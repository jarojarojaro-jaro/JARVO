//! Hermes natywnie z przypięcia (docs/NATYWNIE.md: H01, H02, H03, H13, H16, H23, H24, I13; c3 punkt 5, c4).
//!
//! Logika `jarvo/hermes.py` bez Pythona: instalacja i aktualizacja Hermesa jego menedżerem (pm), środowisko,
//! dowiązania, front dashboardu z pnpm i łatkami Jarva oraz bezpieczna konfiguracja przez CLI Hermesa. Wywołania
//! programów, zamek, czas i podmieniane w testach funkcje idą przez trait `Operacje`; wiązanie PyO3 daje implementację
//! z Pythona, a `Zwykle` działa w Ruście bez Pythona.

use std::collections::{HashSet, VecDeque};
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::przenosne::{self, Blokada, Kodowanie, Zamek};
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;

/// Znacznik checkoutu Hermesa: commit, dodatki, Python uruchamiający pm i katalog środowiska.
pub const ZNACZNIK: &str = srodowisko::ZNACZNIK_HERMESA;
/// Pieczęć instalacji Hermesa w checkoucie (wersja i commit dla checkoutu bez .git).
pub const PIECZEC: &str = "install-stamp.json";
/// Plik .pth w paczkach środowiska: checkout pierwszy w sys.path.
pub const PLIK_PTH: &str = "jarvo_hermes.pth";
/// Narzędzia pm, których Jarvo nie bierze (przeglądarkę ma z systemu, sterownik pulpitu z manifestu).
pub const BEZ_NARZEDZI_PM: [&str; 2] = ["chromium", "cua-driver"];
/// Kod Pythona pytający pm o katalog stanu instalacji.
pub const STAN_PM: &str = "from pm.environments import install_state_dir; from pm.paths import repo_root; print(install_state_dir(repo_root()))";
/// Znacznik zbudowanego frontu dashboardu w checkoucie.
pub const ZNACZNIK_WEB: &str = ".jarvo-web-dist.json";
/// Co znika z checkoutu po checkoucie (jak w obrazie Hermesa bez .git).
pub const ODCHUDZANIE: [&str; 3] = [".git", "website", "tests"];
/// Katalogi zamków pnpm w %LOCALAPPDATA%, które pnpm zakłada mimo zmiennej procesu.
pub const ZAMKI_PNPM: [&str; 2] = ["pnpm-dir-locks", "pnpm-store-operation-locks"];
/// Liczba prób pnpm install frontu przy przerwaniu sieci.
pub const PROBY_PNPM: i32 = 3;
/// Przerwa przed kolejną próbą pnpm (sekundy).
pub const PRZERWA_PNPM_S: f64 = 10.0;
/// Liczba prób gita przy przerwaniu sieci.
pub const PROBY_GIT: i32 = 3;
/// Przerwa przed kolejną próbą gita (sekundy).
pub const PRZERWA_GIT_S: f64 = 10.0;
/// Pliki brandingu, od których zależy łatana kopia dista.
pub const PLIKI_BRANDINGU: [&str; 6] = [
    "patch_dashboard.py",
    "powloka.json",
    "powloka.js",
    "i18n/pl.json",
    "favicon.ico",
    "favicon.svg",
];
/// Stałe opcje gita: długie ścieżki i LF z repo na Windows, bez gc i maintenance w tle, niski limit prędkości.
pub const GIT_C: [&str; 14] = [
    "-c",
    "core.longpaths=true",
    "-c",
    "core.autocrlf=false",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "advice.detachedHead=false",
    "-c",
    "http.lowSpeedLimit=1000",
    "-c",
    "http.lowSpeedTime=120",
];
/// Zmienne UV_* z otoczenia, które zostają: dotyczą sieci, nie tego, co i skąd instalujemy.
pub const UV_ZOSTAJE: [&str; 2] = ["UV_NATIVE_TLS", "UV_HTTP_TIMEOUT"];
/// Sekundy na jedno wywołanie CLI Hermesa (config, --version).
pub const CZAS_CLI: i64 = 180;
/// Zmienna Windows wyłączająca szukanie programów w bieżącym katalogu.
pub const BEZ_CWD: &str = "NoDefaultCurrentDirectoryInExePath";

/// Ile czekać na zakończenie wątków czytających potoki po zakończeniu bezpośredniego dziecka.
const CZAS_WATKOW: Duration = Duration::from_millis(500);
/// Odstęp między sprawdzeniami gotowości wątków i przerwania.
const KROK_WATKOW: Duration = Duration::from_millis(10);

/// Wzór komunikatu pm o dodatku bez paczek na ten system.
pub const WZOR_BEZ_WSPARCIA: &str = r"extras \[([^\]]*)\] are not supported by this Python/platform";
/// Wzór błędów sieci przy pnpm install.
pub const WZOR_SIEC_PNPM: &str = r"\b(EIDLETIMEOUT|ETIMEDOUT|ESOCKETTIMEDOUT|ECONNRESET|ECONNREFUSED|EAI_AGAIN|ENOTFOUND|ENETUNREACH|EPIPE|ERR_PNPM_META_FETCH_FAIL|ERR_PNPM_FETCH_\w+)\b|socket hang up";
/// Wzór błędów sieci przy git clone, fetch i checkout (bez wielkości liter).
pub const WZOR_SIEC_GIT: &str = r"RPC failed|\bcurl \d+\b|early EOF|expected 'packfile'|unexpected disconnect|Could not resolve host|Connection (?:reset|timed out|refused)|Operation (?:timed out|too slow)|returned error: 5\d\d|TLS connection";
/// Wzór pełnego SHA commitu.
pub const WZOR_SHA: &str = r"[0-9a-f]{40}";
/// Wzór nazwy dodatku (extras).
pub const WZOR_DODATEK: &str = r"[a-z0-9][a-z0-9._-]*";
/// Wzór nazwy profilu Hermesa (jak hermes_cli/main.py).
pub const WZOR_PROFIL: &str = r"[a-z0-9][a-z0-9_-]{0,63}";
/// Wzór paska postępu (procent).
pub const WZOR_POSTEP: &str = r"\d{1,3}%";
/// Wzór kodów ANSI (kolory i czyszczenie linii vite, npm).
pub const WZOR_ANSI: &str = r"\x1b\[[0-9;?]*[A-Za-z]";
/// Wzór hasła albo tokenu w adresie URL.
pub const WZOR_URL_Z_HASLEM: &str = r"(\w+://)[^/\s@]+@";
/// Wzór wiersza wersji z `hermes --version`.
pub const WZOR_WERSJA: &str = r"Hermes Agent v(\d[\w.+-]*)";
/// Wzór wersji w pieczęci instalacji.
pub const WZOR_PIECZEC: &str = r"\d+\.\d+\.\d+";

static BEZ_WSPARCIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_BEZ_WSPARCIA).unwrap());
static SIEC_PNPM: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SIEC_PNPM).unwrap());
static SIEC_GIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_SIEC_GIT}")).unwrap());
static SHA_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{WZOR_SHA}\z")).unwrap());
static DODATEK_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{WZOR_DODATEK}\z")).unwrap());
static PROFIL_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{WZOR_PROFIL}\z")).unwrap());
static POSTEP_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POSTEP).unwrap());
static ANSI_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_ANSI).unwrap());
static URL_Z_HASLEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_URL_Z_HASLEM).unwrap());
static WERSJA_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_WERSJA).unwrap());
static PIECZEC_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{WZOR_PIECZEC}\z")).unwrap());

/// Środowisko procesu jako mapa klucz -> wartość (wartości są napisami, jak w `os.environ`).
pub type EnvMap = Map<String, Value>;

/// Wywołanie zwrotne logu: `log(linia)`.
pub type LogFn<'a, E> = &'a mut dyn FnMut(&str) -> Result<(), E>;
/// Wywołanie zwrotne `przemilcz`: `przemilcz(linia)`.
pub type PrzemilczFn<'a, E> = &'a mut dyn FnMut(&str) -> Result<bool, E>;
/// Wywołanie zwrotne przerwania (Ctrl+C): błąd kończy czekanie.
pub type PrzerwanieFn<'a, E> = &'a mut dyn FnMut() -> Result<(), E>;
/// Wywołanie zwrotne snu.
pub type SenFn<'a, E> = &'a mut dyn FnMut(f64) -> Result<(), E>;
/// Wywołanie zwrotne przed kolejną próbą gita.
pub type PrzedProbaFn<'a, E> =
    &'a mut dyn FnMut(&mut dyn Operacje<E>, &mut dyn FnMut() -> Result<(), E>) -> Result<(), E>;

/// Sterowanie wywołaniem `_wywolaj`: konsola, sygnały i sen.
pub struct Sterowanie<'a, E> {
    pub ma_konsole: bool,
    pub przerwanie: PrzerwanieFn<'a, E>,
    pub sen: SenFn<'a, E>,
}

impl<E> std::fmt::Debug for Sterowanie<'_, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sterowanie")
            .field("ma_konsole", &self.ma_konsole)
            .finish_non_exhaustive()
    }
}

/// Wywołanie zwrotne `przemilcz` w `_strumien` (podmieniane w module przez testy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Przemilcz {
    /// Pomija wiersze z `web_dist/` albo `web_dist\` (vite).
    Vite,
    /// Pomija wiersze „✓ …” i „· …” łatki.
    Latki,
}

/// Wynik `_wywolaj` (odpowiednik `subprocess.CompletedProcess`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wynik {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Błąd wywołania zwrotnego albo błąd rdzenia; wiązanie PyO3 zwraca tu wyjątek Pythona.
pub trait BladOperacji: From<Blad> {
    /// `str(e)`, gdy to `OSError` (`except OSError` w Pythonie).
    fn oserror(&self) -> Option<String>;
    /// Komunikat, gdy to `BladHermesa` (`except BladHermesa` w Pythonie).
    fn hermes(&self) -> Option<String>;
}

impl BladOperacji for Blad {
    fn oserror(&self) -> Option<String> {
        match self {
            Blad::System { .. } => Some(self.to_string()),
            Blad::Komunikat {
                rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            } => Some(self.to_string()),
            _ => None,
        }
    }

    fn hermes(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::Hermes,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }
}

/// Operacje zależne od środowiska i podmieniane w module Pythona (czas, wywołania programów, zamek, pliki).
pub trait Operacje<E: BladOperacji> {
    /// Bieżące `os.environ`.
    fn env_procesu(&mut self) -> Result<EnvMap, E>;
    /// `_strumien`: uruchamia program i przekazuje wyjście do logu.
    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &EnvMap,
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przemilcz: Option<Przemilcz>,
    ) -> Result<(i32, Vec<String>), E>;
    /// `_wywolaj`: krótkie wywołanie z przechwyconym wyjściem i limitem czasu.
    fn wywolaj(&mut self, argv: &[String], env: &EnvMap, cwd: &Path, opis: &str, czas: i64) -> Result<Wynik, E>;
    /// `_usun_drzewo`: usuwa drzewo plików (także tylko do odczytu).
    fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E>;
    /// `_web_gotowy`: znacznik frontu i index.html dla tego commitu.
    fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, E>;
    /// `dist_jarva`: kopia frontu z łatkami Jarva.
    fn dist_jarva(
        &mut self,
        u: &Uklad,
        dist: &Path,
        brand: Option<&Path>,
        log: &mut dyn FnMut(&str) -> Result<(), E>,
    ) -> Result<PathBuf, E>;
    /// `_ma_konsole`: czy proces ma konsolę (Windows).
    fn ma_konsole(&mut self) -> Result<bool, E>;
    /// `PRZERWA_GIT_S` z modułu.
    fn przerwa_git_s(&mut self) -> Result<f64, E>;
    /// `PRZERWA_PNPM_S` z modułu.
    fn przerwa_pnpm_s(&mut self) -> Result<f64, E>;
    /// `time.sleep(sekundy)` przerywalny: `przerwanie` wołane co najwyżej co 100 ms.
    fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E>;
    /// `WINDOWS` modułu (podmieniane w testach).
    fn windows(&mut self) -> Result<bool, E> {
        Ok(WINDOWS)
    }
    /// `srodowisko.hermes_python(checkout)`.
    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, E>;
    /// `sys.executable`.
    fn python(&mut self) -> Result<String, E>;
    /// `Zamek(sciezka)` z czekaniem.
    fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, E>;
    /// `Zamek(sciezka, czekaj=False)`: `None`, gdy zajęty.
    fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, E>;
}

/// Czy błąd zamka to zajęty zamek (`BlockingIOError` w Pythonie).
pub fn zajety(blad: &Blad) -> bool {
    #[cfg(unix)]
    {
        matches!(blad, Blad::System { zrodlo, .. } if matches!(zrodlo.raw_os_error(), Some(k) if k == libc::EWOULDBLOCK || k == libc::EAGAIN))
    }
    #[cfg(windows)]
    {
        matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Zajety,
                ..
            }
        )
    }
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// `Path(p).with_name(nazwa)` z pathlib.
fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if nazwa_path(&p).is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst_sciezki(&p))),
        ));
    }
    if nazwa_pusta(nazwa) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid name {}", system::repr_napisu(nazwa)),
        ));
    }
    Ok(system::pathlib(rodzic_pathlib(&p).join(nazwa).as_os_str()))
}

fn nazwa_pusta(nazwa: &str) -> bool {
    nazwa.is_empty() || nazwa.contains('/') || (WINDOWS && nazwa.contains('\\'))
}

/// `str(Path(p))` z pathlib.
pub fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

/// `p / element` z pathlib.
fn dolacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

/// `str(p)[:n]` (znaki Unicode).
fn wycinek(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn lstrip_py(s: &str) -> &str {
    s.trim_start_matches(system::py_isspace)
}

fn rstrip_py(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

/// `str.splitlines()`: dzieli po `\n`, `\r\n`, `\r`, `\v`, `\f`, `\x1c`..`\x1e`, `\x85`, `\u2028`, `\u2029`.
fn podziel_linie(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let granica = match z {
            '\n' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}' => true,
            '\r' => {
                if let Some(&(_, '\n')) = iter.peek() {
                    iter.next();
                }
                true
            }
            _ => false,
        };
        if granica {
            wynik.push(&s[start..i]);
            start = i + z.len_utf8();
            if z == '\r' && s[start..].starts_with('\n') {
                start += 1;
            }
        }
    }
    if start < s.len() {
        wynik.push(&s[start..]);
    }
    wynik
}

/// `repr(x)` dla wartości z `json.loads`.
fn repr_wartosci(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => system::repr_napisu(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, x)| format!("{}: {}", system::repr_napisu(k), repr_wartosci(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `str(x or "")` dla wartości z `json.loads`.
fn wartosc_str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

/// `str(x)` dla wartości środowiska (napisy bez zmian, inne jak w Pythonie).
fn wartosc_tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

/// `json.dumps` dla napisu (z `ensure_ascii`).
fn napis_json(s: &str, ensure_ascii: bool) -> String {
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
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z if ensure_ascii && !z.is_ascii() => {
                let k = z as u32;
                if k <= 0xffff {
                    wynik.push_str(&format!("\\u{k:04x}"));
                } else {
                    let k = k - 0x10000;
                    wynik.push_str(&format!("\\u{:04x}\\u{:04x}", 0xd800 + (k >> 10), 0xdc00 + (k & 0x3ff)));
                }
            }
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

/// `json.dumps(v, ensure_ascii=..., indent=2)` z kolejnością kluczy jak w `dict`.
fn dumps_json(v: &Value, poziom: usize, ensure_ascii: bool) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s, ensure_ascii),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_json(x, poziom + 1, ensure_ascii)))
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
                .map(|(k, x)| {
                    format!(
                        "{wciecie}{}: {}",
                        napis_json(k, ensure_ascii),
                        dumps_json(x, poziom + 1, ensure_ascii)
                    )
                })
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

fn hex_bajtow(b: &[u8]) -> String {
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(b.len() * 2);
    for &x in b {
        wynik.push(char::from(ZNAKI[(x >> 4) as usize]));
        wynik.push(char::from(ZNAKI[(x & 0x0f) as usize]));
    }
    wynik
}

fn sha256_dane(dane: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(dane);
    let w = h.finalize();
    let mut wynik = [0u8; 32];
    wynik.copy_from_slice(&w);
    wynik
}

fn sha256_hex(dane: &[u8]) -> String {
    hex_bajtow(&sha256_dane(dane))
}

fn blad_hermes(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Hermes, tekst)
}

/// Polecenie CLI Hermesa z gotowego Pythona środowiska: `python -P -m hermes_cli.main ...`.
pub fn argv_hermesa_z_python(python: &Path, argumenty: &[String]) -> Vec<String> {
    let mut wynik = vec![
        tekst_sciezki(python),
        "-P".to_owned(),
        "-m".to_owned(),
        "hermes_cli.main".to_owned(),
    ];
    wynik.extend(argumenty.iter().cloned());
    wynik
}

/// Polecenie CLI Hermesa: python venvu checkoutu + `-P -m hermes_cli.main` + argumenty (H13).
pub fn argv_hermesa(checkout: &Path, argumenty: &[String]) -> Vec<String> {
    argv_hermesa_z_python(&srodowisko::hermes_python(checkout), argumenty)
}

/// `<program>/hermes/<commit[:12]>`: wersje obok siebie, `jarvo update` robi nowy katalog (H16, c4).
pub fn katalog_checkoutu(u: &Uklad, commit: &str) -> PathBuf {
    dolacz(&dolacz(&u.program, "hermes"), &wycinek(commit, 12))
}

/// 8 znaków sha256 Pythona (ścieżka jak w `_ta_sama`) i reszty konfiguracji środowiska.
pub fn skrot_srodowiska(python: &str, reszta: &[String]) -> Result<String, Blad> {
    let pelna = system::abspath(OsStr::new(python)).map_err(Blad::bez_sciezki)?;
    let norm = system::normcase(pelna.as_os_str());
    let mut czesci = vec![norm.to_string_lossy().into_owned()];
    czesci.extend(reszta.iter().cloned());
    let tekst = czesci.join("\0");
    Ok(sha256_hex(tekst.as_bytes())[..8].to_owned())
}

/// Hasło albo token w adresie (https://ktoś:token@…, https://token@…) nie trafia do logu.
pub fn bez_sekretow(tekst: &str) -> String {
    URL_Z_HASLEM.replace_all(tekst, "${1}***@").into_owned()
}

/// Ustawia zmienną; na Windows usuwa najpierw tę samą nazwę inną wielkością liter.
pub fn ustaw(env: &mut EnvMap, klucz: &str, wartosc: &str) {
    if WINDOWS {
        let duzy = klucz.to_uppercase();
        let do_usuniecia: Vec<String> = env.keys().filter(|k| k.to_uppercase() == duzy).cloned().collect();
        for k in do_usuniecia {
            env.remove(&k);
        }
    }
    env.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
}

/// `_bez`: otoczenie bez zmiennych o podanych przedrostkach (z wyjątkiem `zostaw`), bez wielkości liter.
pub fn bez(env: &EnvMap, przedrostki: &[&str], zostaw: &[&str]) -> EnvMap {
    let zostaw_duze: HashSet<String> = zostaw.iter().map(|z| z.to_uppercase()).collect();
    let mut wynik = Map::new();
    for (k, v) in env {
        let duze = k.to_uppercase();
        if !przedrostki.iter().any(|p| duze.starts_with(p)) || zostaw_duze.contains(&duze) {
            wynik.insert(k.clone(), v.clone());
        }
    }
    wynik
}

/// Same katalogi bezwzględne (bez cudzysłowów z PATH Windows): pusty wpis, `.` albo `bin` to bieżący katalog.
pub fn jawne(katalogi: &[String]) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    for k in katalogi {
        let k = system::py_strip(k);
        let k = k.trim_matches('"');
        if !k.is_empty() && system::isabs(OsStr::new(k)) && !wynik.iter().any(|x| x.as_str() == k) {
            wynik.push(k.to_owned());
        }
    }
    wynik
}

/// `_katalogi_path`: bezwzględne katalogi z PATH otoczenia.
pub fn katalogi_path(env: &EnvMap) -> Vec<String> {
    let path = match env.get("PATH") {
        Some(v) if prawdziwa(v) => wartosc_tekst(v),
        _ => String::new(),
    };
    let sep = if WINDOWS { ';' } else { ':' };
    let czesci: Vec<String> = path.split(sep).map(|s| s.to_owned()).collect();
    jawne(&czesci)
}

/// `_baza`: os.environ bez zmiennych, które przestawiłyby narzędzia na cudzy Python, venv albo Hermesa.
pub fn baza(env: &EnvMap) -> EnvMap {
    let obce: HashSet<String> = srodowisko::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let mut wynik = Map::new();
    for (k, v) in env {
        if !obce.contains(&k.to_uppercase()) {
            wynik.insert(k.clone(), v.clone());
        }
    }
    let sep = if WINDOWS { ';' } else { ':' };
    let klucze_path: Vec<String> = wynik.keys().filter(|k| k.to_uppercase() == "PATH").cloned().collect();
    for k in klucze_path {
        let wartosc = match wynik.get(&k) {
            Some(v) => wartosc_tekst(v),
            None => continue,
        };
        let czesci: Vec<String> = wartosc.split(sep).map(|s| s.to_owned()).collect();
        let nowe = jawne(&czesci).join(&sep.to_string());
        wynik.insert(k, Value::String(nowe));
    }
    if WINDOWS {
        ustaw(&mut wynik, BEZ_CWD, "1");
    }
    wynik
}

/// `_ta_sama`: ta sama ścieżka po `os.path.abspath` i `os.path.normcase`.
pub fn ta_sama(a: &Path, b: &Path) -> Result<bool, Blad> {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return Ok(false);
    }
    let aa = system::abspath(a.as_os_str()).map_err(Blad::bez_sciezki)?;
    let bb = system::abspath(b.as_os_str()).map_err(Blad::bez_sciezki)?;
    Ok(system::normcase(aa.as_os_str()) == system::normcase(bb.as_os_str()))
}

/// `_szukaj`: pełna ścieżka programu `nazwa` z podanych katalogów bezwzględnych albo None, nigdy z bieżącego.
pub fn szukaj(nazwa: &str, katalogi: &[String]) -> Result<Option<String>, Blad> {
    let jawne = jawne(katalogi);
    if jawne.is_empty() || nazwa.is_empty() || !system::dirname(OsStr::new(nazwa)).as_os_str().is_empty() {
        return Ok(None);
    }
    let sep = if WINDOWS { ";" } else { ":" };
    let polaczone = jawne.join(sep);
    let Some(wynik) = system::ktory_bez_biezacego(OsStr::new(nazwa), Some(OsStr::new(&polaczone))) else {
        return Ok(None);
    };
    if !system::isabs(wynik.as_os_str()) {
        return Ok(None);
    }
    let sciezka = PathBuf::from(wynik.as_os_str());
    let rodzic = rodzic_pathlib(&sciezka);
    for k in &jawne {
        if ta_sama(&rodzic, Path::new(k))? {
            return Ok(Some(wynik.to_string_lossy().into_owned()));
        }
    }
    Ok(None)
}

/// `_program`: pełna ścieżka programu: podana ścieżka bezwzględna istniejącego pliku albo goła nazwa szukana
/// tylko w katalogach bezwzględnych z PATH, nigdy w bieżącym katalogu.
pub fn program<E: BladOperacji>(sciezka: Option<&str>, nazwa: &str, env: &EnvMap) -> Result<String, E> {
    if let Some(tekst) = sciezka.filter(|s| !s.is_empty()) {
        if !system::dirname(OsStr::new(tekst)).as_os_str().is_empty() {
            if !system::isabs(OsStr::new(tekst)) {
                return Err(E::from(blad_hermes(format!(
                    "Program {nazwa}: potrzebna pełna ścieżka, a jest względna ({tekst})."
                ))));
            }
            if Path::new(tekst).is_file() {
                return Ok(tekst.to_owned());
            }
        } else {
            let katalogi = katalogi_path(env);
            if let Some(znaleziony) = szukaj(tekst, &katalogi)? {
                return Ok(znaleziony);
            }
        }
    }
    let koncowka = match sciezka {
        Some(s) if !s.is_empty() => format!(" ({s})."),
        _ => ".".to_owned(),
    };
    Err(E::from(blad_hermes(format!(
        "Nie znalazłem programu {nazwa}{koncowka}"
    ))))
}

/// `_teraz`: bieżący czas lokalny w formacie ISO (sekundy).
pub fn teraz() -> String {
    #[cfg(unix)]
    {
        // SAFETY: time(null) zwraca bieżący czas.
        let czas = unsafe { libc::time(std::ptr::null_mut()) };
        // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
        let ok = unsafe { !libc::localtime_r(&czas, &mut tm).is_null() };
        if !ok {
            return String::new();
        }
        let mut bufor = [0u8; 64];
        let format = CString::new("%Y-%m-%dT%H:%M:%S%z").unwrap();
        // SAFETY: bufor i format są poprawne, strftime pisze do bufora.
        let n = unsafe { libc::strftime(bufor.as_mut_ptr().cast(), bufor.len(), format.as_ptr(), &tm) };
        if n == 0 {
            return String::new();
        }
        let tekst = String::from_utf8_lossy(&bufor[..n]).into_owned();
        if tekst.len() >= 5 {
            let b = tekst.as_bytes();
            let znak = b[tekst.len() - 5];
            if (znak == b'+' || znak == b'-') && b[tekst.len() - 4..].iter().all(u8::is_ascii_digit) {
                return format!("{}:{}", &tekst[..tekst.len() - 2], &tekst[tekst.len() - 2..]);
            }
        }
        tekst
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        use windows_sys::Win32::System::SystemServices::TIME_ZONE_ID_DAYLIGHT;
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: GetLocalTime wypełnia podaną strukturę.
        unsafe { GetLocalTime(&mut st) };
        // SAFETY: zerowa struktura strefy czasowej jest poprawna przed wypełnieniem.
        let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: GetTimeZoneInformation wypełnia podaną strukturę.
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        let mut bias = tz.Bias;
        if id == TIME_ZONE_ID_DAYLIGHT {
            bias += tz.DaylightBias;
        }
        let offset = -bias;
        let znak = if offset >= 0 { '+' } else { '-' };
        let abs = offset.abs();
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
            st.wYear,
            st.wMonth,
            st.wDay,
            st.wHour,
            st.wMinute,
            st.wSecond,
            znak,
            abs / 60,
            abs % 60
        )
    }
    #[cfg(not(any(unix, windows)))]
    {
        String::new()
    }
}

/// `_ma_konsole`: czy ten proces ma konsolę (Windows).
pub fn ma_konsole() -> bool {
    #[cfg(windows)]
    {
        // SAFETY: GetConsoleWindow nie przyjmuje argumentów i zwraca uchwyt okna albo NULL.
        unsafe { !windows_sys::Win32::System::Console::GetConsoleWindow().is_null() }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Argumenty uruchomienia procesu: na Windows creationflags, na POSIX nowa grupa procesów.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uruchomienie {
    Windows(u32),
    Posix { start_new_session: bool },
}

/// `_uruchomienie` na podstawie wyniku `_ma_konsole`.
pub fn uruchomienie(ma_konsole: bool) -> Uruchomienie {
    if WINDOWS {
        Uruchomienie::Windows(if ma_konsole { 0 } else { 0x0800_0000 })
    } else {
        Uruchomienie::Posix {
            start_new_session: true,
        }
    }
}

fn przygotuj_command(argv: &[String], cwd: &Path, env: &EnvMap, ma_konsole: bool) -> Command {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(cwd).env_clear().stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, wartosc_tekst(v));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(if ma_konsole { 0 } else { 0x0800_0000 });
    }
    let _ = ma_konsole;
    cmd
}

fn kod_wyjscia(status: &std::process::ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

/// Odczyt strumienia linia po linii z uniwersalnymi końcami linii.
fn czytaj_linie(mut strumien: impl Read, nadawca: mpsc::Sender<String>) {
    let mut bufor = [0u8; 8192];
    let mut linia: Vec<u8> = Vec::new();
    let mut ostatni_cr = false;
    loop {
        let n = match strumien.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &b in &bufor[..n] {
            if b == b'\n' {
                if ostatni_cr {
                    ostatni_cr = false;
                    continue;
                }
                let _ = nadawca.send(String::from_utf8_lossy(&linia).into_owned());
                linia.clear();
            } else if b == b'\r' {
                let _ = nadawca.send(String::from_utf8_lossy(&linia).into_owned());
                linia.clear();
                ostatni_cr = true;
            } else {
                ostatni_cr = false;
                linia.push(b);
            }
        }
    }
    if !linia.is_empty() {
        let _ = nadawca.send(String::from_utf8_lossy(&linia).into_owned());
    }
}

fn czekaj_na_dziecko<E: BladOperacji>(
    child: &mut Child,
    limit: Option<Duration>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    sen: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<Option<i32>, E> {
    let koniec = limit.map(|d| Instant::now() + d);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(kod_wyjscia(&status))),
            Ok(None) => {}
            Err(e) => return Err(E::from(Blad::bez_sciezki(e))),
        }
        if let Some(k) = koniec
            && Instant::now() >= k
        {
            return Ok(None);
        }
        przerwanie()?;
        sen(0.02)?;
    }
}

fn zakoncz_grupe(pid: u32) {
    #[cfg(unix)]
    {
        let pid = pid as libc::pid_t;
        // SAFETY: pid to grupa procesów dziecka (process_group(0)); killpg wysyła sygnał do grupy.
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        let koniec = Instant::now() + Duration::from_millis(500);
        while Instant::now() < koniec {
            // SAFETY: sygnał 0 sprawdza tylko, czy grupa procesów jeszcze istnieje.
            if unsafe { libc::killpg(pid, 0) } != 0 {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: jak wyżej.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot")
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let taskkill = PathBuf::from(root).join("System32").join("taskkill.exe");
        let mut cmd = Command::new(taskkill);
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        if let Ok(mut proc) = cmd.spawn() {
            let koniec = Instant::now() + Duration::from_secs(60);
            while Instant::now() < koniec {
                if proc.try_wait().ok().flatten().is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let _ = proc.kill();
            let _ = proc.wait();
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
    }
}

fn zakoncz_dziecko(child: &mut Child) {
    let pid = child.id();
    if child.try_wait().ok().flatten().is_some() {
        zakoncz_grupe(pid);
        return;
    }
    #[cfg(unix)]
    {
        let pid = pid as libc::pid_t;
        // SAFETY: pid to grupa procesów dziecka (process_group(0)); killpg wysyła sygnał do grupy.
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        let koniec = Instant::now() + Duration::from_secs(5);
        while Instant::now() < koniec {
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: jak wyżej.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
        let _ = child.kill();
        let koniec = Instant::now() + Duration::from_secs(15);
        while Instant::now() < koniec {
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot")
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let taskkill = PathBuf::from(root).join("System32").join("taskkill.exe");
        let mut cmd = Command::new(taskkill);
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        if let Ok(mut proc) = cmd.spawn() {
            let koniec = Instant::now() + Duration::from_secs(60);
            while Instant::now() < koniec {
                if proc.try_wait().ok().flatten().is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let _ = proc.kill();
            let _ = proc.wait();
        }
        let _ = child.kill();
        let koniec = Instant::now() + Duration::from_secs(15);
        while Instant::now() < koniec {
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct Czytnik {
    dane: Arc<Mutex<Vec<u8>>>,
    watek: Option<JoinHandle<()>>,
}

impl Czytnik {
    fn nowy<R: Read + Send + 'static>(strumien: Option<R>) -> Self {
        let dane = Arc::new(Mutex::new(Vec::new()));
        let cel = Arc::clone(&dane);
        let watek = thread::spawn(move || {
            let Some(mut strumien) = strumien else {
                return;
            };
            let mut bufor = [0u8; 8192];
            loop {
                match strumien.read(&mut bufor) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut dane = cel.lock().unwrap_or_else(|e| e.into_inner());
                        dane.extend_from_slice(&bufor[..n]);
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        Czytnik {
            dane,
            watek: Some(watek),
        }
    }

    fn gotowy(&self) -> bool {
        self.watek.as_ref().is_none_or(|w| w.is_finished())
    }

    fn dolacz_jesli_gotowy(&mut self) {
        if self.gotowy()
            && let Some(watek) = self.watek.take()
        {
            let _ = watek.join();
        }
    }

    fn dane(&self) -> Vec<u8> {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn dolacz_gotowe(watki: &mut [&mut Option<JoinHandle<()>>]) -> bool {
    let mut wszystkie = true;
    for w in watki.iter_mut() {
        let slot = &mut **w;
        let gotowy = slot.as_ref().is_some_and(|h| h.is_finished());
        if gotowy && let Some(h) = slot.take() {
            let _ = h.join();
        } else if slot.is_some() {
            wszystkie = false;
        }
    }
    wszystkie
}

fn czekaj_na_watki<E: BladOperacji>(
    watki: &mut [&mut Option<JoinHandle<()>>],
    koniec: Instant,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    sen: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<bool, E> {
    loop {
        if dolacz_gotowe(watki) {
            return Ok(true);
        }
        if Instant::now() >= koniec {
            return Ok(false);
        }
        przerwanie()?;
        sen(KROK_WATKOW.as_secs_f64())?;
    }
}

fn czekaj_na_czytniki<E: BladOperacji>(
    czytniki: &mut [&mut Czytnik],
    koniec: Instant,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    sen: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<bool, E> {
    loop {
        let mut wszystkie = true;
        for czytnik in czytniki.iter_mut() {
            czytnik.dolacz_jesli_gotowy();
            if !czytnik.gotowy() {
                wszystkie = false;
            }
        }
        if wszystkie {
            return Ok(true);
        }
        if Instant::now() >= koniec {
            return Ok(false);
        }
        przerwanie()?;
        let przed = Instant::now();
        sen(KROK_WATKOW.as_secs_f64())?;
        if przed.elapsed() < Duration::from_millis(1) {
            thread::sleep(KROK_WATKOW);
        }
    }
}

fn blad_spawnu<E: BladOperacji>(e: io::Error, argv0: &str, opis: Option<&str>) -> E {
    let nazwa = nazwa_path(Path::new(argv0));
    let tekst = Blad::systemu(e, Path::new(argv0)).to_string();
    let wiadomosc = match opis {
        Some(opis) => format!("{opis}: nie uruchomię {nazwa}: {tekst}"),
        None => format!("Nie uruchomię {nazwa}: {tekst}"),
    };
    E::from(blad_hermes(wiadomosc))
}

/// `_strumien` z predykatem `przemilcz` (closure): uruchamia program, wyjście stdout i stderr przekazuje do logu
/// linia po linii, paski postępu co 5 s. Zwraca kod wyjścia i ostatnie 40 linii.
pub fn strumien_z_predykatem<E: BladOperacji>(
    argv: &[String],
    cwd: &Path,
    env: &EnvMap,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przemilcz: Option<PrzemilczFn<'_, E>>,
    ma_konsole: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(i32, Vec<String>), E> {
    let mut cmd = przygotuj_command(argv, cwd, env, ma_konsole);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Err(blad_spawnu(e, &argv[0], None)),
    };
    let pid = child.id();
    let (nadawca, odbiorca) = mpsc::channel::<String>();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let nadawca1 = nadawca.clone();
    let mut h_out = Some(thread::spawn(move || {
        if let Some(s) = stdout {
            czytaj_linie(s, nadawca1);
        }
    }));
    let nadawca2 = nadawca.clone();
    let mut h_err = Some(thread::spawn(move || {
        if let Some(s) = stderr {
            czytaj_linie(s, nadawca2);
        }
    }));
    drop(nadawca);

    let mut ogon: VecDeque<String> = VecDeque::new();
    let mut ostatni_postep: Option<Instant> = None;
    let mut blad: Option<E> = None;
    let mut przemilcz = przemilcz;
    loop {
        match odbiorca.recv_timeout(Duration::from_millis(50)) {
            Ok(surowa) => {
                let bez_ansi = ANSI_WZOR.replace_all(&surowa, "");
                let linia = bez_sekretow(rstrip_py(&bez_ansi));
                if system::py_strip(&linia).is_empty() {
                    continue;
                }
                ogon.push_back(linia.clone());
                if ogon.len() > 40 {
                    ogon.pop_front();
                }
                if let Some(p) = przemilcz.as_mut() {
                    match p(&linia) {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(e) => {
                            blad = Some(e);
                            break;
                        }
                    }
                }
                if POSTEP_WZOR.is_match(&linia) && !linia.contains("100%") {
                    let teraz = Instant::now();
                    if let Some(ostatni) = ostatni_postep
                        && teraz.duration_since(ostatni) < Duration::from_secs(5)
                    {
                        continue;
                    }
                    ostatni_postep = Some(teraz);
                }
                if let Err(e) = log(&format!("    {linia}")) {
                    blad = Some(e);
                    break;
                }
                if let Err(e) = przerwanie() {
                    blad = Some(e);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Err(e) = przerwanie() {
                    blad = Some(e);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let mut sen = |s: f64| -> Result<(), E> {
        if s > 0.0 && s.is_finite() {
            thread::sleep(Duration::from_secs_f64(s));
        }
        Ok(())
    };
    if let Some(e) = blad {
        zakoncz_dziecko(&mut child);
        {
            let mut watki = [&mut h_out, &mut h_err];
            let koniec = Instant::now() + CZAS_WATKOW;
            let _ = czekaj_na_watki(&mut watki, koniec, &mut *przerwanie, &mut sen);
        }
        return Err(e);
    }
    let kod = match czekaj_na_dziecko(&mut child, None, &mut *przerwanie, &mut sen) {
        Ok(Some(kod)) => kod,
        Ok(None) => 0,
        Err(e) => {
            zakoncz_dziecko(&mut child);
            {
                let mut watki = [&mut h_out, &mut h_err];
                let koniec = Instant::now() + CZAS_WATKOW;
                let _ = czekaj_na_watki(&mut watki, koniec, &mut *przerwanie, &mut sen);
            }
            return Err(e);
        }
    };
    {
        let mut watki = [&mut h_out, &mut h_err];
        match czekaj_na_watki(&mut watki, Instant::now() + CZAS_WATKOW, &mut *przerwanie, &mut sen) {
            Ok(true) => {}
            Ok(false) => {
                zakoncz_grupe(pid);
                let koniec = Instant::now() + CZAS_WATKOW;
                czekaj_na_watki(&mut watki, koniec, &mut *przerwanie, &mut sen)?;
            }
            Err(e) => {
                zakoncz_grupe(pid);
                let koniec = Instant::now() + CZAS_WATKOW;
                let _ = czekaj_na_watki(&mut watki, koniec, &mut *przerwanie, &mut sen);
                return Err(e);
            }
        }
    }
    Ok((kod, ogon.into_iter().collect()))
}

/// `_wywolaj`: krótkie wywołanie z przechwyconym wyjściem i limitem czasu (stdin zamknięty).
pub fn wywolaj<E: BladOperacji>(
    argv: &[String],
    env: &EnvMap,
    cwd: &Path,
    opis: &str,
    czas: i64,
    sterowanie: Sterowanie<'_, E>,
) -> Result<Wynik, E> {
    let Sterowanie {
        ma_konsole,
        przerwanie,
        sen,
    } = sterowanie;
    let mut cmd = przygotuj_command(argv, cwd, env, ma_konsole);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Err(blad_spawnu(e, &argv[0], Some(opis))),
    };
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut out = Czytnik::nowy(stdout);
    let mut err = Czytnik::nowy(stderr);
    let limit = Some(Duration::from_secs(if czas > 0 { czas as u64 } else { 0 }));
    match czekaj_na_dziecko(&mut child, limit, &mut *przerwanie, &mut *sen) {
        Ok(Some(kod)) => {
            {
                let mut czytniki = [&mut out, &mut err];
                match czekaj_na_czytniki(&mut czytniki, Instant::now() + CZAS_WATKOW, &mut *przerwanie, &mut *sen) {
                    Ok(true) => {}
                    Ok(false) => {
                        zakoncz_grupe(pid);
                        let koniec = Instant::now() + CZAS_WATKOW;
                        if let Err(e) = czekaj_na_czytniki(&mut czytniki, koniec, &mut *przerwanie, &mut *sen) {
                            return Err(e);
                        }
                    }
                    Err(e) => {
                        zakoncz_grupe(pid);
                        let koniec = Instant::now() + CZAS_WATKOW;
                        let _ = czekaj_na_czytniki(&mut czytniki, koniec, &mut *przerwanie, &mut *sen);
                        return Err(e);
                    }
                }
            }
            let d_out = out.dane();
            let d_err = err.dane();
            let dekoduj = |d: Vec<u8>| {
                let s = String::from_utf8_lossy(&d);
                przenosne::nowe_linie(&s).into_owned()
            };
            Ok(Wynik {
                returncode: kod,
                stdout: dekoduj(d_out),
                stderr: dekoduj(d_err),
            })
        }
        Ok(None) => {
            zakoncz_dziecko(&mut child);
            {
                let mut czytniki = [&mut out, &mut err];
                let koniec = Instant::now() + CZAS_WATKOW;
                let _ = czekaj_na_czytniki(&mut czytniki, koniec, &mut *przerwanie, &mut *sen);
            }
            Err(E::from(blad_hermes(format!("{opis}: brak odpowiedzi po {czas} s."))))
        }
        Err(e) => {
            zakoncz_dziecko(&mut child);
            {
                let mut czytniki = [&mut out, &mut err];
                let koniec = Instant::now() + CZAS_WATKOW;
                let _ = czekaj_na_czytniki(&mut czytniki, koniec, &mut *przerwanie, &mut *sen);
            }
            Err(e)
        }
    }
}

/// `_koncowka`: ostatnie `linie` niepustych linii bez sekretów, każda z wcięciem 4 spacji.
pub fn koncowka(teksty: &[&str], linie: usize) -> String {
    let mut wszystkie: Vec<String> = Vec::new();
    for t in teksty {
        if t.is_empty() {
            continue;
        }
        for x in podziel_linie(t) {
            if !system::py_strip(x).is_empty() {
                wszystkie.push(bez_sekretow(x));
            }
        }
    }
    let start = if linie == 0 {
        0
    } else {
        wszystkie.len().saturating_sub(linie)
    };
    wszystkie[start..]
        .iter()
        .map(|x| format!("    {x}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn koncowka_ogon(ogon: &[String]) -> String {
    let refs: Vec<&str> = ogon.iter().map(String::as_str).collect();
    koncowka(&refs, 8)
}

fn ustaw_zapisywalne(p: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(p)?;
    let mut perms = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(windows)]
    {
        perms.set_readonly(false);
    }
    fs::set_permissions(p, perms)
}

fn usun_sciezke(p: &Path, katalog: bool) -> Result<(), Blad> {
    let pierwsza = if katalog { fs::remove_dir(p) } else { fs::remove_file(p) };
    match pierwsza {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = ustaw_zapisywalne(p);
            let druga = if katalog { fs::remove_dir(p) } else { fs::remove_file(p) };
            druga.map_err(|e| Blad::systemu(e, p))
        }
    }
}

fn usun_katalog<E: BladOperacji>(katalog: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    przerwanie()?;
    let wpisy = match fs::read_dir(katalog) {
        Ok(w) => w,
        Err(_) => {
            let _ = ustaw_zapisywalne(katalog);
            fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?
        }
    };
    let mut lista = Vec::new();
    for w in wpisy {
        przerwanie()?;
        let w = w.map_err(|e| Blad::systemu(e, katalog))?;
        lista.push(w.path());
    }
    for sciezka in lista {
        przerwanie()?;
        let meta = match fs::symlink_metadata(&sciezka) {
            Ok(m) => m,
            Err(_) => {
                let _ = ustaw_zapisywalne(&sciezka);
                fs::symlink_metadata(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?
            }
        };
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&sciezka) {
            if przenosne::usun_dowiazanie(&sciezka).is_err() {
                let _ = ustaw_zapisywalne(&sciezka);
                przenosne::usun_dowiazanie(&sciezka)?;
            }
        } else if meta.is_dir() {
            usun_katalog(&sciezka, &mut *przerwanie)?;
            usun_sciezke(&sciezka, true)?;
        } else {
            usun_sciezke(&sciezka, false)?;
        }
    }
    Ok(())
}

/// `_usun_drzewo`: rmtree, który radzi sobie z plikami tylko do odczytu; nie wchodzi w dowiązania.
pub fn usun_drzewo<E: BladOperacji>(p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    przerwanie()?;
    let p = system::pathlib(p.as_os_str());
    let meta = fs::symlink_metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
    if meta.file_type().is_symlink() {
        return Err(E::from(Blad::bez_sciezki(io::Error::other(
            "Cannot call rmtree on a symbolic link",
        ))));
    }
    if !meta.is_dir() {
        return fs::read_dir(&p).map(|_| ()).map_err(|e| E::from(Blad::systemu(e, &p)));
    }
    usun_katalog(&p, &mut *przerwanie)?;
    usun_sciezke(&p, true)?;
    przerwanie()?;
    Ok(())
}

/// `_przenies`: zmiana nazwy katalogu; na Windows ponawia przy chwilowej odmowie dostępu.
pub fn przenies<E: BladOperacji>(
    z: &Path,
    na: &Path,
    proby: i64,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    let z = system::pathlib(z.as_os_str());
    let na = system::pathlib(na.as_os_str());
    let nazwa_na = nazwa_path(&na);
    for i in 0..proby {
        match fs::rename(&z, &na) {
            Ok(()) => return Ok(()),
            Err(e) if system::odmowa_dostepu(&e) => {
                if !WINDOWS || i == proby - 1 {
                    let tekst = Blad::systemu2(e, &z, &na).to_string();
                    return Err(E::from(blad_hermes(format!(
                        "Nie mogę zmienić nazwy {} na {nazwa_na}: {tekst}. Zamknij programy, które mogą trzymać pliki w tym katalogu, i uruchom instalację jeszcze raz.",
                        tekst_sciezki(&z)
                    ))));
                }
                let koniec = Instant::now() + Duration::from_millis(250);
                loop {
                    przerwanie()?;
                    let teraz = Instant::now();
                    if teraz >= koniec {
                        break;
                    }
                    thread::sleep((koniec - teraz).min(Duration::from_millis(100)));
                }
            }
            Err(e) => return Err(E::from(Blad::systemu2(e, &z, &na))),
        }
    }
    Ok(())
}

/// `_wyklucz`: znaczniki Jarva w `.git/info/exclude` (git status checkoutu zostaje czysty).
pub fn wyklucz(checkout: &Path, nazwy: &[&str]) -> Result<(), Blad> {
    let checkout = system::pathlib(checkout.as_os_str());
    let git = dolacz(&checkout, ".git");
    if !git.is_dir() {
        return Ok(());
    }
    let plik = dolacz(&dolacz(&git, "info"), "exclude");
    let tresc = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let linie = podziel_linie(&tresc);
    let mut brak = Vec::new();
    for n in nazwy {
        let b = format!("/{n}");
        if !linie.contains(&b.as_str()) {
            brak.push(b);
        }
    }
    if !brak.is_empty() {
        let mut nowa = tresc;
        if !nowa.is_empty() && !nowa.ends_with('\n') {
            nowa.push('\n');
        }
        for b in brak {
            nowa.push_str(&b);
            nowa.push('\n');
        }
        przenosne::zapisz_atomowo(&plik, nowa.as_bytes(), None, 20)?;
    }
    Ok(())
}

/// `_env_git`: bez GIT_* z otoczenia i bez okien z pytaniem o hasło.
pub fn env_git(sufit: &Path, env: &EnvMap) -> EnvMap {
    let mut wynik = bez(&baza(env), &["GIT_"], &[]);
    wynik.remove("SSH_ASKPASS");
    ustaw(&mut wynik, "GIT_TERMINAL_PROMPT", "0");
    ustaw(&mut wynik, "GCM_INTERACTIVE", "never");
    ustaw(&mut wynik, "GIT_CEILING_DIRECTORIES", &tekst_sciezki(sufit));
    wynik
}

/// `_head`: commit HEAD checkoutu z gita albo None.
pub fn head<E: BladOperacji>(
    git: &str,
    katalog: &Path,
    env: &EnvMap,
    op: &mut dyn Operacje<E>,
) -> Result<Option<String>, E> {
    let katalog = system::pathlib(katalog.as_os_str());
    if !dolacz(&katalog, ".git").exists() {
        return Ok(None);
    }
    let mut argv = vec![git.to_owned()];
    argv.extend(GIT_C.iter().map(|s| (*s).to_owned()));
    argv.push("rev-parse".to_owned());
    argv.push("HEAD".to_owned());
    let w = op.wywolaj(&argv, env, &katalog, "git rev-parse", CZAS_CLI)?;
    if w.returncode == 0 {
        Ok(Some(system::py_strip(&w.stdout).to_lowercase()))
    } else {
        Ok(None)
    }
}

/// `_odchudz`: commit w `.hermes_build_sha`, potem bez ODCHUDZANIE (plik commitu najpierw).
pub fn odchudz<E: BladOperacji>(
    katalog: &Path,
    commit: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let katalog = system::pathlib(katalog.as_os_str());
    let plik = dolacz(&katalog, srodowisko::PLIK_COMMITU_HERMESA);
    przenosne::zapisz_atomowo(&plik, format!("{commit}\n").as_bytes(), None, 20)?;
    for nazwa in ODCHUDZANIE {
        przerwanie()?;
        let p = dolacz(&katalog, nazwa);
        if p.exists() {
            op.usun_drzewo(&p, &mut *przerwanie)?;
        }
    }
    Ok(())
}

/// Polecenie gita do sieci (`_git_z_sieci`).
#[derive(Debug)]
pub struct PolecenieGita<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a EnvMap,
    pub co: &'a str,
}

/// `_git_z_sieci`: polecenie gita, które idzie do sieci; przerwane przez sieć (SIEC_GIT) dostaje kolejną próbę.
pub fn git_z_sieci<E: BladOperacji>(
    polecenie: PolecenieGita<'_>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przed_proba: Option<PrzedProbaFn<'_, E>>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(i32, Vec<String>), E> {
    let PolecenieGita { argv, cwd, env, co } = polecenie;
    let mut przed_proba = przed_proba;
    for proba in 1..=PROBY_GIT {
        let (kod, ogon) = op.strumien(argv, cwd, env, log, None)?;
        if kod == 0 || proba == PROBY_GIT || !ogon.iter().any(|x| SIEC_GIT.is_match(x)) {
            return Ok((kod, ogon));
        }
        let przerwa = op.przerwa_git_s()?;
        let czekaj = przerwa * proba as f64;
        log(&format!(
            "Hermes: {co} przerwany przez sieć, próba {} z {PROBY_GIT} za {czekaj:.0} s…",
            proba + 1
        ))?;
        op.spij(czekaj, &mut *przerwanie)?;
        if let Some(cb) = przed_proba.as_mut() {
            cb(op, &mut *przerwanie)?;
        }
    }
    unreachable!()
}

/// `_checkout`: checkout przypiętego commitu w `<docelowy>.new` i podmiana nazwy po kontroli HEAD.
pub fn checkout<E: BladOperacji>(
    repo: &str,
    commit: &str,
    docelowy: &Path,
    git: &str,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let docelowy = system::pathlib(docelowy.as_os_str());
    let env = env_git(&rodzic_pathlib(&docelowy), &op.env_procesu()?);
    if docelowy.exists() {
        let mut head = head(git, &docelowy, &env, op)?;
        if head.as_deref().is_none_or(str::is_empty) {
            head = srodowisko::commit_hermesa(&docelowy)?;
        }
        let Some(head) = head else {
            return Err(E::from(blad_hermes(format!(
                "{} istnieje, ale nie jest checkoutem gita. Usuń ten katalog i uruchom instalację jeszcze raz.",
                tekst_sciezki(&docelowy)
            ))));
        };
        if head != commit {
            return Err(E::from(blad_hermes(format!(
                "{} ma commit {}, a przypięty jest {}. Usuń ten katalog i uruchom instalację jeszcze raz (nie poprawiam cudzych zmian w kodzie Hermesa).",
                tekst_sciezki(&docelowy),
                wycinek(&head, 12),
                wycinek(commit, 12)
            ))));
        }
        wyklucz(&docelowy, &[ZNACZNIK, ZNACZNIK_WEB])?;
        return Ok(());
    }
    let nowy = z_nazwa(&docelowy, &format!("{}.new", nazwa_path(&docelowy)))?;
    if nowy.exists()
        && let Err(e) = op.usun_drzewo(&nowy, &mut *przerwanie)
    {
        let Some(tekst) = e.oserror() else {
            return Err(e);
        };
        return Err(E::from(blad_hermes(format!(
            "Nie mogę usunąć {} (resztki przerwanej instalacji): {tekst}. Zamknij programy, które mogą trzymać pliki w tym katalogu, i uruchom instalację jeszcze raz.",
            tekst_sciezki(&nowy)
        ))));
    }
    let rodzic_nowego = rodzic_pathlib(&nowy);
    fs::create_dir_all(&rodzic_nowego).map_err(|e| Blad::systemu(e, &rodzic_nowego))?;
    log(&format!(
        "Hermes: pobieram kod z {} (git clone bez blobów historii)…",
        bez_sekretow(repo)
    ))?;
    let mut argv = vec![git.to_owned()];
    argv.extend(GIT_C.iter().map(|s| (*s).to_owned()));
    argv.extend(
        [
            "clone",
            "--filter=blob:none",
            "--no-checkout",
            "--progress",
            "-c",
            "core.longpaths=true",
            "-c",
            "core.autocrlf=false",
            repo,
        ]
        .iter()
        .map(|s| (*s).to_owned()),
    );
    argv.push(tekst_sciezki(&nowy));
    let mut przed = |op: &mut dyn Operacje<E>, przerwanie: &mut dyn FnMut() -> Result<(), E>| -> Result<(), E> {
        if nowy.exists() {
            op.usun_drzewo(&nowy, przerwanie)?;
        }
        Ok(())
    };
    let (kod, ogon) = git_z_sieci(
        PolecenieGita {
            argv: &argv,
            cwd: &rodzic_nowego,
            env: &env,
            co: "git clone",
        },
        log,
        Some(&mut przed),
        &mut *przerwanie,
        op,
    )?;
    if kod != 0 {
        return Err(E::from(blad_hermes(format!(
            "git clone {} nie przeszedł (kod {kod}):\n{}",
            bez_sekretow(repo),
            koncowka_ogon(&ogon)
        ))));
    }
    let mut argv_cat = vec![git.to_owned()];
    argv_cat.extend(GIT_C.iter().map(|s| (*s).to_owned()));
    argv_cat.extend(["cat-file", "-t", commit].iter().map(|s| (*s).to_owned()));
    let w = op.wywolaj(&argv_cat, &env, &nowy, "git cat-file", CZAS_CLI)?;
    if w.returncode != 0 || system::py_strip(&w.stdout) != "commit" {
        log(&format!(
            "Hermes: commitu {} nie ma w gałęziach repo, pobieram go wprost…",
            wycinek(commit, 12)
        ))?;
        let mut argv_fetch = vec![git.to_owned()];
        argv_fetch.extend(GIT_C.iter().map(|s| (*s).to_owned()));
        argv_fetch.extend(
            ["fetch", "--filter=blob:none", "origin", commit]
                .iter()
                .map(|s| (*s).to_owned()),
        );
        let (kod, ogon) = git_z_sieci(
            PolecenieGita {
                argv: &argv_fetch,
                cwd: &nowy,
                env: &env,
                co: "git fetch",
            },
            log,
            None,
            &mut *przerwanie,
            op,
        )?;
        if kod != 0 {
            return Err(E::from(blad_hermes(format!(
                "Commitu {} nie ma w {} (git fetch: kod {kod}):\n{}",
                wycinek(commit, 12),
                bez_sekretow(repo),
                koncowka_ogon(&ogon)
            ))));
        }
    }
    log(&format!(
        "Hermes: checkout {} (git dociąga pliki tego commitu, bez paska postępu)…",
        wycinek(commit, 12)
    ))?;
    let mut argv_checkout = vec![git.to_owned()];
    argv_checkout.extend(GIT_C.iter().map(|s| (*s).to_owned()));
    argv_checkout.extend(["checkout", commit].iter().map(|s| (*s).to_owned()));
    let (kod, ogon) = git_z_sieci(
        PolecenieGita {
            argv: &argv_checkout,
            cwd: &nowy,
            env: &env,
            co: "git checkout",
        },
        log,
        None,
        &mut *przerwanie,
        op,
    )?;
    if kod != 0 {
        return Err(E::from(blad_hermes(format!(
            "git checkout {} nie przeszedł (kod {kod}):\n{}",
            wycinek(commit, 12),
            koncowka_ogon(&ogon)
        ))));
    }
    let head = head(git, &nowy, &env, op)?;
    if head.as_deref() != Some(commit) {
        let opis = match head {
            Some(h) if !h.is_empty() => h,
            _ => "nic".to_owned(),
        };
        return Err(E::from(blad_hermes(format!(
            "Po checkoucie HEAD to {opis}, a przypięty jest {commit}: nie instaluję kodu innego niż przypięty."
        ))));
    }
    odchudz(&nowy, commit, &mut *przerwanie, op)?;
    przenies::<E>(&nowy, &docelowy, 40, &mut *przerwanie)?;
    Ok(())
}

/// `dom_pm`: katalog stanu pm dla checkoutu: jego rodzic (`<program>/hermes`).
pub fn dom_pm(checkout: &Path) -> PathBuf {
    rodzic_pathlib(&system::pathlib(checkout.as_os_str()))
}

/// `sklep_pm`: sklep narzędzi pm, wspólny dla wersji Hermesa.
pub fn sklep_pm(u: &Uklad) -> PathBuf {
    dolacz(&u.program, "hermes-store")
}

/// `_env_pm`: otoczenie pm bez zmiennych właściciela; HERMES_HOME to dom pm.
pub fn env_pm(checkout: &Path, env: &EnvMap) -> EnvMap {
    let mut wynik = bez(&baza(env), &["UV_", "HERMES_", "NPM_", "PNPM_", "PYTHON"], &UV_ZOSTAJE);
    ustaw(&mut wynik, "HERMES_HOME", &tekst_sciezki(&dom_pm(checkout)));
    ustaw(&mut wynik, "PYTHONUTF8", "1");
    ustaw(&mut wynik, "PYTHONIOENCODING", "utf-8");
    wynik
}

/// Katalogi zamków pnpm w %LOCALAPPDATA%, których przed naszym wywołaniem nie było.
pub fn zamki_pnpm_nowe(env: &EnvMap, windows: bool) -> Vec<PathBuf> {
    if !windows {
        return Vec::new();
    }
    let baza = system::pathlib(Path::new(&zmienna(env, "LOCALAPPDATA")).as_os_str());
    if !baza.is_dir() {
        return Vec::new();
    }
    let mut nowe = Vec::new();
    for nazwa in ZAMKI_PNPM {
        let k = dolacz(&baza, nazwa);
        if !k.exists() {
            nowe.push(k);
        }
    }
    nowe
}

/// Usuwa katalogi zamków pnpm, które mają same pliki `.lock`; resztę i błędy (np. trzymany zamek) zostawia.
pub fn zamki_pnpm_usun<E: BladOperacji>(
    nowe: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    for k in nowe {
        przerwanie()?;
        let k = system::pathlib(k.as_os_str());
        if !k.is_dir() {
            continue;
        }
        let wpisy = match fs::read_dir(&k) {
            Ok(w) => w,
            Err(_) => continue,
        };
        let mut tylko_lock = true;
        for w in wpisy {
            przerwanie()?;
            let Ok(w) = w else {
                tylko_lock = false;
                break;
            };
            let p = w.path();
            let ok = match fs::metadata(&p) {
                Ok(m) => m.is_file() && p.extension() == Some(OsStr::new("lock")),
                Err(_) => false,
            };
            if !ok {
                tylko_lock = false;
                break;
            }
        }
        if tylko_lock {
            match usun_drzewo(&k, &mut *przerwanie) {
                Ok(()) => {}
                Err(e) if e.oserror().is_some() => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

/// `_pm`: krok menedżera Hermesa (pm.cli) z sumami z locków.
// 8 argumentów: sygnatura `_pm` z Pythona plus `przerwanie` do sprzątania zamków pnpm.
#[allow(clippy::too_many_arguments)]
pub fn pm<E: BladOperacji>(
    python: &str,
    argumenty: &[String],
    opis: &str,
    checkout: &Path,
    env: &EnvMap,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let mut argv = vec![python.to_owned(), "-m".to_owned(), "pm.cli".to_owned()];
    argv.extend(argumenty.iter().cloned());
    let nowe = if op.windows()? {
        zamki_pnpm_nowe(&op.env_procesu()?, true)
    } else {
        Vec::new()
    };
    let wynik = op.strumien(&argv, checkout, env, log, None);
    let sprzatanie = zamki_pnpm_usun(&nowe, &mut *przerwanie);
    let (kod, ogon) = match wynik {
        Ok(w) => {
            sprzatanie?;
            w
        }
        Err(e) => return Err(e),
    };
    if kod != 0 {
        return Err(E::from(blad_hermes(format!(
            "Hermes: `{opis}` nie przeszedł (kod {kod}). Menedżer Hermesa sprawdza sumy z pm/lock.json i uv.lock i niczego nie instaluje w zastępstwie. Ostatnie linie:\n{}",
            koncowka_ogon(&ogon)
        ))));
    }
    Ok(())
}

/// `_pieczec`: `install-stamp.json` skryptem Hermesa (wersja, commit, aktualizacje external, sklep pm).
pub fn pieczec<E: BladOperacji>(
    checkout: &Path,
    commit: &str,
    wersja: &str,
    python: &str,
    sklep: &Path,
    env: &EnvMap,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    if !PIECZEC_WZOR.is_match(wersja) {
        return Err(E::from(blad_hermes(format!(
            "Pin Hermesa: wersja ma postać X.Y.Z (jest {}); trafia do install-stamp.json.",
            system::repr_napisu(wersja)
        ))));
    }
    let checkout = system::pathlib(checkout.as_os_str());
    let argv = vec![
        python.to_owned(),
        "-I".to_owned(),
        tekst_sciezki(&dolacz(&dolacz(&checkout, "scripts"), "write_install_stamp.py")),
        "--output".to_owned(),
        tekst_sciezki(&dolacz(&checkout, PIECZEC)),
        "--commit".to_owned(),
        commit.to_owned(),
        "--base-version".to_owned(),
        wersja.to_owned(),
        "--distance".to_owned(),
        "0".to_owned(),
        "--source".to_owned(),
        "jarvo".to_owned(),
        "--update-mechanism".to_owned(),
        "external".to_owned(),
        "--runtime-dir".to_owned(),
        tekst_sciezki(sklep),
    ];
    let w = op.wywolaj(&argv, env, &checkout, "pieczęć instalacji Hermesa", CZAS_CLI)?;
    if w.returncode != 0 || !dolacz(&checkout, PIECZEC).is_file() {
        return Err(E::from(blad_hermes(format!(
            "Hermes: pieczęć instalacji ({PIECZEC}) nie powstała (kod {}):\n{}",
            w.returncode,
            koncowka(&[&w.stdout, &w.stderr], 8)
        ))));
    }
    Ok(())
}

fn ostatnia_linia(tekst: &str) -> String {
    let s = system::py_strip(tekst);
    podziel_linie(s).last().map(|x| (*x).to_owned()).unwrap_or_default()
}

fn pobierz_or_pusty(v: &Value, klucz: &str) -> Result<Value, Blad> {
    if !prawdziwa(v) {
        return Ok(Value::Object(Map::new()));
    }
    let wybrany = match v {
        Value::Object(mapa) => mapa.get(klucz).cloned().unwrap_or(Value::Null),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", crate::manifest::typ_pythona(inne)),
            ));
        }
    };
    if prawdziwa(&wybrany) {
        Ok(wybrany)
    } else {
        Ok(Value::Object(Map::new()))
    }
}

/// `_srodowisko_pm`: katalog środowiska (venv), które pm zbudował dla checkoutu, z jego zapisu stanu.
pub fn srodowisko_pm<E: BladOperacji>(
    checkout: &Path,
    python: &str,
    env: &EnvMap,
    op: &mut dyn Operacje<E>,
) -> Result<PathBuf, E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let argv = vec![python.to_owned(), "-c".to_owned(), STAN_PM.to_owned()];
    let w = op.wywolaj(&argv, env, &checkout, "stan pm", CZAS_CLI)?;
    let stan = system::pathlib(Path::new(&ostatnia_linia(&w.stdout)).as_os_str());
    let fakty = srodowisko::wczytaj_json(&dolacz(&stan, "facts.json"));
    let pakiety = pobierz_or_pusty(&fakty, "packages")?;
    let venv_obj = pobierz_or_pusty(&pakiety, "venv")?;
    let venv_val = match &venv_obj {
        Value::Object(mapa) => mapa.get("environment").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    if w.returncode != 0 || !prawdziwa(&venv_val) {
        return Err(E::from(blad_hermes(format!(
            "Hermes: pm skończył bez błędu, ale w {} nie ma środowiska:\n{}",
            tekst_sciezki(&dolacz(&stan, "facts.json")),
            koncowka(&[&w.stdout, &w.stderr], 8)
        ))));
    }
    let venv_tekst = wartosc_tekst(&venv_val);
    Ok(system::pathlib(Path::new(&venv_tekst).as_os_str()))
}

/// `_dopisz_sciezke`: plik .pth w środowisku: checkout pierwszy w sys.path.
pub fn dopisz_sciezke<E: BladOperacji>(
    checkout: &Path,
    venv_python: &Path,
    env: &EnvMap,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let argv = vec![
        tekst_sciezki(venv_python),
        "-I".to_owned(),
        "-c".to_owned(),
        "import sysconfig; print(sysconfig.get_paths()['purelib'])".to_owned(),
    ];
    let w = op.wywolaj(&argv, env, &checkout, "katalog paczek środowiska Hermesa", CZAS_CLI)?;
    let paczki = system::pathlib(Path::new(&ostatnia_linia(&w.stdout)).as_os_str());
    if w.returncode != 0 || !paczki.is_dir() {
        return Err(E::from(blad_hermes(format!(
            "Hermes: nie znalazłem katalogu paczek środowiska ({}):\n{}",
            tekst_sciezki(venv_python),
            koncowka(&[&w.stdout, &w.stderr], 8)
        ))));
    }
    let tresc = format!(
        "import sys; sys.path.insert(0, {})\n",
        system::repr_napisu(&tekst_sciezki(&checkout))
    );
    przenosne::zapisz_atomowo(&dolacz(&paczki, PLIK_PTH), tresc.as_bytes(), None, 20)?;
    Ok(())
}

/// Argumenty kroków pm (`zaleznosci`).
pub struct Zaleznosci<'a, E: BladOperacji> {
    pub u: &'a Uklad,
    pub docelowy: &'a Path,
    pub commit: &'a str,
    pub wersja: &'a str,
    pub dodatki: &'a [String],
    pub python: &'a str,
    pub przerwanie: PrzerwanieFn<'a, E>,
    pub log: LogFn<'a, E>,
    pub op: &'a mut dyn Operacje<E>,
}

impl<E: BladOperacji> std::fmt::Debug for Zaleznosci<'_, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Zaleznosci")
            .field("commit", &self.commit)
            .field("wersja", &self.wersja)
            .field("python", &self.python)
            .finish_non_exhaustive()
    }
}

/// `_zaleznosci`: kroki pm z docstringu modułu; zwraca katalog środowiska (do znacznika).
pub fn zaleznosci<E: BladOperacji>(z: Zaleznosci<'_, E>) -> Result<PathBuf, E> {
    let Zaleznosci {
        u,
        docelowy,
        commit,
        wersja,
        dodatki,
        python,
        przerwanie,
        log,
        op,
    } = z;
    let docelowy = system::pathlib(docelowy.as_os_str());
    let env = env_pm(&docelowy, &op.env_procesu()?);
    pieczec(&docelowy, commit, wersja, python, &sklep_pm(u), &env, op)?;
    log("Hermes: narzędzia i zależności menedżerem Hermesa (pm install; sumy z pm/lock.json i uv.lock)…")?;
    let mut argumenty = vec!["install".to_owned()];
    for n in BEZ_NARZEDZI_PM {
        argumenty.push("--without".to_owned());
        argumenty.push(n.to_owned());
    }
    pm(
        python,
        &argumenty,
        "pm install",
        &docelowy,
        &env,
        log,
        &mut *przerwanie,
        op,
    )?;
    let reszta: Vec<&String> = dodatki.iter().filter(|d| d.as_str() != "all").collect();
    if !reszta.is_empty() {
        let lista = reszta.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
        log(&format!("Hermes: dodatki ({lista})…"))?;
        let mut argumenty = vec!["install".to_owned()];
        for d in &reszta {
            argumenty.push("--extra".to_owned());
            argumenty.push((*d).clone());
        }
        match pm(
            python,
            &argumenty,
            "pm install --extra",
            &docelowy,
            &env,
            log,
            &mut *przerwanie,
            op,
        ) {
            Ok(()) => {}
            Err(e) => {
                let hermes_tekst = e.hermes();
                let Some(tekst) = hermes_tekst else {
                    return Err(e);
                };
                let brak: HashSet<String> = match BEZ_WSPARCIA.captures(&tekst) {
                    Some(m) => m
                        .get(1)
                        .map(|g| {
                            g.as_str()
                                .split(',')
                                .map(|x| x.trim_matches(|c| c == ' ' || c == '\'' || c == '"').to_owned())
                                .collect()
                        })
                        .unwrap_or_default(),
                    None => HashSet::new(),
                };
                let wspierane: Vec<&String> = reszta.iter().copied().filter(|d| !brak.contains(d.as_str())).collect();
                if brak.is_empty() || wspierane.len() == reszta.len() {
                    return Err(e);
                }
                let zbior: HashSet<&str> = reszta.iter().map(|s| s.as_str()).collect();
                let mut pominiete: Vec<&str> = brak
                    .iter()
                    .filter(|b| zbior.contains(b.as_str()))
                    .map(|s| s.as_str())
                    .collect();
                pominiete.sort();
                log(&format!(
                    "Hermes: dodatki bez paczek na ten system pominięte ({})",
                    pominiete.join(", ")
                ))?;
                if !wspierane.is_empty() {
                    let mut argumenty = vec!["install".to_owned()];
                    for d in &wspierane {
                        argumenty.push("--extra".to_owned());
                        argumenty.push((*d).clone());
                    }
                    pm(
                        python,
                        &argumenty,
                        "pm install --extra",
                        &docelowy,
                        &env,
                        log,
                        &mut *przerwanie,
                        op,
                    )?;
                }
            }
        }
    }
    let venv = srodowisko_pm(&docelowy, python, &env, op)?;
    let venv_python = if WINDOWS {
        dolacz(&dolacz(&venv, "Scripts"), "python.exe")
    } else {
        dolacz(&dolacz(&venv, "bin"), "python")
    };
    if !venv_python.is_file() {
        return Err(E::from(blad_hermes(format!(
            "pm skończył bez błędu, ale nie ma {}.",
            tekst_sciezki(&venv_python)
        ))));
    }
    dopisz_sciezke(&docelowy, &venv_python, &env, op)?;
    usun_zbedne_srodowiska(&docelowy, &venv, log, &mut *przerwanie, op)?;
    Ok(venv)
}

/// `_bajty`: rozmiar plików drzewa bez wchodzenia w dowiązania i punkty połączenia.
pub fn bajty<E: BladOperacji>(katalog: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<u64, E> {
    let mut razem: u64 = 0;
    let mut stos: Vec<PathBuf> = vec![system::pathlib(katalog.as_os_str())];
    while let Some(kat) = stos.pop() {
        przerwanie()?;
        let wpisy = match fs::read_dir(&kat) {
            Ok(w) => w,
            Err(_) => continue,
        };
        for w in wpisy {
            przerwanie()?;
            let Ok(w) = w else {
                continue;
            };
            let p = w.path();
            let meta = match fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&p) {
                continue;
            }
            if meta.is_dir() {
                stos.push(p);
            } else {
                razem += meta.len();
            }
        }
    }
    Ok(razem)
}

/// `_usun_zbedne_srodowiska`: środowiska pm tego checkoutu, których nikt nie użyje.
pub fn usun_zbedne_srodowiska<E: BladOperacji>(
    checkout: &Path,
    venv: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let venv = system::pathlib(venv.as_os_str());
    let znacznik = srodowisko::wczytaj_json(&dolacz(&checkout, ZNACZNIK));
    let stare = znacznik.get("srodowisko");
    let mut zostaja: HashSet<OsString> = HashSet::new();
    if let Ok(r) = system::realpath(rodzic_pathlib(&venv).as_os_str()) {
        zostaja.insert(system::normcase(r.as_os_str()));
    }
    if let Some(Value::String(s)) = stare
        && !s.is_empty()
    {
        let p = system::pathlib(Path::new(s).as_os_str());
        if let Ok(r) = system::realpath(rodzic_pathlib(&p).as_os_str()) {
            zostaja.insert(system::normcase(r.as_os_str()));
        }
    }
    let katalog = rodzic_pathlib(&rodzic_pathlib(&venv));
    let wpisy = match fs::read_dir(&katalog) {
        Ok(w) => w,
        Err(_) => return Ok(()),
    };
    let mut katalogi = Vec::new();
    for w in wpisy {
        przerwanie()?;
        let Ok(w) = w else {
            continue;
        };
        let p = w.path();
        let meta = match fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if p.is_dir() {
            katalogi.push(p);
        }
    }
    for k in katalogi {
        przerwanie()?;
        let Ok(r) = system::realpath(k.as_os_str()) else {
            continue;
        };
        if zostaja.contains(&system::normcase(r.as_os_str())) {
            continue;
        }
        let mb = bajty(&k, &mut *przerwanie)? as f64 / 1e6;
        match op.usun_drzewo(&k, &mut *przerwanie) {
            Ok(()) => {
                log(&format!(
                    "Hermes: usunięte zbędne środowisko pm {} ({mb:.0} MB)",
                    nazwa_path(&k)
                ))?;
            }
            Err(e) => {
                let Some(tekst) = e.oserror() else {
                    return Err(e);
                };
                log(&format!(
                    "Hermes: {} zostaje do następnej instalacji ({tekst})",
                    tekst_sciezki(&k)
                ))?;
            }
        }
    }
    Ok(())
}

/// `_dowiaz_srodowisko`: `<checkout>/venv` wskazuje środowisko ze znacznika.
pub fn dowiaz_srodowisko<E: BladOperacji>(
    checkout: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let znacznik = srodowisko::wczytaj_json(&dolacz(&checkout, ZNACZNIK));
    let venv = match znacznik.get("srodowisko") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Ok(()),
    };
    let venv_path = system::pathlib(Path::new(&venv).as_os_str());
    let link = dolacz(&checkout, "venv");
    let wynik: io::Result<()> = (|| {
        match fs::symlink_metadata(&link) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let cel = fs::read_link(&link)?;
                let cel = system::pathlib(cel.as_os_str());
                if system::normcase(cel.as_os_str()) == system::normcase(venv_path.as_os_str()) {
                    return Ok(());
                }
                #[cfg(unix)]
                fs::remove_file(&link)?;
                #[cfg(windows)]
                fs::remove_dir(&link)?;
            }
            Ok(_) => {
                if link.exists() {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&venv_path, &link)?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&venv_path, &link)?;
        Ok(())
    })();
    if let Err(e) = wynik {
        let tekst = Blad::systemu(e, &link).to_string();
        log(&format!(
            "Hermes: bez dowiązania {} ({tekst}); rutyny ze skryptem mogą nie znaleźć Pythona środowiska",
            tekst_sciezki(&link)
        ))?;
    }
    Ok(())
}

/// `_gotowy`: znacznik z tym commitem i dodatkami oraz Python środowiska na miejscu.
pub fn gotowy<E: BladOperacji>(
    checkout: &Path,
    commit: &str,
    dodatki: &[String],
    op: &mut dyn Operacje<E>,
) -> Result<bool, E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let z = srodowisko::wczytaj_json(&dolacz(&checkout, ZNACZNIK));
    let commit_ok = matches!(z.get("commit"), Some(Value::String(s)) if s == commit);
    let dodatki_ok = {
        let z_dod = match z.get("dodatki") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => Value::Array(Vec::new()),
        };
        let mut z_lista: Vec<String> = match z_dod {
            Value::Array(lista) => {
                let mut wynik = Vec::with_capacity(lista.len());
                for d in lista {
                    match d {
                        Value::String(s) => wynik.push(s),
                        _ => return Ok(false),
                    }
                }
                wynik
            }
            _ => return Ok(false),
        };
        z_lista.sort();
        let mut d_lista = dodatki.to_vec();
        d_lista.sort();
        z_lista == d_lista
    };
    let srodowisko_ok = z.get("srodowisko").is_some_and(prawdziwa);
    let python = op.hermes_python(&checkout)?;
    Ok(commit_ok && dodatki_ok && srodowisko_ok && python.is_file())
}

fn url_z_logowaniem(repo: &str) -> bool {
    let reszta = repo.strip_prefix("https://").unwrap_or(repo);
    let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
    let netloc = &reszta[..koniec];
    if let Some(i) = netloc.find('[')
        && !netloc[i..].contains(']')
    {
        return true;
    }
    if let Some(i) = netloc.find(']')
        && !netloc[..i].contains('[')
    {
        return true;
    }
    netloc.contains('@')
}

/// `_pin`: sprawdza pin Hermesa (commit, repo https bez loginu, dodatki) i zwraca (commit, repo, dodatki, tag).
pub fn pin(pin: &Map<String, Value>) -> Result<(String, String, Vec<String>, String), Blad> {
    let commit = wartosc_str_or_empty(pin.get("commit")).to_lowercase();
    let repo = wartosc_str_or_empty(pin.get("repo"));
    let dodatki_val = match pin.get("dodatki") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    if !SHA_WZOR.is_match(&commit) {
        return Err(blad_hermes(format!(
            "Pin Hermesa: commit musi być pełnym SHA (40 znaków), jest {}.",
            system::repr_napisu(&wycinek(&commit, 44))
        )));
    }
    if !repo.starts_with("https://") {
        return Err(blad_hermes(format!(
            "Pin Hermesa: repo tylko przez https (jest {}).",
            system::repr_napisu(&wycinek(&bez_sekretow(&repo), 60))
        )));
    }
    if url_z_logowaniem(&repo) {
        return Err(blad_hermes(format!(
            "Pin Hermesa: adres repo bez loginu i tokenu (jest {}); dostęp do prywatnej kopii idzie przez magazyn kluczy.",
            system::repr_napisu(&wycinek(&bez_sekretow(&repo), 60))
        )));
    }
    let dodatki: Vec<String> = match &dodatki_val {
        Value::Array(lista) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for d in lista {
                match d {
                    Value::String(s) if DODATEK_WZOR.is_match(s) => wynik.push(s.clone()),
                    _ => {
                        return Err(blad_hermes(format!(
                            "Pin Hermesa: dodatki to lista nazw extras z pyproject.toml (jest {}).",
                            repr_wartosci(&dodatki_val)
                        )));
                    }
                }
            }
            wynik
        }
        _ => {
            return Err(blad_hermes(format!(
                "Pin Hermesa: dodatki to lista nazw extras z pyproject.toml (jest {}).",
                repr_wartosci(&dodatki_val)
            )));
        }
    };
    let tag = match pin.get("tag") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => wycinek(&commit, 12),
    };
    Ok((commit, repo, dodatki, tag))
}

/// `zainstaluj`: checkout przypiętego commitu Hermesa i środowisko z jego menedżera (pm).
pub fn zainstaluj<E: BladOperacji>(
    u: &Uklad,
    pin_dane: &Map<String, Value>,
    git_arg: Option<&str>,
    python_arg: Option<&str>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<PathBuf, E> {
    let (commit, repo, dodatki, tag) = pin(pin_dane)?;
    let python = program::<E>(python_arg, "python", &op.env_procesu()?)?;
    let docelowy = katalog_checkoutu(u, &commit);
    if gotowy(&docelowy, &commit, &dodatki, op)? {
        dowiaz_srodowisko(&docelowy, log)?;
        log(&format!(
            "Hermes {tag} ({}): już zainstalowany w {}",
            wycinek(&commit, 12),
            tekst_sciezki(&docelowy)
        ))?;
        return Ok(docelowy);
    }
    let git = program::<E>(git_arg, "git", &op.env_procesu()?)?;
    {
        let _blokada = op.zajmij(&dolacz(&u.stan, "hermes.lock"))?;
        if gotowy(&docelowy, &commit, &dodatki, op)? {
            return Ok(docelowy);
        }
        checkout(&repo, &commit, &docelowy, &git, log, &mut *przerwanie, op)?;
        let wersja = wartosc_str_or_empty(pin_dane.get("wersja"));
        let venv = zaleznosci(Zaleznosci {
            u,
            docelowy: &docelowy,
            commit: &commit,
            wersja: &wersja,
            dodatki: &dodatki,
            python: &python,
            przerwanie: &mut *przerwanie,
            log: &mut *log,
            op: &mut *op,
        })?;
        let mut mapa = Map::new();
        mapa.insert("commit".to_owned(), Value::String(commit.clone()));
        mapa.insert("tag".to_owned(), pin_dane.get("tag").cloned().unwrap_or(Value::Null));
        mapa.insert(
            "wersja".to_owned(),
            pin_dane.get("wersja").cloned().unwrap_or(Value::Null),
        );
        mapa.insert("repo".to_owned(), Value::String(bez_sekretow(&repo)));
        mapa.insert(
            "dodatki".to_owned(),
            Value::Array(dodatki.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert("python".to_owned(), Value::String(python.clone()));
        mapa.insert("srodowisko".to_owned(), Value::String(tekst_sciezki(&venv)));
        mapa.insert("zainstalowano".to_owned(), Value::String(teraz()));
        let tekst = format!("{}\n", dumps_json(&Value::Object(mapa), 2, false));
        przenosne::zapisz_atomowo(&dolacz(&docelowy, ZNACZNIK), tekst.as_bytes(), None, 20)?;
        dowiaz_srodowisko(&docelowy, log)?;
    }
    log(&format!(
        "Hermes {tag} ({}): gotowy w {}",
        wycinek(&commit, 12),
        tekst_sciezki(&docelowy)
    ))?;
    Ok(docelowy)
}

/// `_env_pnpm`: (pnpm, otoczenie) z narzędzi pm tego checkoutu (`pm env`).
pub fn env_pnpm<E: BladOperacji>(u: &Uklad, checkout: &Path, op: &mut dyn Operacje<E>) -> Result<(String, EnvMap), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let python = op.hermes_python(&checkout)?;
    let argv = vec![
        tekst_sciezki(&python),
        "-m".to_owned(),
        "pm.cli".to_owned(),
        "env".to_owned(),
    ];
    let env_pm_ = env_pm(&checkout, &op.env_procesu()?);
    let w = op.wywolaj(&argv, &env_pm_, &checkout, "pm env", CZAS_CLI)?;
    let zmienne: Option<Map<String, Value>> = if w.returncode == 0 {
        match serde_json::from_str::<Value>(&w.stdout) {
            Ok(Value::Object(mapa)) => Some(mapa),
            _ => None,
        }
    } else {
        None
    };
    let zmienne = match zmienne {
        Some(m) if m.get("PATH").is_some_and(Value::is_string) => m,
        _ => {
            return Err(E::from(blad_hermes(format!(
                "Hermes: `pm env` nie podał narzędzi do budowy frontu:\n{}",
                koncowka(&[&w.stdout, &w.stderr], 8)
            ))));
        }
    };
    let path_pm = match zmienne.get("PATH") {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let mut env = bez(&baza(&op.env_procesu()?), &["NPM_", "PNPM_"], &[]);
    let klucze_node: Vec<String> = env.keys().filter(|k| k.to_uppercase() == "NODE_ENV").cloned().collect();
    for k in klucze_node {
        env.remove(&k);
    }
    let stara = env
        .iter()
        .find(|(k, _)| k.to_uppercase() == "PATH")
        .map(|(_, v)| wartosc_tekst(v))
        .unwrap_or_default();
    for (klucz, wartosc) in &zmienne {
        if let Value::String(s) = wartosc
            && klucz.to_uppercase() != "PATH"
        {
            ustaw(&mut env, klucz, s);
        }
    }
    let sep = if WINDOWS { ';' } else { ':' };
    let mut nowy_path = format!("{path_pm}{sep}{stara}");
    while nowy_path.ends_with(sep) {
        nowy_path.pop();
    }
    ustaw(&mut env, "PATH", &nowy_path);
    for (klucz, katalog) in [
        ("XDG_DATA_HOME", "dane"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "stan"),
    ] {
        ustaw(
            &mut env,
            klucz,
            &tekst_sciezki(&dolacz(&dolacz(&u.cache, "pnpm"), katalog)),
        );
    }
    ustaw(&mut env, "NO_COLOR", "1");
    ustaw(&mut env, "CI", "1");
    let katalogi: Vec<String> = path_pm.split(sep).map(|s| s.to_owned()).collect();
    let pnpm = szukaj("pnpm", &katalogi)?.ok_or_else(|| {
        E::from(blad_hermes(format!(
            "Hermes: w narzędziach pm nie ma pnpm (`pm env`: {path_pm})."
        )))
    })?;
    Ok((pnpm, env))
}

/// `_linia_vite`: wiersz z `web_dist/` albo `web_dist\` (lista plików vite).
pub fn linia_vite(linia: &str) -> bool {
    linia.contains("web_dist/") || linia.contains("web_dist\\")
}

/// `_web_gotowy`: front zbudowany dla tego commitu (znacznik i index.html).
pub fn web_gotowy(checkout: &Path, dist: &Path, commit: &str) -> bool {
    let checkout = system::pathlib(checkout.as_os_str());
    let z = srodowisko::wczytaj_json(&dolacz(&checkout, ZNACZNIK_WEB));
    let commit_ok = matches!(z.get("commit"), Some(Value::String(s)) if s == commit);
    commit_ok && dolacz(&system::pathlib(dist.as_os_str()), "index.html").is_file()
}

fn wzgledna_posix(p: &Path, przodek: &Path) -> String {
    let p = system::pathlib(p.as_os_str());
    let przodek = system::pathlib(przodek.as_os_str());
    let rel = p.strip_prefix(&przodek).unwrap_or(&p);
    rel.to_string_lossy().replace('\\', "/")
}

/// `_usun_node_modules`: node_modules po zbudowaniu frontu (korzeń checkoutu i web/).
pub fn usun_node_modules<E: BladOperacji>(
    checkout: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    for katalog in [
        dolacz(&checkout, "node_modules"),
        dolacz(&dolacz(&checkout, "web"), "node_modules"),
    ] {
        przerwanie()?;
        let jest_symlinkiem = fs::symlink_metadata(&katalog)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if !katalog.is_dir() || jest_symlinkiem {
            continue;
        }
        let mb = bajty(&katalog, &mut *przerwanie)? as f64 / 1e6;
        match op.usun_drzewo(&katalog, &mut *przerwanie) {
            Ok(()) => {
                let rel = wzgledna_posix(&katalog, &checkout);
                log(&format!("Hermes: usunięte {rel} ({mb:.0} MB): front jest zbudowany"))?;
            }
            Err(e) => {
                let Some(tekst) = e.oserror() else {
                    return Err(e);
                };
                log(&format!(
                    "Hermes: {} zostaje do następnej instalacji ({tekst})",
                    tekst_sciezki(&katalog)
                ))?;
            }
        }
    }
    Ok(())
}

/// `web_dist`: buduje front dashboardu z `web/` do `hermes_cli/web_dist` i zwraca katalog dla HERMES_WEB_DIST.
pub fn web_dist<E: BladOperacji>(
    u: &Uklad,
    checkout: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    jarva: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
) -> Result<PathBuf, E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let dist = dolacz(&dolacz(&checkout, "hermes_cli"), "web_dist");
    let znacznik = srodowisko::wczytaj_json(&dolacz(&checkout, ZNACZNIK));
    let commit = match znacznik.get("commit") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => {
            return Err(E::from(blad_hermes(format!(
                "{}: brak znacznika instalacji Hermesa ({ZNACZNIK}); najpierw zainstaluj().",
                tekst_sciezki(&checkout)
            ))));
        }
    };
    if op.web_gotowy(&checkout, &dist, &commit)? {
        log(&format!(
            "Hermes: front dashboardu już zbudowany ({})",
            tekst_sciezki(&dist)
        ))?;
        let ma_node =
            dolacz(&checkout, "node_modules").is_dir() || dolacz(&dolacz(&checkout, "web"), "node_modules").is_dir();
        if ma_node {
            match op.sprobuj(&dolacz(&u.stan, "hermes.lock"))? {
                Some(_blokada) => {
                    if op.web_gotowy(&checkout, &dist, &commit)? {
                        usun_node_modules(&checkout, log, &mut *przerwanie, op)?;
                    }
                }
                None => {
                    log(
                        "Hermes: node_modules zostają do następnego przebiegu (drugi instalator właśnie używa checkoutu)",
                    )?;
                }
            }
        }
        return if jarva {
            op.dist_jarva(u, &dist, None, log)
        } else {
            Ok(dist)
        };
    }
    let web = dolacz(&checkout, "web");
    if !dolacz(&web, "package.json").is_file() {
        return Err(E::from(blad_hermes(format!(
            "{}: brak web/package.json, nie ma z czego zbudować frontu.",
            tekst_sciezki(&checkout)
        ))));
    }
    let wynik = (|| -> Result<Option<PathBuf>, E> {
        let _blokada = op.zajmij(&dolacz(&u.stan, "hermes.lock"))?;
        if op.web_gotowy(&checkout, &dist, &commit)? {
            drop(_blokada);
            return Ok(Some(if jarva {
                op.dist_jarva(u, &dist, None, log)?
            } else {
                dist.clone()
            }));
        }
        let znacznik_web = dolacz(&checkout, ZNACZNIK_WEB);
        match fs::remove_file(&znacznik_web) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(E::from(Blad::systemu(e, &znacznik_web))),
        }
        let nowe = if op.windows()? {
            zamki_pnpm_nowe(&op.env_procesu()?, true)
        } else {
            Vec::new()
        };
        let wynik_budowy = (|| -> Result<(), E> {
            let (pnpm, env) = env_pnpm(u, &checkout, op)?;
            log("Hermes: zależności frontu (pnpm install z pnpm-lock.yaml, bez skryptów instalacyjnych)…")?;
            let mut proba = 1;
            let (kod, ogon) = loop {
                let argv = vec![
                    pnpm.clone(),
                    "install".to_owned(),
                    "--frozen-lockfile".to_owned(),
                    "--ignore-scripts".to_owned(),
                    "--filter".to_owned(),
                    "web...".to_owned(),
                    "--store-dir".to_owned(),
                    tekst_sciezki(&dolacz(&dolacz(&u.cache, "pnpm"), "sklep")),
                ];
                let (k, o) = op.strumien(&argv, &checkout, &env, log, None)?;
                if k == 0 || proba == PROBY_PNPM || !o.iter().any(|x| SIEC_PNPM.is_match(x)) {
                    break (k, o);
                }
                let przerwa = op.przerwa_pnpm_s()?;
                let czekaj = przerwa * proba as f64;
                log(&format!(
                    "Hermes: pnpm install przerwany przez sieć, próba {} z {PROBY_PNPM} za {czekaj:.0} s…",
                    proba + 1
                ))?;
                op.spij(czekaj, &mut *przerwanie)?;
                proba += 1;
            };
            if kod != 0 {
                return Err(E::from(blad_hermes(format!(
                    "pnpm install w {} nie przeszedł (kod {kod}):\n{}",
                    tekst_sciezki(&checkout),
                    koncowka_ogon(&ogon)
                ))));
            }
            log("Hermes: budowa frontu (pnpm --filter web build)…")?;
            let argv_build = vec![pnpm, "--filter".to_owned(), "web".to_owned(), "build".to_owned()];
            let (kod, ogon) = op.strumien(&argv_build, &checkout, &env, log, Some(Przemilcz::Vite))?;
            if kod != 0 {
                return Err(E::from(blad_hermes(format!(
                    "pnpm --filter web build w {} nie przeszedł (kod {kod}):\n{}",
                    tekst_sciezki(&checkout),
                    koncowka_ogon(&ogon)
                ))));
            }
            let index = dolacz(&dist, "index.html");
            if !index.is_file() {
                return Err(E::from(blad_hermes(format!(
                    "pnpm --filter web build skończył się bez błędu, ale nie ma {}.",
                    tekst_sciezki(&index)
                ))));
            }
            wyklucz(&checkout, &[ZNACZNIK, ZNACZNIK_WEB])?;
            let mut mapa = Map::new();
            mapa.insert("commit".to_owned(), Value::String(commit.clone()));
            mapa.insert("zbudowano".to_owned(), Value::String(teraz()));
            let tekst = format!("{}\n", dumps_json(&Value::Object(mapa), 2, true));
            przenosne::zapisz_atomowo(&dolacz(&checkout, ZNACZNIK_WEB), tekst.as_bytes(), None, 20)?;
            usun_node_modules(&checkout, log, &mut *przerwanie, op)?;
            Ok(())
        })();
        let sprzatanie = zamki_pnpm_usun(&nowe, &mut *przerwanie);
        match wynik_budowy {
            Ok(()) => sprzatanie?,
            Err(e) => return Err(e),
        }
        drop(_blokada);
        Ok(None)
    })()?;
    if let Some(wynik) = wynik {
        return Ok(wynik);
    }
    log(&format!("Hermes: front dashboardu gotowy ({})", tekst_sciezki(&dist)))?;
    if jarva {
        op.dist_jarva(u, &dist, None, log)
    } else {
        Ok(dist)
    }
}

fn sciezka_brand(brand: &Path, nazwa: &str) -> PathBuf {
    let mut p = system::pathlib(brand.as_os_str());
    for cz in nazwa.split('/') {
        p.push(cz);
    }
    system::pathlib(p.as_os_str())
}

fn zbierz_pliki<E: BladOperacji>(
    katalog: &Path,
    baza: &Path,
    wynik: &mut Vec<(String, PathBuf)>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    przerwanie()?;
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for w in wpisy {
        przerwanie()?;
        let w = w.map_err(|e| Blad::systemu(e, katalog))?;
        let p = w.path();
        let meta = fs::symlink_metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
        if meta.file_type().is_dir() {
            zbierz_pliki(&p, baza, wynik, &mut *przerwanie)?;
        } else if meta.file_type().is_file() || (meta.file_type().is_symlink() && p.is_file()) {
            let rel = p.strip_prefix(baza).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            wynik.push((rel, p));
        }
    }
    Ok(())
}

fn sha256_pliku<E: BladOperacji>(p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<[u8; 32], E> {
    let mut plik = fs::File::open(p).map_err(|e| Blad::systemu(e, p))?;
    let mut h = Sha256::new();
    let mut bufor = [0u8; 64 * 1024];
    loop {
        przerwanie()?;
        let n = match plik.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(E::from(Blad::systemu(e, p))),
        };
        h.update(&bufor[..n]);
    }
    let w = h.finalize();
    let mut wynik = [0u8; 32];
    wynik.copy_from_slice(&w);
    Ok(wynik)
}

/// `_skrot_dista`: sha256 treści dista (ścieżki względne z `/` i skróty plików) i plików brandingu.
pub fn skrot_dista<E: BladOperacji>(
    dist: &Path,
    brand: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<String, E> {
    let dist = system::pathlib(dist.as_os_str());
    let brand = system::pathlib(brand.as_os_str());
    let mut pliki = Vec::new();
    zbierz_pliki(&dist, &dist, &mut pliki, &mut *przerwanie)?;
    pliki.sort_by(|a, b| a.0.cmp(&b.0));
    let mut h = Sha256::new();
    h.update(b"jarvo-dist/1\0");
    for (rel, p) in pliki {
        przerwanie()?;
        let skrot = sha256_pliku(&p, &mut *przerwanie)?;
        h.update(rel.as_bytes());
        h.update(b"\0");
        h.update(skrot);
    }
    for nazwa in PLIKI_BRANDINGU {
        przerwanie()?;
        let p = sciezka_brand(&brand, nazwa);
        h.update(format!("branding/{nazwa}\0").as_bytes());
        if p.is_file() {
            let skrot = sha256_pliku(&p, &mut *przerwanie)?;
            h.update(skrot);
        } else {
            h.update(b"-");
        }
    }
    let w = h.finalize();
    let mut bajty = [0u8; 32];
    bajty.copy_from_slice(&w);
    Ok(hex_bajtow(&bajty))
}

/// `_linia_latki`: wiersze „✓ …” i „· …” łatki zostają w ogonie, ale nie zasypują logu instalacji.
pub fn linia_latki(linia: &str) -> bool {
    let l = lstrip_py(linia);
    l.starts_with("✓") || l.starts_with("·")
}

fn kopiuj_plik<E: BladOperacji>(
    z: &Path,
    c: &Path,
    meta: &fs::Metadata,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    let mut wej = fs::File::open(z).map_err(|e| Blad::systemu(e, z))?;
    let mut wyj = fs::File::create(c).map_err(|e| Blad::systemu(e, c))?;
    let mut bufor = [0u8; 64 * 1024];
    loop {
        przerwanie()?;
        let n = match wej.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(E::from(Blad::systemu(e, z))),
        };
        wyj.write_all(&bufor[..n]).map_err(|e| Blad::systemu(e, c))?;
    }
    drop(wyj);
    let _ = fs::set_permissions(c, meta.permissions());
    Ok(())
}

fn kopiuj_drzewo<E: BladOperacji>(
    zrodlo: &Path,
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    przerwanie()?;
    fs::create_dir(cel).map_err(|e| Blad::systemu(e, cel))?;
    let wpisy = fs::read_dir(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    for w in wpisy {
        przerwanie()?;
        let w = w.map_err(|e| Blad::systemu(e, zrodlo))?;
        let z = w.path();
        let c = cel.join(w.file_name());
        let meta = fs::metadata(&z).map_err(|e| Blad::systemu(e, &z))?;
        if meta.is_dir() {
            kopiuj_drzewo(&z, &c, &mut *przerwanie)?;
        } else {
            kopiuj_plik(&z, &c, &meta, &mut *przerwanie)?;
        }
    }
    if let Ok(meta) = fs::metadata(zrodlo) {
        let _ = fs::set_permissions(cel, meta.permissions());
    }
    Ok(())
}

fn dist_gotowy(docelowy: &Path, opis: &Path, skrot: &str) -> bool {
    if !dolacz(docelowy, "index.html").is_file() {
        return false;
    }
    matches!(
        srodowisko::wczytaj_json(opis).get("skrot"),
        Some(Value::String(s)) if s == skrot
    )
}

/// `dist_jarva`: kopia frontu `dist` z łatkami Jarva w `<program>/web-dist/<skrót>` i jej katalog.
pub fn dist_jarva_core<E: BladOperacji>(
    u: &Uklad,
    dist: &Path,
    brand: Option<&Path>,
    app: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    op: &mut dyn Operacje<E>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
) -> Result<PathBuf, E> {
    let dist = system::pathlib(dist.as_os_str());
    let brand = match brand {
        Some(b) => system::pathlib(b.as_os_str()),
        None => dolacz(&system::pathlib(app.as_os_str()), "branding"),
    };
    let latka = dolacz(&brand, "patch_dashboard.py");
    if !latka.is_file() {
        log(&format!(
            "Hermes: UWAGA: nie ma {}, więc panel dostaje front Hermesa bez brandingu Jarva.",
            tekst_sciezki(&latka)
        ))?;
        return Ok(dist);
    }
    let skrot = skrot_dista(&dist, &brand, &mut *przerwanie)?;
    let katalog = dolacz(&u.program, "web-dist");
    let skrot16 = wycinek(&skrot, 16);
    let docelowy = dolacz(&katalog, &skrot16);
    let opis = dolacz(&katalog, &format!("{skrot16}.json"));
    if dist_gotowy(&docelowy, &opis, &skrot) {
        log(&format!(
            "Hermes: front z łatkami Jarva już jest ({})",
            tekst_sciezki(&docelowy)
        ))?;
        return Ok(docelowy);
    }
    let wynik = (|| -> Result<Option<PathBuf>, E> {
        let _blokada = op.zajmij(&dolacz(&u.stan, "hermes.lock"))?;
        if dist_gotowy(&docelowy, &opis, &skrot) {
            return Ok(Some(docelowy.clone()));
        }
        let nowy = dolacz(&katalog, &format!("{skrot16}.new"));
        for stary in [&nowy, &docelowy] {
            przerwanie()?;
            if stary.exists() {
                op.usun_drzewo(stary, &mut *przerwanie)?;
            }
        }
        fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        kopiuj_drzewo(&dist, &nowy, &mut *przerwanie)?;
        log("Hermes: łatki Jarva we froncie panelu (powłoka /jarvo, marka, polski, bez „Update Hermes”)…")?;
        let python = op.python()?;
        let argv = vec![
            python,
            "-I".to_owned(),
            "-X".to_owned(),
            "utf8".to_owned(),
            tekst_sciezki(&latka),
            tekst_sciezki(&brand),
            "--web".to_owned(),
            tekst_sciezki(&nowy),
            "--natywnie".to_owned(),
        ];
        let env = baza(&op.env_procesu()?);
        let (kod, ogon) = match op.strumien(&argv, &brand, &env, log, Some(Przemilcz::Latki)) {
            Ok(w) => w,
            Err(e) => {
                let Some(tekst) = e.hermes() else {
                    return Err(e);
                };
                (-1, vec![tekst])
            }
        };
        if kod != 0 {
            if let Err(e) = op.usun_drzewo(&nowy, &mut *przerwanie)
                && e.oserror().is_none()
            {
                return Err(e);
            }
            log(&format!(
                "Hermes: UWAGA: łatki Jarva nie pasują do frontu tej wersji Hermesa (kod {kod}). Panel działa z frontem Hermesa bez brandingu, a jego przycisku „Update Hermes” nie używaj (zrywa przypiętą wersję; Jarvo aktualizuje `jarvo update`). Ostatnie linie:\n{}",
                koncowka_ogon(&ogon)
            ))?;
            return Ok(Some(dist.clone()));
        }
        przenies::<E>(&nowy, &docelowy, 40, &mut *przerwanie)?;
        let mut mapa = Map::new();
        mapa.insert("skrot".to_owned(), Value::String(skrot.clone()));
        mapa.insert("zrodlo".to_owned(), Value::String(tekst_sciezki(&dist)));
        mapa.insert("branding".to_owned(), Value::String(tekst_sciezki(&brand)));
        mapa.insert("zbudowano".to_owned(), Value::String(teraz()));
        let tekst = format!("{}\n", dumps_json(&Value::Object(mapa), 2, false));
        przenosne::zapisz_atomowo(&opis, tekst.as_bytes(), None, 20)?;
        Ok(None)
    })()?;
    if let Some(wynik) = wynik {
        return Ok(wynik);
    }
    log(&format!(
        "Hermes: front z łatkami Jarva gotowy ({})",
        tekst_sciezki(&docelowy)
    ))?;
    Ok(docelowy)
}

/// `_env_cli`: środowisko CLI Hermesa bez zmiennych obcych, HERMES_HOME Jarva, UTF-8 i bez bieżącego katalogu.
pub fn env_cli(env: &EnvMap, hermes_home: &str, u: Option<&Uklad>) -> EnvMap {
    let obce: HashSet<String> = srodowisko::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let mut wynik = Map::new();
    for (k, v) in env {
        if !obce.contains(&k.to_uppercase()) {
            wynik.insert(k.clone(), Value::String(wartosc_tekst(v)));
        }
    }
    for (klucz, wartosc) in [("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8")] {
        if !wynik.keys().any(|k| k.to_uppercase() == klucz) {
            wynik.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
        }
    }
    ustaw(&mut wynik, "HERMES_HOME", hermes_home);
    if let Some(u) = u {
        ustaw(
            &mut wynik,
            "HERMES_INSTALL_STATE_DIR",
            &tekst_sciezki(&srodowisko::stan_pm(u)),
        );
    }
    if WINDOWS {
        ustaw(&mut wynik, BEZ_CWD, "1");
    }
    wynik
}

/// `_cytat_bash`: napis w apostrofach basha.
pub fn cytat_bash(tekst: &str) -> String {
    format!("'{}'", tekst.replace('\'', "'\\''"))
}

/// `_dom_windows`: katalogi użytkownika dla programów Windows w terminalu agenta.
pub fn dom_windows(dom: &Path) -> Vec<(String, PathBuf)> {
    let dom = system::pathlib(dom.as_os_str());
    let appdata = dolacz(&dolacz(&dom, "AppData"), "Roaming");
    vec![
        ("USERPROFILE".to_owned(), dom.clone()),
        ("APPDATA".to_owned(), appdata.clone()),
        ("LOCALAPPDATA".to_owned(), dolacz(&dolacz(&dom, "AppData"), "Local")),
        ("XDG_CONFIG_HOME".to_owned(), dolacz(&dom, ".config")),
        ("GH_CONFIG_DIR".to_owned(), dolacz(&appdata, "GitHub CLI")),
        ("CODEX_HOME".to_owned(), dolacz(&dom, ".codex")),
        ("NPM_CONFIG_USERCONFIG".to_owned(), dolacz(&dom, ".npmrc")),
    ]
}

/// `_powloka_windows`: treść pliku terminal.shell_init_files dla Windows (eksporty z _dom_windows).
pub fn powloka_windows(dom: &Path) -> String {
    let mut linie = vec![
        "# Jarvo (docs/NATYWNIE.md, H24 i sekcja d): plik zapisuje jarvo/hermes.py przy każdej instalacji.".to_owned(),
        "# Git Bash czyta go przed migawką środowiska terminala agenta (terminal.shell_init_files), więc".to_owned(),
        "# programy Windows widzą katalog domowy profilu, a nie katalogi właściciela.".to_owned(),
    ];
    for (k, v) in dom_windows(dom) {
        linie.push(format!("export {k}={}", cytat_bash(&tekst_sciezki(&v))));
    }
    format!("{}\n", linie.join("\n"))
}

/// `_przygotuj_powloke`: `<stan>/powloka/<profil>.sh` i katalogi, na które wskazuje; ta sama treść = bez zapisu.
pub fn przygotuj_powloke(u: &Uklad, profil: &str, dom: &Path) -> Result<PathBuf, Blad> {
    let katalogi = dom_windows(dom);
    for nazwa in [
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "CODEX_HOME",
    ] {
        if let Some((_, sciezka)) = katalogi.iter().find(|(k, _)| k.as_str() == nazwa) {
            fs::create_dir_all(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
        }
    }
    let plik = dolacz(&dolacz(&u.stan, "powloka"), &format!("{profil}.sh"));
    let tresc = powloka_windows(dom);
    let jest = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => Some(t),
        Err(Blad::System { .. }) => None,
        Err(e) => return Err(e),
    };
    if jest.as_deref() != Some(tresc.as_str()) {
        przenosne::zapisz_atomowo(&plik, tresc.as_bytes(), None, 20)?;
    }
    Ok(plik)
}

/// Klucz bezpiecznej konfiguracji: (klucz, wartość dla `config set`, wartość oczekiwana, czy wymagany).
#[derive(Debug, Clone)]
pub struct Klawisz {
    pub klucz: String,
    pub tekst: String,
    pub oczekiwana: Value,
    pub wymagany: bool,
}

/// `BEZPIECZNE`: bezpieczne wartości w config.yaml HERMES_HOME Jarva (na Windows dochodzi shell_init_files).
pub fn bezpieczne() -> Vec<Klawisz> {
    vec![
        Klawisz {
            klucz: "security.tirith_enabled".to_owned(),
            tekst: "false".to_owned(),
            oczekiwana: Value::Bool(false),
            wymagany: false,
        },
        Klawisz {
            klucz: "security.allow_lazy_installs".to_owned(),
            tekst: "false".to_owned(),
            oczekiwana: Value::Bool(false),
            wymagany: true,
        },
        Klawisz {
            klucz: "auth.adopt_external_logins".to_owned(),
            tekst: "false".to_owned(),
            oczekiwana: Value::Bool(false),
            wymagany: true,
        },
        Klawisz {
            klucz: "updates.check".to_owned(),
            tekst: "false".to_owned(),
            oczekiwana: Value::Bool(false),
            wymagany: true,
        },
        Klawisz {
            klucz: "terminal.home_mode".to_owned(),
            tekst: "profile".to_owned(),
            oczekiwana: Value::String("profile".to_owned()),
            wymagany: false,
        },
        Klawisz {
            klucz: "terminal.auto_source_bashrc".to_owned(),
            tekst: "false".to_owned(),
            oczekiwana: Value::Bool(false),
            wymagany: !WINDOWS,
        },
    ]
}

/// `_klucze_profilu`: BEZPIECZNE i, na Windows, terminal.shell_init_files z plikiem tego profilu (H24).
pub fn klucze_profilu(u: &Uklad, profil: &str, home: &Path) -> Result<Vec<Klawisz>, Blad> {
    let mut klucze = bezpieczne();
    if WINDOWS {
        let plik = przygotuj_powloke(u, profil, &dolacz(home, "home"))?;
        let plik_s = tekst_sciezki(&plik);
        let tekst = format!("[{}]", napis_json(&plik_s, true));
        klucze.push(Klawisz {
            klucz: "terminal.shell_init_files".to_owned(),
            tekst,
            oczekiwana: Value::Array(vec![Value::String(plik_s)]),
            wymagany: true,
        });
    }
    Ok(klucze)
}

/// `_config_get`: (czy ta wersja zna klucz, wartość z config.yaml albo domyślna) przez `config get --json`.
pub fn config_get<E: BladOperacji>(
    checkout: &Path,
    env: &EnvMap,
    profil: &str,
    klucz: &str,
    op: &mut dyn Operacje<E>,
) -> Result<(bool, Value), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let python = op.hermes_python(&checkout)?;
    let argv = argv_hermesa_z_python(
        &python,
        &[
            "-p".to_owned(),
            profil.to_owned(),
            "config".to_owned(),
            "get".to_owned(),
            klucz.to_owned(),
            "--json".to_owned(),
        ],
    );
    let w = op.wywolaj(&argv, env, &checkout, &format!("hermes config get {klucz}"), CZAS_CLI)?;
    if w.returncode != 0 {
        let polaczony = format!("{}\n{}", w.stderr, w.stdout).to_lowercase();
        if polaczony.contains("config key not set") {
            return Ok((false, Value::Null));
        }
        return Err(E::from(blad_hermes(format!(
            "hermes -p {profil} config get {klucz}: kod {}:\n{}",
            w.returncode,
            koncowka(&[&w.stdout, &w.stderr], 8)
        ))));
    }
    let linie: Vec<&str> = podziel_linie(&w.stdout)
        .into_iter()
        .filter(|x| !system::py_strip(x).is_empty())
        .collect();
    let Some(ostatnia) = linie.last().copied() else {
        return Err(E::from(blad_hermes(format!(
            "hermes config get {klucz} --json: nie rozumiem odpowiedzi:\n{}",
            koncowka(&[&w.stdout], 8)
        ))));
    };
    match serde_json::from_str::<Value>(ostatnia) {
        Ok(v) => Ok((true, v)),
        Err(_) => Err(E::from(blad_hermes(format!(
            "hermes config get {klucz} --json: nie rozumiem odpowiedzi:\n{}",
            koncowka(&[&w.stdout], 8)
        )))),
    }
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    a == b
}

/// `konfiguracja_bezpieczna`: bezpieczne wartości w config.yaml HERMES_HOME Jarva i profili floty.
pub fn konfiguracja_bezpieczna<E: BladOperacji>(
    u: &Uklad,
    checkout: &Path,
    env: &EnvMap,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    profile: &[String],
    op: &mut dyn Operacje<E>,
) -> Result<(), E> {
    let checkout = system::pathlib(checkout.as_os_str());
    let env = env_cli(env, &tekst_sciezki(&u.dane), Some(u));
    fs::create_dir_all(&u.dane).map_err(|e| Blad::systemu(e, &u.dane))?;
    for p in profile {
        if !PROFIL_WZOR.is_match(p) || p == "default" {
            return Err(E::from(blad_hermes(format!(
                "Zła nazwa profilu Hermesa: {}.",
                system::repr_napisu(p)
            ))));
        }
        let katalog = dolacz(&dolacz(&u.dane, "profiles"), p);
        if !katalog.is_dir() {
            return Err(E::from(blad_hermes(format!(
                "Nie ma profilu {p} ({}): najpierw go zainstaluj, potem konfiguracja.",
                tekst_sciezki(&katalog)
            ))));
        }
    }
    let mut wszystkie = vec!["default".to_owned()];
    wszystkie.extend(profile.iter().cloned());
    for profil in &wszystkie {
        let home = if profil == "default" {
            u.dane.clone()
        } else {
            dolacz(&dolacz(&u.dane, "profiles"), profil)
        };
        let gdzie = if profil == "default" {
            String::new()
        } else {
            format!(" (profil {profil})")
        };
        for k in klucze_profilu(u, profil, &home)? {
            let (jest, obecna) = config_get(&checkout, &env, profil, &k.klucz, op)?;
            if !jest {
                if k.wymagany {
                    return Err(E::from(blad_hermes(format!(
                        "Ta wersja Hermesa nie zna klucza {}. Zanim ją przypniesz, sprawdź w jej kodzie, czym go zastąpiono (docs/NATYWNIE.md, I13).",
                        k.klucz
                    ))));
                }
                log(&format!(
                    "Hermes{gdzie}: tej wersji nie dotyczy {} (nie ma takiego klucza), pomijam",
                    k.klucz
                ))?;
                continue;
            }
            if !wartosci_rowne(&obecna, &k.oczekiwana) {
                let python = op.hermes_python(&checkout)?;
                let argv = argv_hermesa_z_python(
                    &python,
                    &[
                        "-p".to_owned(),
                        profil.clone(),
                        "config".to_owned(),
                        "set".to_owned(),
                        k.klucz.clone(),
                        k.tekst.clone(),
                    ],
                );
                let w = op.wywolaj(
                    &argv,
                    &env,
                    &checkout,
                    &format!("hermes config set {}", k.klucz),
                    CZAS_CLI,
                )?;
                if w.returncode != 0 {
                    return Err(E::from(blad_hermes(format!(
                        "hermes -p {profil} config set {} {}: kod {}:\n{}",
                        k.klucz,
                        k.tekst,
                        w.returncode,
                        koncowka(&[&w.stdout, &w.stderr], 8)
                    ))));
                }
                let (_, obecna) = config_get(&checkout, &env, profil, &k.klucz, op)?;
                if !wartosci_rowne(&obecna, &k.oczekiwana) {
                    return Err(E::from(blad_hermes(format!(
                        "{}{gdzie}: po zapisie Hermes podaje {}, a ma być {}.",
                        k.klucz,
                        repr_wartosci(&obecna),
                        repr_wartosci(&k.oczekiwana)
                    ))));
                }
                log(&format!("Hermes{gdzie}: {} = {}", k.klucz, k.tekst))?;
            }
            if k.klucz == "terminal.home_mode" {
                let dom = dolacz(&home, "home");
                fs::create_dir_all(&dom).map_err(|e| Blad::systemu(e, &dom))?;
            }
        }
    }
    Ok(())
}

/// `_zmienna`: wartość zmiennej z env bez względu na wielkość liter albo "".
pub fn zmienna(env: &EnvMap, nazwa: &str) -> String {
    for (k, v) in env {
        if k.to_uppercase() == nazwa && prawdziwa(v) {
            return wartosc_tekst(v);
        }
    }
    String::new()
}

/// `wersja`: wersja Hermesa z `hermes -p default --version`, zawsze w HERMES_HOME Jarva.
pub fn wersja<E: BladOperacji>(
    checkout: &Path,
    env: &EnvMap,
    u: Option<&Uklad>,
    op: &mut dyn Operacje<E>,
) -> Result<String, E> {
    let env = env.clone();
    let dom = if let Some(u) = u {
        tekst_sciezki(&u.dane)
    } else {
        let dom = zmienna(&env, "HERMES_HOME");
        let korzen = zmienna(&env, "JARVO_ROOT");
        if dom.is_empty() || korzen.is_empty() || !ta_sama(Path::new(&dom), &dolacz(Path::new(&korzen), "dane"))? {
            return Err(E::from(blad_hermes(
                "wersja(): HERMES_HOME spoza Jarva (ma być <JARVO_ROOT>/dane); użyj srodowisko.srodowisko(u) albo podaj u=.",
            )));
        }
        dom
    };
    let env_cli = env_cli(&env, &dom, u);
    let checkout = system::pathlib(checkout.as_os_str());
    let python = op.hermes_python(&checkout)?;
    let argv = argv_hermesa_z_python(
        &python,
        &["-p".to_owned(), "default".to_owned(), "--version".to_owned()],
    );
    let w = op.wywolaj(&argv, &env_cli, &checkout, "hermes --version", CZAS_CLI)?;
    let wersja = if w.returncode == 0 {
        WERSJA_WZOR
            .captures(&w.stdout)
            .and_then(|m| m.get(1))
            .map(|m| m.as_str().to_owned())
    } else {
        None
    };
    if w.returncode != 0 || wersja.is_none() {
        return Err(E::from(blad_hermes(format!(
            "hermes --version: kod {}, brak wersji w odpowiedzi:\n{}",
            w.returncode,
            koncowka(&[&w.stdout, &w.stderr], 8)
        ))));
    }
    Ok(wersja.unwrap_or_default())
}

/// Implementacja `Operacje` bez Pythona: prawdziwe procesy, zegar i zamek.
#[derive(Debug)]
pub struct Zwykle {
    pub app: PathBuf,
}

impl Zwykle {
    pub fn nowy(app: PathBuf) -> Self {
        Zwykle { app }
    }
}

impl Operacje<Blad> for Zwykle {
    fn env_procesu(&mut self) -> Result<EnvMap, Blad> {
        let mut mapa = Map::new();
        for (k, v) in std::env::vars_os() {
            mapa.insert(
                k.to_string_lossy().into_owned(),
                Value::String(v.to_string_lossy().into_owned()),
            );
        }
        Ok(mapa)
    }

    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &EnvMap,
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        przemilcz: Option<Przemilcz>,
    ) -> Result<(i32, Vec<String>), Blad> {
        let przem = przemilcz;
        let mut pred = |linia: &str| -> Result<bool, Blad> {
            Ok(match przem {
                Some(Przemilcz::Vite) => linia_vite(linia),
                Some(Przemilcz::Latki) => linia_latki(linia),
                None => false,
            })
        };
        let pred_opt: Option<PrzemilczFn<'_, Blad>> = if przemilcz.is_some() { Some(&mut pred) } else { None };
        let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
        strumien_z_predykatem(argv, cwd, env, log, pred_opt, ma_konsole(), &mut przerwanie)
    }

    fn wywolaj(&mut self, argv: &[String], env: &EnvMap, cwd: &Path, opis: &str, czas: i64) -> Result<Wynik, Blad> {
        let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
        let mut sen = |s: f64| -> Result<(), Blad> {
            if s > 0.0 && s.is_finite() {
                thread::sleep(Duration::from_secs_f64(s));
            }
            Ok(())
        };
        wywolaj(
            argv,
            env,
            cwd,
            opis,
            czas,
            Sterowanie {
                ma_konsole: ma_konsole(),
                przerwanie: &mut przerwanie,
                sen: &mut sen,
            },
        )
    }

    fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
        usun_drzewo(p, przerwanie)
    }

    fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, Blad> {
        Ok(web_gotowy(checkout, dist, commit))
    }

    fn dist_jarva(
        &mut self,
        u: &Uklad,
        dist: &Path,
        brand: Option<&Path>,
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
    ) -> Result<PathBuf, Blad> {
        let mut op = Zwykle { app: self.app.clone() };
        let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
        dist_jarva_core(u, dist, brand, &self.app, &mut przerwanie, &mut op, log)
    }

    fn ma_konsole(&mut self) -> Result<bool, Blad> {
        Ok(ma_konsole())
    }

    fn przerwa_git_s(&mut self) -> Result<f64, Blad> {
        Ok(PRZERWA_GIT_S)
    }

    fn przerwa_pnpm_s(&mut self) -> Result<f64, Blad> {
        Ok(PRZERWA_PNPM_S)
    }

    fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
        if sekundy <= 0.0 || !sekundy.is_finite() {
            return Ok(());
        }
        let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
        loop {
            przerwanie()?;
            let teraz = Instant::now();
            if teraz >= koniec {
                return Ok(());
            }
            thread::sleep((koniec - teraz).min(Duration::from_millis(100)));
        }
    }

    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, Blad> {
        Ok(srodowisko::hermes_python(checkout))
    }

    fn python(&mut self) -> Result<String, Blad> {
        Ok(std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default())
    }

    fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, Blad> {
        Zamek::new(sciezka, true).zajmij(&mut || Ok(()))
    }

    fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, Blad> {
        match Zamek::new(sciezka, false).zajmij(&mut || Ok(())) {
            Ok(b) => Ok(Some(b)),
            Err(e) if zajety(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::io;
    use std::path::Path;

    use serde_json::json;
    use serde_json::{Map, Value};

    use super::*;
    use crate::otoczenie::slownik;
    use crate::sciezki;
    use crate::testowe::Katalog;

    const COMMIT: &str = "a6a705983d77be85fa50121eb5f7768f4f6c321d";

    fn uklad_z(root: &Path) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap()
    }

    fn env_pary(pary: &[(&str, &str)]) -> EnvMap {
        let mut mapa = Map::new();
        for (k, v) in pary {
            mapa.insert((*k).to_owned(), Value::String((*v).to_owned()));
        }
        mapa
    }

    fn pin_dobry() -> Map<String, Value> {
        let mut mapa = Map::new();
        mapa.insert("repo".to_owned(), json!("https://example.invalid/hermes-agent"));
        mapa.insert("tag".to_owned(), json!("v1.0.8"));
        mapa.insert("commit".to_owned(), json!(COMMIT));
        mapa.insert("wersja".to_owned(), json!("1.0.8"));
        mapa.insert("dodatki".to_owned(), json!(["all", "messaging"]));
        mapa
    }

    fn loguj(logi: &mut Vec<String>, linia: &str) -> Result<(), Blad> {
        logi.push(linia.to_owned());
        Ok(())
    }

    fn utworz_program(katalog: &Path, nazwa: &str, tresc: &str) -> PathBuf {
        fs::create_dir_all(katalog).unwrap();
        let plik = if cfg!(windows) {
            katalog.join(format!("{nazwa}.cmd"))
        } else {
            katalog.join(nazwa)
        };
        fs::write(&plik, tresc).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plik, fs::Permissions::from_mode(0o755)).unwrap();
        }
        plik
    }

    fn zamek_nic() -> impl FnMut() -> io::Result<()> {
        || -> io::Result<()> { Ok(()) }
    }

    fn przerwanie_nic() -> impl FnMut() -> Result<(), Blad> {
        || -> Result<(), Blad> { Ok(()) }
    }

    fn przerwanie_po(prog: usize) -> impl FnMut() -> Result<(), Blad> {
        let mut wywolania = 0;
        move || {
            wywolania += 1;
            if wywolania >= prog {
                Err(Blad::komunikat(Rodzaj::System, "przerwano"))
            } else {
                Ok(())
            }
        }
    }

    #[derive(Debug)]
    struct OpProsty {
        env: EnvMap,
        python: String,
        hermes_python: Option<PathBuf>,
        strumien_odp: VecDeque<Result<(i32, Vec<String>), Blad>>,
        wywolaj_odp: VecDeque<Result<Wynik, Blad>>,
        usun_blad: bool,
        web_odp: VecDeque<bool>,
        dist_zwrot: Option<PathBuf>,
        strumien_wolania: Vec<Vec<String>>,
        wywolaj_wolania: Vec<Vec<String>>,
        przerwa_git: f64,
        przerwa_pnpm: f64,
        windows: bool,
    }

    impl OpProsty {
        fn nowy() -> Self {
            OpProsty {
                env: Map::new(),
                python: "python".to_owned(),
                hermes_python: None,
                strumien_odp: VecDeque::new(),
                wywolaj_odp: VecDeque::new(),
                usun_blad: false,
                web_odp: VecDeque::new(),
                dist_zwrot: None,
                strumien_wolania: Vec::new(),
                wywolaj_wolania: Vec::new(),
                przerwa_git: 0.0,
                przerwa_pnpm: 0.0,
                windows: false,
            }
        }
    }

    impl Operacje<Blad> for OpProsty {
        fn env_procesu(&mut self) -> Result<EnvMap, Blad> {
            Ok(self.env.clone())
        }

        fn strumien(
            &mut self,
            argv: &[String],
            _cwd: &Path,
            _env: &EnvMap,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _przemilcz: Option<Przemilcz>,
        ) -> Result<(i32, Vec<String>), Blad> {
            self.strumien_wolania.push(argv.to_vec());
            match self.strumien_odp.pop_front() {
                Some(w) => w,
                None => Ok((0, Vec::new())),
            }
        }

        fn wywolaj(
            &mut self,
            argv: &[String],
            _env: &EnvMap,
            _cwd: &Path,
            _opis: &str,
            _czas: i64,
        ) -> Result<Wynik, Blad> {
            self.wywolaj_wolania.push(argv.to_vec());
            match self.wywolaj_odp.pop_front() {
                Some(w) => w,
                None => Ok(Wynik {
                    returncode: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }),
            }
        }

        fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            if self.usun_blad {
                return Err(Blad::systemu(io::Error::from_raw_os_error(32), p));
            }
            usun_drzewo(p, przerwanie)
        }

        fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, Blad> {
            match self.web_odp.pop_front() {
                Some(w) => Ok(w),
                None => Ok(web_gotowy(checkout, dist, commit)),
            }
        }

        fn dist_jarva(
            &mut self,
            _u: &Uklad,
            dist: &Path,
            _brand: Option<&Path>,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        ) -> Result<PathBuf, Blad> {
            Ok(self.dist_zwrot.clone().unwrap_or_else(|| dist.to_path_buf()))
        }

        fn ma_konsole(&mut self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn windows(&mut self) -> Result<bool, Blad> {
            Ok(self.windows)
        }

        fn przerwa_git_s(&mut self) -> Result<f64, Blad> {
            Ok(self.przerwa_git)
        }

        fn przerwa_pnpm_s(&mut self) -> Result<f64, Blad> {
            Ok(self.przerwa_pnpm)
        }

        fn spij(&mut self, _sekundy: f64, _przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            Ok(())
        }

        fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, Blad> {
            Ok(self
                .hermes_python
                .clone()
                .unwrap_or_else(|| srodowisko::hermes_python(checkout)))
        }

        fn python(&mut self) -> Result<String, Blad> {
            Ok(self.python.clone())
        }

        fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, Blad> {
            Zamek::new(sciezka, true).zajmij(&mut zamek_nic())
        }

        fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, Blad> {
            match Zamek::new(sciezka, false).zajmij(&mut zamek_nic()) {
                Ok(b) => Ok(Some(b)),
                Err(e) if zajety(&e) => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    #[derive(Debug)]
    struct OpInstalacja {
        env: EnvMap,
        app: PathBuf,
        python: String,
        git: String,
        git_head_po_checkout: Option<String>,
        clone_siec: i32,
        clone_blad: bool,
        pm_blad: bool,
        pm_bez_wsparcia: Option<String>,
        usun_blad: bool,
        pnpm_siec: i32,
        pnpm_blad: bool,
        patch_ok: bool,
        pnpm_dir: PathBuf,
        stan_pm: PathBuf,
        purelib: PathBuf,
        venv: PathBuf,
        strumien_wolania: Vec<Vec<String>>,
        wywolaj_wolania: Vec<Vec<String>>,
    }

    impl OpInstalacja {
        fn nowy(t: &Katalog) -> Self {
            let k = t.sciezka();
            let python = k.join("python");
            fs::write(&python, b"").unwrap();
            let git = k.join("git");
            fs::write(&git, b"").unwrap();
            let pnpm_dir = k.join("bin-pm");
            utworz_program(&pnpm_dir, "pnpm", "");
            let stan_pm = k.join("pm-state");
            let venv = stan_pm
                .join("installs")
                .join("klucz")
                .join("environments")
                .join("g1")
                .join("venv");
            let purelib = venv.join("lib").join("site-packages");
            let mut env = Map::new();
            env.insert("PATH".to_owned(), json!("/usr/bin:/bin"));
            OpInstalacja {
                env,
                app: k.join("app"),
                python: tekst_sciezki(&python),
                git: tekst_sciezki(&git),
                git_head_po_checkout: None,
                clone_siec: 0,
                clone_blad: false,
                pm_blad: false,
                pm_bez_wsparcia: None,
                usun_blad: false,
                pnpm_siec: 0,
                pnpm_blad: false,
                patch_ok: true,
                pnpm_dir,
                stan_pm,
                purelib,
                venv,
                strumien_wolania: Vec::new(),
                wywolaj_wolania: Vec::new(),
            }
        }
    }

    fn ustaw_plik(p: &Path, tresc: &str) {
        if let Some(r) = p.parent() {
            fs::create_dir_all(r).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    impl Operacje<Blad> for OpInstalacja {
        fn env_procesu(&mut self) -> Result<EnvMap, Blad> {
            Ok(self.env.clone())
        }

        fn strumien(
            &mut self,
            argv: &[String],
            cwd: &Path,
            _env: &EnvMap,
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _przemilcz: Option<Przemilcz>,
        ) -> Result<(i32, Vec<String>), Blad> {
            self.strumien_wolania.push(argv.to_vec());
            let pelne = argv.join(" ");
            if pelne.contains("--natywnie") {
                if !self.patch_ok {
                    return Ok((1, vec!["blad latki: brak id app-sidebar".to_owned()]));
                }
                let nowy = argv
                    .iter()
                    .position(|a| a == "--web")
                    .and_then(|i| argv.get(i + 1))
                    .map(PathBuf::from)
                    .unwrap_or_else(|| cwd.to_path_buf());
                ustaw_plik(
                    &nowy.join("index.html"),
                    "<title>Jarvo</title><div id=\"jarvo-powloka\"></div>",
                );
                return Ok((0, vec!["✓ latka".to_owned()]));
            }
            if pelne.contains("pm.cli") {
                if argv.iter().any(|a| a == "install") {
                    if self.pm_blad {
                        return Ok((
                            1,
                            vec![
                                "  → Installing Python dependencies…".to_owned(),
                                "✗ venv: uv.lock hash mismatch for aiohttp — retry".to_owned(),
                            ],
                        ));
                    }
                    if let Some(bez) = &self.pm_bez_wsparcia {
                        let ma_extra = argv.windows(2).any(|w| w[0] == "--extra" && w[1] == *bez);
                        if ma_extra {
                            return Ok((
                                1,
                                vec![format!(
                                    "✗ venv: extras ['{bez}'] are not supported by this Python/platform — choose a supported provider"
                                )],
                            ));
                        }
                    }
                    let venv_python = if WINDOWS {
                        self.venv.join("Scripts").join("python.exe")
                    } else {
                        self.venv.join("bin").join("python")
                    };
                    ustaw_plik(&venv_python, "");
                    let fakty = serde_json::json!({
                        "packages": {"venv": {"environment": tekst_sciezki(&self.venv)}}
                    });
                    ustaw_plik(
                        &self.stan_pm.join("facts.json"),
                        &serde_json::to_string(&fakty).unwrap(),
                    );
                    log("    pnpm: 12.0%  9.2 MiB / 24.9 MiB")?;
                    return Ok((0, vec!["✓ venv".to_owned()]));
                }
                return Ok((0, Vec::new()));
            }
            if argv.iter().any(|a| a == "clone") {
                if self.clone_blad {
                    return Ok((128, vec!["fatal: repository not found".to_owned()]));
                }
                if self.clone_siec > 0 {
                    self.clone_siec -= 1;
                    if let Some(cel) = argv.last() {
                        ustaw_plik(&Path::new(cel.as_str()).join("resztka"), "x");
                    }
                    return Ok((
                        128,
                        vec![
                            "error: RPC failed; curl 28 Operation too slow".to_owned(),
                            "fatal: expected 'packfile'".to_owned(),
                        ],
                    ));
                }
                let cel = PathBuf::from(argv.last().unwrap());
                ustaw_plik(
                    &cel.join(".git").join("info").join("exclude"),
                    "# git ls-files --others --exclude-from=.git/info/exclude\n",
                );
                ustaw_plik(&cel.join(".git").join("HEAD_ATRAPY"), &format!("{COMMIT}\n"));
                return Ok((0, vec!["Receiving objects: 100% (10/10), done.".to_owned()]));
            }
            if argv.iter().any(|a| a == "checkout") {
                let head = self.git_head_po_checkout.clone().unwrap_or_else(|| COMMIT.to_owned());
                ustaw_plik(&cwd.join(".git").join("HEAD_ATRAPY"), &format!("{head}\n"));
                ustaw_plik(&cwd.join("pyproject.toml"), "[project]\nname='hermes'\n");
                ustaw_plik(&cwd.join("web").join("package.json"), "{}");
                ustaw_plik(&cwd.join("website").join("docs").join("index.md"), "x");
                ustaw_plik(&cwd.join("tests").join("test_a.py"), "x");
                ustaw_plik(&cwd.join("tests-js").join("package.json"), "x");
                return Ok((0, Vec::new()));
            }
            if argv.iter().any(|a| a == "fetch") {
                return Ok((0, Vec::new()));
            }
            if pelne.contains("pnpm") || argv.iter().any(|a| a == "install") {
                if argv.iter().any(|a| a == "install") {
                    if self.pnpm_siec > 0 {
                        self.pnpm_siec -= 1;
                        return Ok((
                            1,
                            vec![
                                "ERR_PNPM_META_FETCH_FAIL  GET https://registry.npmjs.org/vite: EIDLETIMEOUT"
                                    .to_owned(),
                            ],
                        ));
                    }
                    if self.pnpm_blad {
                        return Ok((
                            1,
                            vec!["ERR_PNPM_UNSUPPORTED_ENGINE  Unsupported environment".to_owned()],
                        ));
                    }
                    fs::create_dir_all(cwd.join("node_modules")).unwrap();
                    return Ok((0, Vec::new()));
                }
                if argv.iter().any(|a| a == "build") {
                    ustaw_plik(
                        &cwd.join("hermes_cli").join("web_dist").join("index.html"),
                        "<!doctype html>",
                    );
                    log("    built in 4.03s")?;
                    return Ok((0, Vec::new()));
                }
            }
            Ok((0, Vec::new()))
        }

        fn wywolaj(
            &mut self,
            argv: &[String],
            _env: &EnvMap,
            cwd: &Path,
            _opis: &str,
            _czas: i64,
        ) -> Result<Wynik, Blad> {
            self.wywolaj_wolania.push(argv.to_vec());
            let pelne = argv.join(" ");
            if pelne.contains("rev-parse") {
                let head = fs::read_to_string(cwd.join(".git").join("HEAD_ATRAPY")).unwrap_or_default();
                return Ok(Wynik {
                    returncode: 0,
                    stdout: head,
                    stderr: String::new(),
                });
            }
            if pelne.contains("cat-file") {
                return Ok(Wynik {
                    returncode: 0,
                    stdout: "commit\n".to_owned(),
                    stderr: String::new(),
                });
            }
            if pelne.contains("write_install_stamp.py") {
                let pole = |nazwa: &str| {
                    argv.iter()
                        .position(|a| a == nazwa)
                        .and_then(|i| argv.get(i + 1))
                        .cloned()
                        .unwrap_or_default()
                };
                let tresc = serde_json::json!({
                    "commit": pole("--commit"),
                    "baseVersion": pole("--base-version"),
                    "source": pole("--source"),
                    "updateMechanism": pole("--update-mechanism"),
                    "runtimeDir": pole("--runtime-dir"),
                });
                ustaw_plik(
                    &PathBuf::from(pole("--output")),
                    &serde_json::to_string(&tresc).unwrap(),
                );
                return Ok(Wynik {
                    returncode: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                });
            }
            if argv.iter().any(|a| a == STAN_PM) {
                return Ok(Wynik {
                    returncode: 0,
                    stdout: format!("{}\n", tekst_sciezki(&self.stan_pm)),
                    stderr: String::new(),
                });
            }
            if pelne.contains("sysconfig.get_paths") {
                fs::create_dir_all(&self.purelib).unwrap();
                return Ok(Wynik {
                    returncode: 0,
                    stdout: format!("{}\n", tekst_sciezki(&self.purelib)),
                    stderr: String::new(),
                });
            }
            if pelne.contains("pm.cli") && argv.iter().any(|a| a == "env") {
                return Ok(Wynik {
                    returncode: 0,
                    stdout: format!(
                        "{{\"PATH\": {}}}\n",
                        serde_json::to_string(&tekst_sciezki(&self.pnpm_dir)).unwrap()
                    ),
                    stderr: String::new(),
                });
            }
            if argv.iter().any(|a| a == "--version") {
                return Ok(Wynik {
                    returncode: 0,
                    stdout: "Hermes Agent v0.21.5 (2026.9.24) · upstream 266a8731\n".to_owned(),
                    stderr: String::new(),
                });
            }
            Ok(Wynik {
                returncode: 0,
                stdout: String::new(),
                stderr: String::new(),
            })
        }

        fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            if self.usun_blad {
                return Err(Blad::systemu(io::Error::from_raw_os_error(32), p));
            }
            usun_drzewo(p, przerwanie)
        }

        fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, Blad> {
            Ok(web_gotowy(checkout, dist, commit))
        }

        fn dist_jarva(
            &mut self,
            _u: &Uklad,
            dist: &Path,
            _brand: Option<&Path>,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        ) -> Result<PathBuf, Blad> {
            Ok(dist.to_path_buf())
        }

        fn ma_konsole(&mut self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn przerwa_git_s(&mut self) -> Result<f64, Blad> {
            Ok(0.0)
        }

        fn przerwa_pnpm_s(&mut self) -> Result<f64, Blad> {
            Ok(0.0)
        }

        fn spij(&mut self, _sekundy: f64, _przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            Ok(())
        }

        fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, Blad> {
            Ok(srodowisko::hermes_python(checkout))
        }

        fn python(&mut self) -> Result<String, Blad> {
            Ok(self.python.clone())
        }

        fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, Blad> {
            Zamek::new(sciezka, true).zajmij(&mut zamek_nic())
        }

        fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, Blad> {
            match Zamek::new(sciezka, false).zajmij(&mut zamek_nic()) {
                Ok(b) => Ok(Some(b)),
                Err(e) if zajety(&e) => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    #[test]
    fn argv_katalog_i_skrot_srodowiska() {
        let t = Katalog::nowy();
        let checkout = t.sciezka().join("h");
        let python = srodowisko::hermes_python(&checkout);
        assert_eq!(
            argv_hermesa(&checkout, &["config".into(), "get".into(), "x".into()]),
            vec![
                tekst_sciezki(&python),
                "-P".into(),
                "-m".into(),
                "hermes_cli.main".into(),
                "config".into(),
                "get".into(),
                "x".into(),
            ]
        );
        assert_eq!(
            argv_hermesa_z_python(&python, &["--version".into()])[0],
            tekst_sciezki(&python)
        );
        let u = uklad_z(&t.sciezka().join("j"));
        assert_eq!(
            katalog_checkoutu(&u, COMMIT),
            u.program.join("hermes").join(&COMMIT[..12])
        );
        let a = skrot_srodowiska("python3", &["cpu".into()]).unwrap();
        let b = skrot_srodowiska("python3", &["cpu".into()]).unwrap();
        let c = skrot_srodowiska("python3", &["cuda".into()]).unwrap();
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|z| z.is_ascii_hexdigit()));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn bez_sekretow_maskuje_haslo_i_token() {
        assert_eq!(
            bez_sekretow("fatal: https://ktos:tajny-token@example.invalid/r"),
            "fatal: https://***@example.invalid/r"
        );
        assert_eq!(
            bez_sekretow("https://ghp_tajnytoken@github.com/x/y"),
            "https://***@github.com/x/y"
        );
    }

    #[test]
    fn ustaw_bez_jawne_katalogi_i_baza() {
        let sep = if WINDOWS { ";" } else { ":" };
        let path = format!(".{sep}{sep}bin{sep}/usr/bin");
        let env = env_pary(&[
            ("PATH", &path),
            ("UV_INDEX_URL", "https://zly.invalid/simple"),
            ("UV_NATIVE_TLS", "1"),
            ("HERMES_HOME", "/prywatny"),
            ("PYTHONPATH", "/obce"),
            ("GIT_DIR", "/obce-repo"),
            ("NPM_CONFIG_REGISTRY", "https://zly.invalid/npm"),
            ("TA_ZMIENNA", "x"),
        ]);
        let b = baza(&env);
        let m = &b;
        assert!(!m.contains_key("UV_INDEX_URL"));
        assert!(!m.contains_key("HERMES_HOME"));
        assert!(!m.contains_key("PYTHONPATH"));
        assert_eq!(m.get("UV_NATIVE_TLS").and_then(Value::as_str), Some("1"));
        assert_eq!(m.get("PATH").and_then(Value::as_str), Some("/usr/bin"));
        let bez_uv = bez(&b, &["UV_", "NPM_"], &UV_ZOSTAJE);
        assert!(bez_uv.contains_key("UV_NATIVE_TLS"));
        assert!(!bez_uv.contains_key("UV_INDEX_URL"));
        assert!(!bez_uv.contains_key("NPM_CONFIG_REGISTRY"));
        assert!(bez_uv.contains_key("GIT_DIR"));
        assert_eq!(
            jawne(&[
                " \"/a\" ".into(),
                "".into(),
                ".".into(),
                "bin".into(),
                "/a".into(),
                "/b".into(),
            ]),
            vec!["/a".to_owned(), "/b".to_owned()]
        );
        let mut e = env_pary(&[("A", "1")]);
        ustaw(&mut e, "A", "2");
        ustaw(&mut e, "B", "3");
        assert_eq!(e.get("A").and_then(Value::as_str), Some("2"));
        assert_eq!(e.get("B").and_then(Value::as_str), Some("3"));
        let kp = katalogi_path(&env_pary(&[("PATH", &path)]));
        if WINDOWS {
            assert!(!kp.iter().any(|k| k == "bin" || k.is_empty()));
        } else {
            assert_eq!(kp, vec!["/usr/bin".to_owned()]);
        }
    }

    #[test]
    fn program_szukaj_i_ta_sama() {
        let t = Katalog::nowy();
        let bin = t.sciezka().join("bin");
        let git = utworz_program(&bin, "git", "");
        let env = env_pary(&[(
            "PATH",
            &format!(".{}{}", if WINDOWS { ";" } else { ":" }, tekst_sciezki(&bin)),
        )]);
        let znaleziony = program::<Blad>(Some("git"), "git", &env).unwrap();
        if cfg!(unix) {
            assert_eq!(PathBuf::from(&znaleziony), git);
            assert_eq!(
                szukaj("git", &[".".into(), "bin".into(), tekst_sciezki(&bin)]).unwrap(),
                Some(znaleziony)
            );
        }
        let abs = program::<Blad>(Some(&tekst_sciezki(&git)), "git", &env).unwrap();
        assert_eq!(abs, tekst_sciezki(&git));
        let rel = program::<Blad>(Some("Pobrane/git"), "git", &env).unwrap_err();
        assert!(rel.to_string().contains("pełna ścieżka"), "{rel}");
        let brak = program::<Blad>(None, "git", &env_pary(&[("PATH", "")])).unwrap_err();
        assert!(brak.to_string().contains("Nie znalazłem programu git"), "{brak}");
        assert!(ta_sama(&git, &git).unwrap());
        assert!(!ta_sama(Path::new(""), &git).unwrap());
    }

    #[test]
    fn teraz_koncowka_uruchomienie_i_ma_konsole() {
        let teraz_s = teraz();
        assert!(teraz_s.len() >= 19 && teraz_s.contains('T'), "{teraz_s}");
        assert_eq!(
            uruchomienie(false),
            if WINDOWS {
                Uruchomienie::Windows(0x0800_0000)
            } else {
                Uruchomienie::Posix {
                    start_new_session: true,
                }
            }
        );
        if WINDOWS {
            assert_eq!(uruchomienie(true), Uruchomienie::Windows(0));
        } else {
            assert!(!ma_konsole());
        }
        let tekst = "pierwsza\nhttps://ktos:tajny@example.invalid/r\ntrzecia\n\nczwarta\n";
        let k = koncowka(&[tekst], 2);
        assert_eq!(k, "    trzecia\n    czwarta");
        assert!(!k.contains("tajny"));
        assert!(koncowka(&[tekst], 8).contains("    https://***@example.invalid/r"));
    }

    #[test]
    fn usun_drzewo_przenies_i_wyklucz() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("drzewo");
        let plik = katalog.join("pack").join("pack-1.pack");
        ustaw_plik(&plik, "PACK");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plik, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let cel = t.sciezka().join("cel");
        ustaw_plik(&cel.join("zostaje.txt"), "x");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&cel, katalog.join("link")).unwrap();
        usun_drzewo(&katalog, &mut przerwanie_nic()).unwrap();
        assert!(!katalog.exists());
        assert!(cel.join("zostaje.txt").is_file());

        let z = t.sciezka().join("stary");
        let na = t.sciezka().join("nowy");
        fs::create_dir_all(&z).unwrap();
        przenies::<Blad>(&z, &na, 2, &mut przerwanie_nic()).unwrap();
        assert!(na.is_dir() && !z.exists());

        let checkout = t.sciezka().join("checkout");
        let exclude = checkout.join(".git").join("info").join("exclude");
        ustaw_plik(&exclude, "# komentarz\n");
        wyklucz(&checkout, &[ZNACZNIK, ZNACZNIK_WEB]).unwrap();
        let tresc = fs::read_to_string(&exclude).unwrap();
        assert_eq!(tresc, "# komentarz\n/.jarvo-hermes.json\n/.jarvo-web-dist.json\n");
        wyklucz(&checkout, &[ZNACZNIK, ZNACZNIK_WEB]).unwrap();
        assert_eq!(fs::read_to_string(&exclude).unwrap(), tresc);
        wyklucz(&t.sciezka().join("bez-gita"), &[ZNACZNIK]).unwrap();
    }

    #[test]
    fn env_git_env_pm_i_dom_pm() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let checkout = t.sciezka().join("hermes").join("abc");
        let env = env_pary(&[
            ("PATH", "/usr/bin"),
            ("GIT_DIR", "/obce"),
            ("SSH_ASKPASS", "/ask"),
            ("UV_INDEX_URL", "https://zly"),
            ("UV_NATIVE_TLS", "1"),
            ("HERMES_HOME", "/prywatny"),
            ("NPM_CONFIG_REGISTRY", "https://zly"),
            ("PYTHONPATH", "/obce"),
        ]);
        let eg = env_git(checkout.parent().unwrap(), &env);
        assert!(!eg.contains_key("GIT_DIR"));
        assert!(!eg.contains_key("SSH_ASKPASS"));
        assert_eq!(eg.get("GIT_TERMINAL_PROMPT").and_then(Value::as_str), Some("0"));
        assert_eq!(eg.get("GCM_INTERACTIVE").and_then(Value::as_str), Some("never"));
        assert_eq!(
            eg.get("GIT_CEILING_DIRECTORIES").and_then(Value::as_str),
            Some(tekst_sciezki(checkout.parent().unwrap()).as_str())
        );
        assert_eq!(dom_pm(&checkout), checkout.parent().unwrap());
        assert_eq!(sklep_pm(&u), u.program.join("hermes-store"));
        let ep = env_pm(&checkout, &env);
        assert_eq!(
            ep.get("HERMES_HOME").and_then(Value::as_str),
            Some(tekst_sciezki(checkout.parent().unwrap()).as_str())
        );
        assert_eq!(ep.get("PYTHONUTF8").and_then(Value::as_str), Some("1"));
        assert_eq!(ep.get("PYTHONIOENCODING").and_then(Value::as_str), Some("utf-8"));
        assert_eq!(ep.get("UV_NATIVE_TLS").and_then(Value::as_str), Some("1"));
        for zly in ["UV_INDEX_URL", "HERMES_HOME", "NPM_CONFIG_REGISTRY", "PYTHONPATH"] {
            if zly != "HERMES_HOME" {
                assert!(!ep.contains_key(zly), "{zly}");
            }
        }
        assert!(ep.get("HERMES_HOME").is_some());
        assert_eq!(ep.get("LOCALAPPDATA"), env.get("LOCALAPPDATA"));
    }

    #[test]
    fn zamki_pnpm_w_localappdata_znikaja_po_naszym_wywołaniu() {
        let t = Katalog::nowy();
        let lad = t.sciezka().join("lad");
        ustaw_plik(&lad.join("pnpm-store-operation-locks").join("all-stores.lock"), "");
        let env = env_pary(&[("LOCALAPPDATA", &tekst_sciezki(&lad))]);
        let nowe = zamki_pnpm_nowe(&env, true);
        assert_eq!(nowe, vec![lad.join("pnpm-dir-locks")]);
        ustaw_plik(&lad.join("pnpm-dir-locks").join("abc.lock"), "");
        zamki_pnpm_usun(&nowe, &mut przerwanie_nic()).unwrap();
        assert!(!lad.join("pnpm-dir-locks").exists());
        assert!(lad.join("pnpm-store-operation-locks").join("all-stores.lock").is_file());
        let nowe = zamki_pnpm_nowe(&env, true);
        ustaw_plik(&lad.join("pnpm-dir-locks").join("notatka.txt"), "cudze");
        zamki_pnpm_usun(&nowe, &mut przerwanie_nic()).unwrap();
        assert!(lad.join("pnpm-dir-locks").join("notatka.txt").is_file());
        assert!(zamki_pnpm_nowe(&env, false).is_empty());
    }

    #[test]
    fn pin_i_gotowy() {
        let pin_dane = pin_dobry();
        let (commit, repo, dodatki, tag) = pin(&pin_dane).unwrap();
        assert_eq!(commit, COMMIT);
        assert_eq!(repo, "https://example.invalid/hermes-agent");
        assert_eq!(dodatki, vec!["all", "messaging"]);
        assert_eq!(tag, "v1.0.8");
        for (zmiana, fragment) in [
            (json!({"commit": "f97608f"}), "pełnym SHA"),
            (json!({"repo": "http://example.invalid/hermes-agent"}), "https"),
            (
                json!({"repo": "https://ktos:tajny-token@example.invalid/hermes-agent"}),
                "bez loginu i tokenu",
            ),
            (
                json!({"repo": "https://tajny-token@example.invalid/hermes-agent"}),
                "bez loginu i tokenu",
            ),
            (json!({"dodatki": ["all", "--no-locked"]}), "extras"),
            (json!({"dodatki": "all"}), "extras"),
        ] {
            let mut p = pin_dane.clone();
            for (k, v) in zmiana.as_object().unwrap() {
                p.insert(k.clone(), v.clone());
            }
            let blad = pin(&p).unwrap_err().to_string();
            assert!(blad.contains(fragment), "{blad}");
            assert!(!blad.contains("tajny-token"));
        }
        let t = Katalog::nowy();
        let checkout = t.sciezka().join("checkout");
        let znacznik = json!({
            "commit": COMMIT,
            "dodatki": ["messaging", "all"],
            "srodowisko": tekst_sciezki(&checkout.join("venv"))
        });
        ustaw_plik(&checkout.join(ZNACZNIK), &serde_json::to_string(&znacznik).unwrap());
        let python = srodowisko::hermes_python(&checkout);
        ustaw_plik(&python, "");
        let mut op = OpProsty::nowy();
        assert!(gotowy(&checkout, COMMIT, &["all".into(), "messaging".into()], &mut op).unwrap());
        assert!(!gotowy(&checkout, COMMIT, &["all".into()], &mut op).unwrap());
        assert!(
            !gotowy(
                &checkout,
                "e".repeat(40).as_str(),
                &["all".into(), "messaging".into()],
                &mut op
            )
            .unwrap()
        );
        fs::remove_file(&python).unwrap();
        assert!(!gotowy(&checkout, COMMIT, &["all".into(), "messaging".into()], &mut op).unwrap());
    }

    #[test]
    fn srodowisko_pm_dopisz_sciezke_i_pieczec() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let checkout = t.sciezka().join("checkout");
        let stan = t.sciezka().join("stan-pm");
        let venv = t.sciezka().join("venv");
        let fakty = json!({"packages": {"venv": {"environment": tekst_sciezki(&venv)}}});
        ustaw_plik(&stan.join("facts.json"), &serde_json::to_string(&fakty).unwrap());
        let mut op = OpProsty::nowy();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: format!("{}\n", tekst_sciezki(&stan)),
            stderr: String::new(),
        }));
        assert_eq!(
            srodowisko_pm(&checkout, "python", &env_pary(&[]), &mut op).unwrap(),
            venv
        );
        let mut op = OpProsty::nowy();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: "\n".into(),
            stderr: String::new(),
        }));
        assert!(
            srodowisko_pm(&checkout, "python", &env_pary(&[]), &mut op)
                .unwrap_err()
                .to_string()
                .contains("nie ma środowiska")
        );

        let paczki = t.sciezka().join("site-packages");
        fs::create_dir_all(&paczki).unwrap();
        let mut op = OpProsty::nowy();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: format!("{}\n", tekst_sciezki(&paczki)),
            stderr: String::new(),
        }));
        dopisz_sciezke(&checkout, &venv.join("bin").join("python"), &env_pary(&[]), &mut op).unwrap();
        let pth = fs::read_to_string(paczki.join(PLIK_PTH)).unwrap();
        assert_eq!(
            pth,
            format!(
                "import sys; sys.path.insert(0, {})\n",
                system::repr_napisu(&tekst_sciezki(&checkout))
            )
        );

        let mut op = OpProsty::nowy();
        let blad = pieczec(
            &checkout,
            COMMIT,
            "v2026.9.24",
            "python",
            &sklep_pm(&u),
            &env_pary(&[]),
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("X.Y.Z"));
        ustaw_plik(&checkout.join(PIECZEC), "{}");
        let mut op = OpProsty::nowy();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: String::new(),
            stderr: String::new(),
        }));
        pieczec(
            &checkout,
            COMMIT,
            "1.0.8",
            "python",
            &sklep_pm(&u),
            &env_pary(&[]),
            &mut op,
        )
        .unwrap();
        assert!(op.wywolaj_wolania[0].contains(&"--runtime-dir".to_owned()));
    }

    #[test]
    fn zainstaluj_od_nowa_drugi_przebieg_i_dodatki() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let mut op = OpInstalacja::nowy(&t);
        let python = op.python.clone();
        let git = op.git.clone();
        let mut logi = Vec::new();
        let checkout = {
            let mut log_cb = |l: &str| loguj(&mut logi, l);
            zainstaluj(
                &u,
                &pin_dobry(),
                Some(&git),
                Some(&python),
                &mut log_cb,
                &mut przerwanie_nic(),
                &mut op,
            )
            .unwrap()
        };
        assert_eq!(checkout, u.program.join("hermes").join(&COMMIT[..12]));
        assert!(checkout.is_dir());
        assert!(
            !checkout
                .with_file_name(format!("{}.new", checkout.file_name().unwrap().to_string_lossy()))
                .exists()
        );
        let znacznik: Value = serde_json::from_str(&fs::read_to_string(checkout.join(ZNACZNIK)).unwrap()).unwrap();
        assert_eq!(znacznik["commit"], json!(COMMIT));
        assert_eq!(znacznik["dodatki"], json!(["all", "messaging"]));
        assert_eq!(znacznik["repo"], json!("https://example.invalid/hermes-agent"));
        assert_eq!(
            fs::read_to_string(checkout.join(".hermes_build_sha")).unwrap(),
            format!("{COMMIT}\n")
        );
        assert!(!checkout.join(".git").exists());
        assert!(!checkout.join("website").exists());
        assert!(!checkout.join("tests").exists());
        assert!(checkout.join("tests-js").join("package.json").is_file());
        assert!(logi.last().unwrap().contains("gotowy"), "{logi:?}");
        #[cfg(unix)]
        assert!(checkout.join("venv").is_symlink());
        let pm_wolania: Vec<Vec<String>> = op
            .strumien_wolania
            .iter()
            .filter(|a| a.iter().any(|x| x == "pm.cli"))
            .cloned()
            .collect();
        assert_eq!(pm_wolania.len(), 2);
        assert_eq!(
            pm_wolania[0][3..].iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["install", "--without", "chromium", "--without", "cua-driver"]
        );
        assert_eq!(
            pm_wolania[1][3..].iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["install", "--extra", "messaging"]
        );
        let clone = op
            .strumien_wolania
            .iter()
            .filter(|a| a.iter().any(|x| x == "clone"))
            .count();
        assert_eq!(clone, 1);

        op.strumien_wolania.clear();
        op.wywolaj_wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        assert_eq!(
            zainstaluj(
                &u,
                &pin_dobry(),
                None,
                Some(&python),
                &mut log_cb,
                &mut przerwanie_nic(),
                &mut op,
            )
            .unwrap(),
            checkout
        );
        assert!(op.strumien_wolania.is_empty() && op.wywolaj_wolania.is_empty());
        assert!(logi.last().unwrap().contains("już zainstalowany"));

        let mut pin2 = pin_dobry();
        pin2.insert("dodatki".to_owned(), json!(["all", "messaging", "otlp"]));
        op.strumien_wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        zainstaluj(
            &u,
            &pin2,
            Some(&git),
            Some(&python),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap();
        assert!(!op.strumien_wolania.iter().any(|a| a.iter().any(|x| x == "clone")));
        assert!(
            op.strumien_wolania
                .iter()
                .any(|a| a.windows(2).any(|w| w[0] == "--extra" && w[1] == "otlp"))
        );
    }

    #[test]
    fn zainstaluj_dodatek_bez_paczek_i_bledy() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let mut op = OpInstalacja::nowy(&t);
        op.pm_bez_wsparcia = Some("google-chat".to_owned());
        let python = op.python.clone();
        let git = op.git.clone();
        let mut pin = pin_dobry();
        pin.insert("dodatki".to_owned(), json!(["all", "messaging", "google-chat", "ddgs"]));
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let checkout = zainstaluj(
            &u,
            &pin,
            Some(&git),
            Some(&python),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap();
        assert!(logi.iter().any(|l| l.contains("pominięte (google-chat)")), "{logi:?}");
        let extra_argv: Vec<Vec<String>> = op
            .strumien_wolania
            .iter()
            .filter(|a| a.iter().any(|x| x == "--extra"))
            .cloned()
            .collect();
        assert_eq!(extra_argv.len(), 2);
        assert!(
            extra_argv[0]
                .windows(2)
                .any(|w| w[0] == "--extra" && w[1] == "google-chat")
        );
        assert!(
            !extra_argv[1]
                .windows(2)
                .any(|w| w[0] == "--extra" && w[1] == "google-chat")
        );
        assert!(checkout.join(ZNACZNIK).is_file());

        let t2 = Katalog::nowy();
        let u2 = uklad_z(&t2.sciezka().join("j"));
        let mut op2 = OpInstalacja::nowy(&t2);
        let git2 = op2.git.clone();
        let python2 = op2.python.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let mut zly = pin_dobry();
        zly.insert("commit".to_owned(), json!("f97608f"));
        let blad = zainstaluj(
            &u2,
            &zly,
            Some(&git2),
            Some(&python2),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op2,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("pełnym SHA"));
        assert!(op2.strumien_wolania.is_empty() && op2.wywolaj_wolania.is_empty());

        let mut op3 = OpInstalacja::nowy(&t2);
        op3.pm_blad = true;
        let python3 = op3.python.clone();
        let git3 = op3.git.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = zainstaluj(
            &u2,
            &pin_dobry(),
            Some(&git3),
            Some(&python3),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op3,
        )
        .unwrap_err();
        let tekst = blad.to_string();
        assert!(
            tekst.contains("`pm install` nie przeszedł")
                && tekst.contains("hash mismatch")
                && tekst.contains("w zastępstwie"),
            "{tekst}"
        );
        let docelowy = u2.program.join("hermes").join(&COMMIT[..12]);
        assert!(docelowy.is_dir() && !docelowy.join(ZNACZNIK).exists());
    }

    #[test]
    fn zainstaluj_resztki_klonu_i_zly_head_i_ponowienie() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let nowy = u.program.join("hermes").join(format!("{}.new", &COMMIT[..12]));
        fs::create_dir_all(&nowy).unwrap();
        let mut op = OpInstalacja::nowy(&t);
        op.usun_blad = true;
        let python = op.python.clone();
        let git = op.git.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = zainstaluj(
            &u,
            &pin_dobry(),
            Some(&git),
            Some(&python),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("resztki przerwanej instalacji"));
        assert!(op.strumien_wolania.is_empty());

        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let mut op = OpInstalacja::nowy(&t);
        op.git_head_po_checkout = Some("e".repeat(40));
        let python = op.python.clone();
        let git = op.git.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = zainstaluj(
            &u,
            &pin_dobry(),
            Some(&git),
            Some(&python),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap_err();
        assert!(
            blad.to_string().contains("nie instaluję kodu innego niż przypięty"),
            "{blad}"
        );
        let docelowy = u.program.join("hermes").join(&COMMIT[..12]);
        assert!(!docelowy.exists());

        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let mut op = OpInstalacja::nowy(&t);
        op.clone_siec = 2;
        let python = op.python.clone();
        let git = op.git.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let checkout = zainstaluj(
            &u,
            &pin_dobry(),
            Some(&git),
            Some(&python),
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap();
        assert!(checkout.is_dir());
        assert_eq!(
            op.strumien_wolania
                .iter()
                .filter(|a| a.iter().any(|x| x == "clone"))
                .count(),
            3
        );
        assert_eq!(
            logi.iter()
                .filter(|l| l.contains("git clone przerwany przez sieć"))
                .count(),
            2
        );
    }

    #[test]
    fn checkout_istniejacy_z_inym_commitem_i_bez_gita() {
        let t = Katalog::nowy();
        let docelowy = t.sciezka().join("checkout");
        fs::create_dir_all(docelowy.join(".git")).unwrap();
        fs::write(
            docelowy.join(".git").join("HEAD_ATRAPY"),
            format!("{}\n", "e".repeat(40)),
        )
        .unwrap();
        let mut op = OpInstalacja::nowy(&t);
        let git = op.git.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = checkout(
            "https://example.invalid/hermes",
            COMMIT,
            &docelowy,
            &git,
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("ma commit eeeeeeeeeeee"), "{blad}");
        fs::remove_file(docelowy.join(".git").join("HEAD_ATRAPY")).unwrap();
        fs::remove_dir(docelowy.join(".git")).unwrap();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = checkout(
            "https://example.invalid/hermes",
            COMMIT,
            &docelowy,
            &git,
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("nie jest checkoutem gita"), "{blad}");
        ustaw_plik(&docelowy.join(".hermes_build_sha"), &format!("{}\n", "e".repeat(40)));
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = checkout(
            "https://example.invalid/hermes",
            COMMIT,
            &docelowy,
            &git,
            &mut log_cb,
            &mut przerwanie_nic(),
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("ma commit eeeeeeeeeeee"), "{blad}");
    }

    #[test]
    fn web_dist_pelny_ponowienie_i_bledy() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let checkout = t.sciezka().join("checkout");
        ustaw_plik(
            &checkout.join(ZNACZNIK),
            &format!("{{\"commit\": {}}}", serde_json::to_string(COMMIT).unwrap()),
        );
        ustaw_plik(&checkout.join("web").join("package.json"), "{}");
        let mut op = OpInstalacja::nowy(&t);
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let dist = web_dist(&u, &checkout, &mut log_cb, false, &mut przerwanie_nic(), &mut op).unwrap();
        assert_eq!(dist, checkout.join("hermes_cli").join("web_dist"));
        assert!(dist.join("index.html").is_file());
        let marker: Value = serde_json::from_str(&fs::read_to_string(checkout.join(ZNACZNIK_WEB)).unwrap()).unwrap();
        assert_eq!(marker["commit"], json!(COMMIT));
        assert!(!checkout.join("node_modules").exists());
        assert!(logi.iter().any(|l| l.contains("built in 4.03s")), "{logi:?}");
        assert!(!logi.iter().any(|l| l.contains("index-abc.js")));
        assert!(!logi.iter().any(|l| l.contains('\u{1b}')));

        op.strumien_wolania.clear();
        op.wywolaj_wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        assert_eq!(
            web_dist(&u, &checkout, &mut log_cb, false, &mut przerwanie_nic(), &mut op).unwrap(),
            dist
        );
        assert!(op.strumien_wolania.is_empty() && op.wywolaj_wolania.is_empty());

        fs::remove_file(checkout.join(ZNACZNIK_WEB)).unwrap();
        op.pnpm_siec = 2;
        op.strumien_wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        web_dist(&u, &checkout, &mut log_cb, false, &mut przerwanie_nic(), &mut op).unwrap();
        let instalacje = op
            .strumien_wolania
            .iter()
            .filter(|a| a.iter().any(|x| x == "install"))
            .count();
        assert_eq!(instalacje, 3);
        assert_eq!(logi.iter().filter(|l| l.contains("przerwany przez sieć")).count(), 2);

        fs::remove_file(checkout.join(ZNACZNIK_WEB)).unwrap();
        op.pnpm_blad = true;
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = web_dist(&u, &checkout, &mut log_cb, false, &mut przerwanie_nic(), &mut op).unwrap_err();
        assert!(blad.to_string().contains("ERR_PNPM_UNSUPPORTED_ENGINE"), "{blad}");
        assert!(!checkout.join(ZNACZNIK_WEB).exists());

        let pusty = t.sciezka().join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = web_dist(&u, &pusty, &mut log_cb, false, &mut przerwanie_nic(), &mut op).unwrap_err();
        assert!(blad.to_string().contains("najpierw zainstaluj"), "{blad}");
    }

    #[test]
    fn web_gotowy_bajty_linie_i_skrot_dista() {
        assert!(linia_vite("assets/web_dist/index.js"));
        assert!(linia_vite("assets\\web_dist\\index.js"));
        assert!(!linia_vite("assets/index.js"));
        assert!(linia_latki("  ✓ gotowe"));
        assert!(linia_latki("· wiersz"));
        assert!(!linia_latki("zwykly"));
        let t = Katalog::nowy();
        let checkout = t.sciezka().join("checkout");
        ustaw_plik(
            &checkout.join(ZNACZNIK_WEB),
            &format!("{{\"commit\": {}}}", serde_json::to_string(COMMIT).unwrap()),
        );
        let dist = checkout.join("dist");
        ustaw_plik(&dist.join("index.html"), "x");
        assert!(web_gotowy(&checkout, &dist, COMMIT));
        assert!(!web_gotowy(&checkout, &dist, "e"));

        let drzewo = t.sciezka().join("drzewo");
        ustaw_plik(&drzewo.join("a.bin"), "12345");
        let zewnatrz = t.sciezka().join("zewnatrz");
        ustaw_plik(&zewnatrz.join("b.bin"), "123456789");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&zewnatrz, drzewo.join("link")).unwrap();
        assert_eq!(bajty(&drzewo, &mut przerwanie_nic()).unwrap(), 5);

        let brand = t.sciezka().join("brand");
        for nazwa in PLIKI_BRANDINGU {
            ustaw_plik(&sciezka_brand(&brand, nazwa), "x");
        }
        let a = skrot_dista(&dist, &brand, &mut przerwanie_nic()).unwrap();
        let b = skrot_dista(&dist, &brand, &mut przerwanie_nic()).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(a, b);
        ustaw_plik(&dist.join("index.html"), "y");
        let c = skrot_dista(&dist, &brand, &mut przerwanie_nic()).unwrap();
        assert_ne!(a, c);
        ustaw_plik(&sciezka_brand(&brand, "powloka.js"), "zmiana");
        let d = skrot_dista(&dist, &brand, &mut przerwanie_nic()).unwrap();
        assert_ne!(c, d);
    }

    #[test]
    fn dist_jarva_latka_i_niepasujaca() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let zrodlo = t.sciezka().join("dist");
        ustaw_plik(&zrodlo.join("index.html"), "<title>Hermes</title>");
        let brand = t.sciezka().join("brand");
        ustaw_plik(&brand.join("patch_dashboard.py"), "pass");
        let mut op = OpInstalacja::nowy(&t);
        let app = op.app.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let wynik = dist_jarva_core(
            &u,
            &zrodlo,
            Some(&brand),
            &app,
            &mut przerwanie_nic(),
            &mut op,
            &mut log_cb,
        )
        .unwrap();
        assert_eq!(wynik.parent(), Some(u.program.join("web-dist").as_path()));
        assert_eq!(wynik.file_name().unwrap().to_string_lossy().len(), 16);
        assert!(
            fs::read_to_string(wynik.join("index.html"))
                .unwrap()
                .contains("jarvo-powloka")
        );
        let opis: Value = serde_json::from_str(
            &fs::read_to_string(
                u.program
                    .join("web-dist")
                    .join(format!("{}.json", wynik.file_name().unwrap().to_string_lossy())),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(opis["zrodlo"], json!(tekst_sciezki(&zrodlo)));
        assert_eq!(opis["branding"], json!(tekst_sciezki(&brand)));
        assert!(!wynik.join("opis.json").exists());
        assert_eq!(
            fs::read_to_string(zrodlo.join("index.html")).unwrap(),
            "<title>Hermes</title>"
        );

        op.strumien_wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        assert_eq!(
            dist_jarva_core(
                &u,
                &zrodlo,
                Some(&brand),
                &app,
                &mut przerwanie_nic(),
                &mut op,
                &mut log_cb
            )
            .unwrap(),
            wynik
        );
        assert!(op.strumien_wolania.is_empty());
        assert!(logi.last().unwrap().contains("już jest"));

        fs::remove_dir_all(u.program.join("web-dist")).unwrap();
        op.patch_ok = false;
        let app = op.app.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        assert_eq!(
            dist_jarva_core(
                &u,
                &zrodlo,
                Some(&brand),
                &app,
                &mut przerwanie_nic(),
                &mut op,
                &mut log_cb
            )
            .unwrap(),
            zrodlo
        );
        assert!(logi.iter().any(|l| l.contains("UWAGA") && l.contains("Update Hermes")));
        let pusta = t.sciezka().join("brak-brandu");
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        assert_eq!(
            dist_jarva_core(
                &u,
                &zrodlo,
                Some(&pusta),
                &app,
                &mut przerwanie_nic(),
                &mut op,
                &mut log_cb
            )
            .unwrap(),
            zrodlo
        );
        assert!(logi.last().unwrap().contains("UWAGA"));
    }

    #[test]
    fn env_cli_cytat_dom_windows_i_powloka() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let env = env_pary(&[
            ("PATH", "/usr/bin"),
            ("HERMES_HOME", "/prywatny"),
            ("PYTHONPATH", "/obce"),
            ("PYTHONUTF8", "0"),
            ("JARVO_ROOT", "/jarvo"),
        ]);
        let wynik = env_cli(&env, &tekst_sciezki(&u.dane), Some(&u));
        assert_eq!(
            wynik.get("HERMES_HOME").and_then(Value::as_str),
            Some(tekst_sciezki(&u.dane).as_str())
        );
        assert!(!wynik.contains_key("PYTHONPATH"));
        assert_eq!(wynik.get("PYTHONUTF8").and_then(Value::as_str), Some("0"));
        assert_eq!(
            wynik.get("HERMES_INSTALL_STATE_DIR").and_then(Value::as_str),
            Some(tekst_sciezki(&srodowisko::stan_pm(&u)).as_str())
        );
        assert_eq!(cytat_bash("a'b"), "'a'\\''b'");
        let dom = t.sciezka().join("home");
        let katalogi = dom_windows(&dom);
        let nazwy: Vec<&str> = katalogi.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            nazwy,
            vec![
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "XDG_CONFIG_HOME",
                "GH_CONFIG_DIR",
                "CODEX_HOME",
                "NPM_CONFIG_USERCONFIG"
            ]
        );
        let tresc = powloka_windows(&dom);
        assert!(tresc.contains(&format!("export USERPROFILE='{}'\n", tekst_sciezki(&dom))));
        assert!(tresc.contains(&format!("export CODEX_HOME='{}'\n", tekst_sciezki(&dom.join(".codex")))));
        assert!(!tresc.contains('\r'));
        let plik = przygotuj_powloke(&u, "default", &dom).unwrap();
        assert!(plik.is_file());
        let przed = fs::read_to_string(&plik).unwrap();
        przygotuj_powloke(&u, "default", &dom).unwrap();
        assert_eq!(fs::read_to_string(&plik).unwrap(), przed);
        let klucze = klucze_profilu(&u, "default", &dom).unwrap();
        if WINDOWS {
            assert_eq!(klucze.len(), 7);
            assert_eq!(klucze.last().unwrap().klucz, "terminal.shell_init_files");
        } else {
            assert_eq!(klucze.len(), 6);
        }
        assert!(klucze.iter().any(|k| k.klucz == "updates.check" && k.wymagany));
    }

    #[derive(Debug)]
    struct OpKonfiguracja {
        env: EnvMap,
        python: String,
        hermes_python: PathBuf,
        domyslne: Map<String, Value>,
        brak: HashSet<String>,
        wolania: Vec<Vec<String>>,
    }

    impl OpKonfiguracja {
        fn nowy(t: &Katalog) -> Self {
            let mut domyslne = Map::new();
            domyslne.insert("security.tirith_enabled".into(), json!(true));
            domyslne.insert("security.allow_lazy_installs".into(), json!(true));
            domyslne.insert("auth.adopt_external_logins".into(), json!(true));
            domyslne.insert("updates.check".into(), json!(true));
            domyslne.insert("terminal.home_mode".into(), json!("auto"));
            domyslne.insert("terminal.auto_source_bashrc".into(), json!(true));
            domyslne.insert("terminal.shell_init_files".into(), json!([]));
            let mut env = Map::new();
            env.insert("PATH".into(), json!("/usr/bin"));
            let python = t.sciezka().join("checkout").join(".venv").join("bin").join("python");
            OpKonfiguracja {
                env,
                python: tekst_sciezki(&python),
                hermes_python: python,
                domyslne,
                brak: HashSet::new(),
                wolania: Vec::new(),
            }
        }

        fn plik(&self, env: &EnvMap, profil: &str) -> PathBuf {
            let dom = env
                .get("HERMES_HOME")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .unwrap_or_default();
            let home = if profil == "default" {
                dom
            } else {
                dom.join("profiles").join(profil)
            };
            home.join("atrapa-config.json")
        }
    }

    impl Operacje<Blad> for OpKonfiguracja {
        fn env_procesu(&mut self) -> Result<EnvMap, Blad> {
            Ok(self.env.clone())
        }

        fn strumien(
            &mut self,
            _argv: &[String],
            _cwd: &Path,
            _env: &EnvMap,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _przemilcz: Option<Przemilcz>,
        ) -> Result<(i32, Vec<String>), Blad> {
            Ok((0, Vec::new()))
        }

        fn wywolaj(
            &mut self,
            argv: &[String],
            env: &EnvMap,
            _cwd: &Path,
            _opis: &str,
            _czas: i64,
        ) -> Result<Wynik, Blad> {
            self.wolania.push(argv.to_vec());
            let mut profil = "default".to_owned();
            let mut reszta: Vec<String> = argv.to_vec();
            if let Some(i) = reszta.iter().position(|a| a == "-p")
                && let Some(p) = reszta.get(i + 1).cloned()
            {
                profil = p;
                reszta.drain(i..i + 2);
            }
            if reszta.iter().any(|a| a == "--version") {
                let mut stan = Map::new();
                let plik = self.plik(env, &profil);
                if let Ok(tekst) = fs::read_to_string(&plik)
                    && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&tekst)
                {
                    stan = m;
                }
                let mut wynik = String::from("Hermes Agent v0.21.5 (2026.9.24) · upstream 266a8731\n");
                let updates = stan
                    .get("updates.check")
                    .cloned()
                    .unwrap_or_else(|| self.domyslne.get("updates.check").cloned().unwrap_or(json!(true)));
                if prawdziwa(&updates) {
                    wynik.push_str("Update available: 3 commits behind — run 'hermes update'\n");
                }
                return Ok(Wynik {
                    returncode: 0,
                    stdout: wynik,
                    stderr: String::new(),
                });
            }
            let idx = reszta.iter().position(|a| a == "config");
            let Some(idx) = idx else {
                return Ok(Wynik {
                    returncode: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                });
            };
            let akcja = reszta.get(idx + 1).map(String::as_str).unwrap_or("");
            let klucz = reszta.get(idx + 2).cloned().unwrap_or_default();
            let plik = self.plik(env, &profil);
            let mut stan = match fs::read_to_string(&plik)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            if akcja == "get" {
                if self.brak.contains(&klucz) || (!self.domyslne.contains_key(&klucz) && !stan.contains_key(&klucz)) {
                    return Ok(Wynik {
                        returncode: 1,
                        stdout: String::new(),
                        stderr: format!("Config key not set: {klucz}\n"),
                    });
                }
                let wartosc = stan
                    .get(&klucz)
                    .cloned()
                    .or_else(|| self.domyslne.get(&klucz).cloned())
                    .unwrap_or(Value::Null);
                return Ok(Wynik {
                    returncode: 0,
                    stdout: format!("{}\n", serde_json::to_string(&wartosc).unwrap()),
                    stderr: String::new(),
                });
            }
            if akcja == "set" {
                let wartosc = reszta.get(idx + 3).cloned().unwrap_or_default();
                let domyslna = self.domyslne.get(&klucz).cloned();
                let nowa = match domyslna {
                    Some(Value::Bool(_)) => match wartosc.to_lowercase().as_str() {
                        "false" => Value::Bool(false),
                        "true" => Value::Bool(true),
                        _ => Value::String(wartosc.clone()),
                    },
                    Some(Value::Array(_)) if wartosc.trim_start().starts_with('[') => {
                        serde_json::from_str::<Value>(&wartosc).unwrap_or(Value::String(wartosc.clone()))
                    }
                    _ => Value::String(wartosc.clone()),
                };
                stan.insert(klucz.clone(), nowa);
                if let Some(r) = plik.parent() {
                    fs::create_dir_all(r).unwrap();
                }
                ustaw_plik(&plik, &serde_json::to_string(&Value::Object(stan)).unwrap());
                return Ok(Wynik {
                    returncode: 0,
                    stdout: format!("✓ Set {klucz} = {wartosc}\n"),
                    stderr: String::new(),
                });
            }
            Ok(Wynik {
                returncode: 0,
                stdout: String::new(),
                stderr: String::new(),
            })
        }

        fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            usun_drzewo(p, przerwanie)
        }

        fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, Blad> {
            Ok(web_gotowy(checkout, dist, commit))
        }

        fn dist_jarva(
            &mut self,
            _u: &Uklad,
            dist: &Path,
            _brand: Option<&Path>,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        ) -> Result<PathBuf, Blad> {
            Ok(dist.to_path_buf())
        }

        fn ma_konsole(&mut self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn przerwa_git_s(&mut self) -> Result<f64, Blad> {
            Ok(0.0)
        }

        fn przerwa_pnpm_s(&mut self) -> Result<f64, Blad> {
            Ok(0.0)
        }

        fn spij(&mut self, _sekundy: f64, _przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
            Ok(())
        }

        fn hermes_python(&mut self, _checkout: &Path) -> Result<PathBuf, Blad> {
            Ok(self.hermes_python.clone())
        }

        fn python(&mut self) -> Result<String, Blad> {
            Ok(self.python.clone())
        }

        fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, Blad> {
            Zamek::new(sciezka, true).zajmij(&mut zamek_nic())
        }

        fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, Blad> {
            match Zamek::new(sciezka, false).zajmij(&mut zamek_nic()) {
                Ok(b) => Ok(Some(b)),
                Err(e) if zajety(&e) => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    #[test]
    fn konfiguracja_bezpieczna_i_wersja() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        fs::create_dir_all(&u.dane).unwrap();
        let checkout = t.sciezka().join("checkout");
        let mut op = OpKonfiguracja::nowy(&t);
        let env = op.env.clone();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &[], &mut op).unwrap();
        let config: Value =
            serde_json::from_str(&fs::read_to_string(u.dane.join("atrapa-config.json")).unwrap()).unwrap();
        assert_eq!(config["updates.check"], json!(false));
        assert_eq!(config["security.tirith_enabled"], json!(false));
        assert_eq!(config["terminal.home_mode"], json!("profile"));
        assert_eq!(config["terminal.auto_source_bashrc"], json!(false));
        assert!(u.dane.join("home").is_dir());
        let ustawienia = if WINDOWS { 7 } else { 6 };
        assert_eq!(
            op.wolania
                .iter()
                .filter(|a| a.windows(2).any(|w| w[0] == "config" && w[1] == "set"))
                .count(),
            ustawienia
        );

        op.wolania.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &[], &mut op).unwrap();
        assert_eq!(
            op.wolania
                .iter()
                .filter(|a| a.windows(2).any(|w| w[0] == "config" && w[1] == "set"))
                .count(),
            0
        );

        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        op.brak.insert("terminal.home_mode".into());
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &["jarvo".into()], &mut op).unwrap();
        assert!(logi.iter().any(|l| l.contains("nie dotyczy terminal.home_mode")));

        op.brak.insert("updates.check".into());
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &[], &mut op).unwrap_err();
        assert!(blad.to_string().contains("nie zna klucza updates.check"), "{blad}");
        op.brak.clear();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &["../obcy".into()], &mut op).unwrap_err();
        assert!(blad.to_string().contains("Zła nazwa profilu"), "{blad}");
        let przed = op.wolania.len();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = konfiguracja_bezpieczna(&u, &checkout, &env, &mut log_cb, &["brak".into()], &mut op).unwrap_err();
        assert!(blad.to_string().contains("Nie ma profilu brak"), "{blad}");
        assert_eq!(op.wolania.len(), przed);

        let env = env_pary(&[
            ("HERMES_HOME", &tekst_sciezki(&u.dane)),
            ("JARVO_ROOT", &tekst_sciezki(&u.root)),
        ]);
        let mut opw = OpKonfiguracja::nowy(&t);
        assert_eq!(wersja(&checkout, &env, None, &mut opw).unwrap(), "0.21.5");
        let zle = env_pary(&[("HERMES_HOME", "/prywatny"), ("JARVO_ROOT", &tekst_sciezki(&u.root))]);
        let blad = wersja(&checkout, &zle, None, &mut opw).unwrap_err();
        assert!(blad.to_string().contains("HERMES_HOME spoza Jarva"), "{blad}");
        assert_eq!(wersja(&checkout, &zle, Some(&u), &mut opw).unwrap(), "0.21.5");
    }

    #[test]
    fn env_pnpm_i_ustawienia() {
        let t = Katalog::nowy();
        let u = uklad_z(&t.sciezka().join("j"));
        let checkout = t.sciezka().join("checkout");
        let pnpm_dir = t.sciezka().join("pnpm-bin");
        utworz_program(&pnpm_dir, "pnpm", "");
        let mut op = OpProsty::nowy();
        op.hermes_python = Some(t.sciezka().join("python"));
        op.env = env_pary(&[
            ("PATH", "/usr/bin"),
            ("NODE_ENV", "production"),
            ("NPM_CONFIG_REGISTRY", "https://zly"),
        ]);
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: format!(
                "{{\"PATH\": {}}}\n",
                serde_json::to_string(&tekst_sciezki(&pnpm_dir)).unwrap()
            ),
            stderr: String::new(),
        }));
        let (pnpm, env) = env_pnpm(&u, &checkout, &mut op).unwrap();
        assert!(!pnpm.is_empty());
        if cfg!(unix) {
            assert_eq!(pnpm, tekst_sciezki(&utworz_program(&pnpm_dir, "pnpm", "")));
        }
        assert!(!env.contains_key("NODE_ENV"));
        assert!(!env.contains_key("NPM_CONFIG_REGISTRY"));
        assert_eq!(env.get("NO_COLOR").and_then(Value::as_str), Some("1"));
        assert_eq!(env.get("CI").and_then(Value::as_str), Some("1"));
        assert_eq!(
            env.get("XDG_DATA_HOME").and_then(Value::as_str),
            Some(tekst_sciezki(&u.cache.join("pnpm").join("dane")).as_str())
        );
        assert_eq!(
            env.get("PATH")
                .and_then(Value::as_str)
                .unwrap()
                .split(if WINDOWS { ';' } else { ':' })
                .next(),
            Some(tekst_sciezki(&pnpm_dir).as_str())
        );
        let mut op = OpProsty::nowy();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 1,
            stdout: String::new(),
            stderr: "blad\n".into(),
        }));
        let blad = env_pnpm(&u, &checkout, &mut op).unwrap_err();
        assert!(blad.to_string().contains("nie podał narzędzi"), "{blad}");
        let mut op = OpProsty::nowy();
        op.hermes_python = Some(t.sciezka().join("python"));
        let pusty = t.sciezka().join("pusty-pm");
        fs::create_dir_all(&pusty).unwrap();
        op.wywolaj_odp.push_back(Ok(Wynik {
            returncode: 0,
            stdout: format!(
                "{{\"PATH\": {}}}\n",
                serde_json::to_string(&tekst_sciezki(&pusty)).unwrap()
            ),
            stderr: String::new(),
        }));
        let blad = env_pnpm(&u, &checkout, &mut op).unwrap_err();
        assert!(blad.to_string().contains("nie ma pnpm"), "{blad}");
    }

    #[test]
    fn zwykle_zamek_i_polecenia() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("hermes.lock");
        let mut op = Zwykle::nowy(t.sciezka().to_path_buf());
        let b = op.zajmij(&p).unwrap();
        let mut op2 = Zwykle::nowy(t.sciezka().to_path_buf());
        assert!(op2.sprobuj(&p).unwrap().is_none());
        drop(b);
        let b2 = op2.sprobuj(&p).unwrap();
        assert!(b2.is_some());
        drop(b2);
        let _ = op.env_procesu().unwrap();
        let _ = op.python().unwrap();
        assert!(!op.ma_konsole().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn strumien_i_wywolaj_na_prawdziwych_procesach() {
        let t = Katalog::nowy();
        let argv: Vec<String> = [
            "/bin/sh",
            "-c",
            "printf '\\033[32mzielony\\033[0m\\nweb_dist/x.js\\nkoniec\\n'",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let mut pred = |linia: &str| -> Result<bool, Blad> { Ok(linia_vite(linia)) };
        let mut sprawdz = || -> Result<(), Blad> { Ok(()) };
        let (kod, ogon) = strumien_z_predykatem(
            &argv,
            t.sciezka(),
            &env_pary(&[]),
            &mut log_cb,
            Some(&mut pred),
            false,
            &mut sprawdz,
        )
        .unwrap();
        assert_eq!(kod, 0);
        assert_eq!(ogon.len(), 3);
        drop(log_cb);
        assert_eq!(logi, vec!["    zielony".to_owned(), "    koniec".to_owned()]);

        let argv: Vec<String> = ["/bin/sh", "-c", "printf out; printf err >&2; exit 3"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let mut sprawdz = || -> Result<(), Blad> { Ok(()) };
        let mut sen = |_s: f64| -> Result<(), Blad> { Ok(()) };
        let w = wywolaj(
            &argv,
            &env_pary(&[]),
            t.sciezka(),
            "test",
            5,
            Sterowanie {
                ma_konsole: false,
                przerwanie: &mut sprawdz,
                sen: &mut sen,
            },
        )
        .unwrap();
        assert_eq!((w.returncode, w.stdout.as_str(), w.stderr.as_str()), (3, "out", "err"));

        let argv: Vec<String> = ["/bin/sh", "-c", "sleep 5"].iter().map(|s| (*s).to_owned()).collect();
        let blad = wywolaj(
            &argv,
            &env_pary(&[]),
            t.sciezka(),
            "śpioch",
            1,
            Sterowanie {
                ma_konsole: false,
                przerwanie: &mut sprawdz,
                sen: &mut sen,
            },
        )
        .unwrap_err();
        assert!(blad.to_string().contains("brak odpowiedzi po 1 s."), "{blad}");

        let argv: Vec<String> = vec!["/nie-ma-programu".to_owned()];
        let mut logi2 = Vec::new();
        let mut log_cb2 = |l: &str| loguj(&mut logi2, l);
        let blad = strumien_z_predykatem(
            &argv,
            t.sciezka(),
            &env_pary(&[]),
            &mut log_cb2,
            None,
            false,
            &mut sprawdz,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("Nie uruchomię"), "{blad}");
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_zatrzymuje_cale_drzewo_procesow() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let puls = t.sciezka().join("puls.txt");
        let skrypt = t.sciezka().join("spioch.sh");
        let tresc = "#!/bin/sh\n(\nwhile true; do echo x > \"$1\"; sleep 0.05; done\n) &\necho start\nsleep 120\n";
        fs::write(&skrypt, tresc).unwrap();
        fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
        let argv = vec![tekst_sciezki(&skrypt), tekst_sciezki(&puls)];
        let mut przerwano = false;
        let mut log_cb = |linia: &str| -> Result<(), Blad> {
            if linia.contains("start") {
                let koniec = Instant::now() + Duration::from_secs(5);
                while !puls.exists() && Instant::now() < koniec {
                    thread::sleep(Duration::from_millis(20));
                }
                przerwano = true;
                return Err(Blad::komunikat(Rodzaj::System, "przerwano"));
            }
            Ok(())
        };
        let mut sprawdz = || -> Result<(), Blad> { Ok(()) };
        let wynik = strumien_z_predykatem(
            &argv,
            t.sciezka(),
            &env_pary(&[]),
            &mut log_cb,
            None,
            false,
            &mut sprawdz,
        );
        assert!(wynik.is_err() && przerwano);
        let koniec = Instant::now() + Duration::from_secs(2);
        while !puls.exists() && Instant::now() < koniec {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(puls.exists());
        thread::sleep(Duration::from_millis(300));
        let przed = fs::read_to_string(&puls).unwrap_or_default();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(fs::read_to_string(&puls).unwrap_or_default(), przed);
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_konczy_czekanie_na_dlugi_proces_w_mniej_niz_sekunde() {
        let t = Katalog::nowy();
        let argv: Vec<String> = ["/bin/sh", "-c", "sleep 120"].iter().map(|s| (*s).to_owned()).collect();
        let start = Instant::now();
        let mut przerwano = false;
        let mut przerwanie = || -> Result<(), Blad> {
            if start.elapsed() >= Duration::from_millis(100) {
                przerwano = true;
                Err(Blad::komunikat(Rodzaj::System, "przerwano"))
            } else {
                Ok(())
            }
        };
        let mut log_cb = |_linia: &str| -> Result<(), Blad> { Ok(()) };
        let wynik = strumien_z_predykatem(
            &argv,
            t.sciezka(),
            &env_pary(&[]),
            &mut log_cb,
            None,
            false,
            &mut przerwanie,
        );
        assert!(wynik.is_err() && przerwano);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "czekanie trwało {:?}",
            start.elapsed()
        );
    }

    #[cfg(unix)]
    fn polecenie_potomka(t: &Katalog) -> (Vec<String>, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let puls = t.sciezka().join("puls.txt");
        let skrypt = t.sciezka().join("potomek.sh");
        let tresc = "#!/bin/sh\n(\n echo x > \"$1\"\n while true; do sleep 0.05; echo x >> \"$1\"; done\n) &\nwhile [ ! -s \"$1\" ]; do sleep 0.01; done\nprintf out\nprintf err >&2\nexit 0\n";
        fs::write(&skrypt, tresc).unwrap();
        fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
        let argv = vec![tekst_sciezki(&skrypt), tekst_sciezki(&puls)];
        (argv, puls)
    }

    #[cfg(unix)]
    #[test]
    fn wywolaj_nie_czeka_na_potomka_trzymajacego_potok() {
        let t = Katalog::nowy();
        let (argv, puls) = polecenie_potomka(&t);
        let mut przerwanie = przerwanie_nic();
        let mut sen = |_s: f64| -> Result<(), Blad> { Ok(()) };
        let start = Instant::now();
        let w = wywolaj(
            &argv,
            &env_pary(&[]),
            t.sciezka(),
            "potomek",
            5,
            Sterowanie {
                ma_konsole: false,
                przerwanie: &mut przerwanie,
                sen: &mut sen,
            },
        )
        .unwrap();
        assert_eq!((w.returncode, w.stdout.as_str(), w.stderr.as_str()), (0, "out", "err"));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "czekanie trwało {:?}",
            start.elapsed()
        );
        assert!(puls.exists());
        let przed = fs::read_to_string(&puls).unwrap_or_default();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(fs::read_to_string(&puls).unwrap_or_default(), przed);
    }

    #[cfg(unix)]
    #[test]
    fn wywolaj_przerwanie_przerywa_czekanie_na_potomka_trzymajacego_potok() {
        let t = Katalog::nowy();
        let (argv, puls) = polecenie_potomka(&t);
        let start = Instant::now();
        let mut przerwanie = || -> Result<(), Blad> {
            if start.elapsed() >= Duration::from_millis(100) {
                Err(Blad::komunikat(Rodzaj::System, "przerwano"))
            } else {
                Ok(())
            }
        };
        let mut sen = |_s: f64| -> Result<(), Blad> { Ok(()) };
        let wynik = wywolaj(
            &argv,
            &env_pary(&[]),
            t.sciezka(),
            "potomek",
            5,
            Sterowanie {
                ma_konsole: false,
                przerwanie: &mut przerwanie,
                sen: &mut sen,
            },
        );
        assert!(wynik.is_err());
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "czekanie trwało {:?}",
            start.elapsed()
        );
        let przed = fs::read_to_string(&puls).unwrap_or_default();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(fs::read_to_string(&puls).unwrap_or_default(), przed);
    }

    #[test]
    fn drzewa_i_zamki_pnpm_przerywalne() {
        let t = Katalog::nowy();
        let drzewo = t.sciezka().join("drzewo");
        ustaw_plik(&drzewo.join("a.txt"), "12345");
        ustaw_plik(&drzewo.join("pod").join("b.txt"), "123456789");
        let blad = bajty(&drzewo, &mut przerwanie_po(2)).unwrap_err();
        assert!(blad.to_string().contains("przerwano"), "{blad}");
        assert_eq!(bajty(&drzewo, &mut przerwanie_nic()).unwrap(), 14);

        let kopia = t.sciezka().join("do-usuniecia");
        ustaw_plik(&kopia.join("a.txt"), "x");
        assert!(usun_drzewo(&kopia, &mut przerwanie_po(2)).is_err());
        assert!(kopia.exists());
        usun_drzewo(&kopia, &mut przerwanie_nic()).unwrap();
        assert!(!kopia.exists());

        let dist = t.sciezka().join("dist");
        ustaw_plik(&dist.join("index.html"), "x");
        let brand = t.sciezka().join("brand");
        for nazwa in PLIKI_BRANDINGU {
            ustaw_plik(&sciezka_brand(&brand, nazwa), "x");
        }
        assert!(skrot_dista(&dist, &brand, &mut przerwanie_po(2)).is_err());
        assert_eq!(skrot_dista(&dist, &brand, &mut przerwanie_nic()).unwrap().len(), 64);

        let zrodlo = t.sciezka().join("zrodlo");
        ustaw_plik(&zrodlo.join("duzy.bin"), &"a".repeat(200_000));
        let cel = t.sciezka().join("cel");
        assert!(kopiuj_drzewo(&zrodlo, &cel, &mut przerwanie_po(4)).is_err());
        let cel_ok = t.sciezka().join("cel-ok");
        kopiuj_drzewo(&zrodlo, &cel_ok, &mut przerwanie_nic()).unwrap();
        assert_eq!(fs::read_to_string(cel_ok.join("duzy.bin")).unwrap().len(), 200_000);

        let lad = t.sciezka().join("lad");
        ustaw_plik(&lad.join("pnpm-dir-locks").join("abc.lock"), "");
        let nowe = vec![lad.join("pnpm-dir-locks")];
        assert!(zamki_pnpm_usun(&nowe, &mut przerwanie_po(1)).is_err());
        assert!(lad.join("pnpm-dir-locks").exists());
        zamki_pnpm_usun(&nowe, &mut przerwanie_nic()).unwrap();
        assert!(!lad.join("pnpm-dir-locks").exists());

        let checkout = t.sciezka().join("checkout");
        let venv = t
            .sciezka()
            .join("installs")
            .join("k")
            .join("environments")
            .join("g")
            .join("venv");
        ustaw_plik(
            &venv.parent().unwrap().parent().unwrap().join("stary").join("plik"),
            "x",
        );
        let mut op = OpProsty::nowy();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = usun_zbedne_srodowiska(&checkout, &venv, &mut log_cb, &mut przerwanie_po(1), &mut op).unwrap_err();
        assert!(blad.to_string().contains("przerwano"), "{blad}");

        let moduly = t.sciezka().join("moduly");
        ustaw_plik(&moduly.join("node_modules").join("a"), "x");
        let mut op = OpProsty::nowy();
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let blad = usun_node_modules(&moduly, &mut log_cb, &mut przerwanie_po(1), &mut op).unwrap_err();
        assert!(blad.to_string().contains("przerwano"), "{blad}");
    }

    #[test]
    fn pm_nie_gubi_bledu_gdy_sprzatanie_zamkow_tez_zwraca_blad() {
        let t = Katalog::nowy();
        let lad = t.sciezka().join("lad");
        fs::create_dir_all(&lad).unwrap();
        let checkout = t.sciezka().join("checkout");
        let env = env_pary(&[("LOCALAPPDATA", &tekst_sciezki(&lad))]);
        let mut op = OpProsty::nowy();
        op.windows = true;
        op.env = env.clone();
        op.strumien_odp
            .push_back(Err(Blad::komunikat(Rodzaj::Hermes, "pierwotny blad")));
        let mut logi = Vec::new();
        let mut log_cb = |l: &str| loguj(&mut logi, l);
        let mut przerwanie = || -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::System, "blad sprzatania")) };
        let blad = pm(
            "python",
            &[],
            "test",
            &checkout,
            &env,
            &mut log_cb,
            &mut przerwanie,
            &mut op,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("pierwotny blad"), "{blad}");
    }
}
