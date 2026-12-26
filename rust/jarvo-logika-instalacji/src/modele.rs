//! Modele z manifestu do `<dane>/jarvo/models` (docs/NATYWNIE.md: V02, V03, V07, V10, D06, I39; c3 krok 8).
//!
//! Sekcja `modele` manifestu: pliki niezależne od platformy z przypiętej rewizji repo modelu (adres z commitem, sha256,
//! rozmiar). Instalator pobiera modele z `kiedy: instalacja` (bez pola: instalacja): lektory Matcha-TTS-PL i Paradee,
//! Indra OCR, języki Tesseracta, fonty Noto i e5-small (wektory skarbca wiedzy); Parakeet, Silero, MODNet i YuNet
//! przyjdą przy pierwszym użyciu. Każdy plik przez rust/jarvo-logika-instalacji/src/pobieracz.rs (suma przed użyciem, pasek, wznawianie). Obok
//! plików `JARVO-ZRODLO.txt` jak w obrazie (skąd, która rewizja, licencja) i znacznik `.jarvo-model.json` z sumami:
//! drugi przebieg sprawdza same rozmiary plików, bez liczenia sum i bez sieci.
//!
//! Wpis `model-<nazwa>` w `<stan>/narzedzia.json` daje procesom Jarva katalog modelu w zmiennej, której szukają
//! skrypty floty (ZMIENNE: jarvo-tts, jarvo skrypt ocr, Tesseract); pozostałe modele czytają JARVO_MODELS_DIR.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::pobieracz;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_fundament::system;

/// Znacznik gotowego modelu z rewizją i sumami plików.
pub const ZNACZNIK: &str = ".jarvo-model.json";
/// Plik ze źródłem, rewizją i licencją modelu obok plików.
pub const ZRODLO: &str = "JARVO-ZRODLO.txt";
/// Zmienne procesów Jarva z katalogiem modelu (domyślne wartości skryptów to ścieżki obrazu /opt/jarvo/models).
pub(crate) const ZMIENNE: [(&str, &str); 5] = [
    ("matcha-pl", "JARVO_TTS_MATCHA_DIR"),
    ("paradee", "JARVO_TTS_MODEL_DIR"),
    ("indra-ocr", "INDRA_OCR_MODEL_DIR"),
    ("fonty-noto-sans", "JARVO_FONTY_NOTO_SANS"),
    ("fonty-noto-emoji", "JARVO_FONTY_NOTO_EMOJI"),
];

const KONCOWKA_OPISU: &str = concat!(
    "Pobrane przez instalator Jarva z sumą sha256 każdego pliku (vendor/natywne.yaml, sekcja modele; ",
    "przegląd: vendor/zrodla.yaml).\n"
);

/// Tekst ścieżki jak `str(Path)`.
fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Brakujący klucz modelu (`KeyError`).
fn brak(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::BrakKlucza, klucz)
}

/// Słownik modelu; inna wartość to `TypeError`.
fn obiekt(v: &Value) -> Result<&Map<String, Value>, Blad> {
    v.as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "model musi być słownikiem".to_owned()))
}

/// `model.get("pliki") or []`: lista słowników plików modelu.
fn pliki(m: &Map<String, Value>) -> Result<Vec<&Map<String, Value>>, Blad> {
    let Some(v) = m.get("pliki").filter(|v| prawdziwa(v)) else {
        return Ok(Vec::new());
    };
    let lista = v
        .as_array()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "'pliki' musi być listą".to_owned()))?;
    lista.iter().map(obiekt).collect()
}

/// Pole modelu jako napis; brak to `KeyError`, inny typ to `TypeError`.
fn pole_tekst<'a>(m: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match m.get(klucz) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(Blad::komunikat(Rodzaj::ZlyTyp, format!("'{klucz}' musi być napisem"))),
        None => Err(brak(klucz)),
    }
}

/// Rozmiar pliku z manifestu: liczba całkowita albo napis z liczbą (`int()`), fałszywa wartość to `None`.
fn rozmiar(p: &Map<String, Value>) -> Result<Option<i64>, Blad> {
    let Some(v) = p.get("rozmiar").filter(|v| prawdziwa(v)) else {
        return Ok(None);
    };
    let liczba = match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)
            }
        }
        Value::String(s) => parsuj(s),
        _ => None,
    };
    liczba
        .map(Some)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "rozmiar musi być liczbą całkowitą".to_owned()))
}

/// Suma rozmiarów plików modelu (`sum(int(p.get("rozmiar") or 0))`).
fn suma_rozmiarow(pliki: &[&Map<String, Value>]) -> Result<i64, Blad> {
    let mut suma = 0_i64;
    for p in pliki {
        suma = suma.saturating_add(rozmiar(p)?.unwrap_or(0));
    }
    Ok(suma)
}

/// Sygnał przerwania jako błąd rdzenia (binding zamienia go na `KeyboardInterrupt`).
fn sprawdz_przerwanie<E: From<Blad>>(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), E> {
    przerwanie().map_err(|e| E::from(Blad::bez_sciezki(e)))
}

/// Nazwy modeli z `kiedy: instalacja` (bez pola: instalacja) w kolejności manifestu.
pub fn do_instalacji(modele: &Value) -> Result<Vec<String>, Blad> {
    let mapa = obiekt(modele)?;
    Ok(mapa
        .iter()
        .filter(|(_, m)| {
            m.as_object().is_some_and(|m| match m.get("kiedy") {
                None => true,
                Some(Value::String(k)) => k.is_empty() || k == "instalacja",
                Some(v) => !prawdziwa(v),
            })
        })
        .map(|(n, _)| n.clone())
        .collect())
}

/// Katalog modelu: `Path(katalog_modeli) / str(model["katalog"])`.
pub fn katalog(katalog_modeli: &Path, model: &Value) -> Result<PathBuf, Blad> {
    let nazwa = obiekt(model)?.get("katalog").ok_or_else(|| brak("katalog"))?;
    let baza = system::pathlib(katalog_modeli.as_os_str());
    Ok(system::pathlib(baza.join(tekst_pythona(nazwa)).as_os_str()))
}

/// Opis źródła modelu do `JARVO-ZRODLO.txt`.
pub fn opis(nazwa: &str, model: &Value) -> Result<String, Blad> {
    let m = obiekt(model)?;
    let pole = |k| m.get(k).map_or_else(|| "?".to_owned(), tekst_pythona);
    Ok(format!(
        "{nazwa}: pliki bez zmian z {} w rewizji {}.\nLicencja: {}. Rola: {}.\n{KONCOWKA_OPISU}",
        pole("zrodlo"),
        pole("rewizja"),
        pole("licencja"),
        pole("rola")
    ))
}

/// Znacznik gotowego modelu: `{"rewizja": ..., "pliki": {cel: [sha256, rozmiar]}}`; model MLX (plik ma `git_oid`)
/// dostaje `"format": "mlx"` i sumę z `sha256` albo `git_oid`, jak w `lokalny_instalator._znacznik_mlx`.
pub(crate) fn znacznik(model: &Value) -> Result<Value, Blad> {
    let m = obiekt(model)?;
    let pliki = pliki(m)?;
    let mlx = pliki.iter().any(|p| p.contains_key("git_oid"));
    let mut mapa = Map::new();
    for p in pliki {
        let cel = p.get("cel").ok_or_else(|| brak("cel"))?;
        let sha = if mlx {
            let suma = p.get("sha256").filter(|v| prawdziwa(v));
            let git = p.get("git_oid").filter(|v| prawdziwa(v));
            suma.or(git).cloned().unwrap_or_else(|| Value::String(String::new()))
        } else {
            p.get("sha256").cloned().ok_or_else(|| brak("sha256"))?
        };
        let rozmiar = p.get("rozmiar").cloned().unwrap_or(Value::Null);
        mapa.insert(tekst_pythona(cel), Value::Array(vec![sha, rozmiar]));
    }
    let rewizja = m.get("rewizja").cloned().unwrap_or(Value::Null);
    let mut wynik = Map::new();
    wynik.insert("rewizja".to_owned(), rewizja);
    if mlx {
        wynik.insert("format".to_owned(), Value::String("mlx".to_owned()));
    }
    wynik.insert("pliki".to_owned(), Value::Object(mapa));
    Ok(Value::Object(wynik))
}

/// Znacznik z tymi samymi sumami i pliki o rozmiarach z manifestu (bez liczenia sum).
pub fn gotowy(kat: &Path, model: &Value) -> Result<bool, Blad> {
    let kat = system::pathlib(kat.as_os_str());
    let plik_znacznika = system::pathlib(kat.join(ZNACZNIK).as_os_str());
    if wczytaj_json(&plik_znacznika) != znacznik(model)? {
        return Ok(false);
    }
    for p in pliki(obiekt(model)?)? {
        let cel = p.get("cel").ok_or_else(|| brak("cel"))?;
        let plik = system::pathlib(kat.join(tekst_pythona(cel)).as_os_str());
        let meta = fs::metadata(&plik).ok().filter(|m| m.is_file());
        let Some(meta) = meta else {
            return Ok(false);
        };
        if rozmiar(p)?.is_some_and(|r| meta.len() != r as u64) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Wpis `model-<nazwa>` dla narzedzia.json.
pub(crate) fn wpis_spisu(nazwa: &str, model: &Value, kat: &Path) -> Result<Value, Blad> {
    let kat = tekst(kat);
    let rewizja = obiekt(model)?
        .get("rewizja")
        .filter(|v| prawdziwa(v))
        .map_or_else(|| "?".to_owned(), tekst_pythona);
    let wersja: String = rewizja.chars().take(12).collect();
    let zmienna = ZMIENNE.iter().find(|(n, _)| *n == nazwa).map(|(_, z)| *z);
    let env = zmienna.map_or_else(Map::new, |z| {
        Map::from_iter([(z.to_owned(), Value::String(kat.clone()))])
    });
    Ok(json!({
        "wersja": wersja,
        "katalog": kat,
        "bin": [],
        "env": Value::Object(env)
    }))
}

/// Model z manifestu w postaci, którą pobiera `pobieracz::zainstaluj_model`.
fn model_pobieracza(model: &Value) -> Result<pobieracz::Model, Blad> {
    let m = obiekt(model)?;
    let katalog = pole_tekst(m, "katalog")?.to_owned();
    let lista = m
        .get("pliki")
        .ok_or_else(|| brak("pliki"))?
        .as_array()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "'pliki' musi być listą".to_owned()))?;
    let mut pliki = Vec::with_capacity(lista.len());
    for p in lista {
        let p = obiekt(p)?;
        pliki.push(pobieracz::PlikModelu {
            cel: pole_tekst(p, "cel")?.to_owned(),
            url: pole_tekst(p, "url")?.to_owned(),
            sha256: pole_tekst(p, "sha256")?.to_owned(),
            rozmiar: rozmiar(p)?,
        });
    }
    Ok(pobieracz::Model { katalog, pliki })
}

/// Kanał paska postępu: pisze do strumienia wywołującego, a błąd wywołania oddaje po pobraniu.
struct Kanal<'a, E> {
    pisz: &'a mut dyn FnMut(&str) -> Result<(), E>,
    blad: &'a mut Option<E>,
    tty: bool,
}

impl<E> pobieracz::Wyjscie<Blad> for Kanal<'_, E> {
    fn isatty(&mut self) -> Result<bool, Blad> {
        Ok(self.tty)
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        (self.pisz)(tekst).map_err(|e| {
            *self.blad = Some(e);
            Blad::komunikat(Rodzaj::ZlaWartosc, "błąd wyjścia".to_owned())
        })
    }

    fn oproznij(&mut self) -> Result<(), Blad> {
        Ok(())
    }
}

/// Błąd pobierania staje się `BladModelu` z tym samym komunikatem, inne błędy idą bez zmian.
fn blad_modelu(blad: Blad) -> Blad {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Pobieranie,
            tekst,
        } => Blad::komunikat(Rodzaj::Model, tekst),
        inny => inny,
    }
}

/// Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano).
#[allow(clippy::too_many_arguments)]
pub fn zainstaluj<E: From<Blad>>(
    nazwa: &str,
    model: &Value,
    katalog_modeli: &Path,
    pasek: bool,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    postep: &mut dyn FnMut(i64, i64, &str) -> Result<(), E>,
    wyjscie: &mut dyn FnMut(&str) -> Result<(), E>,
    tty: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, bool), E> {
    let kat = katalog(katalog_modeli, model)?;
    let m = obiekt(model)?;
    let pliki = pliki(m)?;
    sprawdz_przerwanie(przerwanie)?;
    if gotowy(&kat, model)? {
        let suma = suma_rozmiarow(&pliki)?;
        postep(suma, suma, nazwa)?;
        sprawdz_przerwanie(przerwanie)?;
        let wpis = wpis_spisu(nazwa, model, &kat)?;
        return Ok((wpis, false));
    }
    sprawdz_przerwanie(przerwanie)?;
    let suma = suma_rozmiarow(&pliki)?;
    let rewizja: String = tekst_pythona(m.get("rewizja").unwrap_or(&Value::Null))
        .chars()
        .take(12)
        .collect();
    let komunikat = format!(
        "model {nazwa}: {} plików, {:.0} MB (rewizja {rewizja})",
        pliki.len(),
        suma as f64 / 1e6
    );
    log(&komunikat)?;
    sprawdz_przerwanie(przerwanie)?;
    let model_pob = model_pobieracza(model)?;
    let mut blad_postepu: Option<E> = None;
    let mut blad_kanalu: Option<E> = None;
    let wynik = {
        let mut postep_cb = |mam: i64, razem: i64, nazwa_pliku: &str| -> Result<(), Blad> {
            match postep(mam, razem, nazwa_pliku) {
                Ok(()) => Ok(()),
                Err(e) => {
                    blad_postepu = Some(e);
                    Err(Blad::komunikat(Rodzaj::ZlaWartosc, "błąd postępu".to_owned()))
                }
            }
        };
        let mut kanal = Kanal {
            pisz: wyjscie,
            blad: &mut blad_kanalu,
            tty,
        };
        let mut opcje = pobieracz::OpcjeInstalacji {
            pasek,
            wyjscie: &mut kanal,
            usun_archiwum: false,
            postep: Some(&mut postep_cb),
        };
        pobieracz::zainstaluj_model::<Blad>(nazwa, &model_pob, katalog_modeli, &mut opcje, &mut *przerwanie)
    };
    if let Some(e) = blad_postepu.or(blad_kanalu) {
        return Err(e);
    }
    match wynik {
        Ok(_) => {}
        Err(blad) => return Err(E::from(blad_modelu(blad))),
    }
    sprawdz_przerwanie(przerwanie)?;
    let opis = opis(nazwa, model)?;
    jarvo_fundament::przenosne::zapisz_atomowo(&kat.join(ZRODLO), opis.as_bytes(), None, 20)?;
    sprawdz_przerwanie(przerwanie)?;
    let znacznik = znacznik(model)?;
    let json = format!("{}\n", dumps(&znacznik, false, false, Some(2)));
    sprawdz_przerwanie(przerwanie)?;
    jarvo_fundament::przenosne::zapisz_atomowo(&kat.join(ZNACZNIK), json.as_bytes(), None, 20)?;
    let wpis = wpis_spisu(nazwa, model, &kat)?;
    Ok((wpis, true))
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    const REV: &str = "93744740ae645648c003abb09e8c617d9c5e34cd";
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn model() -> Value {
        json!({"zrodlo": "atrapa", "rewizja": REV, "licencja": "CC", "rola": "lektor", "katalog": "m",
               "pliki": [{"cel": "a", "url": "https://x/a", "sha256": SHA, "rozmiar": 3}]})
    }

    fn json_znacznika(m: &Value) -> String {
        format!("{}\n", dumps(&znacznik(m).unwrap(), false, false, Some(2)))
    }

    #[test]
    fn znacznik_gotowy_i_mlx() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("m");
        let m = model();
        assert!(!gotowy(&kat, &m).unwrap());
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("a"), b"abc").unwrap();
        let z = json_znacznika(&m);
        let oczekiwany = format!(
            "{{\n  \"rewizja\": \"{REV}\",\n  \"pliki\": {{\n    \"a\": [\n      \"{SHA}\",\n      3\n    ]\n  }}\n}}\n"
        );
        assert_eq!(z, oczekiwany);
        fs::write(kat.join(ZNACZNIK), &z).unwrap();
        assert!(gotowy(&kat, &m).unwrap());
        fs::write(kat.join("a"), b"ab").unwrap();
        assert!(!gotowy(&kat, &m).unwrap());
        let tekstowy = json!({"rewizja": "r", "pliki": [{"cel": "a", "sha256": SHA, "rozmiar": "3"}]});
        fs::write(kat.join("a"), b"abc").unwrap();
        fs::write(kat.join(ZNACZNIK), json_znacznika(&tekstowy)).unwrap();
        assert!(gotowy(&kat, &tekstowy).unwrap());
        let mlx = znacznik(&json!({"rewizja": "main", "pliki": [{"cel": "c", "git_oid": "oid"}]})).unwrap();
        assert_eq!(
            (mlx["format"].as_str(), mlx["pliki"]["c"][0].as_str()),
            (Some("mlx"), Some("oid"))
        );
        assert_eq!(
            znacznik(&json!({"pliki": [{"sha256": "s"}]})).unwrap_err().to_string(),
            "'cel'"
        );
    }

    #[test]
    fn zainstaluj_gotowy_przerwanie_i_bledy() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("models");
        let m = model();
        let kat = katalog(&baza, &m).unwrap();
        let mut log = |_: &str| -> Result<(), Blad> { Ok(()) };
        let mut postep = |_: i64, _: i64, _: &str| -> Result<(), Blad> { panic!("postep przed pobraniem") };
        let mut wyj = |_: &str| -> Result<(), Blad> { Ok(()) };
        let mut przerwanie = || Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
        let err = zainstaluj(
            "m",
            &m,
            &baza,
            false,
            &mut log,
            &mut postep,
            &mut wyj,
            false,
            &mut przerwanie,
        )
        .unwrap_err();
        assert!(matches!(err, Blad::System { .. }) && !kat.join(ZRODLO).exists());
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("a"), b"abc").unwrap();
        fs::write(kat.join(ZNACZNIK), json_znacznika(&m)).unwrap();
        let mut postep = |mam: i64, razem: i64, n: &str| -> Result<(), Blad> {
            assert_eq!((mam, razem, n), (3, 3, "m"));
            Ok(())
        };
        let mut przerwanie = || Ok(());
        let (wpis, zmiana) = zainstaluj(
            "m",
            &m,
            &baza,
            false,
            &mut log,
            &mut postep,
            &mut wyj,
            false,
            &mut przerwanie,
        )
        .unwrap();
        assert!(!zmiana && wpis["wersja"] == "93744740ae64");
        assert_eq!(
            blad_modelu(Blad::komunikat(Rodzaj::Pobieranie, "suma")).to_string(),
            "suma"
        );
        let zly = json!({"katalog": "m", "pliki": [{"cel": 5, "url": "https://x", "sha256": SHA}]});
        assert!(matches!(
            model_pobieracza(&zly),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            })
        ));
    }

    #[test]
    fn do_instalacji_opis_wpis_katalog() {
        let modele = json!({"a": {}, "b": {"kiedy": "przy-uzyciu"}, "c": "x", "d": {"kiedy": ""}});
        assert_eq!(do_instalacji(&modele).unwrap(), vec!["a", "d"]);
        assert!(
            opis("x", &json!({"zrodlo": null}))
                .unwrap()
                .starts_with("x: pliki bez zmian z None w rewizji ?.")
        );
        let wpis = wpis_spisu("indra-ocr", &json!({"rewizja": "łąka1234567890"}), Path::new("/m")).unwrap();
        assert_eq!(
            (wpis["wersja"].as_str(), wpis["env"]["INDRA_OCR_MODEL_DIR"].as_str()),
            (Some("łąka12345678"), Some("/m"))
        );
        assert_eq!(
            katalog(Path::new("/models"), &json!({})).unwrap_err().to_string(),
            "'katalog'"
        );
    }
}
