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

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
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

/// Błąd `x.get` z Pythona dla wartości, która nie jest słownikiem.
fn blad_get(v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute 'get'", typ_pythona(v)),
    )
}

/// `x.get(klucz)` z Pythona: brak klucza to `None`, a wartość to kopia.
fn pobierz(v: &Value, klucz: &str) -> Result<Value, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).cloned().unwrap_or(Value::Null)),
        inne => Err(blad_get(inne)),
    }
}

/// `x.get(klucz, domyslna)` z Pythona.
fn pobierz_domyslny(v: &Value, klucz: &str, domyslna: Value) -> Result<Value, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).cloned().unwrap_or(domyslna)),
        inne => Err(blad_get(inne)),
    }
}

/// `x[klucz]` z Pythona na wartości JSON.
fn element(v: &Value, klucz: &str) -> Result<Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

/// Iteracja z Pythona: lista, klucze słownika albo znaki napisu.
fn iteruj(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().map(Value::String).collect()),
        Value::String(s) => Ok(s.chars().map(|z| Value::String(z.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// `model.get("pliki") or []` z Pythona.
fn pliki(model: &Value) -> Result<Vec<Value>, Blad> {
    let wartosc = pobierz(model, "pliki")?;
    if prawdziwa(&wartosc) {
        iteruj(&wartosc)
    } else {
        Ok(Vec::new())
    }
}

/// `int(x)` z Pythona dla wartości JSON.
fn na_int(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, format!("int too large: {u}"))
                })
            } else if let Some(f) = n.as_f64() {
                if f.is_nan() {
                    Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float NaN to integer",
                    ))
                } else if f.is_infinite() {
                    Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float infinity to integer",
                    ))
                } else {
                    Ok(f.trunc() as i64)
                }
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid int"))
            }
        }
        Value::String(s) => parsuj_int(s),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

/// Błąd `int(napis)` z Pythona.
fn zly_int(s: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
    )
}

/// `int(napis)` z Pythona: odstępy wokół, znak, cyfry i podkreślenia między cyframi.
fn parsuj_int(s: &str) -> Result<i64, Blad> {
    let tekst = system::py_strip(s);
    let (ujemna, cyfry) = match tekst.as_bytes().first() {
        Some(b'+') => (false, &tekst[1..]),
        Some(b'-') => (true, &tekst[1..]),
        _ => (false, tekst),
    };
    let mut wynik: i128 = 0;
    let mut poprzednia_cyfra = false;
    let mut jakakolwiek = false;
    for z in cyfry.chars() {
        if z == '_' {
            if !poprzednia_cyfra {
                return Err(zly_int(s));
            }
            poprzednia_cyfra = false;
            continue;
        }
        let Some(cyfra) = z.to_digit(10) else {
            return Err(zly_int(s));
        };
        wynik = wynik
            .checked_mul(10)
            .and_then(|w| w.checked_add(i128::from(cyfra)))
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("int too large: {s}")))?;
        poprzednia_cyfra = true;
        jakakolwiek = true;
    }
    if !jakakolwiek || !poprzednia_cyfra {
        return Err(zly_int(s));
    }
    if ujemna {
        wynik = -wynik;
    }
    i64::try_from(wynik).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, format!("int too large: {s}")))
}

/// Wartość całkowita z `Value` do porównania jak w Pythonie (`True == 1`, `1 == 1.0`).
fn jako_calkowita(v: &Value) -> Option<i128> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n.as_i64().map(i128::from).or(n.as_u64().map(i128::from)),
        _ => None,
    }
}

/// Wartość liczbowa z `Value` jako `f64` do porównania jak w Pythonie.
fn jako_float(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Porównanie liczby całkowitej z `f64` jak `int == float` w Pythonie.
fn porownaj_int_float(calkowita: i128, zmiennoprzecinkowa: f64) -> bool {
    if !zmiennoprzecinkowa.is_finite() || zmiennoprzecinkowa.fract() != 0.0 {
        return false;
    }
    if zmiennoprzecinkowa < i128::MIN as f64 || zmiennoprzecinkowa > i128::MAX as f64 {
        return false;
    }
    calkowita == zmiennoprzecinkowa as i128
}

/// Porównanie liczb jak w Pythonie.
fn rowne_liczby(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (jako_calkowita(a), jako_calkowita(b)) {
        return x == y;
    }
    let (Some(fa), Some(fb)) = (jako_float(a), jako_float(b)) else {
        return false;
    };
    if fa.is_nan() || fb.is_nan() {
        return false;
    }
    match (jako_calkowita(a), jako_calkowita(b)) {
        (Some(ia), None) => porownaj_int_float(ia, fb),
        (None, Some(ib)) => porownaj_int_float(ib, fa),
        _ => fa == fb,
    }
}

/// Porównanie wartości JSON jak `==` w Pythonie (kolejność kluczy bez znaczenia, `1 == 1.0`, `True == 1`).
fn rowne_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(_), Value::Bool(_)) => a == b,
        (Value::Bool(_), Value::Number(_))
        | (Value::Number(_), Value::Bool(_))
        | (Value::Number(_), Value::Number(_)) => rowne_liczby(a, b),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(u, v)| rowne_py(u, v))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| rowne_py(v, w)))
        }
        _ => false,
    }
}

/// Napis JSON jak `json.dumps(..., ensure_ascii=False)`.
fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => {
                let _ = write!(&mut wynik, "\\u{:04x}", z as u32);
            }
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

/// `json.dumps(..., ensure_ascii=False, indent=2)` dla wartości JSON, w kolejności kluczy słownika.
fn dumps_py(v: &Value, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_py(x, poziom + 1)))
                .collect();
            format!("[\n{}\n{koncowe}]", elementy.join(",\n"))
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let elementy: Vec<String> = mapa
                .iter()
                .map(|(k, x)| format!("{wciecie}{}: {}", napis_json(k), dumps_py(x, poziom + 1)))
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

/// Klucz słownika `_znacznik` w postaci, w jakiej `json.dumps` zapisuje klucz.
fn klucz_json(v: &Value) -> Result<String, Blad> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_owned()),
        Value::Null => Ok("null".to_owned()),
        Value::Number(_) => Ok(tekst_pythona(v)),
        Value::Array(_) | Value::Object(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("unhashable type: '{}'", typ_pythona(v)),
        )),
    }
}

/// `isinstance(m, dict) and (m.get("kiedy") or "instalacja") == "instalacja"` dla jednego wpisu.
pub fn kwalifikuje(model: &Value) -> Result<bool, Blad> {
    if !matches!(model, Value::Object(_)) {
        return Ok(false);
    }
    let kiedy = pobierz(model, "kiedy")?;
    let wartosc = if prawdziwa(&kiedy) {
        kiedy
    } else {
        Value::String("instalacja".to_owned())
    };
    match wartosc {
        Value::String(s) => Ok(s == "instalacja"),
        _ => Ok(false),
    }
}

/// Nazwy modeli z `kiedy: instalacja` (bez pola: instalacja) w kolejności manifestu.
pub fn do_instalacji(modele: &Value) -> Result<Vec<String>, Blad> {
    let mapa = match modele {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
            ));
        }
    };
    let mut wynik = Vec::new();
    for (nazwa, model) in mapa {
        if kwalifikuje(model)? {
            wynik.push(nazwa.clone());
        }
    }
    Ok(wynik)
}

/// Katalog modelu: `Path(katalog_modeli) / str(model["katalog"])`.
pub fn katalog(katalog_modeli: &Path, model: &Value) -> Result<PathBuf, Blad> {
    let nazwa = element(model, "katalog")?;
    let nazwa = tekst_pythona(&nazwa);
    let baza = system::pathlib(katalog_modeli.as_os_str());
    Ok(system::pathlib(baza.join(nazwa).as_os_str()))
}

/// Opis źródła modelu do `JARVO-ZRODLO.txt`.
pub fn opis(nazwa: &str, model: &Value) -> Result<String, Blad> {
    let zrodlo = pobierz_domyslny(model, "zrodlo", Value::String("?".to_owned()))?;
    let rewizja = pobierz_domyslny(model, "rewizja", Value::String("?".to_owned()))?;
    let licencja = pobierz_domyslny(model, "licencja", Value::String("?".to_owned()))?;
    let rola = pobierz_domyslny(model, "rola", Value::String("?".to_owned()))?;
    Ok(format!(
        "{nazwa}: pliki bez zmian z {} w rewizji {}.\nLicencja: {}. Rola: {}.\n{}",
        tekst_pythona(&zrodlo),
        tekst_pythona(&rewizja),
        tekst_pythona(&licencja),
        tekst_pythona(&rola),
        KONCOWKA_OPISU
    ))
}

/// Znacznik gotowego modelu: `{"rewizja": ..., "pliki": {cel: [sha256, rozmiar]}}`.
pub fn znacznik(model: &Value) -> Result<Value, Blad> {
    let rewizja = pobierz(model, "rewizja")?;
    let pliki = pliki(model)?;
    let mut mapa = Map::new();
    for p in pliki {
        let cel = klucz_json(&element(&p, "cel")?)?;
        let sha = element(&p, "sha256")?;
        let rozmiar = pobierz(&p, "rozmiar")?;
        mapa.insert(cel, Value::Array(vec![sha, rozmiar]));
    }
    let mut wynik = Map::new();
    wynik.insert("rewizja".to_owned(), rewizja);
    wynik.insert("pliki".to_owned(), Value::Object(mapa));
    Ok(Value::Object(wynik))
}

/// Znacznik z tymi samymi sumami i pliki o rozmiarach z manifestu (bez liczenia sum).
pub fn gotowy(kat: &Path, model: &Value) -> Result<bool, Blad> {
    let kat = system::pathlib(kat.as_os_str());
    let znacznik_modelu = znacznik(model)?;
    let plik_znacznika = system::pathlib(kat.join(ZNACZNIK).as_os_str());
    let z_pliku = crate::srodowisko::wczytaj_json(&plik_znacznika);
    if !rowne_py(&z_pliku, &znacznik_modelu) {
        return Ok(false);
    }
    for p in pliki(model)? {
        let cel = element(&p, "cel")?;
        let cel = match cel {
            Value::String(s) => s,
            inne => {
                let klasa = if crate::sciezki::WINDOWS {
                    "WindowsPath"
                } else {
                    "PosixPath"
                };
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "unsupported operand type(s) for /: '{klasa}' and '{}'",
                        typ_pythona(&inne)
                    ),
                ));
            }
        };
        let plik = system::pathlib(kat.join(cel).as_os_str());
        if !plik.is_file() {
            return Ok(false);
        }
        let rozmiar = pobierz(&p, "rozmiar")?;
        if prawdziwa(&rozmiar) {
            let meta = match fs::metadata(&plik) {
                Ok(meta) => meta,
                Err(_) => return Ok(false),
            };
            let oczekiwany = na_int(&rozmiar)?;
            let oczekiwany = u64::try_from(oczekiwany).unwrap_or(u64::MAX);
            if meta.len() != oczekiwany {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Wpis `model-<nazwa>` dla narzedzia.json.
pub fn wpis_spisu(nazwa: &str, model: &Value, kat: &str) -> Result<Value, Blad> {
    let zmienna = ZMIENNE.iter().find(|(n, _)| *n == nazwa).map(|(_, z)| *z);
    let rewizja = pobierz(model, "rewizja")?;
    let rewizja = if prawdziwa(&rewizja) {
        tekst_pythona(&rewizja)
    } else {
        "?".to_owned()
    };
    let rewizja: String = rewizja.chars().take(12).collect();
    let mut env = Map::new();
    if let Some(zmienna) = zmienna {
        env.insert(zmienna.to_owned(), Value::String(kat.to_owned()));
    }
    let mut wpis = Map::new();
    wpis.insert("wersja".to_owned(), Value::String(rewizja));
    wpis.insert("katalog".to_owned(), Value::String(kat.to_owned()));
    wpis.insert("bin".to_owned(), Value::Array(Vec::new()));
    wpis.insert("env".to_owned(), Value::Object(env));
    Ok(Value::Object(wpis))
}

/// Pobieranie modelu (`pobieracz.zainstaluj_model` w Pythonie) i raport postępu gotowego modelu.
pub trait Pobieracz {
    type Blad;

    /// Czy podano `postep` (`postep is not None` w Pythonie).
    fn ma_postep(&self) -> bool;

    /// `postep(razem, razem, nazwa)` dla gotowego modelu.
    fn postep(&mut self, razem: i64, nazwa: &str) -> Result<(), Self::Blad>;

    /// `pobieracz.zainstaluj_model(nazwa, model, katalog_modeli, pasek=pasek, postep=postep)`.
    fn zainstaluj_model(
        &mut self,
        nazwa: &str,
        model: &Value,
        katalog_modeli: &Path,
        pasek: bool,
    ) -> Result<(), Self::Blad>;
}

/// Suma `int(p.get("rozmiar") or 0)` po plikach modelu.
fn suma_rozmiarow(model: &Value) -> Result<i64, Blad> {
    let mut suma: i64 = 0;
    for p in pliki(model)? {
        let rozmiar = pobierz(&p, "rozmiar")?;
        if prawdziwa(&rozmiar) {
            suma = suma.saturating_add(na_int(&rozmiar)?);
        }
    }
    Ok(suma)
}

/// Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano).
pub fn zainstaluj<E: From<Blad>>(
    nazwa: &str,
    model: &Value,
    katalog_modeli: &Path,
    pasek: bool,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    pobieracz: &mut dyn Pobieracz<Blad = E>,
) -> Result<(Value, bool), E> {
    let kat = katalog(katalog_modeli, model).map_err(E::from)?;
    if gotowy(&kat, model).map_err(E::from)? {
        if pobieracz.ma_postep() {
            let razem = suma_rozmiarow(model).map_err(E::from)?;
            pobieracz.postep(razem, nazwa)?;
        }
        let wpis = wpis_spisu(nazwa, model, &tekst(&kat)).map_err(E::from)?;
        return Ok((wpis, false));
    }
    let suma = suma_rozmiarow(model).map_err(E::from)?;
    let mb = suma as f64 / 1e6;
    let pliki = pliki(model).map_err(E::from)?;
    let rewizja = pobierz(model, "rewizja").map_err(E::from)?;
    let rewizja: String = tekst_pythona(&rewizja).chars().take(12).collect();
    let komunikat = format!(
        "model {nazwa}: {} plików, {mb:.0} MB (rewizja {rewizja})",
        pliki.len()
    );
    log(&komunikat)?;
    pobieracz.zainstaluj_model(nazwa, model, katalog_modeli, pasek)?;
    let opis = opis(nazwa, model).map_err(E::from)?;
    crate::przenosne::zapisz_atomowo(&kat.join(ZRODLO), opis.as_bytes(), None, 20).map_err(E::from)?;
    let znacznik = znacznik(model).map_err(E::from)?;
    let json = format!("{}\n", dumps_py(&znacznik, 0));
    crate::przenosne::zapisz_atomowo(&kat.join(ZNACZNIK), json.as_bytes(), None, 20).map_err(E::from)?;
    let wpis = wpis_spisu(nazwa, model, &tekst(&kat)).map_err(E::from)?;
    Ok((wpis, true))
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    fn rewizja_9() -> String {
        "9".repeat(40)
    }

    fn model_przyklad() -> Value {
        json!({
            "zrodlo": "atrapa-tts",
            "rewizja": rewizja_9(),
            "licencja": "CC-BY-SA-4.0",
            "rola": "lektor",
            "katalog": "matcha-pl",
            "kiedy": "instalacja",
            "pliki": [
                {"cel": "meski/model.onnx", "url": "https://x/a", "sha256": "a".repeat(64), "rozmiar": 600},
                {"cel": "LICENSE", "url": "https://x/b", "sha256": "b".repeat(64), "rozmiar": 16}
            ]
        })
    }

    fn zapisz_znacznik(kat: &Path, model: &Value) {
        let tekst = format!("{}\n", dumps_py(&znacznik(model).unwrap(), 0));
        fs::create_dir_all(kat).unwrap();
        fs::write(kat.join(ZNACZNIK), tekst).unwrap();
    }

    #[derive(Debug, Default)]
    struct AtrapaPobieracza {
        postep: bool,
        pobrania: Vec<(String, PathBuf, bool)>,
        postepy: Vec<(i64, String)>,
        blad: Option<Blad>,
    }

    impl Pobieracz for AtrapaPobieracza {
        type Blad = Blad;

        fn ma_postep(&self) -> bool {
            self.postep
        }

        fn postep(&mut self, razem: i64, nazwa: &str) -> Result<(), Blad> {
            self.postepy.push((razem, nazwa.to_owned()));
            Ok(())
        }

        fn zainstaluj_model(
            &mut self,
            nazwa: &str,
            _model: &Value,
            katalog_modeli: &Path,
            pasek: bool,
        ) -> Result<(), Blad> {
            self.pobrania
                .push((nazwa.to_owned(), katalog_modeli.to_path_buf(), pasek));
            if let Some(blad) = self.blad.take() {
                return Err(blad);
            }
            Ok(())
        }
    }

    #[test]
    fn stale_modulu() {
        assert_eq!(ZNACZNIK, ".jarvo-model.json");
        assert_eq!(ZRODLO, "JARVO-ZRODLO.txt");
        assert_eq!(ZMIENNE.len(), 5);
        assert_eq!(ZMIENNE[0], ("matcha-pl", "JARVO_TTS_MATCHA_DIR"));
        assert_eq!(ZMIENNE[4], ("fonty-noto-emoji", "JARVO_FONTY_NOTO_EMOJI"));
    }

    #[test]
    fn do_instalacji_wybiera_kiedy_instalacja() {
        let modele = json!({
            "matcha-pl": {"kiedy": "instalacja"},
            "bez-pola": {},
            "parakeet": {"kiedy": "przy-uzyciu"},
            "puste-kiedy": {"kiedy": ""},
            "zero": {"kiedy": 0},
            "nie-dict": "cos",
            "lista": [],
            "brak": null,
            "inny": {"kiedy": "instalacja", "katalog": "inny"}
        });
        assert_eq!(
            do_instalacji(&modele).unwrap(),
            vec!["matcha-pl", "bez-pola", "puste-kiedy", "zero", "inny"]
        );
        assert_eq!(do_instalacji(&json!({})).unwrap(), Vec::<String>::new());
        let blad = do_instalacji(&json!([])).unwrap_err();
        assert_eq!(blad.to_string(), "'list' object has no attribute 'items'");
        assert!(matches!(
            do_instalacji(&json!("x")).unwrap_err(),
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
    }

    #[test]
    fn katalog_join_i_bledy_modelu() {
        let baza = Path::new("dane").join("models");
        let oczekiwany = system::pathlib(Path::new("dane").join("models").join("matcha-pl").as_os_str());
        assert_eq!(
            katalog(&baza, &json!({"katalog": "matcha-pl"})).unwrap(),
            oczekiwany
        );
        assert_eq!(
            katalog(&baza, &json!({"katalog": 5})).unwrap(),
            system::pathlib(Path::new("dane").join("models").join("5").as_os_str())
        );
        assert_eq!(
            katalog(&baza, &json!({"katalog": "podkatalog//model"})).unwrap(),
            system::pathlib(Path::new("dane/models/podkatalog/model").as_os_str())
        );
        let brak = katalog(&baza, &json!({})).unwrap_err();
        assert_eq!(brak.to_string(), "'katalog'");
        let zly = katalog(&baza, &json!([])).unwrap_err();
        assert_eq!(zly.to_string(), "list indices must be integers or slices, not str");
        let none = katalog(&baza, &json!(null)).unwrap_err();
        assert_eq!(none.to_string(), "'NoneType' object is not subscriptable");
    }

    #[test]
    fn opis_z_domyslnymi_i_none() {
        let model = model_przyklad();
        assert_eq!(
            opis("matcha-pl", &model).unwrap(),
            format!(
                "matcha-pl: pliki bez zmian z atrapa-tts w rewizji {}.\nLicencja: CC-BY-SA-4.0. Rola: lektor.\n{}",
                rewizja_9(),
                KONCOWKA_OPISU
            )
        );
        let pusty = json!({"zrodlo": null, "rewizja": ["a", 1]});
        assert_eq!(
            opis("x", &pusty).unwrap(),
            format!(
                "x: pliki bez zmian z None w rewizji ['a', 1].\nLicencja: ?. Rola: ?.\n{}",
                KONCOWKA_OPISU
            )
        );
        let blad = opis("x", &json!([])).unwrap_err();
        assert_eq!(blad.to_string(), "'list' object has no attribute 'get'");
    }

    #[test]
    fn znacznik_rewizja_i_pliki_w_kolejnosci() {
        let model = model_przyklad();
        let z = znacznik(&model).unwrap();
        let mapa = z.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["rewizja", "pliki"]);
        let pliki = mapa.get("pliki").unwrap().as_object().unwrap();
        let pliki_klucze: Vec<&str> = pliki.keys().map(String::as_str).collect();
        assert_eq!(pliki_klucze, ["meski/model.onnx", "LICENSE"]);
        assert_eq!(
            pliki.get("LICENSE").unwrap(),
            &json!(["b".repeat(64), 16])
        );
        let bez = json!({"pliki": null});
        assert_eq!(znacznik(&bez).unwrap(), json!({"rewizja": null, "pliki": {}}));
        let bez_rozmiaru = json!({"pliki": [{"cel": "a", "sha256": "s"}]});
        assert_eq!(
            znacznik(&bez_rozmiaru).unwrap(),
            json!({"rewizja": null, "pliki": {"a": ["s", null]}})
        );
        let brak_cel = znacznik(&json!({"pliki": [{"sha256": "s"}]})).unwrap_err();
        assert_eq!(brak_cel.to_string(), "'cel'");
        let brak_sha = znacznik(&json!({"pliki": [{"cel": "a"}]})).unwrap_err();
        assert_eq!(brak_sha.to_string(), "'sha256'");
    }

    #[test]
    fn gotowy_znacznik_rozmiary_i_brak_pliku() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("matcha-pl");
        fs::create_dir_all(kat.join("meski")).unwrap();
        fs::write(kat.join("meski/model.onnx"), b"wagi").unwrap();
        fs::write(kat.join("LICENSE"), b"CC-BY-SA-4.0\n").unwrap();
        let model = json!({
            "rewizja": rewizja_9(),
            "pliki": [
                {"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": 4},
                {"cel": "LICENSE", "sha256": "b".repeat(64), "rozmiar": 13}
            ]
        });
        assert!(!gotowy(&kat, &model).unwrap());
        zapisz_znacznik(&kat, &model);
        assert!(gotowy(&kat, &model).unwrap());
        let inny = json!({"rewizja": "8".repeat(40), "pliki": model.get("pliki").unwrap().clone()});
        assert!(!gotowy(&kat, &inny).unwrap());
        fs::write(kat.join("LICENSE"), b"CC").unwrap();
        assert!(!gotowy(&kat, &model).unwrap());
        fs::write(kat.join("LICENSE"), b"CC-BY-SA-4.0\n").unwrap();
        fs::remove_file(kat.join("LICENSE")).unwrap();
        assert!(!gotowy(&kat, &model).unwrap());

        // rozmiar jako napis i float, porównanie z liczbą w znaczniku
        fs::write(kat.join("LICENSE"), b"CC-BY-SA-4.0\n").unwrap();
        let jako_napis = json!({
            "rewizja": rewizja_9(),
            "pliki": [
                {"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": "4"},
                {"cel": "LICENSE", "sha256": "b".repeat(64), "rozmiar": 13.0}
            ]
        });
        zapisz_znacznik(&kat, &jako_napis);
        assert!(gotowy(&kat, &jako_napis).unwrap());
        let znacznik_z_liczb = json!({
            "rewizja": rewizja_9(),
            "pliki": [
                {"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": 4},
                {"cel": "LICENSE", "sha256": "b".repeat(64), "rozmiar": 13}
            ]
        });
        let z_floatem = json!({
            "rewizja": rewizja_9(),
            "pliki": [
                {"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": 4.0},
                {"cel": "LICENSE", "sha256": "b".repeat(64), "rozmiar": 13.0}
            ]
        });
        zapisz_znacznik(&kat, &znacznik_z_liczb);
        assert!(gotowy(&kat, &z_floatem).unwrap());
        let zly_rozmiar = json!({
            "rewizja": rewizja_9(),
            "pliki": [{"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": "x"}]
        });
        zapisz_znacznik(&kat, &zly_rozmiar);
        let blad = gotowy(&kat, &zly_rozmiar).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "invalid literal for int() with base 10: 'x'"
        );
        let zerowy = json!({
            "rewizja": rewizja_9(),
            "pliki": [{"cel": "meski/model.onnx", "sha256": "a".repeat(64), "rozmiar": null}]
        });
        zapisz_znacznik(&kat, &zerowy);
        assert!(gotowy(&kat, &zerowy).unwrap());

        // katalog zamiast pliku
        let t2 = Katalog::nowy();
        let kat2 = t2.sciezka().join("m");
        fs::create_dir_all(kat2.join("plik")).unwrap();
        let model2 = json!({
            "rewizja": rewizja_9(),
            "pliki": [{"cel": "plik", "sha256": "s", "rozmiar": 0}]
        });
        zapisz_znacznik(&kat2, &model2);
        assert!(!gotowy(&kat2, &model2).unwrap());
    }

    #[test]
    fn wpis_spisu_zmienna_i_rewizja() {
        let model = json!({"rewizja": rewizja_9()});
        assert_eq!(
            wpis_spisu("matcha-pl", &model, "/dane/models/matcha-pl").unwrap(),
            json!({
                "wersja": "999999999999",
                "katalog": "/dane/models/matcha-pl",
                "bin": [],
                "env": {"JARVO_TTS_MATCHA_DIR": "/dane/models/matcha-pl"}
            })
        );
        let nieznany = wpis_spisu("nie-ma", &json!({"rewizja": null}), "k").unwrap();
        assert_eq!(nieznany.get("wersja").unwrap(), &json!("?"));
        assert_eq!(nieznany.get("env").unwrap(), &json!({}));
        let krotki = wpis_spisu("paradee", &json!({"rewizja": "za długi tekst"}), "k").unwrap();
        assert_eq!(krotki.get("wersja").unwrap(), &json!("za długi tek"));
        let pusty = wpis_spisu("fonty-noto-sans", &json!({}), "k").unwrap();
        assert_eq!(pusty.get("env").unwrap(), &json!({"JARVO_FONTY_NOTO_SANS": "k"}));
        assert_eq!(pusty.get("wersja").unwrap(), &json!("?"));
        let unicode = wpis_spisu("indra-ocr", &json!({"rewizja": "łąka1234567890"}), "k").unwrap();
        assert_eq!(unicode.get("wersja").unwrap(), &json!("łąka12345678"));
        let blad = wpis_spisu("x", &json!([]), "k").unwrap_err();
        assert_eq!(blad.to_string(), "'list' object has no attribute 'get'");
    }

    #[test]
    fn zainstaluj_pobiera_loguje_i_zapisuje_znacznik() {
        let t = Katalog::nowy();
        let katalog_modeli = t.sciezka().join("models");
        let model = model_przyklad();
        let kat = katalog(&katalog_modeli, &model).unwrap();
        let mut logi = Vec::new();
        let mut log = |tekst: &str| -> Result<(), Blad> {
            logi.push(tekst.to_owned());
            Ok(())
        };
        let mut pobieracz = AtrapaPobieracza::default();
        let (wpis, zmiana) = zainstaluj(
            "matcha-pl",
            &model,
            &katalog_modeli,
            false,
            &mut log,
            &mut pobieracz,
        )
        .unwrap();
        assert!(zmiana);
        assert_eq!(
            logi,
            vec!["model matcha-pl: 2 plików, 0 MB (rewizja 999999999999)".to_owned()]
        );
        assert_eq!(
            pobieracz.pobrania,
            vec![(
                "matcha-pl".to_owned(),
                katalog_modeli.clone(),
                false
            )]
        );
        assert!(pobieracz.postepy.is_empty());
        assert_eq!(
            wpis,
            wpis_spisu("matcha-pl", &model, &tekst(&kat)).unwrap()
        );
        assert_eq!(
            fs::read_to_string(kat.join(ZRODLO)).unwrap(),
            opis("matcha-pl", &model).unwrap()
        );
        assert_eq!(
            fs::read_to_string(kat.join(ZNACZNIK)).unwrap(),
            format!("{}\n", dumps_py(&znacznik(&model).unwrap(), 0))
        );

        // drugi przebieg: znacznik i pliki na dysku, bez pobierania i bez logu
        fs::create_dir_all(kat.join("meski")).unwrap();
        fs::write(kat.join("meski/model.onnx"), vec![0u8; 600]).unwrap();
        fs::write(kat.join("LICENSE"), vec![0u8; 16]).unwrap();
        let mut logi2 = Vec::new();
        let mut log2 = |tekst: &str| -> Result<(), Blad> {
            logi2.push(tekst.to_owned());
            Ok(())
        };
        let mut pobieracz2 = AtrapaPobieracza {
            postep: true,
            ..AtrapaPobieracza::default()
        };
        let (wpis2, zmiana2) = zainstaluj(
            "matcha-pl",
            &model,
            &katalog_modeli,
            false,
            &mut log2,
            &mut pobieracz2,
        )
        .unwrap();
        assert!(!zmiana2);
        assert_eq!(wpis2, wpis);
        assert!(logi2.is_empty());
        assert!(pobieracz2.pobrania.is_empty());
        assert_eq!(pobieracz2.postepy, vec![(616, "matcha-pl".to_owned())]);
    }

    #[test]
    fn zainstaluj_blad_pobierania_jest_blad_modelu() {
        let t = Katalog::nowy();
        let katalog_modeli = t.sciezka().join("models");
        let model = json!({
            "rewizja": null,
            "katalog": "m",
            "pliki": [{"cel": "plik", "url": "https://x/plik", "sha256": "s", "rozmiar": 2_500_000}]
        });
        let kat = katalog(&katalog_modeli, &model).unwrap();
        let mut logi = Vec::new();
        let mut log = |tekst: &str| -> Result<(), Blad> {
            logi.push(tekst.to_owned());
            Ok(())
        };
        let mut pobieracz = AtrapaPobieracza {
            blad: Some(Blad::komunikat(
                Rodzaj::Model,
                "suma sha256 się nie zgadza (jest 000…, ma być 111…)",
            )),
            ..AtrapaPobieracza::default()
        };
        let blad = zainstaluj(
            "m",
            &model,
            &katalog_modeli,
            true,
            &mut log,
            &mut pobieracz,
        )
        .unwrap_err();
        assert_eq!(
            blad.to_string(),
            "suma sha256 się nie zgadza (jest 000…, ma być 111…)"
        );
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Model,
                ..
            }
        ));
        assert_eq!(logi, vec!["model m: 1 plików, 2 MB (rewizja None)".to_owned()]);
        assert_eq!(
            pobieracz.pobrania,
            vec![("m".to_owned(), katalog_modeli.clone(), true)]
        );
        assert!(!kat.join(ZNACZNIK).exists());
        assert!(!kat.join(ZRODLO).exists());
    }
}
