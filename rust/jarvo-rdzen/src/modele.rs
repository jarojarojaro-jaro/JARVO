//! Modele z manifestu do `<dane>/jarvo/models` (docs/NATYWNIE.md: V02, V03, V07, V10, D06, I39; c3 krok 8).
//!
//! Sekcja `modele` manifestu: pliki niezależne od platformy z przypiętej rewizji repo modelu (adres z commitem, sha256,
//! rozmiar). Instalator pobiera modele z `kiedy: instalacja` (bez pola: instalacja): lektory Matcha-TTS-PL i Paradee,
//! Indra OCR, języki Tesseracta, fonty Noto i e5-small (wektory skarbca wiedzy); Parakeet, Silero, MODNet i YuNet
//! przyjdą przy pierwszym użyciu. Każdy plik przez jarvo/pobieracz.py (suma przed użyciem, pasek, wznawianie). Obok
//! plików `JARVO-ZRODLO.txt` jak w obrazie (skąd, która rewizja, licencja) i znacznik `.jarvo-model.json` z sumami:
//! drugi przebieg sprawdza same rozmiary plików, bez liczenia sum i bez sieci.
//!
//! Wpis `model-<nazwa>` w `<stan>/narzedzia.json` daje procesom Jarva katalog modelu w zmiennej, której szukają
//! skrypty floty (ZMIENNE: jarvo-tts, ocr.py, Tesseract); pozostałe modele czytają JARVO_MODELS_DIR.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::system;

/// Znacznik gotowego modelu z rewizją i sumami plików.
pub const ZNACZNIK: &str = ".jarvo-model.json";
/// Plik ze źródłem, rewizją i licencją modelu obok plików.
pub const ZRODLO: &str = "JARVO-ZRODLO.txt";
/// Zmienne procesów Jarva z katalogiem modelu (domyślne wartości skryptów to ścieżki obrazu /opt/jarvo/models).
pub const ZMIENNE: [(&str, &str); 5] = [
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
    let nazwa = model.get("katalog").ok_or_else(|| brak("katalog"))?;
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

/// Znacznik gotowego modelu: `{"rewizja": ..., "pliki": {cel: [sha256, rozmiar]}}`.
pub fn znacznik(model: &Value) -> Result<Value, Blad> {
    let m = obiekt(model)?;
    let mut mapa = Map::new();
    for p in pliki(m)? {
        let cel = p.get("cel").ok_or_else(|| brak("cel"))?;
        let sha = p.get("sha256").cloned().ok_or_else(|| brak("sha256"))?;
        let rozmiar = p.get("rozmiar").cloned().unwrap_or(Value::Null);
        mapa.insert(tekst_pythona(cel), Value::Array(vec![sha, rozmiar]));
    }
    let rewizja = m.get("rewizja").cloned().unwrap_or(Value::Null);
    let mut wynik = Map::new();
    wynik.insert("rewizja".to_owned(), rewizja);
    wynik.insert("pliki".to_owned(), Value::Object(mapa));
    Ok(Value::Object(wynik))
}

/// Znacznik z tymi samymi sumami i pliki o rozmiarach z manifestu (bez liczenia sum).
pub fn gotowy(kat: &Path, model: &Value) -> Result<bool, Blad> {
    let kat = system::pathlib(kat.as_os_str());
    let plik_znacznika = system::pathlib(kat.join(ZNACZNIK).as_os_str());
    if crate::srodowisko::wczytaj_json(&plik_znacznika) != znacznik(model)? {
        return Ok(false);
    }
    for p in pliki(obiekt(model)?)? {
        let cel = p.get("cel").ok_or_else(|| brak("cel"))?;
        let plik = system::pathlib(kat.join(tekst_pythona(cel)).as_os_str());
        let meta = fs::metadata(&plik).ok().filter(|m| m.is_file());
        let Some(meta) = meta else {
            return Ok(false);
        };
        let zly_rozmiar = p
            .get("rozmiar")
            .and_then(Value::as_i64)
            .is_some_and(|r| r != 0 && meta.len() != r as u64);
        if zly_rozmiar {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Wpis `model-<nazwa>` dla narzedzia.json.
pub fn wpis_spisu(nazwa: &str, model: &Value, kat: &str) -> Result<Value, Blad> {
    let rewizja = model
        .get("rewizja")
        .filter(|v| prawdziwa(v))
        .map_or_else(|| "?".to_owned(), tekst_pythona);
    let wersja: String = rewizja.chars().take(12).collect();
    let zmienna = ZMIENNE.iter().find(|(n, _)| *n == nazwa).map(|(_, z)| *z);
    let env = zmienna.map_or_else(Map::new, |z| {
        Map::from_iter([(z.to_owned(), Value::String(kat.to_owned()))])
    });
    Ok(json!({
        "wersja": wersja,
        "katalog": kat,
        "bin": [],
        "env": Value::Object(env)
    }))
}

/// Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano).
pub fn zainstaluj<E: From<Blad>>(
    nazwa: &str,
    model: &Value,
    katalog_modeli: &Path,
    pasek: bool,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    postep: &mut dyn FnMut(i64, &str) -> Result<(), E>,
    pobierz: &mut dyn FnMut(&str, bool) -> Result<(), E>,
) -> Result<(Value, bool), E> {
    let kat = katalog(katalog_modeli, model)?;
    let m = obiekt(model)?;
    let pliki = pliki(m)?;
    let suma: i64 = pliki
        .iter()
        .map(|p| p.get("rozmiar").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    if gotowy(&kat, model)? {
        postep(suma, nazwa)?;
        let wpis = wpis_spisu(nazwa, model, &tekst(&kat))?;
        return Ok((wpis, false));
    }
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
    pobierz(nazwa, pasek)?;
    let opis = opis(nazwa, model)?;
    crate::przenosne::zapisz_atomowo(&kat.join(ZRODLO), opis.as_bytes(), None, 20)?;
    let znacznik = znacznik(model)?;
    let json = serde_json::to_string_pretty(&znacznik)
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
    let json = format!("{json}\n");
    crate::przenosne::zapisz_atomowo(&kat.join(ZNACZNIK), json.as_bytes(), None, 20)?;
    let wpis = wpis_spisu(nazwa, model, &tekst(&kat))?;
    Ok((wpis, true))
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const REVIZJA: &str = "93744740ae645648c003abb09e8c617d9c5e34cd";
    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn model() -> Value {
        json!({
            "zrodlo": "atrapa-tts",
            "rewizja": REVIZJA,
            "licencja": "CC-BY-SA-4.0",
            "rola": "lektor",
            "katalog": "matcha-pl",
            "pliki": [
                {"cel": "meski/model.onnx", "url": "https://x/a", "sha256": SHA_A, "rozmiar": 4},
                {"cel": "LICENSE", "url": "https://x/b", "sha256": SHA_B, "rozmiar": 13}
            ]
        })
    }

    #[test]
    fn zainstaluj_zapisuje_dokladne_pliki() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("models");
        let m = model();
        let kat = katalog(&baza, &m).unwrap();
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> { logi.push(t.to_owned()); Ok(()) };
        let mut pobrania = 0;
        let mut pobierz = |_: &str, _: bool| -> Result<(), Blad> { pobrania += 1; Ok(()) };
        let mut postep = |_: i64, _: &str| -> Result<(), Blad> { panic!("postep przed pobraniem") };
        let (wpis, zmiana) =
            zainstaluj("matcha-pl", &m, &baza, false, &mut log, &mut postep, &mut pobierz).unwrap();
        assert!(zmiana && pobrania == 1);
        assert_eq!(logi, vec!["model matcha-pl: 2 plików, 0 MB (rewizja 93744740ae64)".to_owned()]);
        let k = tekst(&kat);
        assert_eq!(wpis["wersja"].as_str(), Some("93744740ae64"));
        assert_eq!(wpis["katalog"].as_str(), Some(k.as_str()));
        assert_eq!(wpis["env"]["JARVO_TTS_MATCHA_DIR"].as_str(), Some(k.as_str()));
        assert_eq!(
            fs::read_to_string(kat.join(ZRODLO)).unwrap(),
            format!("matcha-pl: pliki bez zmian z atrapa-tts w rewizji {REVIZJA}.\nLicencja: CC-BY-SA-4.0. Rola: lektor.\nPobrane przez instalator Jarva z sumą sha256 każdego pliku (vendor/natywne.yaml, sekcja modele; przegląd: vendor/zrodla.yaml).\n")
        );
        let znacznik_oczekiwany = format!(
            "{{\n  \"rewizja\": \"{REVIZJA}\",\n  \"pliki\": {{\n    \"meski/model.onnx\": [\n      \"{SHA_A}\",\n      4\n    ],\n    \"LICENSE\": [\n      \"{SHA_B}\",\n      13\n    ]\n  }}\n}}\n"
        );
        assert_eq!(fs::read_to_string(kat.join(ZNACZNIK)).unwrap(), znacznik_oczekiwany);
    }

    #[test]
    fn gotowy_sprawdza_znacznik_rozmiar_i_brak_pliku() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("m");
        let m = json!({"rewizja": REVIZJA, "pliki": [
            {"cel": "a.bin", "sha256": SHA_A, "rozmiar": 3},
            {"cel": "pusty", "sha256": SHA_B, "rozmiar": 0}
        ]});
        assert!(!gotowy(&kat, &m).unwrap());
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("a.bin"), b"abc").unwrap();
        fs::write(kat.join("pusty"), b"x").unwrap();
        let z = format!("{}\n", serde_json::to_string_pretty(&znacznik(&m).unwrap()).unwrap());
        fs::write(kat.join(ZNACZNIK), z).unwrap();
        assert!(gotowy(&kat, &m).unwrap());
        fs::write(kat.join("a.bin"), b"ab").unwrap();
        assert!(!gotowy(&kat, &m).unwrap());
        fs::write(kat.join("a.bin"), b"abc").unwrap();
        fs::remove_file(kat.join("pusty")).unwrap();
        assert!(!gotowy(&kat, &m).unwrap());
        fs::write(kat.join(ZNACZNIK), "{}").unwrap();
        assert!(!gotowy(&kat, &m).unwrap());
        assert_eq!(
            znacznik(&json!({"pliki": [{"sha256": "s"}]}))
                .unwrap_err()
                .to_string(),
            "'cel'"
        );
    }

    #[test]
    fn przerwanie_i_blad_pobierania_nie_zapisuja_plikow() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("models");
        let m = model();
        let kat = katalog(&baza, &m).unwrap();
        let mut postep = |_: i64, _: &str| -> Result<(), Blad> { Ok(()) };
        let mut pobierz = |_: &str, _: bool| -> Result<(), Blad> { Ok(()) };
        let mut log =
            |_: &str| -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano")) };
        let err =
            zainstaluj("m", &m, &baza, false, &mut log, &mut postep, &mut pobierz).unwrap_err();
        assert_eq!(err.to_string(), "przerwano");
        let mut log = |_: &str| -> Result<(), Blad> { Ok(()) };
        let mut pobierz = |_: &str, _: bool| -> Result<(), Blad> {
            Err(Blad::komunikat(Rodzaj::Model, "suma sha256 się nie zgadza"))
        };
        let err =
            zainstaluj("m", &m, &baza, false, &mut log, &mut postep, &mut pobierz).unwrap_err();
        assert!(matches!(err, Blad::Komunikat { rodzaj: Rodzaj::Model, .. }));
        assert!(!kat.join(ZRODLO).exists() && !kat.join(ZNACZNIK).exists());
        let brak = json!({});
        assert_eq!(katalog(&baza, &brak).unwrap_err().to_string(), "'katalog'");
    }

    #[test]
    fn do_instalacji_wpis_spisu_i_opis_granice() {
        let modele = json!({"puste": {"kiedy": ""}, "brak": {}, "null": {"kiedy": null},
                            "zero": {"kiedy": 0}, "inny": {"kiedy": "przy-uzyciu"}, "x": "y"});
        assert_eq!(
            do_instalacji(&modele).unwrap(),
            vec!["puste".to_owned(), "brak".to_owned(), "null".to_owned(), "zero".to_owned()]
        );
        let wpis = wpis_spisu("indra-ocr", &json!({"rewizja": "łąka1234567890"}), "/m").unwrap();
        assert_eq!(wpis["wersja"].as_str(), Some("łąka12345678"));
        assert_eq!(wpis["env"]["INDRA_OCR_MODEL_DIR"].as_str(), Some("/m"));
        let pusty = wpis_spisu("nieznany", &json!({"rewizja": ""}), "/m").unwrap();
        assert_eq!(pusty["wersja"].as_str(), Some("?"));
        assert_eq!(pusty["env"], json!({}));
        assert_eq!(
            opis("x", &json!({"zrodlo": null, "rewizja": 5})).unwrap(),
            "x: pliki bez zmian z None w rewizji 5.\nLicencja: ?. Rola: ?.\nPobrane przez instalator Jarva z sumą sha256 każdego pliku (vendor/natywne.yaml, sekcja modele; przegląd: vendor/zrodla.yaml).\n"
        );
    }
}
