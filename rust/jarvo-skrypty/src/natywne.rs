//! Natywne wejście skryptu `natywne.py`: manifest narzędzi instalacji natywnej
//! (`vendor/natywne.yaml` → `vendor/natywne.lock.json`).
//!
//! Port `scripts/natywne.py` (wyrocznia c69cbc2b, zmiany main 0a30e08f): YAML i lock przez
//! `jarvo_build::fleet::load_yaml`, JSON `jarvo_rdzen::fundament::json`, wzorce `regex`.
//! Moduł wypisuje identyczny stdout i stderr oraz zwraca kod wyjścia.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, as_posix, wzgledna_posix};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::system;

const OPIS: &str = r#"Manifest narzędzi instalacji natywnej (docs/NATYWNIE.md, L03): vendor/natywne.yaml → vendor/natywne.lock.json.

    python scripts/natywne.py sprawdz      # kompletność wpisów (url https, sha256, rozmiar, format, źródło w spisie)
    python scripts/natywne.py generuj      # zapis vendor/natywne.lock.json (czyta go instalator bez YAML)

Lock trzyma też sumę każdego locka venvu (sekcja `venvy`), więc zmiana manifestu albo locka venvu bez nowego
natywne.lock.json nie przejdzie `sprawdz` ani testu tests/test_natywne.py. Sekcja `lekka` (rdzeń i dodatki lekkiej
instalacji, JARVO_LEKKA=1) idzie do locka z listami nazw; każdy wpis `kiedy: instalacja` musi być w rdzeniu albo dodatku.
"#;

const PLATFORMY: [&str; 5] = ["windows-x64", "windows-arm64", "macos-arm64", "linux-x64", "linux-arm64"];
const FORMATY: [&str; 5] = ["zip", "tar.gz", "tar.xz", "tar.bz2", "plik"];
const FORMATY_SORTED: [&str; 5] = ["plik", "tar.bz2", "tar.gz", "tar.xz", "zip"];
const KIEDY: [&str; 3] = ["instalacja", "przy-uzyciu", "dodatek"];
const KIEDY_SORTED: [&str; 3] = ["dodatek", "instalacja", "przy-uzyciu"];
const POLA_PLIKU: [&str; 13] = [
    "url",
    "sha256",
    "rozmiar",
    "format",
    "usun_poziom",
    "bin",
    "env",
    "nazwa_pliku",
    "usun",
    "zmien_nazwe",
    "brak",
    "zamiast",
    "rozpakowane",
];
const POLA_MODELU: [&str; 7] = ["zrodlo", "rewizja", "licencja", "rola", "kiedy", "katalog", "pliki"];
const POLA_VENVU: [&str; 8] = ["python", "lock", "kiedy", "rola", "bez", "pobranie_mb", "venv_mb", "torch_backend"];
const SEKCJE_LEKKIEJ: [&str; 5] = ["narzedzia", "venvy", "modele", "kroki", "zrodla_skilli"];
const KROKI_LEKKIEJ: [&str; 2] = ["tesseract", "node-floty"];
const TORCH_BACKEND: [&str; 1] = ["cpu"];

static RE_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9-]*\n?\z").expect("wzorzec nazwy"));
static RE_SHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9a-f]{64}\n?\z").expect("wzorzec sha256"));
static RE_SHA40: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9a-f]{40}\n?\z").expect("wzorzec SHA"));
static RE_ZMIENNA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z_][A-Za-z0-9_]*\n?\z").expect("wzorzec zmiennej"));
static RE_NAZWA_PLIKU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9._+-]*\n?\z").expect("wzorzec nazwy pliku"));
static RE_REPO_GITHUB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\Ahttps://github\.com/[\w.-]+/[\w.-]+\n?\z").expect("wzorzec repozytorium GitHub")
});
static RE_KATALOG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9._-]*\n?\z").expect("wzorzec katalogu modelu"));
static RE_SPLIT_LOCKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s=<>!~;@\[]").expect("wzorzec podziału wymagania"));
static RE_CIAG_DALSZY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\\r?\n").expect("wzorzec kontynuacji linii locka"));

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }

    fn z_rdzenia(blad: Blad) -> Self {
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

    fn z_io(e: io::Error, p: &Path) -> Self {
        Self::z_rdzenia(Blad::systemu(e, p))
    }

    fn z_budowy(blad: BladBudowy) -> Self {
        match blad {
            BladBudowy::SystemExit(komunikat) => BladSkryptu::SystemExit(komunikat),
            BladBudowy::Rdzen(blad) => Self::z_rdzenia(blad),
        }
    }
}

type Wynik<T> = Result<T, BladSkryptu>;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(komunikat) => {
            wypisz_stderr(&format!("{komunikat}\n"));
        }
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
        }
    }
    1
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(&v);
        if let Ok(real) = system::realpath(p.as_os_str()) {
            return system::pathlib(real.as_os_str());
        }
        return system::pathlib(&v);
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("vendor").join("natywne.yaml").is_file()
            || p.join("scripts").join("natywne.py").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
    }
    PathBuf::from(".")
}

fn attr_error(v: &Value, atrybut: &str) -> BladSkryptu {
    BladSkryptu::wyjatek(
        "AttributeError",
        format!("'{}' object has no attribute '{}'", typ_pythona(v), atrybut),
    )
}

fn nie_iterowalne(v: &Value) -> BladSkryptu {
    BladSkryptu::wyjatek("TypeError", format!("'{}' object is not iterable", typ_pythona(v)))
}

fn unhashable(v: &Value) -> BladSkryptu {
    BladSkryptu::wyjatek("TypeError", format!("unhashable type: '{}'", typ_pythona(v)))
}

fn key_error(klucz: &str) -> BladSkryptu {
    BladSkryptu::wyjatek("KeyError", system::repr_napisu(klucz))
}

fn get_pole<'a>(v: &'a Value, klucz: &str) -> Wynik<Option<&'a Value>> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(attr_error(inne, "get")),
    }
}

fn mapa<'a>(v: &'a Value, metoda: &str) -> Wynik<&'a Map<String, Value>> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(attr_error(inne, metoda)),
    }
}

fn pobierz_wymagane<'a>(m: &'a Map<String, Value>, klucz: &str) -> Wynik<&'a Value> {
    m.get(klucz).ok_or_else(|| key_error(klucz))
}

fn or_value(v: Option<&Value>, domyslna: Value) -> Value {
    match v {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => domyslna,
    }
}

fn or_tekst(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn tekst_pola(v: &Value, klucz: &str) -> Wynik<String> {
    Ok(or_tekst(get_pole(v, klucz)?))
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn is_dict(v: &Value) -> bool {
    matches!(v, Value::Object(_))
}

fn is_list(v: &Value) -> bool {
    matches!(v, Value::Array(_))
}

fn is_int_py(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => {
            let s = n.to_string();
            !s.contains('.') && !s.contains('e') && !s.contains('E')
        }
        _ => false,
    }
}

fn int_py(v: &Value) -> Option<i128> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n.to_string().parse::<i128>().ok(),
        _ => None,
    }
}

fn int_gt_zero(v: &Value) -> bool {
    if let Some(i) = int_py(v) {
        return i > 0;
    }
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => {
            let s = n.to_string();
            !s.starts_with('-') && s != "0"
        }
        _ => false,
    }
}

fn int_lt(a: &Value, b: &Value) -> bool {
    match (int_py(a), int_py(b)) {
        (Some(x), Some(y)) => x < y,
        _ => false,
    }
}

fn eq_int_one(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => {
            if let Some(i) = int_py(v) {
                i == 1
            } else {
                n.as_f64() == Some(1.0)
            }
        }
        _ => false,
    }
}

fn w_zbiorze_str(v: &Value, zbior: &[&str]) -> Wynik<bool> {
    match v {
        Value::Array(_) | Value::Object(_) => Err(unhashable(v)),
        Value::String(s) => Ok(zbior.iter().any(|x| *x == s.as_str())),
        _ => Ok(false),
    }
}

fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Bool(x), Value::Number(y)) | (Value::Number(y), Value::Bool(x)) => {
            let n = if *x { 1.0 } else { 0.0 };
            y.as_f64() == Some(n)
        }
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(i), Some(j)) = (int_py(a), int_py(b)) {
                i == j
            } else {
                x.as_f64() == y.as_f64()
            }
        }
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => false,
    }
}

fn zawiera_py(kontener: &Value, wartosc: &Value) -> Wynik<bool> {
    match kontener {
        Value::Object(mapa) => match wartosc {
            Value::Array(_) | Value::Object(_) => Err(unhashable(wartosc)),
            Value::String(s) => Ok(mapa.contains_key(s)),
            _ => Ok(false),
        },
        Value::Array(lista) => Ok(lista.iter().any(|x| py_eq(x, wartosc))),
        Value::String(s) => match wartosc {
            Value::String(w) => Ok(s.contains(w.as_str())),
            inne => Err(BladSkryptu::wyjatek(
                "TypeError",
                format!(
                    "'in <string>' requires string as left operand, not {}",
                    typ_pythona(inne)
                ),
            )),
        },
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("argument of type '{}' is not iterable", typ_pythona(inne)),
        )),
    }
}

fn iteruj_py(v: &Value) -> Wynik<Vec<Value>> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(nie_iterowalne(inne)),
    }
}

fn lista_repr(items: &[String]) -> String {
    format!(
        "[{}]",
        items.iter().map(|s| system::repr_napisu(s)).collect::<Vec<_>>().join(", ")
    )
}

fn pola_zbedne(klucze: &[String], dozwolone: &[&str]) -> Vec<String> {
    let mut obce: Vec<String> = klucze
        .iter()
        .filter(|k| !dozwolone.iter().any(|d| *d == k.as_str()))
        .cloned()
        .collect();
    obce.sort();
    obce
}

fn wzgledna_str(s: &str) -> bool {
    let s = s.replace('\\', "/");
    !system::py_strip(&s).is_empty()
        && !s.starts_with('/')
        && !s.contains(':')
        && !s.split('/').any(|c| c == "..")
}

fn wzgledna(v: Option<&Value>) -> bool {
    wzgledna_str(&or_tekst(v))
}

fn unquote(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut i = 0usize;
    while i < bajty.len() {
        if bajty[i] == b'%'
            && i + 2 < bajty.len()
            && let (Some(a), Some(b)) = (hex(bajty[i + 1]), hex(bajty[i + 2]))
        {
            wynik.push((a << 4) | b);
            i += 3;
            continue;
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn nazwa_pliku(p: &Map<String, Value>) -> Wynik<String> {
    if let Some(v) = p.get("nazwa_pliku")
        && prawdziwa(v)
    {
        return Ok(tekst_pythona(v));
    }
    let url = or_tekst(p.get("url"));
    let bez_zapytania = url.split_once('?').map_or(url.as_str(), |(przed, _)| przed);
    let koncowka = bez_zapytania.rsplit('/').next().unwrap_or("");
    Ok(unquote(koncowka))
}

fn wymagania_locka(tekst: &str) -> (Vec<String>, Vec<String>) {
    let scalony = RE_CIAG_DALSZY.replace_all(tekst, " ");
    let mut nazwy = Vec::new();
    let mut problemy = Vec::new();
    for linia in linie(scalony.as_ref()) {
        let s = system::py_strip(linia);
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if s.starts_with('-') {
            let opcja = system::py_split(s).next().unwrap_or(s);
            problemy.push(format!(
                "opcja {opcja} w locku (dozwolone tylko wymagania z --hash)"
            ));
            continue;
        }
        let nazwa = RE_SPLIT_LOCKA
            .splitn(s, 2)
            .next()
            .unwrap_or("")
            .to_lowercase()
            .replace('_', "-");
        if !s.contains("--hash=sha256:") {
            problemy.push(format!(
                "{nazwa}: bez --hash=sha256 (uv pip install --require-hashes odmówi)"
            ));
        }
        nazwy.push(nazwa);
    }
    (nazwy, problemy)
}

fn bledy(dane: &Value, zrodla: Option<&Value>, repo: &Path) -> Wynik<Vec<String>> {
    let mut wynik: Vec<String> = Vec::new();
    if !get_pole(dane, "version")?.is_some_and(eq_int_one) {
        wynik.push("natywne.yaml: version musi być 1".to_owned());
    }
    let hermes = or_value(get_pole(dane, "hermes")?, Value::Object(Map::new()));
    if !RE_REPO_GITHUB.is_match(&tekst_pola(&hermes, "repo")?) {
        wynik.push("natywne.yaml/hermes: repo musi być adresem https://github.com/<właściciel>/<repo>".to_owned());
    }
    if !RE_SHA40.is_match(&tekst_pola(&hermes, "commit")?) {
        wynik.push("natywne.yaml/hermes: commit musi być pełnym SHA (40 znaków)".to_owned());
    }
    if system::py_strip(&tekst_pola(&hermes, "tag")?).is_empty()
        || system::py_strip(&tekst_pola(&hermes, "wersja")?).is_empty()
    {
        wynik.push("natywne.yaml/hermes: brak tagu albo wersji".to_owned());
    }
    let dodatki_ok = matches!(
        get_pole(&hermes, "dodatki")?,
        Some(Value::Array(lista)) if lista.iter().all(Value::is_string)
    );
    if !dodatki_ok {
        wynik.push("natywne.yaml/hermes: dodatki to lista nazw extras z pyproject.toml Hermesa".to_owned());
    }

    let mut narzedzia = or_value(get_pole(dane, "narzedzia")?, Value::Object(Map::new()));
    let narzedzia_ok = matches!(&narzedzia, Value::Object(mapa) if !mapa.is_empty());
    if !narzedzia_ok {
        wynik.push("natywne.yaml: brak sekcji narzedzia".to_owned());
        narzedzia = Value::Object(Map::new());
    }
    if let Value::Object(narzedzia_map) = &narzedzia {
        for (nazwa, wpis) in narzedzia_map {
            let gdzie = format!("natywne.yaml/{nazwa}");
            if !RE_NAZWA.is_match(nazwa) {
                wynik.push(format!("{gdzie}: nazwa tylko z małych liter, cyfr i myślników"));
            }
            if !is_dict(wpis) {
                wynik.push(format!("{gdzie}: wpis musi być słownikiem"));
                continue;
            }
            for pole in ["zrodlo", "wersja", "licencja", "rola"] {
                if system::py_strip(&tekst_pola(wpis, pole)?).is_empty() {
                    wynik.push(format!("{gdzie}: brak pola {pole}"));
                }
            }
            let zrodlo_val = get_pole(wpis, "zrodlo")?;
            if let Some(z) = zrodlo_val
                && prawdziwa(z)
                && let Some(zr) = zrodla
                && !zawiera_py(zr, z)?
            {
                wynik.push(format!(
                    "{gdzie}: źródła {} nie ma w vendor/zrodla.yaml (przegląd z docs/SOURCES.md)",
                    repr_wartosci(z)
                ));
            }
            let kiedy_val = or_value(get_pole(wpis, "kiedy")?, Value::String("instalacja".to_owned()));
            if !w_zbiorze_str(&kiedy_val, &KIEDY)? {
                let lista = KIEDY_SORTED.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
                wynik.push(format!("{gdzie}: kiedy spoza {}", lista_repr(&lista)));
            }
            let pliki = or_value(get_pole(wpis, "pliki")?, Value::Object(Map::new()));
            for platforma in PLATFORMY {
                let gp = format!("{gdzie}/{platforma}");
                let p = match get_pole(&pliki, platforma)? {
                    Some(Value::Object(mapa)) => mapa,
                    _ => {
                        wynik.push(format!(
                            "{gp}: brak pliku (podaj plik albo `brak: <powód>`)"
                        ));
                        continue;
                    }
                };
                let obce = pola_zbedne(
                    &p.keys().cloned().collect::<Vec<_>>(),
                    &POLA_PLIKU,
                );
                if !obce.is_empty() {
                    wynik.push(format!("{gp}: nieznane pola {}", lista_repr(&obce)));
                }
                if p.contains_key("brak") {
                    if system::py_strip(&or_tekst(p.get("brak"))).is_empty() {
                        wynik.push(format!("{gp}: `brak` wymaga powodu"));
                    }
                    continue;
                }
                let url = or_tekst(p.get("url"));
                if !url.starts_with("https://")
                    || url
                        .split('?')
                        .next()
                        .unwrap_or("")
                        .split('/')
                        .any(|x| x == "latest")
                {
                    wynik.push(format!("{gp}: url musi być dokładnym adresem https (bez latest)"));
                }
                if !RE_SHA.is_match(&or_tekst(p.get("sha256"))) {
                    wynik.push(format!("{gp}: sha256 musi mieć 64 znaki hex"));
                }
                let rozmiar = p.get("rozmiar").filter(|v| is_int_py(*v));
                if rozmiar.is_none() || !int_gt_zero(rozmiar.unwrap()) {
                    wynik.push(format!("{gp}: rozmiar w bajtach (liczba)"));
                }
                if let Some(rozp) = p.get("rozpakowane") {
                    let zle = if !is_int_py(rozp) {
                        true
                    } else {
                        let prog = p
                            .get("rozmiar")
                            .filter(|v| is_int_py(*v))
                            .cloned()
                            .unwrap_or(Value::Number(1.into()));
                        int_lt(rozp, &prog)
                    };
                    if zle {
                        wynik.push(format!(
                            "{gp}: rozpakowane w bajtach (liczba nie mniejsza niż rozmiar)"
                        ));
                    }
                }
                let format_val = p.get("format").cloned().unwrap_or(Value::Null);
                if !w_zbiorze_str(&format_val, &FORMATY)? {
                    let lista = FORMATY_SORTED.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
                    wynik.push(format!("{gp}: format spoza {}", lista_repr(&lista)));
                }
                let usun_poziom = p.get("usun_poziom").cloned().unwrap_or(Value::Number(0.into()));
                if !is_int_py(&usun_poziom) || int_py(&usun_poziom).is_some_and(|x| x < 0) {
                    wynik.push(format!("{gp}: usun_poziom to liczba >= 0"));
                }
                let bin_val = or_value(p.get("bin"), Value::Array(Vec::new()));
                for k in iteruj_py(&bin_val)? {
                    let s = tekst_pythona(&k);
                    if s.starts_with('/')
                        || s.starts_with('\\')
                        || s.replace('\\', "/").split('/').any(|x| x == "..")
                    {
                        wynik.push(format!(
                            "{gp}: bin {} ma być ścieżką względną w katalogu narzędzia",
                            repr_wartosci(&k)
                        ));
                    }
                }
                if let Some(np) = p.get("nazwa_pliku")
                    && !RE_NAZWA_PLIKU.is_match(&or_tekst(Some(np)))
                {
                    wynik.push(format!(
                        "{gp}: nazwa_pliku to sama nazwa pliku (litery, cyfry, . _ + -), bez katalogów"
                    ));
                }
                let env = or_value(p.get("env"), Value::Object(Map::new()));
                let env_ok = match &env {
                    Value::Object(mapa) => mapa.iter().all(|(k, v)| {
                        RE_ZMIENNA.is_match(k) && matches!(v, Value::String(_))
                    }),
                    _ => false,
                };
                if !env_ok {
                    wynik.push(format!(
                        "{gp}: env to słownik NAZWA: \"tekst\" (wartości w cudzysłowie)"
                    ));
                }
                let usun = p
                    .get("usun")
                    .cloned()
                    .unwrap_or_else(|| Value::Array(Vec::new()));
                let mut usun_zle = !is_list(&usun);
                if !usun_zle {
                    if let Value::Array(lista) = &usun {
                        usun_zle = !lista.iter().all(|x| matches!(x, Value::String(_)) && wzgledna(Some(x)));
                        if !usun_zle {
                            let mut widziane = HashSet::new();
                            for x in lista {
                                if let Value::String(s) = x
                                    && !widziane.insert(s.clone())
                                {
                                    usun_zle = true;
                                    break;
                                }
                            }
                        }
                    }
                }
                if usun_zle {
                    wynik.push(format!(
                        "{gp}: usun to lista różnych ścieżek względnych w katalogu narzędzia"
                    ));
                }
                let zmien = p
                    .get("zmien_nazwe")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let zmien_zle = match &zmien {
                    Value::Object(mapa) => {
                        let ok = mapa.iter().all(|(k, v)| {
                            matches!(v, Value::String(_))
                                && wzgledna_str(k)
                                && wzgledna(Some(v))
                        });
                        if !ok {
                            true
                        } else {
                            let mut wartosci = HashSet::new();
                            mapa.values().any(|v| {
                                let s = tekst_pythona(v);
                                !wartosci.insert(s)
                            })
                        }
                    }
                    _ => true,
                };
                if zmien_zle {
                    wynik.push(format!(
                        "{gp}: zmien_nazwe to słownik {{stara: nowa}} ścieżek względnych (bez powtórzeń)"
                    ));
                }
                let format_plik = p.get("format").and_then(Value::as_str) == Some("plik");
                if format_plik && (prawdziwa(&usun) || prawdziwa(&zmien)) {
                    wynik.push(format!(
                        "{gp}: format plik nie ma czego usuwać ani przemianowywać (użyj nazwa_pliku)"
                    ));
                }
                if format_plik && let Value::Object(env_mapa) = &env {
                    let plik = nazwa_pliku(p)?;
                    for (k, v) in env_mapa {
                        let sv = tekst_pythona(v);
                        if sv.starts_with("{katalog}/") && sv != format!("{{katalog}}/{plik}") {
                            wynik.push(format!(
                                "{gp}: env {k} wskazuje {sv}, a plik ląduje jako {{katalog}}/{plik}"
                            ));
                        }
                    }
                }
            }
            if let Value::Object(pliki_map) = &pliki {
                for platforma in pliki_map.keys() {
                    if !PLATFORMY.iter().any(|p| *p == platforma.as_str()) {
                        wynik.push(format!("{gdzie}: nieznana platforma {platforma}"));
                    }
                }
            }
        }
    }

    let modele = or_value(get_pole(dane, "modele")?, Value::Object(Map::new()));
    for (nazwa, m) in mapa(&modele, "items")? {
        let gdzie = format!("natywne.yaml/modele/{nazwa}");
        if !RE_NAZWA.is_match(nazwa) || !is_dict(m) {
            wynik.push(format!(
                "{gdzie}: nazwa z małych liter i myślników, wpis jako słownik"
            ));
            continue;
        }
        let obce = pola_zbedne(&m.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), &POLA_MODELU);
        if !obce.is_empty() {
            wynik.push(format!("{gdzie}: nieznane pola {}", lista_repr(&obce)));
        }
        for pole in ["zrodlo", "licencja", "rola", "katalog"] {
            if system::py_strip(&tekst_pola(m, pole)?).is_empty() {
                wynik.push(format!("{gdzie}: brak pola {pole}"));
            }
        }
        let zrodlo_val = get_pole(m, "zrodlo")?;
        if let Some(z) = zrodlo_val
            && prawdziwa(z)
            && let Some(zr) = zrodla
            && !zawiera_py(zr, z)?
        {
            wynik.push(format!(
                "{gdzie}: źródła {} nie ma w vendor/zrodla.yaml",
                repr_wartosci(z)
            ));
        }
        if !RE_SHA40.is_match(&tekst_pola(m, "rewizja")?) {
            wynik.push(format!(
                "{gdzie}: rewizja musi być pełnym commitem repo modelu (40 znaków), nie tagiem"
            ));
        }
        let kiedy_val = or_value(get_pole(m, "kiedy")?, Value::String("instalacja".to_owned()));
        if !w_zbiorze_str(&kiedy_val, &KIEDY)? {
            let lista = KIEDY_SORTED.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            wynik.push(format!("{gdzie}: kiedy spoza {}", lista_repr(&lista)));
        }
        if !RE_KATALOG.is_match(&tekst_pola(m, "katalog")?) {
            wynik.push(format!(
                "{gdzie}: katalog to jedna nazwa (małe litery, cyfry, . _ -)"
            ));
        }
        let mut cele: HashSet<String> = HashSet::new();
        let pliki_iter_val = or_value(get_pole(m, "pliki")?, Value::Array(Vec::new()));
        for (i, p) in iteruj_py(&pliki_iter_val)?.into_iter().enumerate() {
            let gp = format!("{gdzie}/pliki[{i}]");
            let p_base = or_value(Some(&p), Value::Object(Map::new()));
            let cel = or_tekst(get_pole(&p_base, "cel")?);
            if cel.is_empty()
                || cel.starts_with('/')
                || cel.starts_with('\\')
                || cel.replace('\\', "/").split('/').any(|x| x == "..")
            {
                wynik.push(format!("{gp}: cel to ścieżka względna w katalogu modelu"));
            }
            if !cele.insert(cel.clone()) {
                wynik.push(format!("{gp}: cel {cel} powtórzony"));
            }
            let url = or_tekst(get_pole(&p_base, "url")?);
            let rewizja_val = get_pole(m, "rewizja")?;
            let rewizja_tekst = rewizja_val.filter(|v| prawdziwa(*v)).map(tekst_pythona);
            if !url.starts_with("https://")
                || (rewizja_tekst
                    .as_deref()
                    .is_some_and(|r| !url.contains(r))
                    && url.contains("huggingface.co"))
            {
                wynik.push(format!("{gp}: url https z rewizją modelu w adresie"));
            }
            if !RE_SHA.is_match(&or_tekst(get_pole(&p_base, "sha256")?)) {
                wynik.push(format!("{gp}: sha256 musi mieć 64 znaki hex"));
            }
            let rozmiar = get_pole(&p_base, "rozmiar")?.filter(|v| is_int_py(*v));
            if rozmiar.is_none() || !int_gt_zero(rozmiar.unwrap()) {
                wynik.push(format!("{gp}: rozmiar w bajtach (liczba)"));
            }
        }
        if !prawda(get_pole(m, "pliki")?) {
            wynik.push(format!("{gdzie}: brak plików"));
        }
    }

    let venvy = or_value(get_pole(dane, "venvy")?, Value::Object(Map::new()));
    wynik.extend(bledy_venvow(&venvy, &narzedzia, repo)?);
    if let Value::Object(dane_map) = dane
        && dane_map.contains_key("lekka")
    {
        wynik.extend(bledy_lekkiej(dane, repo)?);
    }
    Ok(wynik)
}

fn czesci(wpis: &Value) -> Wynik<Map<String, Value>> {
    let mut out = Map::new();
    for sekcja in SEKCJE_LEKKIEJ {
        let val = or_value(get_pole(wpis, sekcja)?, Value::Array(Vec::new()));
        let lista = iteruj_py(&val)?
            .into_iter()
            .map(|n| Value::String(tekst_pythona(&n)))
            .collect();
        out.insert(sekcja.to_owned(), Value::Array(lista));
    }
    Ok(out)
}

fn zbior_py(v: &Value) -> Wynik<HashSet<String>> {
    let mut out = HashSet::new();
    for x in iteruj_py(v)? {
        match x {
            Value::Array(_) | Value::Object(_) => return Err(unhashable(&x)),
            Value::String(s) => {
                out.insert(s);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn bledy_lekkiej(dane: &Value, repo: &Path) -> Wynik<Vec<String>> {
    let lekka = get_pole(dane, "lekka")?.cloned().unwrap_or(Value::Null);
    let lmap = match &lekka {
        Value::Object(mapa) => mapa,
        _ => {
            return Ok(vec![
                "natywne.yaml/lekka: rdzen (słownik sekcji) i dodatki ({nazwa: wpis})".to_owned(),
            ]);
        }
    };
    let rdzen = match lmap.get("rdzen") {
        Some(Value::Object(mapa)) => mapa.clone(),
        _ => {
            return Ok(vec![
                "natywne.yaml/lekka: rdzen (słownik sekcji) i dodatki ({nazwa: wpis})".to_owned(),
            ]);
        }
    };
    let dodatki = match lmap.get("dodatki") {
        Some(Value::Object(mapa)) if !mapa.is_empty() => mapa.clone(),
        _ => {
            return Ok(vec![
                "natywne.yaml/lekka: rdzen (słownik sekcji) i dodatki ({nazwa: wpis})".to_owned(),
            ]);
        }
    };
    let mut wynik: Vec<String> = Vec::new();
    let mut znane: HashMap<String, HashSet<String>> = HashMap::new();
    for sekcja in ["narzedzia", "venvy", "modele"] {
        let val = or_value(get_pole(dane, sekcja)?, Value::Object(Map::new()));
        znane.insert(sekcja.to_owned(), zbior_py(&val)?);
    }
    znane.insert(
        "kroki".to_owned(),
        KROKI_LEKKIEJ.iter().map(|s| (*s).to_owned()).collect(),
    );
    let skills_lock = repo.join("vendor").join("skills.lock.yaml");
    let zrodla_val = if skills_lock.is_file() {
        let loaded = fleet::load_yaml(&skills_lock).map_err(BladSkryptu::z_budowy)?;
        let baza = or_value(Some(&loaded), Value::Object(Map::new()));
        let zrodla = or_value(get_pole(&baza, "sources")?, Value::Object(Map::new()));
        zrodla
    } else {
        Value::Object(Map::new())
    };
    let mut zrodla_skilli: HashSet<String> = HashSet::new();
    for (n, s) in mapa(&zrodla_val, "items")? {
        if is_dict(s)
            && let Some(Value::String(typ)) = get_pole(s, "type")?
            && typ.as_str() == "git"
        {
            zrodla_skilli.insert(n.clone());
        }
    }
    znane.insert("zrodla_skilli".to_owned(), zrodla_skilli);
    let mut pokryte: HashMap<String, HashSet<String>> = HashMap::new();
    for sekcja in SEKCJE_LEKKIEJ {
        pokryte.insert(sekcja.to_owned(), HashSet::new());
    }

    let mut wpisy: Vec<(String, Value)> = vec![("rdzen".to_owned(), Value::Object(rdzen))];
    for (k, v) in dodatki {
        if k.as_str() == "rdzen" {
            wpisy[0].1 = v;
        } else {
            wpisy.push((k, v));
        }
    }
    for (nazwa, wpis) in wpisy {
        let gdzie = format!("natywne.yaml/lekka/{nazwa}");
        if !is_dict(&wpis) {
            wynik.push(format!("{gdzie}: wpis musi być słownikiem"));
            continue;
        }
        let wpis_map = wpis.as_object().unwrap();
        let mut dozwolone: Vec<&str> = SEKCJE_LEKKIEJ.to_vec();
        if nazwa.as_str() != "rdzen" {
            dozwolone.push("opis");
        }
        let obce = pola_zbedne(&wpis_map.keys().cloned().collect::<Vec<_>>(), &dozwolone);
        if !obce.is_empty() {
            wynik.push(format!("{gdzie}: nieznane pola {}", lista_repr(&obce)));
        }
        if nazwa.as_str() != "rdzen" {
            if !RE_NAZWA.is_match(&nazwa) || nazwa.as_str() == "wszystkie" {
                wynik.push(format!(
                    "{gdzie}: nazwa dodatku z małych liter, cyfr i myślników (bez „wszystkie”)"
                ));
            }
            if system::py_strip(&tekst_pola(&wpis, "opis")?).is_empty() {
                wynik.push(format!("{gdzie}: brak pola opis"));
            }
        }
        for sekcja in SEKCJE_LEKKIEJ {
            let val = or_value(get_pole(&wpis, sekcja)?, Value::Array(Vec::new()));
            if !is_list(&val) {
                wynik.push(format!("{gdzie}: {sekcja} to lista nazw"));
                continue;
            }
            let cz = czesci(&wpis)?;
            let lista = cz.get(sekcja).and_then(Value::as_array).cloned().unwrap_or_default();
            for n in lista {
                let n = tekst_pythona(&n);
                if !znane.get(sekcja).is_some_and(|z| z.contains(&n)) {
                    wynik.push(format!(
                        "{gdzie}: {sekcja}: {} nie ma w manifeście",
                        system::repr_napisu(&n)
                    ));
                }
                if let Some(p) = pokryte.get_mut(sekcja) {
                    p.insert(n);
                }
            }
        }
    }
    for sekcja in ["narzedzia", "venvy", "modele"] {
        let val = or_value(get_pole(dane, sekcja)?, Value::Object(Map::new()));
        for (n, w) in mapa(&val, "items")? {
            if is_dict(w)
                && matches!(
                    or_value(get_pole(w, "kiedy")?, Value::String("instalacja".to_owned())),
                    Value::String(s) if s.as_str() == "instalacja"
                )
                && !pokryte.get(sekcja).is_some_and(|p| p.contains(n))
            {
                wynik.push(format!(
                    "natywne.yaml/lekka: {sekcja}/{n} (kiedy: instalacja) nie jest w rdzeniu ani w dodatku"
                ));
            }
        }
    }
    Ok(wynik)
}

fn bledy_venvow(venvy: &Value, narzedzia: &Value, repo: &Path) -> Wynik<Vec<String>> {
    let mut wynik: Vec<String> = Vec::new();
    let venvy_map = match venvy {
        Value::Object(mapa) => mapa,
        _ => return Ok(vec!["natywne.yaml: venvy to słownik {nazwa: wpis}".to_owned()]),
    };
    let narzedzia_map = narzedzia.as_object();
    for (nazwa, v) in venvy_map {
        let gdzie = format!("natywne.yaml/venvy/{nazwa}");
        if !RE_NAZWA.is_match(nazwa) || !is_dict(v) {
            wynik.push(format!(
                "{gdzie}: nazwa z małych liter i myślników, wpis jako słownik"
            ));
            continue;
        }
        let v_map = v.as_object().unwrap();
        let obce = pola_zbedne(&v_map.keys().cloned().collect::<Vec<_>>(), &POLA_VENVU);
        if !obce.is_empty() {
            wynik.push(format!("{gdzie}: nieznane pola {}", lista_repr(&obce)));
        }
        let python_val = get_pole(v, "python")?;
        let python_ok = match python_val {
            Some(Value::String(s)) => {
                s.starts_with("python")
                    && narzedzia_map.is_some_and(|m| m.contains_key(s.as_str()))
            }
            _ => false,
        };
        if !python_ok {
            wynik.push(format!(
                "{gdzie}: python to wpis Pythona z sekcji narzedzia (np. python312)"
            ));
        }
        if system::py_strip(&tekst_pola(v, "rola")?).is_empty() {
            wynik.push(format!("{gdzie}: brak pola rola"));
        }
        let kiedy_val = or_value(get_pole(v, "kiedy")?, Value::String("instalacja".to_owned()));
        if !w_zbiorze_str(&kiedy_val, &KIEDY)? {
            let lista = KIEDY_SORTED.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            wynik.push(format!("{gdzie}: kiedy spoza {}", lista_repr(&lista)));
        }
        let bez_raw = v
            .as_object()
            .and_then(|m| m.get("bez"))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let bez = match &bez_raw {
            Value::Array(lista)
                if lista
                    .iter()
                    .all(|b| matches!(b, Value::String(s) if !s.is_empty())) =>
            {
                lista
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            }
            _ => {
                wynik.push(format!(
                    "{gdzie}: bez to lista nazw paczek celowo pominiętych (uv pip check je zgłosi)"
                ));
                Vec::new()
            }
        };
        let mb_val = get_pole(v, "pobranie_mb")?;
        let mb_ok = match mb_val {
            Some(Value::Object(mapa)) => {
                mapa.len() == PLATFORMY.len()
                    && PLATFORMY.iter().all(|p| mapa.contains_key(*p))
                    && mapa.values().all(|x| is_int_py(x) && int_gt_zero(x))
            }
            _ => false,
        };
        if !mb_ok {
            wynik.push(format!(
                "{gdzie}: pobranie_mb to MB kół dla każdej z {} platform",
                PLATFORMY.len()
            ));
        }
        if let Some(venv_mb) = v_map.get("venv_mb")
            && (!is_int_py(venv_mb) || !int_gt_zero(venv_mb))
        {
            wynik.push(format!("{gdzie}: venv_mb to rozmiar venvu w MB (liczba)"));
        }
        if let Some(torch) = v_map.get("torch_backend")
            && !w_zbiorze_str(torch, &TORCH_BACKEND)?
        {
            let lista = TORCH_BACKEND.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            wynik.push(format!("{gdzie}: torch_backend spoza {}", lista_repr(&lista)));
        }
        let sciezka = or_tekst(get_pole(v, "lock")?);
        if !(sciezka.starts_with("infra/python/") && wzgledna_str(&sciezka)) {
            wynik.push(format!(
                "{gdzie}: lock to plik w infra/python/ (ścieżka od korzenia repo)"
            ));
            continue;
        }
        let lock_path = repo.join(&sciezka);
        if !lock_path.is_file() {
            wynik.push(format!("{gdzie}: nie ma pliku {sciezka}"));
            continue;
        }
        let tekst = jarvo_build::util::czytaj_tekst(&lock_path).map_err(BladSkryptu::z_rdzenia)?;
        let (nazwy, problemy) = wymagania_locka(&tekst);
        for p in problemy.iter().take(5) {
            wynik.push(format!("{gdzie}: {sciezka}: {p}"));
        }
        if nazwy.is_empty() {
            wynik.push(format!("{gdzie}: {sciezka} nie ma żadnej paczki"));
        }
        for b in bez {
            let norm = b.to_lowercase().replace('_', "-");
            if nazwy.iter().any(|n| n == &norm) {
                wynik.push(format!("{gdzie}: {b} jest w `bez`, a lock go instaluje"));
            }
        }
    }
    Ok(wynik)
}

fn venv_do_locka(v: &Value, repo: &Path) -> Wynik<Value> {
    let v_map = mapa(v, "get")?;
    let lock_val = pobierz_wymagane(v_map, "lock")?;
    let lock_sciezka = tekst_pythona(lock_val);
    let lock_path = repo.join(&lock_sciezka);
    let dane = fs::read(&lock_path).map_err(|e| BladSkryptu::z_io(e, &lock_path))?;
    let tekst = std::str::from_utf8(&dane)
        .map_err(|e| BladSkryptu::wyjatek("UnicodeDecodeError", Blad::utf8(&dane, e).to_string()))?;
    let (nazwy, _) = wymagania_locka(tekst);
    let mut out = Map::new();
    out.insert(
        "python".to_owned(),
        Value::String(tekst_pythona(pobierz_wymagane(v_map, "python")?)),
    );
    out.insert("lock".to_owned(), Value::String(tekst_pythona(lock_val)));
    out.insert("sha256".to_owned(), Value::String(sha256_hex(&dane)));
    out.insert(
        "paczek".to_owned(),
        Value::Number((nazwy.into_iter().collect::<HashSet<_>>().len() as u64).into()),
    );
    out.insert(
        "kiedy".to_owned(),
        or_value(get_pole(v, "kiedy")?, Value::String("instalacja".to_owned())),
    );
    out.insert(
        "bez".to_owned(),
        or_value(get_pole(v, "bez")?, Value::Array(Vec::new())),
    );
    let mb_val = pobierz_wymagane(v_map, "pobranie_mb")?;
    let mb_map = mapa(mb_val, "get")?;
    let mut pobranie = Map::new();
    for p in PLATFORMY {
        let val = mb_map.get(p).ok_or_else(|| key_error(p))?;
        pobranie.insert(p.to_owned(), val.clone());
    }
    out.insert("pobranie_mb".to_owned(), Value::Object(pobranie));
    for pole in ["venv_mb", "torch_backend"] {
        if let Some(val) = v_map.get(pole) {
            out.insert(pole.to_owned(), val.clone());
        }
    }
    Ok(Value::Object(out))
}

fn lock(dane: &Value, repo: &Path) -> Wynik<Value> {
    let mut out = Map::new();
    let narzedzia = or_value(get_pole(dane, "narzedzia")?, Value::Object(Map::new()));
    let narzedzia_map = mapa(&narzedzia, "items")?;
    let mut nazwy_narzedzi: Vec<&String> = narzedzia_map.keys().collect();
    nazwy_narzedzi.sort();
    for nazwa in nazwy_narzedzi {
        let w = narzedzia_map.get(nazwa).unwrap();
        let w_map = mapa(w, "get")?;
        let pliki_w = or_value(get_pole(w, "pliki")?, Value::Object(Map::new()));
        let mut pliki = Map::new();
        for platforma in PLATFORMY {
            let p_val = or_value(get_pole(&pliki_w, platforma)?, Value::Object(Map::new()));
            let p_map = mapa(&p_val, "items")?;
            let mut klucze: Vec<&String> = p_map.keys().collect();
            klucze.sort();
            let mut p_out = Map::new();
            for k in klucze {
                p_out.insert(k.clone(), p_map.get(k).unwrap().clone());
            }
            pliki.insert(platforma.to_owned(), Value::Object(p_out));
        }
        let mut wpis = Map::new();
        wpis.insert(
            "wersja".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(w_map, "wersja")?)),
        );
        wpis.insert(
            "kiedy".to_owned(),
            or_value(get_pole(w, "kiedy")?, Value::String("instalacja".to_owned())),
        );
        wpis.insert(
            "licencja".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(w_map, "licencja")?)),
        );
        wpis.insert(
            "zrodlo".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(w_map, "zrodlo")?)),
        );
        wpis.insert("pliki".to_owned(), Value::Object(pliki));
        out.insert(nazwa.clone(), Value::Object(wpis));
    }
    let h = or_value(get_pole(dane, "hermes")?, Value::Object(Map::new()));
    let h_map = mapa(&h, "get")?;
    let mut hermes = Map::new();
    for k in ["repo", "tag", "commit", "wersja", "dodatki"] {
        if let Some(v) = h_map.get(k) {
            hermes.insert(k.to_owned(), v.clone());
        }
    }
    let mut modele = Map::new();
    let modele_val = or_value(get_pole(dane, "modele")?, Value::Object(Map::new()));
    let modele_map = mapa(&modele_val, "items")?;
    let mut nazwy_modeli: Vec<&String> = modele_map.keys().collect();
    nazwy_modeli.sort();
    for nazwa in nazwy_modeli {
        let m = modele_map.get(nazwa).unwrap();
        let m_map = mapa(m, "get")?;
        let mut wpis = Map::new();
        wpis.insert(
            "rewizja".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(m_map, "rewizja")?)),
        );
        wpis.insert(
            "kiedy".to_owned(),
            or_value(get_pole(m, "kiedy")?, Value::String("instalacja".to_owned())),
        );
        wpis.insert(
            "licencja".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(m_map, "licencja")?)),
        );
        wpis.insert(
            "zrodlo".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(m_map, "zrodlo")?)),
        );
        wpis.insert(
            "katalog".to_owned(),
            Value::String(tekst_pythona(pobierz_wymagane(m_map, "katalog")?)),
        );
        let pliki_val = or_value(get_pole(m, "pliki")?, Value::Array(Vec::new()));
        let pliki_iter = iteruj_py(&pliki_val)?;
        let mut pliki = Vec::new();
        for p in pliki_iter {
            let p_map = mapa(&p, "get")?;
            let mut p_out = Map::new();
            for k in ["cel", "url", "sha256", "rozmiar"] {
                p_out.insert(k.to_owned(), pobierz_wymagane(p_map, k)?.clone());
            }
            pliki.push(Value::Object(p_out));
        }
        wpis.insert("pliki".to_owned(), Value::Array(pliki));
        modele.insert(nazwa.clone(), Value::Object(wpis));
    }
    let venvy_val = or_value(get_pole(dane, "venvy")?, Value::Object(Map::new()));
    let venvy_map = mapa(&venvy_val, "items")?;
    let mut nazwy_venvow: Vec<&String> = venvy_map.keys().collect();
    nazwy_venvow.sort();
    let mut venvy = Map::new();
    for nazwa in nazwy_venvow {
        let v = venvy_map.get(nazwa).unwrap();
        venvy.insert(nazwa.clone(), venv_do_locka(v, repo)?);
    }
    let mut wynik = Map::new();
    wynik.insert("version".to_owned(), Value::Number(1.into()));
    wynik.insert("hermes".to_owned(), Value::Object(hermes));
    wynik.insert("narzedzia".to_owned(), Value::Object(out));
    wynik.insert("modele".to_owned(), Value::Object(modele));
    wynik.insert("venvy".to_owned(), Value::Object(venvy));
    if let Some(lekka) = get_pole(dane, "lekka")?
        && prawdziwa(lekka)
    {
        let rdzen_val = or_value(get_pole(lekka, "rdzen")?, Value::Object(Map::new()));
        let rdzen_cz = czesci(&rdzen_val)?;
        let mut rdzen_out = Map::new();
        for sekcja in SEKCJE_LEKKIEJ {
            if let Some(val) = rdzen_cz.get(sekcja)
                && prawdziwa(val)
            {
                rdzen_out.insert(sekcja.to_owned(), val.clone());
            }
        }
        let dodatki_val = or_value(get_pole(lekka, "dodatki")?, Value::Object(Map::new()));
        let dodatki_map = mapa(&dodatki_val, "items")?;
        let mut dodatki_out = Map::new();
        for (nazwa, w) in dodatki_map {
            let mut wpis = Map::new();
            wpis.insert(
                "opis".to_owned(),
                Value::String(or_tekst(get_pole(w, "opis")?)),
            );
            let cz = czesci(w)?;
            for sekcja in SEKCJE_LEKKIEJ {
                if let Some(val) = cz.get(sekcja)
                    && prawdziwa(val)
                {
                    wpis.insert(sekcja.to_owned(), val.clone());
                }
            }
            dodatki_out.insert(nazwa.clone(), Value::Object(wpis));
        }
        let mut lekka_out = Map::new();
        lekka_out.insert("rdzen".to_owned(), Value::Object(rdzen_out));
        lekka_out.insert("dodatki".to_owned(), Value::Object(dodatki_out));
        wynik.insert("lekka".to_owned(), Value::Object(lekka_out));
    }
    Ok(Value::Object(wynik))
}

fn tekst_locka(dane: &Value, repo: &Path) -> Wynik<String> {
    Ok(format!("{}\n", dumps(&lock(dane, repo)?, false, false, Some(1))))
}

fn wczytaj(sciezka: &Path) -> Wynik<Value> {
    let wartosc = fleet::load_yaml(sciezka).map_err(BladSkryptu::z_budowy)?;
    if prawdziwa(&wartosc) {
        Ok(wartosc)
    } else {
        Ok(Value::Object(Map::new()))
    }
}

fn dlugosc_py(v: &Value) -> Wynik<usize> {
    match v {
        Value::Object(m) => Ok(m.len()),
        Value::Array(a) => Ok(a.len()),
        Value::String(s) => Ok(s.chars().count()),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("object of type '{}' has no len()", typ_pythona(inne)),
        )),
    }
}

fn glowny(argv: &[String]) -> Wynik<i32> {
    let polecenie = argv.first().map(String::as_str).unwrap_or("sprawdz");
    let repo = korzen_repo();
    let manifest = repo.join("vendor").join("natywne.yaml");
    let lock_path = repo.join("vendor").join("natywne.lock.json");
    let zrodla_path = repo.join("vendor").join("zrodla.yaml");
    let dane = wczytaj(&manifest)?;
    let zrodla_raw = wczytaj(&zrodla_path)?;
    let zrodla_baza = or_value(Some(&zrodla_raw), Value::Object(Map::new()));
    let zrodla = or_value(get_pole(&zrodla_baza, "zrodla")?, Value::Object(Map::new()));
    let problemy = bledy(&dane, Some(&zrodla), &repo)?;
    if !problemy.is_empty() {
        let mut out = String::new();
        for p in &problemy {
            out.push_str(&format!("✗ {p}\n"));
        }
        wypisz_stdout(&out);
        return Ok(1);
    }
    if polecenie == "generuj" {
        let tekst = tekst_locka(&dane, &repo)?;
        fs::write(&lock_path, tekst.as_bytes()).map_err(|e| BladSkryptu::z_io(e, &lock_path))?;
        let wzgledna = wzgledna_posix(&lock_path, &repo).unwrap_or_else(|| as_posix(&lock_path));
        let narzedzia = dane.get("narzedzia").ok_or_else(|| key_error("narzedzia"))?;
        let modele = or_value(dane.get("modele"), Value::Object(Map::new()));
        let venvy = or_value(dane.get("venvy"), Value::Object(Map::new()));
        wypisz_stdout(&format!(
            "✓ {względna}: {} narzędzi, {} modeli, {} venvów\n",
            dlugosc_py(narzedzia)?,
            dlugosc_py(&modele)?,
            dlugosc_py(&venvy)?
        ));
        return Ok(0);
    }
    if polecenie == "sprawdz" {
        let aktualny = if lock_path.is_file() {
            let tekst = jarvo_build::util::czytaj_tekst(&lock_path).map_err(BladSkryptu::z_rdzenia)?;
            tekst == tekst_locka(&dane, &repo)?
        } else {
            false
        };
        wypisz_stdout(&format!(
            "✓ manifest kompletny{}\n",
            if aktualny {
                ""
            } else {
                "; lock nieaktualny: python scripts/natywne.py generuj"
            }
        ));
        return Ok(if aktualny { 0 } else { 1 });
    }
    wypisz_stdout(&format!("{OPIS}\n"));
    Ok(2)
}

/// Uruchamia `natywne.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
