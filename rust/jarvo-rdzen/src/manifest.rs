//! Manifest narzędzi z sumami (vendor/natywne.lock.json, generowany z vendor/natywne.yaml przez scripts/natywne.py).
//!
//! Instalator czyta go bez dodatkowych bibliotek. Wpis platformy to plik do pobrania (url, sha256, rozmiar, format,
//! opcjonalnie usun_poziom, nazwa_pliku, usun, zmien_nazwe, bin, env: wszystko to wykonuje jarvo/pobieracz.py;
//! rozpakowane: zmierzone bajty po rozpakowaniu dla szacunku miejsca w jarvo/instalator.py) albo `brak` z powodem:
//! wtedy narzędzia na tym systemie nie ma i `jarvo doctor` mówi to wprost. Sekcja `venvy` mówi, z którego locka
//! w infra/python/ i na którym Pythonie z sekcji narzedzia zbudować venv (c3, krok 6).
//!
//! Dokument czytamy jak `json.loads` z Pythona: kolejność kluczy zostaje, przy powtórzonym kluczu wygrywa ostatnia
//! wartość, a błędy mają te same rodzaje (`ValueError`, `KeyError`, `TypeError`, `AttributeError`).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::nowe_linie;
use crate::system;

/// Ścieżka locka względem katalogu kodu Jarva, po elementach (`Path("vendor") / "natywne.lock.json"`).
pub const LOCK: [&str; 2] = ["vendor", "natywne.lock.json"];

/// Pełna ścieżka locka w katalogu kodu Jarva `app` (korzeń repo albo rozpakowanej wersji).
pub fn sciezka_locka(app: &Path) -> PathBuf {
    system::pathlib(app.join(LOCK[0]).join(LOCK[1]).as_os_str())
}

/// Nazwa typu Pythona dla wartości z `json.loads`.
pub fn typ_pythona(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `bool(x)` dla wartości z `json.loads`.
pub fn prawdziwa(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `repr(liczba_zmiennoprzecinkowa)` z Pythona: najkrótszy zapis, notacja wykładnicza poza 1e-4..1e16.
fn repr_float(x: f64) -> String {
    let zapis = format!("{x:e}");
    let (mantysa, wykladnik) = zapis.split_once('e').unwrap_or((&zapis, "0"));
    let wykladnik: i32 = wykladnik.parse().unwrap_or(0);
    let znak = if mantysa.starts_with('-') { "-" } else { "" };
    let cyfry: String = mantysa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&wykladnik) {
        let kropka = wykladnik + 1;
        let liczba = if kropka <= 0 {
            format!("0.{}{cyfry}", "0".repeat(kropka.unsigned_abs() as usize))
        } else if kropka as usize >= cyfry.len() {
            format!("{cyfry}{}.0", "0".repeat(kropka as usize - cyfry.len()))
        } else {
            format!("{}.{}", &cyfry[..kropka as usize], &cyfry[kropka as usize..])
        };
        format!("{znak}{liczba}")
    } else {
        let mantysa = if cyfry.len() > 1 {
            format!("{}.{}", &cyfry[..1], &cyfry[1..])
        } else {
            cyfry
        };
        format!(
            "{znak}{mantysa}e{}{:02}",
            if wykladnik < 0 { '-' } else { '+' },
            wykladnik.unsigned_abs()
        )
    }
}

fn repr_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => system::repr_napisu(s),
        inne => tekst_pythona(inne),
    }
}

/// `str(x)` dla wartości z `json.loads` (napis bez zmian, `None`, `True`, liczby i kontenery jak w Pythonie).
pub fn tekst_pythona(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => repr_float(f),
            _ => n.to_string(),
        },
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", system::repr_napisu(k), repr_wartosci(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `x[klucz]` z Pythona na wartości z `json.loads`.
fn element(dane: Value, klucz: &str) -> Result<Value, Blad> {
    match dane {
        Value::Object(mut mapa) => mapa
            .remove(klucz)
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
            format!("'{}' object is not subscriptable", typ_pythona(&inne)),
        )),
    }
}

/// `x.get` z Pythona: słownik albo `AttributeError`.
fn slownik(dane: Value) -> Result<Map<String, Value>, Blad> {
    match dane {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
        )),
    }
}

/// Pozycja znaku błędu parsera z wiersza i kolumny (bajtów) w tekście.
fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

/// Cały dokument locka jak `json.loads(Path(...).read_text(encoding="utf-8"))`.
fn dokument(app: &Path) -> Result<Value, Blad> {
    let sciezka = sciezka_locka(app);
    let dane = fs::read(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    let tekst = nowe_linie(tekst);
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.into_owned(),
            pozycja: 0,
        });
    }
    serde_json::from_str(&tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(&tekst, e.line(), e.column()),
            dokument: tekst.to_string(),
        }
    })
}

/// Narzędzia z manifestu (sekcja `narzedzia`); format inny niż wersja 1 to `ValueError`.
pub fn wczytaj(app: &Path) -> Result<Value, Blad> {
    let mut mapa = slownik(dokument(app)?)?;
    let wersja_1 = match mapa.get("version") {
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        Some(Value::Bool(b)) => *b,
        _ => false,
    };
    if !wersja_1 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "natywne.lock.json: nieznana wersja formatu",
        ));
    }
    mapa.remove("narzedzia")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "narzedzia"))
}

/// Przypięcie Hermesa: {"repo", "tag", "commit", "wersja", "dodatki"} (jedno miejsce: vendor/natywne.yaml).
pub fn hermes(app: &Path) -> Result<Value, Blad> {
    element(dokument(app)?, "hermes")
}

/// Sekcja dokumentu albo `{}`, gdy jej nie ma albo jest pusta (`.get(nazwa) or {}`).
fn sekcja(app: &Path, nazwa: &str) -> Result<Value, Blad> {
    let mut mapa = slownik(dokument(app)?)?;
    Ok(mapa
        .remove(nazwa)
        .filter(prawdziwa)
        .unwrap_or_else(|| Value::Object(Map::new())))
}

/// Modele niezależne od platformy: {nazwa: {"rewizja", "katalog", "kiedy", "pliki": [{"cel", "url", "sha256",
/// "rozmiar"}]}}.
pub fn modele(app: &Path) -> Result<Value, Blad> {
    sekcja(app, "modele")
}

/// Venvy Jarva: {nazwa: {"python", "lock", "sha256", "paczek", "kiedy", "bez", "pobranie_mb", opcjonalnie "venv_mb",
/// "torch_backend"}}. `lock` to ścieżka od korzenia kodu, `sha256` = suma tego pliku (instalator sprawdza ją przed
/// `uv pip install` i bierze 12 znaków do nazwy katalogu venvu); `torch_backend` przekazuje jako
/// `uv pip install --torch-backend <wartość>`.
pub fn venvy(app: &Path) -> Result<Value, Blad> {
    sekcja(app, "venvy")
}

/// Lekka instalacja (JARVO_LEKKA=1): {"rdzen": {sekcja: [nazwy]}, "dodatki": {nazwa: {"opis", sekcja: [nazwy]}}},
/// sekcje narzedzia, venvy, modele i kroki (tesseract, node-floty); {} = wersja bez profilu lekkiego.
pub fn lekka(app: &Path) -> Result<Value, Blad> {
    sekcja(app, "lekka")
}

/// Wartość, po której chodzą `plik` i `wersja`: wartość z `json.loads` w Ruście albo dowolny obiekt Pythona
/// w wiązaniu (wtedy działają jego własne `get`, `in` i `str`).
pub trait Wartosc: Sized {
    type Blad;
    /// `x.get(klucz)`; `None`, gdy klucza nie ma albo wartość to `None`.
    fn pobierz(&self, klucz: &str) -> Result<Option<Self>, Self::Blad>;
    /// `bool(x)`.
    fn prawdziwa(&self) -> Result<bool, Self::Blad>;
    /// `klucz in x`.
    fn zawiera(&self, klucz: &str) -> Result<bool, Self::Blad>;
    /// `x[klucz]`.
    fn element(&self, klucz: &str) -> Result<Self, Self::Blad>;
    /// `str(x)`.
    fn tekst(&self) -> Result<String, Self::Blad>;
}

impl Wartosc for Value {
    type Blad = Blad;

    fn pobierz(&self, klucz: &str) -> Result<Option<Value>, Blad> {
        match self {
            Value::Object(mapa) => Ok(mapa.get(klucz).filter(|v| !v.is_null()).cloned()),
            inne => Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )),
        }
    }

    fn prawdziwa(&self) -> Result<bool, Blad> {
        Ok(prawdziwa(self))
    }

    fn zawiera(&self, klucz: &str) -> Result<bool, Blad> {
        match self {
            Value::Object(mapa) => Ok(mapa.contains_key(klucz)),
            Value::Array(lista) => Ok(lista.iter().any(|v| v.as_str() == Some(klucz))),
            Value::String(s) => Ok(s.contains(klucz)),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument of type '{}' is not iterable", typ_pythona(inne)),
            )),
        }
    }

    fn element(&self, klucz: &str) -> Result<Value, Blad> {
        element(self.clone(), klucz)
    }

    fn tekst(&self) -> Result<String, Blad> {
        Ok(tekst_pythona(self))
    }
}

/// Błąd `plik`: narzędzia albo pliku platformy nie ma (`BrakNarzedzia`) albo błąd samej wartości.
#[derive(Debug)]
pub enum BladPliku<E> {
    BrakNarzedzia(String),
    Wartosc(E),
}

/// Wpis pliku narzędzia dla platformy; `BrakNarzedzia`, gdy narzędzia nie ma albo platforma ma `brak`.
pub fn plik<W: Wartosc>(narzedzia: &W, nazwa: &str, platforma: &str) -> Result<W, BladPliku<W::Blad>> {
    let w = BladPliku::Wartosc;
    let Some(wpis) = narzedzia.pobierz(nazwa).map_err(w)? else {
        return Err(BladPliku::BrakNarzedzia(format!("{nazwa}: nie ma w manifeście")));
    };
    let p = match wpis.pobierz("pliki").map_err(w)? {
        Some(pliki) if pliki.prawdziwa().map_err(w)? => pliki.pobierz(platforma).map_err(w)?,
        _ => None,
    };
    let p = match p {
        Some(p) if p.prawdziwa().map_err(w)? => p,
        _ => return Err(BladPliku::BrakNarzedzia(format!("{nazwa}: brak pliku dla {platforma}"))),
    };
    if p.zawiera("brak").map_err(w)? {
        let powod = p.element("brak").map_err(w)?.tekst().map_err(w)?;
        return Err(BladPliku::BrakNarzedzia(format!("{nazwa} na {platforma}: {powod}")));
    }
    Ok(p)
}

/// Wersja narzędzia jako napis (`str(narzedzia[nazwa]["wersja"])`).
pub fn wersja<W: Wartosc>(narzedzia: &W, nazwa: &str) -> Result<String, W::Blad> {
    narzedzia.element(nazwa)?.element("wersja")?.tekst()
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use crate::sciezki::PLATFORMY;
    use crate::testowe::Katalog;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn app_z_lockiem(tresc: &[u8]) -> Katalog {
        let t = Katalog::nowy();
        fs::create_dir_all(t.sciezka().join("vendor")).unwrap();
        fs::write(t.sciezka().join("vendor").join("natywne.lock.json"), tresc).unwrap();
        t
    }

    fn brak(w: Result<Value, BladPliku<Blad>>) -> String {
        match w {
            Err(BladPliku::BrakNarzedzia(k)) => k,
            inne => panic!("oczekiwany BrakNarzedzia, jest {inne:?}"),
        }
    }

    #[test]
    fn manifest_kompletny_dla_kazdej_platformy() {
        let n = wczytaj(&repo()).unwrap();
        for nazwa in ["uv", "python313", "python312"] {
            for platforma in PLATFORMY {
                let p = plik(&n, nazwa, platforma).unwrap();
                assert!(
                    p["url"].as_str().unwrap().starts_with("https://"),
                    "{nazwa} {platforma}"
                );
                assert_eq!(p["sha256"].as_str().unwrap().len(), 64);
            }
        }
        assert!(!wersja(&n, "uv").unwrap().is_empty());
    }

    #[test]
    fn hermes_przypiety_w_jednym_miejscu() {
        let h = hermes(&repo()).unwrap();
        assert!(h["tag"].as_str().unwrap().starts_with('v'));
        let commit = h["commit"].as_str().unwrap();
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(h["dodatki"].as_array().unwrap().iter().any(|d| d == "all"));
    }

    #[test]
    fn sekcje_modeli_venvow_i_lekkiej_instalacji() {
        for sekcja in [
            modele(&repo()).unwrap(),
            venvy(&repo()).unwrap(),
            lekka(&repo()).unwrap(),
        ] {
            assert!(sekcja.as_object().is_some_and(|m| !m.is_empty()));
        }
        let t = app_z_lockiem(br#"{"version": 1, "narzedzia": {}, "modele": null, "venvy": []}"#);
        assert_eq!(modele(t.sciezka()).unwrap(), json!({}));
        assert_eq!(venvy(t.sciezka()).unwrap(), json!({}));
        assert_eq!(lekka(t.sciezka()).unwrap(), json!({}));
    }

    #[test]
    fn plik_i_brak_narzedzia() {
        let n = json!({
            "ok": {"wersja": "1.2", "pliki": {"linux-x64": {"url": "https://x/a.tar.gz"}, "windows-x64": {}}},
            "bez": {"wersja": 3, "pliki": {"linux-x64": {"brak": "nie wydaje wersji na Linuksa"}}},
            "pusty": {}
        });
        assert_eq!(
            plik(&n, "ok", "linux-x64").unwrap(),
            json!({"url": "https://x/a.tar.gz"})
        );
        assert_eq!(brak(plik(&n, "nie-ma", "linux-x64")), "nie-ma: nie ma w manifeście");
        assert_eq!(brak(plik(&n, "ok", "windows-x64")), "ok: brak pliku dla windows-x64");
        assert_eq!(brak(plik(&n, "ok", "macos-arm64")), "ok: brak pliku dla macos-arm64");
        assert_eq!(brak(plik(&n, "pusty", "linux-x64")), "pusty: brak pliku dla linux-x64");
        assert_eq!(
            brak(plik(&n, "bez", "linux-x64")),
            "bez na linux-x64: nie wydaje wersji na Linuksa"
        );
        assert_eq!(wersja(&n, "ok").unwrap(), "1.2");
        assert_eq!(wersja(&n, "bez").unwrap(), "3");
        assert!(matches!(
            wersja(&n, "nie-ma"),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            })
        ));
        assert!(matches!(plik(&json!({"x": [1]}), "x", "a"), Err(BladPliku::Wartosc(_))));
    }

    #[test]
    fn bledy_dokumentu_jak_w_pythonie() {
        let t = app_z_lockiem(br#"{"version": 2, "narzedzia": {}}"#);
        assert_eq!(
            wczytaj(t.sciezka()).unwrap_err().to_string(),
            "natywne.lock.json: nieznana wersja formatu"
        );
        let t = app_z_lockiem(br#"{"version": 1.0, "hermes": {"tag": "v1"}}"#);
        assert_eq!(wczytaj(t.sciezka()).unwrap_err().to_string(), "'narzedzia'");
        assert_eq!(hermes(t.sciezka()).unwrap(), json!({"tag": "v1"}));
        let t = app_z_lockiem(b"[1]");
        assert_eq!(
            hermes(t.sciezka()).unwrap_err().to_string(),
            "list indices must be integers or slices, not str"
        );
        assert_eq!(
            modele(t.sciezka()).unwrap_err().to_string(),
            "'list' object has no attribute 'get'"
        );
        let t = app_z_lockiem(b"\xef\xbb\xbf{}");
        assert!(matches!(hermes(t.sciezka()), Err(Blad::Json { pozycja: 0, .. })));
        let t = app_z_lockiem(b"{\n  \"a\": x}");
        assert!(matches!(hermes(t.sciezka()), Err(Blad::Json { pozycja: 9, .. })));
        let t = app_z_lockiem(b"{\"a\": \"\xff\"}");
        assert!(matches!(hermes(t.sciezka()), Err(Blad::Utf8 { start: 7, .. })));
        let brak_pliku = hermes(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            brak_pliku.zrodlo_systemu().map(std::io::Error::kind),
            Some(std::io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn kolejnosc_kluczy_i_powtorzony_klucz_jak_json_loads() {
        let t = app_z_lockiem(br#"{"version": 1, "narzedzia": {"b": 1, "a": 2, "b": 3}}"#);
        let n = wczytaj(t.sciezka()).unwrap();
        let klucze: Vec<_> = n.as_object().unwrap().iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(klucze, ["b=3", "a=2"]);
    }

    #[test]
    fn typ_i_prawdziwosc_jak_w_pythonie() {
        for (v, typ, prawda) in [
            (json!(null), "NoneType", false),
            (json!(true), "bool", true),
            (json!(false), "bool", false),
            (json!(0), "int", false),
            (json!(7), "int", true),
            (json!(0.0), "float", false),
            (json!(1.5), "float", true),
            (json!(""), "str", false),
            (json!("a"), "str", true),
            (json!([]), "list", false),
            (json!([0]), "list", true),
            (json!({}), "dict", false),
            (json!({"a": 1}), "dict", true),
        ] {
            assert_eq!((typ_pythona(&v), prawdziwa(&v)), (typ, prawda), "{v}");
        }
        assert_eq!(
            sciezka_locka(Path::new("/app")),
            Path::new("/app").join("vendor").join("natywne.lock.json")
        );
    }

    #[test]
    fn manifest_kompletny_dla_kazdej_platformy() {
        let n = wczytaj(&repo()).unwrap();
        for nazwa in ["uv", "python313", "python312"] {
            for platforma in PLATFORMY {
                let p = plik(&n, nazwa, platforma).unwrap();
                assert!(p["url"].as_str().is_some_and(|u| u.starts_with("https://")), "{nazwa} {platforma}");
                assert_eq!(p["sha256"].as_str().map(str::len), Some(64), "{nazwa} {platforma}");
            }
        }
    }

    #[test]
    fn manifest_bez_chrome_for_testing() {
        let narzedzia = wczytaj(&repo()).unwrap();
        let narzedzia = narzedzia.as_object().unwrap();
        assert!(!narzedzia.contains_key("chrome-headless-shell") && !narzedzia.contains_key("chrome-komputer"));
        let lekka = serde_json::to_string(&lekka(&repo()).unwrap()).unwrap();
        assert!(!lekka.replace("Google Chrome", "").contains("chrome"));
        let caly = fs::read_to_string(sciezka_locka(&repo())).unwrap();
        assert!(!caly.contains("chrome-for-testing-public") && !caly.contains("CHROME_PATH"));
    }

    #[test]
    fn tekst_jak_str_w_pythonie() {
        assert_eq!(tekst_pythona(&json!(null)), "None");
        assert_eq!(tekst_pythona(&json!(true)), "True");
        assert_eq!(tekst_pythona(&json!(12)), "12");
        assert_eq!(tekst_pythona(&json!(1.0)), "1.0");
        assert_eq!(tekst_pythona(&json!(1e16)), "1e+16");
        assert_eq!(tekst_pythona(&json!(0.0001)), "0.0001");
        assert_eq!(tekst_pythona(&json!(1.5e-5)), "1.5e-05");
        assert_eq!(tekst_pythona(&json!(-123.25)), "-123.25");
        assert_eq!(tekst_pythona(&json!("a'b")), "a'b");
        assert_eq!(tekst_pythona(&json!(["x", 1, null])), "['x', 1, None]");
        assert_eq!(
            tekst_pythona(&json!({"k": "v", "n": [true]})),
            "{'k': 'v', 'n': [True]}"
        );
    }
}
