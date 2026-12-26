//! Telefon testowy z Androidem przez adb (warstwa 2 bramki aplikacji): instalacja, zrzuty, logi i testy wrogie na
//! prawdziwym systemie Android (telefon właściciela przez USB albo Wi-Fi albo emulator z Android Studio).
//!
//! Logika modułu `jarvo skrypt urzadzenie` bez Pythona. Ruch do urządzenia idzie przez trait
//! `Urzadzenie` (wiązanie PyO3 przekazuje wywołania do obiektu Pythona, także podklas i atrap), a procesy i czekanie
//! są przerywalne sygnałem przez parametr `przerwanie`. Ustawienia telefonu opisuje jedna deklaratywna tabela:
//! odczyt, wartości dozwolone, domyślna wartość i polecenia przywrócenia; dziennik przywróceń na dysku zna tylko
//! nazwy ustawień i wartości o znanym kształcie, polecenia składa kod.

pub(crate) use jarvo_fundament::wspolne::{OPISY, Wypis};
use std::collections::HashSet;
use std::ffi::OsStr;
#[cfg(unix)]
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::{limit_czasu, sen_z_przerwaniem, skrot};

pub(crate) const OPIS: &str = r#"Telefon testowy z Androidem przez adb (warstwa 2 bramki aplikacji): instalacja, zrzuty, logi i testy wrogie na
prawdziwym systemie Android (telefon właściciela przez USB albo Wi-Fi albo emulator z Android Studio).

    jarvo skrypt urzadzenie status [--json]                        # czy jest urządzenie, wersja Androida, ekran
    jarvo skrypt urzadzenie zainstaluj <plik.apk>
    jarvo skrypt urzadzenie otworz <pakiet | exp://…>               # aplikacja albo podgląd w Expo Go
    jarvo skrypt urzadzenie zrzut <plik.png>
    jarvo skrypt urzadzenie logi [--pakiet p] [--linie 200]
    jarvo skrypt urzadzenie wrogie <pakiet | exp://…> <outdir> [--tylko duza-czcionka,ciemny,…]
    jarvo skrypt urzadzenie przywroc                                # ustawienia zostawione przez przerwany test

Urządzenie i adb:
- telefon włącza właściciel poleceniem `jarvo android on` (jarvo/android.py: platform-tools przy pierwszym użyciu po
  akceptacji licencji Google). adb z `<stan>/narzedzia.json` (wpis platform-tools; na Linuksie arm64 adb z systemu),
  stan i urządzenie z `<stan>/android.json`; bez wybranego urządzenia bierzemy jedyne gotowe z `adb devices`.
  `jarvo android off` = flota nie używa telefonu (kod 3). Serwer adb startuje z wyjściem do pliku (proces w tle
  dziedziczy uchwyty, potok by nie dostał końca), z ADB_MDNS=0, z logiem serwera w logach Jarva
  (ANDROID_ADB_LOG_PATH z android.json), a na macOS i Linuksie z katalogiem domowym adb w `<stan>/adb-dom` (klucz
  adb Jarva nie trafia do katalogu domowego właściciela) i kluczem adb właściciela w ADB_VENDOR_KEYS (telefon, który
  go zna, nie pyta o zgodę jeszcze raz). `JARVO_ADB` i `JARVO_ANDROID_ADB` z otoczenia wygrywają.

Testy wrogie (każdy: ustawienie → uruchomienie → zrzut → awarie z bufora `crash` i błędy ReactNativeJS → przywrócenie
ustawień): start, duza-czcionka (font_scale 2.0), maly-ekran (720×1280, 320 dpi), ciemny, offline (tryb samolotowy,
Wi-Fi i dane wyłączone; `not_run`, gdy urządzenie nie umie odciąć sieci albo adb idzie do telefonu przez Wi-Fi),
uprawnienia (odebrane wszystkie przyznane, potem oddane), wstecz (dwa razy), smierc-procesu (aplikacja w tle zabita
i przywrócona), swieza-instalacja (dane wyczyszczone; nie dla Expo Go). Wynik: <outdir>/wrogie.json + zrzuty.

Urządzeniem floty bywa prywatny telefon właściciela, więc test zostawia go takim, jakim był:
- przed każdą zmianą ustawienia skrypt odczytuje obecną wartość i zapisuje ją w dzienniku przywróceń na dysku
  (`<stan>/android-przywroc.json`), po teście
  przywraca ją i sprawdza odczytem, także po błędzie adb, przekroczeniu czasu i Ctrl+C. Czego nie przywrócił (telefon
  odłączony w trakcie), przywraca następne polecenie tego skryptu, `jarvo skrypt urzadzenie przywroc` albo `jarvo android off`;
  `wrogie` nie rusza, dopóki takie zaległości są. Dziennik zna tylko ustawienia z listy (USTAWIENIA), a polecenia
  przywrócenia składa kod, nie plik,
- wartości, której nie da się odczytać, na telefonie nie zmienia (test `not_run`); na urządzeniu jednorazowym (emulator
  albo telefon testowy) wraca wtedy do domyślnej,
- nieodwracalne kroki (`pm clear` w swieza-instalacja) tylko na urządzeniu jednorazowym albo na telefonie, który
  właściciel oznaczył jako testowy (`jarvo android on --telefon-testowy`),
- bez śladów: zrzut hierarchii widoku w /data/local/tmp (usuwany od razu), bufor logów bez `logcat -c` (czytany od
  chwili startu testu i tylko dla testowanej aplikacji; na urządzeniu jednorazowym `logcat -c` jak dotąd).
Kody: 0 dobrze, 1 któryś test ma status `blad`, 3 nie ma urządzenia, 4 na telefonie zostały ustawienia zmienione przez
test (lista na stderr i w wrogie.json, `telefon_zmieniony`: powiedz o tym właścicielowi).
"#;

/// Ten kod działa na Windows.
pub(crate) const WINDOWS: bool = jarvo_fundament::sciezki::WINDOWS;
/// Pakiet Expo Go.
pub(crate) const EXPO_GO: &str = "host.exp.exponent";
/// Dziennik przywróceń ustawień telefonu w `<stan>`.
pub(crate) const PLIK_PRZYWROCEN: &str = "android-przywroc.json";
/// Plik hierarchii widoku na urządzeniu, usuwany po odczycie.
pub(crate) const ZRZUT_UI: &str = "/data/local/tmp/jarvo-ui.xml";
/// Limit czasu jednego polecenia przywracającego ustawienie.
pub(crate) const CZAS_PRZYWROCENIA: i64 = 20;
/// Komunikat, jak włączyć telefon testowy.
pub(crate) const WLACZ: &str = "właściciel włącza go poleceniem `jarvo android on` (telefon z debugowaniem USB albo bezprzewodowym, emulator z Android Studio; bramka-aplikacji: references/wrogie.md, „Urządzenie z Androidem”)";
/// Dozwolone tryby nocne Androida.
pub(crate) const NOCNE: [&str; 6] = ["yes", "no", "auto", "custom", "custom_schedule", "custom_bedtime"];
/// Testy wrogie w kolejności uruchamiania.
pub(crate) const SCENARIUSZE: [&str; 9] = [
    "start",
    "duza-czcionka",
    "maly-ekran",
    "ciemny",
    "offline",
    "uprawnienia",
    "wstecz",
    "smierc-procesu",
    "swieza-instalacja",
];
/// Wzór awarii w buforze logów.
pub(crate) const AWARIA_RE: &str =
    r"FATAL EXCEPTION|ANR in|has stopped|przestała działać|Process: \S+, PID|ReactNativeJS.*(Error|Exception)";
/// Wzór serialu adb przez sieć.
pub(crate) const PRZEZ_SIEC: &str = r"^(?:\[[0-9A-Fa-f:.%]+\]|[A-Za-z0-9][A-Za-z0-9.\-]*):\d{1,5}$|\._adb-tls-";
/// Wzór komunikatu adb, po którym urządzenie zniknęło.
pub(crate) const ZNIKNAL: &str = r"not found|offline|no devices|unauthorized|brak odpowiedzi|nie uruchomię";
/// Wartości domyślne, gdy na urządzeniu jednorazowym nie da się odczytać obecnej wartości.
pub(crate) const DOMYSLNE: [(&str, &str); 8] = [
    ("font_scale", "1.0"),
    ("wm_size", "-"),
    ("wm_density", "-"),
    ("noc", "no"),
    ("samolot", "0"),
    ("wifi", "1"),
    ("dane", "1"),
    ("demo_zgoda", "null"),
];
/// Ustawienia, które umiemy odczytać z urządzenia (klucze `CZYTAJ`).
pub(crate) const CZYTAJ_NAZWY: [&str; 8] = [
    "font_scale",
    "wm_size",
    "wm_density",
    "noc",
    "samolot",
    "wifi",
    "dane",
    "demo_zgoda",
];

static LICZBA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,2}(?:\.\d{1,6})?$").unwrap());
static ROZMIAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{2,5}x\d{2,5}$").unwrap());
static GESTOSC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{2,4}$").unwrap());
static PAKIET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)+$").unwrap());
static UPRAWNIENIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)*\.permission\.[A-Za-z0-9_]+$").unwrap());
static AWARIA_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){AWARIA_RE}")).unwrap());
static PRZEZ_SIEC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(PRZEZ_SIEC).unwrap());
static ZNIKNAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ZNIKNAL}")).unwrap());
static NOC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Night mode:\s*(\S+)").unwrap());
static WM_SIZE_FIZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Physical size:\s*\S+").unwrap());
static WM_DENSITY_FIZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Physical density:\s*\S+").unwrap());
static WM_SIZE_NAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Override size:\s*(\S+)").unwrap());
static WM_DENSITY_NAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Override density:\s*(\S+)").unwrap());
static NA_WIERZCHU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:mResumedActivity|topResumedActivity)[^\n]*?\s([\w.]+)/").unwrap());
static TEKST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new("text=\"([^\"]+)\"").unwrap());
static CZAS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d{9,11})(?:\.\d+)?\s").unwrap());
static PRZYZNANE_SEKCJA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"runtime permissions:\s*\n((?:[ \t]+\S.*\n?)*)").unwrap());
static PRZYZNANE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([A-Za-z0-9_.]+\.permission\.[A-Za-z0-9_]+): granted=true").unwrap());
static ZMIEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)changeable|SecurityException|not a runtime").unwrap());
static SIEC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b1 (?:packets )?received").unwrap());

/// Błąd operacji urządzenia: rodzaj wyjątku z oryginału i komunikat po polsku.
#[derive(Debug)]
pub enum BladUrzadzenia {
    Brak(String),
    Zmieniony(String),
    Runtime(String),
    ValueError(String),
    BrakKlucza(String),
    Indeks(String),
    System(Blad),
    Przerwanie(io::Error),
    Python,
}

impl From<Blad> for BladUrzadzenia {
    fn from(blad: Blad) -> Self {
        BladUrzadzenia::System(blad)
    }
}

/// Wynik `Adb.run`: tekst albo bajty (gdy `binarnie=True`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikAdb {
    Tekst(String),
    Bajty(Vec<u8>),
}

/// Warstwa nad adb widziana przez logikę: implementuje ją obiekt Pythona (także podklasa i atrapa).
pub trait Urzadzenie {
    fn sh(&mut self, polecenie: &str, timeout: i64) -> Result<String, BladUrzadzenia>;
    fn run(&mut self, args: &[String], timeout: i64, binarnie: bool) -> Result<WynikAdb, BladUrzadzenia>;
    fn polacz(&mut self) -> Result<(), BladUrzadzenia>;
    fn serial(&mut self) -> Result<Option<String>, BladUrzadzenia>;
    fn korzen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia>;
    fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia>;
    fn zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia>;
    fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia>;
}

/// Stan warstwy adb: wybrane urządzenie, program, otoczenie i dziennik przywróceń.
#[derive(Debug, Clone)]
pub struct AdbDane {
    pub korzen: Option<PathBuf>,
    pub serial: Option<String>,
    pub adb: String,
    pub env: Option<Vec<(String, String)>>,
    pub plik_przywrocen: Option<PathBuf>,
    pub polaczony: bool,
    pub przywrocone_zalegle: Vec<String>,
    pub zalegle: Vec<String>,
}

impl AdbDane {
    /// Konstruktor `Adb`: argumenty jawne wygrywają z otoczeniem i instalacją natywną.
    pub fn nowy(
        serial: Option<String>,
        adb: Option<String>,
        korzen: Option<PathBuf>,
        env: Option<Vec<(String, String)>>,
        adb_natywny_fn: impl FnOnce(&Path) -> Option<String>,
    ) -> AdbDane {
        let korzen = match korzen {
            Some(k) => Some(system::pathlib(k.as_os_str())),
            None => {
                if serial.is_none() || adb.is_none() {
                    korzen_natywny()
                } else {
                    None
                }
            }
        };
        let natywny = korzen.as_ref().and_then(|k| {
            let st = stan_natywny(k);
            match st.get("serial") {
                Some(v) if prawdziwa(v) => Some(tekst_pythona(v)),
                _ => None,
            }
        });
        let serial = serial
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("JARVO_ANDROID_ADB").ok().filter(|s| !s.is_empty()))
            .or(natywny);
        let adb = adb
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("JARVO_ADB").ok().filter(|s| !s.is_empty()))
            .or_else(|| korzen.as_deref().and_then(adb_natywny_fn).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "adb".to_owned());
        let env = match env {
            Some(e) => Some(e),
            None => korzen.as_ref().map(|k| env_adb(k)),
        };
        let plik = plik_przywrocen(korzen.as_deref());
        AdbDane {
            korzen,
            serial,
            adb,
            env,
            plik_przywrocen: plik,
            polaczony: false,
            przywrocone_zalegle: Vec::new(),
            zalegle: Vec::new(),
        }
    }
}

/// Domyślny czas oczekiwania na telefon z `JARVO_ANDROID_CZEKAJ`.
pub fn czekaj_s_z_otoczenia() -> Result<f64, Blad> {
    let tekst = match std::env::var("JARVO_ANDROID_CZEKAJ") {
        Ok(v) => v,
        Err(std::env::VarError::NotPresent) => "6".to_owned(),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "could not convert string to float"));
        }
    };
    jarvo_fundament::json::parsuj::<f64>(&tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(&tekst)),
        )
    })
}

/// Korzeń instalacji natywnej Jarva (`JARVO_ROOT` z `program/current.json`), albo None.
pub(crate) fn korzen_natywny() -> Option<PathBuf> {
    let k = std::env::var("JARVO_ROOT").ok().filter(|s| !s.is_empty())?;
    let p = system::pathlib(OsStr::new(&k));
    if zlacz_wiele(&p, &["program", "current.json"]).is_file() {
        Some(p)
    } else {
        None
    }
}

/// `<stan>/android.json` z `jarvo android on|off`: wlaczony, serial, wifi, telefon_testowy, log_adb.
pub(crate) fn stan_natywny(korzen: &Path) -> Value {
    wczytaj_json(&zlacz_wiele(korzen, &["stan", "android.json"]))
}

fn platform_tools(korzen: &Path) -> Value {
    let w = wczytaj_json(&zlacz_wiele(korzen, &["stan", "narzedzia.json"]));
    match w.get("platform-tools") {
        Some(v) if v.is_object() => v.clone(),
        _ => Value::Object(Map::new()),
    }
}

/// adb z platform-tools instalacji; Linux arm64: z systemu.
pub fn adb_natywny(korzen: &Path) -> Option<String> {
    let w = platform_tools(korzen);
    let lista: Vec<Value> = match w.get("bin") {
        Some(Value::Array(a)) if !a.is_empty() => a.clone(),
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => a.clone(),
            _ => vec![v.clone()],
        },
        _ => vec![w.get("katalog").cloned().unwrap_or(Value::Null)],
    };
    for k in lista {
        if !prawdziwa(&k) {
            continue;
        }
        let s = tekst_pythona(&k);
        let p = system::pathlib(OsStr::new(&s)).join(if WINDOWS { "adb.exe" } else { "adb" });
        let p = system::pathlib(p.as_os_str());
        if p.is_file() {
            return Some(tekst_sciezki(&p));
        }
    }
    if system::SYS_PLATFORM.starts_with("linux")
        && matches!(system::maszyna().to_lowercase().as_str(), "aarch64" | "arm64")
    {
        return przenosne::program(OsStr::new("adb"), None).map(|p| p.to_string_lossy().into_owned());
    }
    None
}

#[cfg(unix)]
fn dom_z_bazy() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStringExt;

    // SAFETY: zeroed passwd jest poprawną wartością przed wypełnieniem przez getpwuid_r.
    let mut wpis: libc::passwd = unsafe { std::mem::zeroed() };
    let mut wynik: *mut libc::passwd = std::ptr::null_mut();
    let mut bufor: Vec<libc::c_char> = vec![0; 16384];
    // SAFETY: getpwuid_r dostaje poprawne wskaźniki na strukturę, bufor i wynik.
    let kod = unsafe { libc::getpwuid_r(libc::getuid(), &mut wpis, bufor.as_mut_ptr(), bufor.len(), &mut wynik) };
    if kod != 0 || wynik.is_null() || wpis.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir wskazuje napis zakończony zerem w buforze, który jeszcze żyje.
    let bajty = unsafe { CStr::from_ptr(wpis.pw_dir) }.to_bytes().to_vec();
    Some(system::pathlib(OsString::from_vec(bajty).as_os_str()))
}

/// `~/.android/adbkey` z katalogu domowego konta (POSIX; nie z HOME profilu agenta).
pub(crate) fn klucz_wlasciciela() -> Option<PathBuf> {
    if WINDOWS {
        return None;
    }
    #[cfg(unix)]
    {
        let dom = dom_z_bazy()?;
        Some(system::pathlib(dom.join(".android").join("adbkey").as_os_str()))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// HOME adb na macOS i Linuksie: `<stan>/adb-dom`; Windows: None.
pub(crate) fn dom_adb(korzen: &Path) -> Option<PathBuf> {
    if WINDOWS {
        None
    } else {
        Some(zlacz_wiele(korzen, &["stan", "adb-dom"]))
    }
}

fn set_env(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

/// Otoczenie adb instalacji natywnej: zmienne platform-tools, ADB_MDNS=0, HOME adb Jarva, log serwera i klucz
/// właściciela w ADB_VENDOR_KEYS.
pub(crate) fn env_adb(korzen: &Path) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect();
    let pt = platform_tools(korzen);
    if let Some(Value::Object(mapa)) = pt.get("env") {
        for (k, v) in mapa {
            set_env(&mut env, k, &tekst_pythona(v));
        }
    }
    if !env.iter().any(|(k, _)| k == "ADB_MDNS") {
        env.push(("ADB_MDNS".to_owned(), "0".to_owned()));
    }
    if let Some(dom) = dom_adb(korzen) {
        set_env(&mut env, "HOME", &tekst_sciezki(&dom));
    }
    let log = match stan_natywny(korzen).get("log_adb") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let log_plik = system::pathlib(OsStr::new(&log));
    if !log.is_empty() && system::isabs(OsStr::new(&log)) && rodzic_pathlib(&log_plik).is_dir() {
        set_env(&mut env, "ANDROID_ADB_LOG_PATH", &log);
    }
    if let Some(klucz) = klucz_wlasciciela()
        && klucz.is_file()
    {
        let separator = if WINDOWS { ';' } else { ':' };
        let obecne = env
            .iter()
            .find(|(k, _)| k == "ADB_VENDOR_KEYS")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let mut wynik: Vec<String> = Vec::new();
        for x in obecne
            .split(separator)
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
            .chain(std::iter::once(tekst_sciezki(&klucz)))
        {
            if !wynik.contains(&x) {
                wynik.push(x);
            }
        }
        let sep = if WINDOWS { ";" } else { ":" };
        set_env(&mut env, "ADB_VENDOR_KEYS", &wynik.join(sep));
    }
    env
}

#[cfg(unix)]
fn dostep_do_zapisu(p: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(c) = CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: c to poprawny napis C zakończony zerem.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn dostep_do_zapisu(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

/// Dziennik przywróceń: `<stan>/android-przywroc.json`, albo `<JARVO_DATA_DIR>/state/android-przywroc.json`.
pub(crate) fn plik_przywrocen(korzen: Option<&Path>) -> Option<PathBuf> {
    if let Some(korzen) = korzen {
        return Some(zlacz_wiele(korzen, &["stan", PLIK_PRZYWROCEN]));
    }
    let dane = std::env::var("JARVO_DATA_DIR").ok().filter(|s| !s.is_empty())?;
    let dane = system::pathlib(OsStr::new(&dane));
    let stan = zlacz_wiele(&dane, &["state"]);
    if stan.is_dir() && dostep_do_zapisu(&stan) {
        Some(zlacz_wiele(&stan, &[PLIK_PRZYWROCEN]))
    } else {
        None
    }
}

fn strerror_or(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn python_oserror(e: &io::Error, sciezka: &str) -> String {
    match e.raw_os_error() {
        Some(kod) => format!("[Errno {}] {}: '{}'", kod, system::opis_bledu(kod), sciezka),
        None => e.to_string(),
    }
}

fn skroc_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn ostatnie_znaki(s: &str, n: usize) -> String {
    let wszystkie: Vec<char> = s.chars().collect();
    let start = wszystkie.len().saturating_sub(n);
    wszystkie[start..].iter().collect()
}

fn sen(sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladUrzadzenia> {
    sen_z_przerwaniem(sekundy, przerwanie).map_err(|blad| match blad {
        Blad::System { zrodlo, .. } => BladUrzadzenia::Przerwanie(zrodlo),
        inne => BladUrzadzenia::System(inne),
    })
}

enum WynikUruchomienia {
    Zakonczony { kod: i32, stdout: Vec<u8>, stderr: Vec<u8> },
    Przekroczony,
    NieUruchomiono(io::Error),
}

fn uruchom_proces(
    argv: &[String],
    env: Option<&[(String, String)]>,
    timeout_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikUruchomienia, io::Error> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if let Some(env) = env {
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k, v);
        }
    }
    let limit = limit_czasu(timeout_s);
    let mut sen_cb = jarvo_fundament::proces::spij::<io::Error>;
    let wynik = jarvo_fundament::proces::wynik::<io::Error>(&mut cmd, limit, false, None, przerwanie, &mut sen_cb)?;
    Ok(match wynik {
        Ok(Some(out)) => WynikUruchomienia::Zakonczony {
            kod: jarvo_fundament::proces::kod(out.status),
            stdout: out.stdout,
            stderr: out.stderr,
        },
        Ok(None) => WynikUruchomienia::Przekroczony,
        Err(e) => WynikUruchomienia::NieUruchomiono(e),
    })
}

enum WynikDoPliku {
    Zakonczony { kod: i32, wyjscie: Vec<u8> },
    Przekroczony,
    NieUruchomiono(io::Error),
}

fn plik_tymczasowy() -> io::Result<(File, PathBuf)> {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let katalog = std::env::temp_dir();
    for _ in 0..1000 {
        let nr = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let sciezka = katalog.join(format!(".jarvo-adb-{}-{}.tmp", std::process::id(), nr));
        let mut opcje = OpenOptions::new();
        opcje.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&sciezka) {
            Ok(f) => return Ok((f, sciezka)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "brak nazwy pliku tymczasowego",
    ))
}

fn uruchom_do_pliku_wew(
    plik: &mut File,
    argv: &[String],
    env: Option<&[(String, String)]>,
    timeout_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikDoPliku, BladUrzadzenia> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if let Some(env) = env {
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k, v);
        }
    }
    cmd.stdin(Stdio::null());
    let out = plik
        .try_clone()
        .map_err(|e| BladUrzadzenia::System(Blad::bez_sciezki(e)))?;
    let err = plik
        .try_clone()
        .map_err(|e| BladUrzadzenia::System(Blad::bez_sciezki(e)))?;
    cmd.stdout(Stdio::from(out));
    cmd.stderr(Stdio::from(err));
    let mut dziecko = match cmd.spawn() {
        Ok(d) => d,
        Err(e) => return Ok(WynikDoPliku::NieUruchomiono(e)),
    };
    let limit = limit_czasu(timeout_s);
    let start = Instant::now();
    loop {
        przerwanie().map_err(BladUrzadzenia::Przerwanie)?;
        match dziecko.try_wait() {
            Ok(Some(status)) => {
                let kod = jarvo_fundament::proces::kod(status);
                plik.seek(SeekFrom::Start(0))
                    .map_err(|e| BladUrzadzenia::System(Blad::bez_sciezki(e)))?;
                let mut dane = Vec::new();
                plik.read_to_end(&mut dane)
                    .map_err(|e| BladUrzadzenia::System(Blad::bez_sciezki(e)))?;
                return Ok(WynikDoPliku::Zakonczony { kod, wyjscie: dane });
            }
            Ok(None) => {}
            Err(e) => return Err(BladUrzadzenia::System(Blad::bez_sciezki(e))),
        }
        if start.elapsed() >= limit {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Ok(WynikDoPliku::Przekroczony);
        }
        sen(0.01, przerwanie)?;
    }
}

fn uruchom_do_pliku(
    argv: &[String],
    env: Option<&[(String, String)]>,
    timeout_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikDoPliku, BladUrzadzenia> {
    let (mut plik, sciezka) = plik_tymczasowy().map_err(|e| BladUrzadzenia::System(Blad::bez_sciezki(e)))?;
    let wynik = uruchom_do_pliku_wew(&mut plik, argv, env, timeout_s, przerwanie);
    drop(plik);
    let _ = fs::remove_file(&sciezka);
    wynik
}

/// `Adb.run`: polecenie `[adb, "-s", serial, *args]`, błąd procesu jako RuntimeError.
pub fn run_adb(
    dane: &AdbDane,
    args: &[String],
    timeout: i64,
    binarnie: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikAdb, BladUrzadzenia> {
    if timeout < 0 {
        return Err(BladUrzadzenia::ValueError("timeout must be non-negative".to_owned()));
    }
    let mut argv = vec![
        dane.adb.clone(),
        "-s".to_owned(),
        dane.serial.clone().unwrap_or_default(),
    ];
    argv.extend(args.iter().cloned());
    match uruchom_proces(&argv, dane.env.as_deref(), timeout as f64, przerwanie) {
        Err(e) => Err(BladUrzadzenia::Przerwanie(e)),
        Ok(WynikUruchomienia::Przekroczony) => Err(BladUrzadzenia::Runtime(format!(
            "adb {}: brak odpowiedzi po {} s (telefon odłączony?)",
            skroc_znaki(&args.join(" "), 120),
            timeout
        ))),
        Ok(WynikUruchomienia::NieUruchomiono(e)) => Err(BladUrzadzenia::Runtime(format!(
            "adb: nie uruchomię {} ({})",
            dane.adb,
            strerror_or(&e)
        ))),
        Ok(WynikUruchomienia::Zakonczony { kod, stdout, stderr }) => {
            if kod != 0 {
                let tekst = String::from_utf8_lossy(&stderr);
                let tekst = skroc_znaki(system::py_strip(&tekst), 300);
                return Err(BladUrzadzenia::Runtime(format!("adb {}: {}", args.join(" "), tekst)));
            }
            if binarnie {
                Ok(WynikAdb::Bajty(stdout))
            } else {
                Ok(WynikAdb::Tekst(String::from_utf8_lossy(&stdout).into_owned()))
            }
        }
    }
}

struct WynikTekst {
    stdout: String,
    stderr: String,
}

fn adb_tekst(
    dane: &AdbDane,
    args: &[String],
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikTekst, BladUrzadzenia> {
    let mut argv = vec![dane.adb.clone()];
    argv.extend(args.iter().cloned());
    match uruchom_proces(&argv, dane.env.as_deref(), timeout as f64, przerwanie) {
        Err(e) => Err(BladUrzadzenia::Przerwanie(e)),
        Ok(WynikUruchomienia::Przekroczony) => {
            let rada = if dane.korzen.is_some() {
                WLACZ
            } else {
                "urządzenie floty nie odpowiada (jarvo android status)"
            };
            Err(BladUrzadzenia::Brak(format!(
                "adb {}: brak odpowiedzi po {} s; {}",
                args.join(" "),
                timeout,
                rada
            )))
        }
        Ok(WynikUruchomienia::NieUruchomiono(e)) => Err(BladUrzadzenia::Brak(format!(
            "nie uruchomię {} ({})",
            dane.adb,
            strerror_or(&e)
        ))),
        Ok(WynikUruchomienia::Zakonczony { stdout, stderr, .. }) => Ok(WynikTekst {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }),
    }
}

fn serwer(dane: &AdbDane, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladUrzadzenia> {
    if let Some(korzen) = dane.korzen.as_deref()
        && let Some(dom) = dom_adb(korzen)
    {
        let home = dane
            .env
            .as_ref()
            .and_then(|e| e.iter().find(|(k, _)| k == "HOME").map(|(_, v)| v.as_str()));
        let dom_tekst = tekst_sciezki(&dom);
        if home == Some(dom_tekst.as_str()) {
            fs::create_dir_all(&dom).map_err(|e| BladUrzadzenia::System(Blad::systemu(e, &dom)))?;
        }
    }
    let argv = vec![dane.adb.clone(), "start-server".to_owned()];
    let (kod, wyjscie) = match uruchom_do_pliku(&argv, dane.env.as_deref(), 60.0, przerwanie)? {
        WynikDoPliku::NieUruchomiono(e) => {
            return Err(BladUrzadzenia::Brak(format!(
                "serwer adb nie wstał ({}); {}",
                python_oserror(&e, &dane.adb),
                WLACZ
            )));
        }
        WynikDoPliku::Przekroczony => {
            return Err(BladUrzadzenia::Brak(format!(
                "serwer adb nie wstał (Command '{:?}' timed out after 60 seconds); {}",
                argv, WLACZ
            )));
        }
        WynikDoPliku::Zakonczony { kod, wyjscie } => (kod, wyjscie),
    };
    let wyjscie = system::py_strip(&String::from_utf8_lossy(&wyjscie)).to_owned();
    if kod != 0 {
        return Err(BladUrzadzenia::Brak(format!(
            "serwer adb nie wstał (kod {}: {}); {}",
            kod,
            ostatnie_znaki(&wyjscie, 200),
            WLACZ
        )));
    }
    if let Some(korzen) = dane.korzen.as_deref() {
        let st = stan_natywny(korzen);
        if let Some(wifi_v) = st.get("wifi")
            && prawdziwa(wifi_v)
        {
            let wifi = tekst_pythona(wifi_v);
            let serial = dane.serial.as_deref();
            if serial.is_none() || serial == Some(wifi.as_str()) {
                adb_tekst(dane, &["connect".to_owned(), wifi], 20, przerwanie)?;
            }
        }
    }
    Ok(())
}

fn jedyne(dane: &AdbDane, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, BladUrzadzenia> {
    let r = adb_tekst(dane, &["devices".to_owned()], 20, przerwanie)?;
    let linie = jarvo_fundament::tekst::linie(&r.stdout);
    let wiersze: Vec<Vec<&str>> = linie
        .iter()
        .skip(1)
        .filter(|w| !system::py_strip(w).is_empty() && !w.starts_with('*'))
        .map(|w| system::py_split(w).collect())
        .collect();
    let gotowe: Vec<&str> = wiersze
        .iter()
        .filter(|w| w.len() >= 2 && w[1] == "device")
        .map(|w| w[0])
        .collect();
    if gotowe.len() == 1 {
        return Ok(gotowe[0].to_owned());
    }
    if !gotowe.is_empty() {
        return Err(BladUrzadzenia::Brak(format!(
            "kilka urządzeń ({}): właściciel wybiera urządzenie floty poleceniem `jarvo android on --urzadzenie SERIAL`",
            gotowe.join(", ")
        )));
    }
    let inne = wiersze
        .iter()
        .map(|w| w.iter().take(2).cloned().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(", ");
    let mut tekst = String::from("nie widzę telefonu");
    if !inne.is_empty() {
        tekst.push_str(&format!(" ({inne}: odblokuj telefon i zaakceptuj na nim debugowanie)"));
    }
    tekst.push_str(&format!("; {WLACZ}"));
    Err(BladUrzadzenia::Brak(tekst))
}

/// Połączenie z urządzeniem: kontrole instalacji, serwer adb, jedyne urządzenie, connect i get-state.
pub fn przygotuj_polaczenie(
    dane: &mut AdbDane,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladUrzadzenia> {
    if let Some(korzen) = dane.korzen.as_deref()
        && std::env::var("JARVO_ANDROID_ADB")
            .ok()
            .filter(|s| !s.is_empty())
            .is_none()
    {
        let st = stan_natywny(korzen);
        if !st.get("wlaczony").map(prawdziwa).unwrap_or(false) {
            let opis = if prawdziwa(&st) {
                "wyłączony (jarvo android off)"
            } else {
                "nie jest włączony"
            };
            return Err(BladUrzadzenia::Brak(format!("telefon testowy {opis}; {WLACZ}")));
        }
    }
    if przenosne::program(OsStr::new(&dane.adb), None).is_none() && !Path::new(&dane.adb).exists() {
        return Err(BladUrzadzenia::Brak(format!(
            "brak adb w instalacji Jarva (platform-tools pobiera `jarvo android on` po akceptacji licencji Google); {WLACZ}"
        )));
    }
    if dane.korzen.is_some() {
        serwer(dane, przerwanie)?;
        if dane.serial.as_deref().filter(|s| !s.is_empty()).is_none() {
            let s = jedyne(dane, przerwanie)?;
            dane.serial = Some(s);
        }
    }
    let serial = match dane.serial.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => s.to_owned(),
        None => {
            return Err(BladUrzadzenia::Brak(format!(
                "nie wskazano urządzenia Android; {WLACZ}"
            )));
        }
    };
    if serial.contains(':') {
        adb_tekst(dane, &["connect".to_owned(), serial.clone()], 20, przerwanie)?;
    }
    let stan = adb_tekst(
        dane,
        &["-s".to_owned(), serial.clone(), "get-state".to_owned()],
        20,
        przerwanie,
    )?;
    if system::py_strip(&stan.stdout) != "device" {
        let zrodlo = if stan.stderr.is_empty() {
            &stan.stdout
        } else {
            &stan.stderr
        };
        let opis = skroc_znaki(system::py_strip(zrodlo), 200);
        return Err(BladUrzadzenia::Brak(format!(
            "urządzenie {serial} niedostępne ({opis}); {WLACZ}"
        )));
    }
    dane.polaczony = true;
    Ok(())
}

fn ostatnia(tekst: &str) -> String {
    let linie = jarvo_fundament::tekst::linie(tekst);
    linie
        .into_iter()
        .map(system::py_strip)
        .rfind(|x| !x.is_empty())
        .unwrap_or("")
        .to_owned()
}

fn pole_wpisu<'a>(w: &'a Value, klucz: &str) -> Option<&'a Value> {
    w.as_object().and_then(|m| m.get(klucz))
}

fn pole_tekst(w: &Value, klucz: &str) -> String {
    match pole_wpisu(w, klucz) {
        Some(v) => tekst_pythona(v),
        None => "None".to_owned(),
    }
}

fn opis_opisu(u: &str) -> String {
    OPISY
        .iter()
        .find(|(k, _)| *k == u)
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| u.to_owned())
}

/// Polecenia `adb shell` przywracające ustawienie do wartości sprzed testu; ValueError dla nieznanych kształtów.
pub(crate) fn polecenia_przywrocenia(ustawienie: &str, wartosc: &str) -> Result<Vec<String>, BladUrzadzenia> {
    let v = wartosc;
    let wynik = match ustawienie {
        "font_scale" if v == "null" || LICZBA_RE.is_match(v) => vec![if v == "null" {
            "settings delete system font_scale".to_owned()
        } else {
            format!("settings put system font_scale {v}")
        }],
        "wm_size" if v == "-" || ROZMIAR_RE.is_match(v) => vec![if v == "-" {
            "wm size reset".to_owned()
        } else {
            format!("wm size {v}")
        }],
        "wm_density" if v == "-" || GESTOSC_RE.is_match(v) => vec![if v == "-" {
            "wm density reset".to_owned()
        } else {
            format!("wm density {v}")
        }],
        "noc" if NOCNE.contains(&v) => vec![format!("cmd uimode night {v}")],
        "samolot" if v == "0" || v == "1" => vec![format!(
            "cmd connectivity airplane-mode {}",
            if v == "1" { "enable" } else { "disable" }
        )],
        "wifi" if v == "0" || v == "1" => vec![format!("svc wifi {}", if v == "1" { "enable" } else { "disable" })],
        "dane" if v == "0" || v == "1" => vec![format!("svc data {}", if v == "1" { "enable" } else { "disable" })],
        "demo_zgoda" if v == "0" || v == "1" || v == "null" => vec![if v == "null" {
            "settings delete global sysui_demo_allowed".to_owned()
        } else {
            format!("settings put global sysui_demo_allowed {v}")
        }],
        "demo" => vec!["am broadcast -a com.android.systemui.demo -e command exit".to_owned()],
        "uprawnienie" => {
            let (pakiet, upr) = v.split_once(' ').unwrap_or((v, ""));
            if PAKIET_RE.is_match(pakiet) && UPRAWNIENIE_RE.is_match(upr) {
                vec![format!("pm grant {pakiet} {upr}")]
            } else {
                return Err(BladUrzadzenia::ValueError(format!(
                    "nieznane ustawienie albo wartość w dzienniku przywróceń: {ustawienie}={}",
                    system::repr_napisu(v)
                )));
            }
        }
        _ => {
            return Err(BladUrzadzenia::ValueError(format!(
                "nieznane ustawienie albo wartość w dzienniku przywróceń: {ustawienie}={}",
                system::repr_napisu(v)
            )));
        }
    };
    Ok(wynik)
}

/// Opis wpisu dziennika przywróceń do komunikatu użytkownika.
pub(crate) fn opis(wpis: &Value) -> String {
    let u = pole_tekst(wpis, "ustawienie");
    let v = pole_tekst(wpis, "wartosc");
    if u == "uprawnienie" {
        let upr = v.split_once(' ').map(|(_, r)| r).unwrap_or("");
        return format!("{} {upr}", opis_opisu(&u));
    }
    if u == "demo" {
        return opis_opisu(&u);
    }
    let bylo = if v == "-" || v == "null" {
        "domyślne"
    } else {
        v.as_str()
    };
    format!("{} (było: {bylo})", opis_opisu(&u))
}

/// Czy wpis dziennika ma znane ustawienie i kształt wartości.
pub(crate) fn znany(wpis: &Value) -> bool {
    let u = pole_tekst(wpis, "ustawienie");
    let v = pole_tekst(wpis, "wartosc");
    polecenia_przywrocenia(&u, &v).is_ok()
}

fn ustawienie_z_dozwolonymi(
    adb: &mut dyn Urzadzenie,
    polecenie: &str,
    dozwolone: Option<&[&str]>,
) -> Result<Option<String>, BladUrzadzenia> {
    let v = ostatnia(&adb.sh(polecenie, 60)?);
    match dozwolone {
        None => {
            if v == "null" || LICZBA_RE.is_match(&v) {
                Ok(Some(v))
            } else {
                Ok(None)
            }
        }
        Some(lista) => {
            if lista.iter().any(|x| *x == v) {
                Ok(Some(v))
            } else {
                Ok(None)
            }
        }
    }
}

fn wm(adb: &mut dyn Urzadzenie, co: &str) -> Result<Option<String>, BladUrzadzenia> {
    let out = adb.sh(&format!("wm {co}"), 60)?;
    let (fiz, nad) = if co == "size" {
        (&*WM_SIZE_FIZ, &*WM_SIZE_NAD)
    } else {
        (&*WM_DENSITY_FIZ, &*WM_DENSITY_NAD)
    };
    if !fiz.is_match(&out) {
        return Ok(None);
    }
    let Some(m) = nad.captures(&out) else {
        return Ok(Some("-".to_owned()));
    };
    let v = m.get(1).map(|x| x.as_str()).unwrap_or("");
    let wzor = if co == "size" { &*ROZMIAR_RE } else { &*GESTOSC_RE };
    if wzor.is_match(v) {
        Ok(Some(v.to_owned()))
    } else {
        Ok(None)
    }
}

/// Odczyt surowej wartości ustawienia z urządzenia (None, gdy nie da się jej odczytać).
pub(crate) fn czytaj_ustawienie(adb: &mut dyn Urzadzenie, ustawienie: &str) -> Result<Option<String>, BladUrzadzenia> {
    match ustawienie {
        "font_scale" => ustawienie_z_dozwolonymi(adb, "settings get system font_scale", None),
        "wm_size" => wm(adb, "size"),
        "wm_density" => wm(adb, "density"),
        "noc" => {
            let out = adb.sh("cmd uimode night", 60)?;
            match NOC_RE.captures(&out) {
                Some(m) => {
                    let v = m.get(1).map(|x| x.as_str()).unwrap_or("");
                    if NOCNE.contains(&v) {
                        Ok(Some(v.to_owned()))
                    } else {
                        Ok(None)
                    }
                }
                None => Ok(None),
            }
        }
        "samolot" => ustawienie_z_dozwolonymi(adb, "settings get global airplane_mode_on", Some(&["0", "1"])),
        "wifi" => {
            let v = ostatnia(&adb.sh("settings get global wifi_on", 60)?);
            let wynik = match v.as_str() {
                "0" | "3" => Some("0"),
                "1" | "2" => Some("1"),
                _ => None,
            };
            Ok(wynik.map(str::to_owned))
        }
        "dane" => ustawienie_z_dozwolonymi(adb, "settings get global mobile_data", Some(&["0", "1"])),
        "demo_zgoda" => {
            ustawienie_z_dozwolonymi(adb, "settings get global sysui_demo_allowed", Some(&["0", "1", "null"]))
        }
        _ => Err(BladUrzadzenia::BrakKlucza(ustawienie.to_owned())),
    }
}

fn rowne(ustawienie: &str, teraz: Option<&str>, ma_byc: &str) -> Result<bool, BladUrzadzenia> {
    let Some(teraz) = teraz else {
        return Ok(false);
    };
    if ustawienie == "font_scale" && teraz != "null" && ma_byc != "null" {
        let a: f64 = teraz.parse().map_err(|_| {
            BladUrzadzenia::ValueError(format!(
                "could not convert string to float: {}",
                system::repr_napisu(teraz)
            ))
        })?;
        let b: f64 = ma_byc.parse().map_err(|_| {
            BladUrzadzenia::ValueError(format!(
                "could not convert string to float: {}",
                system::repr_napisu(ma_byc)
            ))
        })?;
        return Ok((a - b).abs() < 1e-6);
    }
    Ok(teraz == ma_byc)
}

/// `(wartość, odczytana)`: obecna wartość ustawienia; na urządzeniu jednorazowym domyślna, gdy nieczytelna.
pub fn odczytaj(
    adb: &mut dyn Urzadzenie,
    ustawienie: &str,
    jednorazowe: bool,
) -> Result<(Option<String>, bool), BladUrzadzenia> {
    let v = match czytaj_ustawienie(adb, ustawienie) {
        Ok(v) => v,
        Err(BladUrzadzenia::Runtime(_)) => None,
        Err(e) => return Err(e),
    };
    if let Some(v) = v {
        return Ok((Some(v), true));
    }
    let dom = if jednorazowe {
        DOMYSLNE
            .iter()
            .find(|(k, _)| *k == ustawienie)
            .map(|(_, v)| (*v).to_owned())
    } else {
        None
    };
    Ok((dom, false))
}

fn przyznane(adb: &mut dyn Urzadzenie, pakiet: &str) -> Result<Vec<String>, BladUrzadzenia> {
    let out = adb.sh(&format!("dumpsys package {pakiet}"), 60)?;
    let zakres = match PRZYZNANE_SEKCJA_RE.captures(&out) {
        Some(m) => m.get(1).map(|x| x.as_str()).unwrap_or(""),
        None => out.as_str(),
    };
    let mut lista: Vec<String> = PRZYZNANE_RE
        .captures_iter(zakres)
        .filter_map(|m| m.get(1).map(|x| x.as_str().to_owned()))
        .collect();
    lista.sort();
    lista.dedup();
    Ok(lista)
}

/// Czy ustawienie ma już wartość sprzed testu (odczyt z urządzenia).
pub(crate) fn przywrocone(adb: &mut dyn Urzadzenie, ustawienie: &str, wartosc: &str) -> Result<bool, BladUrzadzenia> {
    if ustawienie == "uprawnienie" {
        let (pakiet, upr) = wartosc.split_once(' ').unwrap_or((wartosc, ""));
        let lista = przyznane(adb, pakiet)?;
        return Ok(lista.iter().any(|x| x == upr));
    }
    if CZYTAJ_NAZWY.contains(&ustawienie) {
        let teraz = czytaj_ustawienie(adb, ustawienie)?;
        return rowne(ustawienie, teraz.as_deref(), wartosc);
    }
    Ok(true)
}

fn wczytaj_przywrocenia(plik: Option<&Path>) -> Map<String, Value> {
    let Some(plik) = plik else {
        return Map::new();
    };
    let d = wczytaj_json(plik);
    let mut wynik = Map::new();
    if let Value::Object(mapa) = d {
        for (k, v) in mapa {
            if let Value::Array(lista) = v {
                let filtrowane: Vec<Value> = lista.into_iter().filter(|w| w.is_object()).collect();
                wynik.insert(k, Value::Array(filtrowane));
            }
        }
    }
    wynik
}

fn zapisz_przywrocenia(plik: Option<&Path>, dane: &Map<String, Value>) -> Result<(), BladUrzadzenia> {
    let Some(plik) = plik else {
        return Ok(());
    };
    let mut filtrowane = Map::new();
    for (k, v) in dane {
        if prawdziwa(v) {
            filtrowane.insert(k.clone(), v.clone());
        }
    }
    if filtrowane.is_empty() {
        return match przenosne::usun_plik(plik) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(BladUrzadzenia::System(Blad::systemu(e, plik))),
        };
    }
    let tekst = format!("{}\n", dumps(&Value::Object(filtrowane), false, false, Some(2)));
    przenosne::zapisz_tekst(plik, &tekst, None).map_err(BladUrzadzenia::System)
}

/// Wpisy dziennika przywróceń dla tego urządzenia (także nieznane: przywracanie je pomija i usuwa).
pub(crate) fn zalegle_przywrocenia(adb: &mut dyn Urzadzenie) -> Result<Vec<Value>, BladUrzadzenia> {
    let plik = adb.plik_przywrocen()?;
    let dane = wczytaj_przywrocenia(plik.as_deref());
    let serial = adb.serial()?.filter(|s| !s.is_empty()).unwrap_or_default();
    match dane.get(&serial) {
        Some(Value::Array(lista)) => Ok(lista.clone()),
        _ => Ok(Vec::new()),
    }
}

fn nowy_id() -> Result<String, BladUrzadzenia> {
    let mut bajty = [0u8; 16];
    getrandom::getrandom(&mut bajty).map_err(|e| {
        let blad = io::Error::other(format!("nie udało się wylosować UUID: {e}"));
        BladUrzadzenia::System(Blad::bez_sciezki(blad))
    })?;
    bajty[6] = (bajty[6] & 0x0f) | 0x40;
    bajty[8] = (bajty[8] & 0x3f) | 0x80;
    Ok(skrot::hex(&bajty))
}

fn teraz_lokalny() -> String {
    jarvo_logika_instalacji::hermes::teraz().chars().take(19).collect()
}

/// `Zmiany.zmien`: zapis wartości sprzed zmiany i wykonanie poleceń, z cofnięciem wpisu, gdy nic się nie zmieniło.
pub fn zmien_wpis(
    adb: &mut dyn Urzadzenie,
    wpisy: &mut Vec<Value>,
    test: &str,
    ustawienie: &str,
    wartosc: &str,
    polecenia: &[String],
    sprawdz: bool,
) -> Result<(), BladUrzadzenia> {
    polecenia_przywrocenia(ustawienie, wartosc)?;
    let mut wpis = Map::new();
    wpis.insert("id".to_owned(), Value::String(nowy_id()?));
    wpis.insert("ustawienie".to_owned(), Value::String(ustawienie.to_owned()));
    wpis.insert("wartosc".to_owned(), Value::String(wartosc.to_owned()));
    wpis.insert("sprawdz".to_owned(), Value::Bool(sprawdz));
    wpis.insert("test".to_owned(), Value::String(test.to_owned()));
    wpis.insert("kiedy".to_owned(), Value::String(teraz_lokalny()));
    let wpis = Value::Object(wpis);
    let plik = adb.plik_przywrocen()?;
    let mut dane = wczytaj_przywrocenia(plik.as_deref());
    let serial = adb.serial()?.filter(|s| !s.is_empty()).unwrap_or_default();
    if !matches!(dane.get(&serial), Some(Value::Array(_))) {
        dane.insert(serial.clone(), Value::Array(Vec::new()));
    }
    if let Some(Value::Array(lista)) = dane.get_mut(&serial) {
        lista.push(wpis.clone());
    }
    zapisz_przywrocenia(plik.as_deref(), &dane)?;
    wpisy.push(wpis.clone());
    let mut blad_sh: Option<BladUrzadzenia> = None;
    for p in polecenia {
        if let Err(e) = adb.sh(p, 60) {
            blad_sh = Some(e);
            break;
        }
    }
    if let Some(blad) = blad_sh {
        if matches!(blad, BladUrzadzenia::Runtime(_)) {
            let czytelne = CZYTAJ_NAZWY.contains(&ustawienie) || ustawienie == "uprawnienie";
            let mut bez_zmiany = false;
            if sprawdz && czytelne {
                match przywrocone(adb, ustawienie, wartosc) {
                    Ok(v) => bez_zmiany = v,
                    Err(BladUrzadzenia::Runtime(_)) => bez_zmiany = false,
                    Err(e) => return Err(e),
                }
            }
            if bez_zmiany {
                if let Some(pozycja) = wpisy.iter().rposition(|w| w == &wpis) {
                    wpisy.remove(pozycja);
                }
                let mut dane2 = wczytaj_przywrocenia(plik.as_deref());
                let mut lista = match dane2.get(&serial) {
                    Some(Value::Array(a)) => a.clone(),
                    _ => Vec::new(),
                };
                lista.retain(|w| pole_wpisu(w, "id") != pole_wpisu(&wpis, "id"));
                dane2.insert(serial.clone(), Value::Array(lista));
                zapisz_przywrocenia(plik.as_deref(), &dane2)?;
            }
        }
        return Err(blad);
    }
    Ok(())
}

fn przywroc_wpisy_wew(adb: &mut dyn Urzadzenie, wpisy: &[Value]) -> Result<(Vec<Value>, Vec<usize>), BladUrzadzenia> {
    let mut nieudane_idx: Vec<usize> = Vec::new();
    let mut zniknal = false;
    let mut kolejnosc: Vec<usize> = (0..wpisy.len()).rev().collect();
    let samoloty: Vec<usize> = kolejnosc
        .iter()
        .copied()
        .filter(|&i| pole_wpisu(&wpisy[i], "ustawienie").and_then(Value::as_str) == Some("samolot"))
        .collect();
    if !samoloty.is_empty() {
        let reszta: Vec<usize> = kolejnosc
            .iter()
            .copied()
            .filter(|&i| pole_wpisu(&wpisy[i], "ustawienie").and_then(Value::as_str) != Some("samolot"))
            .collect();
        kolejnosc = samoloty;
        kolejnosc.extend(reszta);
    }
    for idx in kolejnosc {
        if zniknal {
            nieudane_idx.push(idx);
            continue;
        }
        let w = &wpisy[idx];
        let ustawienie = pole_tekst(w, "ustawienie");
        let wartosc = pole_tekst(w, "wartosc");
        let polecenia = match polecenia_przywrocenia(&ustawienie, &wartosc) {
            Ok(p) => p,
            Err(BladUrzadzenia::ValueError(_)) => continue,
            Err(e) => return Err(e),
        };
        let sprawdz = pole_wpisu(w, "sprawdz").map(prawdziwa).unwrap_or(true);
        let mut ok = true;
        for p in &polecenia {
            match adb.sh(p, CZAS_PRZYWROCENIA) {
                Ok(_) => {}
                Err(BladUrzadzenia::Runtime(msg)) => {
                    ok = false;
                    zniknal = ZNIKNAL_RE.is_match(&msg);
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        if ok && sprawdz {
            match przywrocone(adb, &ustawienie, &wartosc) {
                Ok(v) => ok = v,
                Err(BladUrzadzenia::Runtime(msg)) => {
                    ok = false;
                    zniknal = ZNIKNAL_RE.is_match(&msg);
                }
                Err(e) => return Err(e),
            }
        }
        if !ok {
            nieudane_idx.push(idx);
        }
    }
    nieudane_idx.reverse();
    let nieudane: Vec<Value> = nieudane_idx.iter().map(|&i| wpisy[i].clone()).collect();
    let zostaja: HashSet<usize> = nieudane_idx.iter().copied().collect();
    let gotowe_ids: Vec<Option<Value>> = wpisy
        .iter()
        .enumerate()
        .filter(|(i, _)| !zostaja.contains(i))
        .map(|(_, w)| pole_wpisu(w, "id").cloned())
        .collect();
    let plik = adb.plik_przywrocen()?;
    let mut dane = wczytaj_przywrocenia(plik.as_deref());
    if let Some(serial) = adb.serial()?
        && dane.contains_key(&serial)
    {
        if let Some(Value::Array(lista)) = dane.get_mut(&serial) {
            lista.retain(|w| {
                let id = pole_wpisu(w, "id").cloned();
                !gotowe_ids.contains(&id)
            });
        }
        zapisz_przywrocenia(plik.as_deref(), &dane)?;
    }
    Ok((nieudane, nieudane_idx))
}

/// Przywraca wpisy od końca, każdy osobno, i sprawdza odczytem; zwraca wpisy nieprzywrócone.
pub(crate) fn przywroc_wpisy(adb: &mut dyn Urzadzenie, wpisy: &[Value]) -> Result<Vec<Value>, BladUrzadzenia> {
    Ok(przywroc_wpisy_wew(adb, wpisy)?.0)
}

/// `(przywrócone, nieprzywrócone)` z dziennika na dysku dla tego urządzenia.
pub fn przywroc_zalegle(adb: &mut dyn Urzadzenie) -> Result<(Vec<String>, Vec<String>), BladUrzadzenia> {
    let wpisy = zalegle_przywrocenia(adb)?;
    if wpisy.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (nieudane, nieudane_idx) = przywroc_wpisy_wew(adb, &wpisy)?;
    let zostaly: HashSet<usize> = nieudane_idx.iter().copied().collect();
    let przywrocone: Vec<String> = wpisy
        .iter()
        .enumerate()
        .filter(|(i, w)| !zostaly.contains(i) && znany(w))
        .map(|(_, w)| opis(w))
        .collect();
    let nie: Vec<String> = nieudane.iter().map(opis).collect();
    Ok((przywrocone, nie))
}

/// `Zmiany.przywroc`: przywraca wpisy i czyści listę; zwraca opisy nieprzywróconych.
pub fn zmiany_przywroc(adb: &mut dyn Urzadzenie, wpisy: &mut Vec<Value>) -> Result<Vec<String>, BladUrzadzenia> {
    if wpisy.is_empty() {
        return Ok(Vec::new());
    }
    let nieudane = przywroc_wpisy(adb, wpisy)?;
    wpisy.clear();
    Ok(nieudane.iter().map(opis).collect())
}

fn serial_na_liscie(wartosc: Option<&Value>, serial: &str) -> bool {
    match wartosc {
        Some(Value::Array(lista)) => lista.iter().any(|v| v.as_str() == Some(serial)),
        Some(Value::String(s)) => s.contains(serial),
        _ => false,
    }
}

/// {"jednorazowe", "przez_siec", "dlaczego"} dla urządzenia.
pub fn urzadzenie_testowe(adb: &mut dyn Urzadzenie) -> Result<Value, BladUrzadzenia> {
    let serial = adb.serial()?.filter(|s| !s.is_empty()).unwrap_or_default();
    let mut emulator = serial.starts_with("emulator-");
    if !emulator {
        for wlasciwosc in ["ro.kernel.qemu", "ro.boot.qemu"] {
            match adb.sh(&format!("getprop {wlasciwosc}"), 20) {
                Ok(out) => emulator = ostatnia(&out) == "1",
                Err(BladUrzadzenia::Runtime(_)) => emulator = false,
                Err(e) => return Err(e),
            }
            if emulator {
                break;
            }
        }
    }
    let testowy = match adb.korzen()? {
        Some(korzen) => {
            let st = stan_natywny(&korzen);
            serial_na_liscie(st.get("telefon_testowy"), &serial)
        }
        None => false,
    };
    let przez_siec = PRZEZ_SIEC_RE.is_match(&serial) && !emulator;
    let mut wynik = Map::new();
    if emulator {
        wynik.insert("jednorazowe".to_owned(), Value::Bool(true));
        wynik.insert("przez_siec".to_owned(), Value::Bool(przez_siec));
        wynik.insert("dlaczego".to_owned(), Value::String("emulator".to_owned()));
    } else if testowy {
        wynik.insert("jednorazowe".to_owned(), Value::Bool(true));
        wynik.insert("przez_siec".to_owned(), Value::Bool(przez_siec));
        wynik.insert(
            "dlaczego".to_owned(),
            Value::String("telefon testowy (oznaczył go właściciel)".to_owned()),
        );
    } else {
        wynik.insert("jednorazowe".to_owned(), Value::Bool(false));
        wynik.insert("przez_siec".to_owned(), Value::Bool(przez_siec));
        wynik.insert("dlaczego".to_owned(), Value::String("telefon właściciela".to_owned()));
    }
    Ok(Value::Object(wynik))
}

fn ostatni_token(tekst: &str) -> Result<String, BladUrzadzenia> {
    let tekst = system::py_strip(tekst);
    let czesci: Vec<&str> = system::py_split(tekst).collect();
    czesci
        .last()
        .map(|s| (*s).to_owned())
        .ok_or_else(|| BladUrzadzenia::Indeks("list index out of range".to_owned()))
}

/// Stan urządzenia do `status` i raportu.
pub(crate) fn status(adb: &mut dyn Urzadzenie) -> Result<Value, BladUrzadzenia> {
    adb.polacz()?;
    let rozm = ostatni_token(&adb.sh("wm size", 60)?)?;
    let android = system::py_strip(&adb.sh("getprop ro.build.version.release", 60)?).to_owned();
    let sdk = system::py_strip(&adb.sh("getprop ro.build.version.sdk", 60)?).to_owned();
    let model = system::py_strip(&adb.sh("getprop ro.product.model", 60)?).to_owned();
    let gestosc = ostatni_token(&adb.sh("wm density", 60)?)?;
    let pakiety = adb.sh(&format!("pm list packages {EXPO_GO}"), 60)?;
    let expo_go = pakiety.contains(EXPO_GO);
    let telefon = urzadzenie_testowe(adb)?;
    let zalegle = adb.zalegle()?;
    let mut wynik = Map::new();
    wynik.insert(
        "serial".to_owned(),
        match adb.serial()? {
            Some(s) => Value::String(s),
            None => Value::Null,
        },
    );
    wynik.insert("android".to_owned(), Value::String(android));
    wynik.insert("sdk".to_owned(), Value::String(sdk));
    wynik.insert("model".to_owned(), Value::String(model));
    wynik.insert("ekran".to_owned(), Value::String(rozm));
    wynik.insert("gestosc".to_owned(), Value::String(gestosc));
    wynik.insert("expo_go".to_owned(), Value::Bool(expo_go));
    wynik.insert("telefon".to_owned(), telefon);
    wynik.insert(
        "zalegle_przywrocenia".to_owned(),
        Value::Array(zalegle.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(wynik))
}

/// Uruchamia aplikację (pakiet) albo podgląd Expo Go (exp://…); zwraca pakiet na pierwszym planie.
pub(crate) fn otworz(adb: &mut dyn Urzadzenie, cel: &str) -> Result<String, BladUrzadzenia> {
    if cel.starts_with("exp://") || cel.starts_with("exps://") {
        adb.sh(
            &format!("am start -a android.intent.action.VIEW -d '{cel}' {EXPO_GO}"),
            60,
        )?;
        return Ok(EXPO_GO.to_owned());
    }
    adb.sh(&format!("monkey -p {cel} -c android.intent.category.LAUNCHER 1"), 60)?;
    Ok(cel.to_owned())
}

/// Pakiet na pierwszym planie z `dumpsys activity activities`.
pub(crate) fn na_wierzchu(adb: &mut dyn Urzadzenie) -> Result<String, BladUrzadzenia> {
    let out = adb.sh("dumpsys activity activities", 60)?;
    Ok(NA_WIERZCHU_RE
        .captures(&out)
        .and_then(|m| m.get(1))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default())
}

/// Teksty z hierarchii widoku (uiautomator); plik zrzutu w /data/local/tmp usuwany od razu.
pub(crate) fn tekst_ekranu(adb: &mut dyn Urzadzenie) -> Result<Vec<String>, BladUrzadzenia> {
    let mut xml: Option<String> = None;
    let mut blad: Option<BladUrzadzenia> = None;
    match adb.sh(&format!("uiautomator dump {ZRZUT_UI}"), 30) {
        Ok(_) => match adb.sh(&format!("cat {ZRZUT_UI}"), 60) {
            Ok(x) => xml = Some(x),
            Err(BladUrzadzenia::Runtime(_)) => {}
            Err(e) => blad = Some(e),
        },
        Err(BladUrzadzenia::Runtime(_)) => {}
        Err(e) => blad = Some(e),
    }
    match adb.sh(&format!("rm -f {ZRZUT_UI}"), 15) {
        Ok(_) => {}
        Err(BladUrzadzenia::Runtime(_)) => {}
        Err(e) => blad = Some(e),
    }
    if let Some(b) = blad {
        return Err(b);
    }
    let Some(xml) = xml else {
        return Ok(Vec::new());
    };
    Ok(TEKST_RE
        .captures_iter(&xml)
        .filter_map(|m| m.get(1).map(|x| x.as_str().to_owned()))
        .filter(|t| !system::py_strip(t).is_empty())
        .collect())
}

fn czas_urzadzenia(adb: &mut dyn Urzadzenie) -> Result<Option<i64>, BladUrzadzenia> {
    match adb.sh("date +%s", 20) {
        Ok(out) => {
            let v = ostatnia(&out);
            if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) {
                Ok(v.parse::<i64>().ok())
            } else {
                Ok(None)
            }
        }
        Err(BladUrzadzenia::Runtime(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Awarie z bufora crash i main; z pakietem tylko testowanej aplikacji i od chwili `od`.
pub(crate) fn awarie(
    adb: &mut dyn Urzadzenie,
    pakiet: Option<&str>,
    od: Option<i64>,
) -> Result<Vec<String>, BladUrzadzenia> {
    let (polecenie, tryb) = match pakiet {
        None => ("logcat -d -b crash -b main -v brief *:E", false),
        Some(_) => ("logcat -d -b crash -b main -v epoch *:E", true),
    };
    let out = adb.sh(polecenie, 30)?;
    let linie = jarvo_fundament::tekst::linie(&out);
    let mut wynik: Vec<String> = Vec::new();
    if !tryb {
        for l in &linie {
            if AWARIA_WZOR.is_match(l) {
                wynik.push(skroc_znaki(l, 240));
                if wynik.len() >= 8 {
                    break;
                }
            }
        }
        return Ok(wynik);
    }
    let pakiet = pakiet.unwrap_or("");
    let proces = format!("Process: {pakiet},");
    for (i, l) in linie.iter().enumerate() {
        if let Some(m) = CZAS_RE.captures(l)
            && let Some(od) = od
        {
            let czas = m.get(1).and_then(|x| x.as_str().parse::<i64>().ok()).unwrap_or(0);
            if czas < od {
                continue;
            }
        }
        if !AWARIA_WZOR.is_match(l) {
            continue;
        }
        let nastepna = linie.get(i + 1).copied().unwrap_or("");
        if pakiet.is_empty() || l.contains(pakiet) || l.contains("ReactNativeJS") || nastepna.contains(&proces) {
            wynik.push(skroc_znaki(l, 240));
            if wynik.len() >= 8 {
                break;
            }
        }
    }
    Ok(wynik)
}

/// Zrzut ekranu do pliku PNG (`adb exec-out screencap -p`).
pub fn zrzut(adb: &mut dyn Urzadzenie, plik: &Path) -> Result<PathBuf, BladUrzadzenia> {
    let plik = system::pathlib(plik.as_os_str());
    let rodzic = rodzic_pathlib(&plik);
    fs::create_dir_all(&rodzic).map_err(|e| BladUrzadzenia::System(Blad::systemu(e, &rodzic)))?;
    let args = vec!["exec-out".to_owned(), "screencap".to_owned(), "-p".to_owned()];
    let dane = match adb.run(&args, 30, true)? {
        WynikAdb::Bajty(b) => b,
        WynikAdb::Tekst(_) => {
            return Err(BladUrzadzenia::ValueError(
                "adb.run(binarnie=True) nie zwróciło bajtów".to_owned(),
            ));
        }
    };
    if !dane.starts_with(b"\x89PNG\r\n\x1a\n") || !dane.ends_with(b"IEND\xaeB`\x82") {
        let opis = if dane.starts_with(b"\x89PNG") {
            format!("urwany po {} bajtach", dane.len())
        } else {
            skroc_znaki(system::py_strip(&String::from_utf8_lossy(&dane)), 120)
        };
        return Err(BladUrzadzenia::Runtime(format!(
            "adb exec-out screencap -p: telefon nie oddał całego obrazu PNG ({opis})"
        )));
    }
    fs::write(&plik, dane).map_err(|e| BladUrzadzenia::System(Blad::systemu(e, &plik)))?;
    Ok(plik)
}

fn ma_siec(adb: &mut dyn Urzadzenie) -> Result<bool, BladUrzadzenia> {
    match adb.sh("ping -c 1 -W 2 1.1.1.1", 10) {
        Ok(out) => Ok(SIEC_RE.is_match(&out)),
        Err(BladUrzadzenia::Runtime(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

fn zlacz_plik(outdir: &Path, nazwa: &str) -> PathBuf {
    system::pathlib(outdir.join(nazwa).as_os_str())
}

fn dodaj_zrzut(r: &mut Map<String, Value>, sciezka: &Path) {
    if let Some(Value::Array(lista)) = r.get_mut("zrzuty") {
        lista.push(Value::String(tekst_sciezki(sciezka)));
    }
}

fn ustaw_status_dlaczego(r: &mut Map<String, Value>, status: &str, dlaczego: &str) {
    r.insert("status".to_owned(), Value::String(status.to_owned()));
    r.insert("dlaczego".to_owned(), Value::String(dlaczego.to_owned()));
}

fn ustaw_obserwacje(r: &mut Map<String, Value>, klucz: &str, wartosc: Value) {
    if let Some(Value::Object(mapa)) = r.get_mut("obserwacje") {
        mapa.insert(klucz.to_owned(), wartosc);
    }
}

fn uruchom_i_patrz(
    adb: &mut dyn Urzadzenie,
    cel: &str,
    id_: &str,
    outdir: &Path,
    r: &mut Map<String, Value>,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladUrzadzenia> {
    otworz(adb, cel)?;
    sen(czekaj_s, przerwanie)?;
    let plik = zlacz_plik(outdir, &format!("{id_}-ekran.png"));
    let p = zrzut(adb, &plik)?;
    dodaj_zrzut(r, &p);
    Ok(())
}

type WartoscUstawienia = (String, bool);
type WartosciUstawien = Vec<(String, WartoscUstawienia)>;

fn wartosci(
    adb: &mut dyn Urzadzenie,
    nazwy: &[&str],
    jednorazowe: bool,
    r: &mut Map<String, Value>,
) -> Result<Option<WartosciUstawien>, BladUrzadzenia> {
    let mut v: WartosciUstawien = Vec::new();
    let mut brak: Vec<String> = Vec::new();
    for &n in nazwy {
        let (x, odcz) = odczytaj(adb, n, jednorazowe)?;
        match x {
            Some(x) => {
                v.push((n.to_owned(), (x, odcz)));
            }
            None => {
                brak.push(opis_opisu(n));
            }
        }
    }
    if !brak.is_empty() {
        ustaw_status_dlaczego(
            r,
            "not_run",
            &format!(
                "nie odczytam obecnej wartości ({}), więc jej na telefonie nie zmieniam: nie umiałbym jej przywrócić",
                brak.join(", ")
            ),
        );
        return Ok(None);
    }
    Ok(Some(v))
}

fn wartosc_v<'a>(v: &'a [(String, WartoscUstawienia)], klucz: &str) -> Result<&'a WartoscUstawienia, BladUrzadzenia> {
    v.iter()
        .find(|(k, _)| k == klucz)
        .map(|(_, w)| w)
        .ok_or_else(|| BladUrzadzenia::BrakKlucza(klucz.to_owned()))
}

fn zmien_z_wpisami(
    adb: &mut dyn Urzadzenie,
    wpisy: &mut Vec<Value>,
    id_: &str,
    v: &[(String, WartoscUstawienia)],
    ustawienie: &str,
    polecenia: &[String],
) -> Result<(), BladUrzadzenia> {
    let (wartosc, odczytana) = wartosc_v(v, ustawienie)?;
    zmien_wpis(adb, wpisy, id_, ustawienie, wartosc, polecenia, *odczytana)
}

/// Jeden test wrogi. `urz` = urzadzenie_testowe(adb); bez niego traktuje urządzenie jak jednorazowe.
pub(crate) fn scenariusz(
    adb: &mut dyn Urzadzenie,
    id_: &str,
    cel: &str,
    outdir: &Path,
    urz: Option<&Value>,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUrzadzenia> {
    let domyslne_urz = {
        let mut m = Map::new();
        m.insert("jednorazowe".to_owned(), Value::Bool(true));
        m.insert("przez_siec".to_owned(), Value::Bool(false));
        m.insert(
            "dlaczego".to_owned(),
            Value::String("urządzenie jednorazowe".to_owned()),
        );
        m
    };
    let urz: Map<String, Value> = match urz {
        Some(Value::Object(m)) if !m.is_empty() => m.clone(),
        _ => domyslne_urz,
    };
    let jednorazowe = urz
        .get("jednorazowe")
        .ok_or_else(|| BladUrzadzenia::BrakKlucza("jednorazowe".to_owned()))
        .map(prawdziwa)?;
    let expo_go = cel.starts_with("exp://") || cel.starts_with("exps://");
    let pakiet = if expo_go { EXPO_GO } else { cel };
    let mut r = Map::new();
    r.insert("id".to_owned(), Value::String(id_.to_owned()));
    r.insert("warstwa".to_owned(), Value::String("android".to_owned()));
    r.insert("status".to_owned(), Value::String("ok".to_owned()));
    r.insert("obserwacje".to_owned(), Value::Object(Map::new()));
    r.insert("dlaczego".to_owned(), Value::String(String::new()));
    r.insert("zrzuty".to_owned(), Value::Array(Vec::new()));
    let mut wpisy: Vec<Value> = Vec::new();
    let mut od: Option<i64> = None;
    let outdir = system::pathlib(outdir.as_os_str());

    #[allow(clippy::redundant_closure_call)] // blok try/finally: złap RuntimeError i zawsze przywróć wpisy
    let wynik_wewn: Result<(), BladUrzadzenia> = (|| {
        if jednorazowe {
            adb.sh("logcat -c", 60)?;
        } else {
            od = czas_urzadzenia(adb)?;
        }
        match id_ {
            "start" => {
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "duza-czcionka" => {
                let Some(v) = wartosci(adb, &["font_scale"], jednorazowe, &mut r)? else {
                    return Ok(());
                };
                zmien_z_wpisami(
                    adb,
                    &mut wpisy,
                    id_,
                    &v,
                    "font_scale",
                    &["settings put system font_scale 2.0".to_owned()],
                )?;
                adb.sh(&format!("am force-stop {pakiet}"), 60)?;
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "maly-ekran" => {
                let Some(v) = wartosci(adb, &["wm_size", "wm_density"], jednorazowe, &mut r)? else {
                    return Ok(());
                };
                zmien_z_wpisami(adb, &mut wpisy, id_, &v, "wm_size", &["wm size 720x1280".to_owned()])?;
                zmien_z_wpisami(adb, &mut wpisy, id_, &v, "wm_density", &["wm density 320".to_owned()])?;
                adb.sh(&format!("am force-stop {pakiet}"), 60)?;
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "ciemny" => {
                let Some(v) = wartosci(adb, &["noc"], jednorazowe, &mut r)? else {
                    return Ok(());
                };
                zmien_z_wpisami(adb, &mut wpisy, id_, &v, "noc", &["cmd uimode night yes".to_owned()])?;
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "offline" => {
                if urz.get("przez_siec").map(prawdziwa).unwrap_or(false) {
                    ustaw_status_dlaczego(
                        &mut r,
                        "not_run",
                        "adb łączy się z telefonem przez Wi-Fi: tryb samolotowy odciąłby sam adb (i flotę od telefonu); test offline przez kabel USB albo na emulatorze",
                    );
                    return Ok(());
                }
                let Some(v) = wartosci(adb, &["samolot", "wifi"], jednorazowe, &mut r)? else {
                    return Ok(());
                };
                if wartosc_v(&v, "samolot")?.0 != "1" {
                    zmien_z_wpisami_samolot(adb, &mut wpisy, id_, &v)?;
                }
                if wartosc_v(&v, "wifi")?.0 == "1" {
                    zmien_z_wpisami(adb, &mut wpisy, id_, &v, "wifi", &["svc wifi disable".to_owned()])?;
                }
                sen(2.0, przerwanie)?;
                if ma_siec(adb)? {
                    ustaw_status_dlaczego(&mut r, "not_run", "urządzenie nie odcina sieci: sprawdź na telefonie");
                    return Ok(());
                }
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
                let pasek = tekst_ekranu(adb)?.iter().any(|t| t.contains("Brak internetu"));
                ustaw_obserwacje(&mut r, "pasek_brak_sieci", Value::Bool(pasek));
                if !pasek {
                    ustaw_status_dlaczego(&mut r, "blad", "bez sieci brak komunikatu „Brak internetu”");
                }
            }
            "uprawnienia" => {
                if expo_go {
                    ustaw_status_dlaczego(
                        &mut r,
                        "not_run",
                        "w Expo Go uprawnienia należą do Expo Go, nie do aplikacji: test na buildzie",
                    );
                    return Ok(());
                }
                let mut odebrane: Vec<String> = Vec::new();
                for p in przyznane(adb, pakiet)? {
                    let polecenia = vec![format!("pm revoke {pakiet} {p}")];
                    match zmien_wpis(
                        adb,
                        &mut wpisy,
                        id_,
                        "uprawnienie",
                        &format!("{pakiet} {p}"),
                        &polecenia,
                        true,
                    ) {
                        Ok(()) => odebrane.push(p),
                        Err(BladUrzadzenia::Runtime(msg)) => {
                            if ZMIEN_RE.is_match(&msg) {
                                continue;
                            }
                            return Err(BladUrzadzenia::Runtime(msg));
                        }
                        Err(e) => return Err(e),
                    }
                }
                ustaw_obserwacje(
                    &mut r,
                    "odebrane",
                    Value::Array(odebrane.into_iter().map(Value::String).collect()),
                );
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "wstecz" => {
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
                adb.sh("input keyevent KEYCODE_BACK", 60)?;
                sen(1.0, przerwanie)?;
                adb.sh("input keyevent KEYCODE_BACK", 60)?;
                sen(1.5, przerwanie)?;
                let p = zrzut(adb, &zlacz_plik(&outdir, &format!("{id_}-po.png")))?;
                dodaj_zrzut(&mut r, &p);
            }
            "smierc-procesu" => {
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
                adb.sh("input keyevent KEYCODE_HOME", 60)?;
                sen(1.0, przerwanie)?;
                adb.sh(&format!("am kill {pakiet}"), 60)?;
                sen(1.0, przerwanie)?;
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            "swieza-instalacja" => {
                if expo_go {
                    ustaw_status_dlaczego(
                        &mut r,
                        "not_run",
                        "czyszczenie danych Expo Go wylogowałoby właściciela: test na buildzie",
                    );
                    return Ok(());
                }
                if !jednorazowe {
                    let opis_urz = urz
                        .get("dlaczego")
                        .filter(|v| prawdziwa(v))
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "telefon".to_owned());
                    ustaw_status_dlaczego(
                        &mut r,
                        "not_run",
                        &format!(
                            "{opis_urz}: wyczyszczenia danych aplikacji (pm clear) nie da się cofnąć, więc robię je tylko na emulatorze albo telefonie testowym (właściciel oznacza go: `jarvo android on --telefon-testowy`)"
                        ),
                    );
                    return Ok(());
                }
                adb.sh(&format!("pm clear {pakiet}"), 60)?;
                uruchom_i_patrz(adb, cel, id_, &outdir, &mut r, czekaj_s, przerwanie)?;
            }
            _ => {}
        }
        let bledy = awarie(adb, if jednorazowe { None } else { Some(pakiet) }, od)?;
        let tekst = if id_ != "wstecz" {
            tekst_ekranu(adb)?
        } else {
            vec!["-".to_owned()]
        };
        let wierzchu = na_wierzchu(adb)?;
        ustaw_obserwacje(
            &mut r,
            "awarie",
            Value::Array(bledy.iter().map(|x| Value::String(x.clone())).collect()),
        );
        ustaw_obserwacje(&mut r, "tekst_na_ekranie", Value::Number((tekst.len() as u64).into()));
        ustaw_obserwacje(&mut r, "na_wierzchu", Value::String(wierzchu));
        if !bledy.is_empty() {
            ustaw_status_dlaczego(&mut r, "blad", "awaria aplikacji (log crash / ReactNativeJS)");
        } else if tekst.is_empty() && id_ != "wstecz" {
            ustaw_status_dlaczego(&mut r, "blad", "pusty ekran (brak tekstu w hierarchii widoku)");
        }
        Ok(())
    })();

    let mut wynik = match wynik_wewn {
        Err(BladUrzadzenia::Runtime(msg)) => {
            ustaw_status_dlaczego(&mut r, "blad", &format!("adb: {msg}"));
            Ok(())
        }
        inne => inne,
    };
    match zmiany_przywroc(adb, &mut wpisy) {
        Ok(nie) if !nie.is_empty() => {
            r.insert(
                "nieprzywrocone".to_owned(),
                Value::Array(nie.iter().map(|x| Value::String(x.clone())).collect()),
            );
            let stare = r.get("dlaczego").and_then(Value::as_str).unwrap_or("").to_owned();
            let nowe = format!("nie przywróciłem: {}", nie.join(", "));
            let dlaczego = if stare.is_empty() {
                nowe
            } else {
                format!("{stare}; {nowe}")
            };
            ustaw_status_dlaczego(&mut r, "blad", &dlaczego);
        }
        Ok(_) => {}
        Err(b) => wynik = Err(b),
    }
    match wynik {
        Ok(()) => Ok(Value::Object(r)),
        Err(b) => Err(b),
    }
}

fn zmien_z_wpisami_samolot(
    adb: &mut dyn Urzadzenie,
    wpisy: &mut Vec<Value>,
    id_: &str,
    v: &[(String, WartoscUstawienia)],
) -> Result<(), BladUrzadzenia> {
    zmien_z_wpisami(
        adb,
        wpisy,
        id_,
        v,
        "samolot",
        &["cmd connectivity airplane-mode enable".to_owned()],
    )
}

/// Uruchamia wybrane testy wrogie, zapisuje `<outdir>/wrogie.json` i zwraca raport.
pub(crate) fn wrogie(
    adb: &mut dyn Urzadzenie,
    cel: &str,
    outdir: &Path,
    tylko: Option<&[String]>,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUrzadzenia> {
    adb.polacz()?;
    let zalegle = adb.zalegle()?;
    if !zalegle.is_empty() {
        return Err(BladUrzadzenia::Zmieniony(format!(
            "na telefonie są jeszcze ustawienia zmienione przez przerwany test: {}; nowy test odczytałby je jako ustawienia właściciela. Najpierw `jarvo skrypt urzadzenie przywroc` (telefon musi odpowiadać).",
            zalegle.join(", ")
        )));
    }
    let outdir = system::pathlib(outdir.as_os_str());
    fs::create_dir_all(&outdir).map_err(|e| BladUrzadzenia::System(Blad::systemu(e, &outdir)))?;
    let info = status(adb)?;
    let expo_go = info.get("expo_go").map(prawdziwa).unwrap_or(false);
    if (cel.starts_with("exp://") || cel.starts_with("exps://")) && !expo_go {
        return Err(BladUrzadzenia::Brak(
            "na urządzeniu nie ma Expo Go (zainstaluj: `npx expo start --android` w katalogu aplikacji)".to_owned(),
        ));
    }
    let urz = info
        .get("telefon")
        .cloned()
        .ok_or_else(|| BladUrzadzenia::BrakKlucza("telefon".to_owned()))?;
    let lista: Vec<&str> = match tylko {
        Some(t) if !t.is_empty() => t.iter().map(String::as_str).collect(),
        _ => SCENARIUSZE.to_vec(),
    };
    let mut wyniki: Vec<Value> = Vec::new();
    for s in lista {
        wyniki.push(scenariusz(adb, s, cel, &outdir, Some(&urz), czekaj_s, przerwanie)?);
    }
    let licz = |status: &str| -> usize {
        wyniki
            .iter()
            .filter(|w| {
                w.get("status")
                    .and_then(Value::as_str)
                    .map(|s| s == status)
                    .unwrap_or(false)
            })
            .count()
    };
    let mut zmienione: Vec<String> = Vec::new();
    for w in &wyniki {
        if let Some(Value::Array(lista)) = w.get("nieprzywrocone") {
            for x in lista {
                zmienione.push(tekst_pythona(x));
            }
        }
    }
    let android = info.get("android").map(tekst_pythona).unwrap_or_default();
    let podsumowanie = format!(
        "android {android}: {} ok, {} błędów, {} bez pomiaru",
        licz("ok"),
        licz("blad"),
        licz("not_run")
    );
    let mut raport = Map::new();
    raport.insert("urzadzenie".to_owned(), info);
    raport.insert("cel".to_owned(), Value::String(cel.to_owned()));
    raport.insert("wyniki".to_owned(), Value::Array(wyniki));
    raport.insert(
        "telefon_zmieniony".to_owned(),
        Value::Array(zmienione.iter().map(|x| Value::String(x.clone())).collect()),
    );
    raport.insert("podsumowanie".to_owned(), Value::String(podsumowanie));
    let raport = Value::Object(raport);
    let plik = zlacz_plik(&outdir, "wrogie.json");
    let tresc = dumps(&raport, false, false, Some(2));
    przenosne::zapisz_tekst(&plik, &tresc, None).map_err(BladUrzadzenia::System)?;
    Ok(raport)
}

fn komunikat_zmian(zmienione: &[String]) -> String {
    format!(
        "UWAGA: na telefonie zostały zmienione ustawienia, których nie przywróciłem: {}. Powiedz o tym właścicielowi; przywróci je `jarvo skrypt urzadzenie przywroc`, gdy telefon znów odpowiada (albo `jarvo android off`), a w ostateczności właściciel w ustawieniach telefonu.",
        zmienione.join(", ")
    )
}

/// Polecenie CLI po sparsowaniu argumentów.
#[derive(Debug, PartialEq, Eq)]
pub enum Polecenie {
    Status {
        json: bool,
    },
    Zainstaluj {
        apk: String,
    },
    Otworz {
        cel: String,
    },
    Zrzut {
        plik: String,
    },
    Logi {
        pakiet: Option<String>,
        linie: i64,
    },
    Wrogie {
        cel: String,
        outdir: String,
        tylko: Option<String>,
    },
    Przywroc,
}

/// Wynik parsowania argumentów: polecenie, pomoc albo błąd argparse (kod 2).
#[derive(Debug, PartialEq, Eq)]
pub enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

fn linie_uzycia(poczatek: &str, opt: &[&str], pos: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let indent_dl = indent.chars().count();
    let kontynuacja = " ".repeat(indent_dl.saturating_sub(1));
    let mut linia = poczatek.to_owned();
    let mut dlugosc = linia.chars().count();
    for czesc in opt {
        let dl = czesc.chars().count();
        if dlugosc + 1 + dl > szerokosc {
            linie.push(linia);
            linia = kontynuacja.clone();
            dlugosc = indent_dl.saturating_sub(1);
        }
        linia.push(' ');
        linia.push_str(czesc);
        dlugosc += 1 + dl;
    }
    linie.push(linia);
    let mut linia_pos = kontynuacja;
    let mut dlugosc_pos = indent_dl.saturating_sub(1);
    let mut cos_pos = false;
    for czesc in pos {
        let dl = czesc.chars().count();
        if dlugosc_pos + 1 + dl > szerokosc && cos_pos {
            linie.push(linia_pos);
            linia_pos = " ".repeat(indent_dl.saturating_sub(1));
            dlugosc_pos = indent_dl.saturating_sub(1);
        }
        linia_pos.push(' ');
        linia_pos.push_str(czesc);
        dlugosc_pos += 1 + dl;
        cos_pos = true;
    }
    if !pos.is_empty() {
        linie.push(linia_pos);
    }
    linie
}

fn usage(prog: &str, polecenie: Option<&str>, opt: &[&str], pos: &[&str]) -> String {
    let nazwa = match polecenie {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    let prefix = "usage: ";
    let mut czesci = vec![nazwa.as_str()];
    czesci.extend_from_slice(opt);
    czesci.extend_from_slice(pos);
    let pelny = format!("{prefix}{}", czesci.join(" "));
    if pelny.chars().count() <= 78 {
        return pelny;
    }
    let dl_prog = nazwa.chars().count();
    let indent = " ".repeat(prefix.len() + dl_prog + 1);
    let linie = if prefix.len() + dl_prog <= 58 {
        let mut linie = linie_uzycia(&format!("{prefix}{nazwa}"), opt, &[], &indent, 78);
        linie.extend(linie_uzycia(&indent, &[], pos, &indent, 78).into_iter().skip(1));
        linie
    } else {
        linie_uzycia(&format!("{prefix}{nazwa}"), opt, pos, &indent, 78)
    };
    linie.join("\n")
}

fn help_glowny(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS}\npositional arguments:\n  {{status,zainstaluj,otworz,zrzut,logi,wrogie,przywroc}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        usage(
            prog,
            None,
            &["[-h]"],
            &["{status,zainstaluj,otworz,zrzut,logi,wrogie,przywroc} ..."]
        )
    )
}

fn help_polecenia(prog: &str, polecenie: &str) -> String {
    match polecenie {
        "status" => format!(
            "{}\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n",
            usage(prog, Some("status"), &["[-h]", "[--json]"], &[])
        ),
        "zainstaluj" => format!(
            "{}\n\npositional arguments:\n  apk\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage(prog, Some("zainstaluj"), &["[-h]"], &["apk"])
        ),
        "otworz" => format!(
            "{}\n\npositional arguments:\n  cel\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage(prog, Some("otworz"), &["[-h]"], &["cel"])
        ),
        "zrzut" => format!(
            "{}\n\npositional arguments:\n  plik\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage(prog, Some("zrzut"), &["[-h]"], &["plik"])
        ),
        "logi" => format!(
            "{}\n\noptions:\n  -h, --help       show this help message and exit\n  --pakiet PAKIET\n  --linie LINIE\n",
            usage(
                prog,
                Some("logi"),
                &["[-h]", "[--pakiet PAKIET]", "[--linie LINIE]"],
                &[]
            )
        ),
        "wrogie" => format!(
            "{}\n\npositional arguments:\n  cel\n  outdir\n\noptions:\n  -h, --help     show this help message and exit\n  --tylko TYLKO\n",
            usage(prog, Some("wrogie"), &["[-h]", "[--tylko TYLKO]"], &["cel", "outdir"])
        ),
        _ => format!(
            "{}\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage(prog, Some("przywroc"), &["[-h]"], &[])
        ),
    }
}

fn blad_glowny(prog: &str, komunikat: &str) -> WynikParsowania {
    WynikParsowania::Blad(format!(
        "{}\n{prog}: error: {komunikat}\n",
        usage(
            prog,
            None,
            &["[-h]"],
            &["{status,zainstaluj,otworz,zrzut,logi,wrogie,przywroc} ..."]
        )
    ))
}

fn blad_polecenia(prog: &str, polecenie: &str, komunikat: &str) -> WynikParsowania {
    let (opt, pos): (&[&str], &[&str]) = match polecenie {
        "status" => (&["[-h]", "[--json]"], &[]),
        "zainstaluj" => (&["[-h]"], &["apk"]),
        "otworz" => (&["[-h]"], &["cel"]),
        "zrzut" => (&["[-h]"], &["plik"]),
        "logi" => (&["[-h]", "[--pakiet PAKIET]", "[--linie LINIE]"], &[]),
        "wrogie" => (&["[-h]", "[--tylko TYLKO]"], &["cel", "outdir"]),
        _ => (&["[-h]"], &[]),
    };
    WynikParsowania::Blad(format!(
        "{}\n{prog} {polecenie}: error: {komunikat}\n",
        usage(prog, Some(polecenie), opt, pos)
    ))
}

fn czy_wartosc_opcji(token: &str) -> bool {
    if !token.starts_with('-') || token == "-" {
        return true;
    }
    jarvo_fundament::json::parsuj::<i64>(token).is_some() || jarvo_fundament::json::parsuj::<f64>(token).is_some()
}

fn wartosc_opcji(
    reszta: &[String],
    i: &mut usize,
    nazwa: &str,
    w_tej: Option<String>,
    liczba: bool,
) -> Result<String, String> {
    if let Some(w) = w_tej {
        return Ok(w);
    }
    if *i + 1 >= reszta.len() {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    let nast = &reszta[*i + 1];
    if !liczba && nast.starts_with('-') && nast != "-" {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    if !czy_wartosc_opcji(nast) {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    *i += 1;
    Ok(reszta[*i].clone())
}

fn parsuj_polecenie(prog: &str, polecenie: &str, reszta: &[String]) -> WynikParsowania {
    let mut json = false;
    let mut pakiet: Option<String> = None;
    let mut linie: i64 = 200;
    let mut tylko: Option<String> = None;
    let mut pozycyjne: Vec<String> = Vec::new();
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0;
    let mut po_kresce = false;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (arg == "-h" || arg == "--help") {
            return WynikParsowania::Pomoc(help_polecenia(prog, polecenie));
        }
        if !po_kresce && arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            match (polecenie, nazwa) {
                ("status", "--json") => {
                    if let Some(w) = w_tej {
                        return blad_polecenia(
                            prog,
                            polecenie,
                            &format!("argument --json: ignored explicit argument {}", system::repr_napisu(&w)),
                        );
                    }
                    json = true;
                }
                ("logi", "--pakiet") => match wartosc_opcji(reszta, &mut i, "--pakiet", w_tej, false) {
                    Ok(w) => pakiet = Some(w),
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                ("logi", "--linie") => match wartosc_opcji(reszta, &mut i, "--linie", w_tej, true) {
                    Ok(w) => match jarvo_fundament::json::parsuj::<i64>(&w) {
                        Some(v) => linie = v,
                        None => {
                            return blad_polecenia(
                                prog,
                                polecenie,
                                &format!("argument --linie: invalid int value: {}", system::repr_napisu(&w)),
                            );
                        }
                    },
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                ("wrogie", "--tylko") => match wartosc_opcji(reszta, &mut i, "--tylko", w_tej, false) {
                    Ok(w) => {
                        if let Some(zla) = w.split(',').find(|s| !w.is_empty() && !SCENARIUSZE.contains(s)) {
                            return blad_polecenia(
                                prog,
                                polecenie,
                                &format!(
                                    "argument --tylko: invalid choice: {} (choose from {})",
                                    system::repr_napisu(zla),
                                    SCENARIUSZE.join(", ")
                                ),
                            );
                        }
                        tylko = Some(w);
                    }
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                _ => extras.push(arg.clone()),
            }
        } else if !po_kresce && arg.starts_with('-') && arg != "-" {
            extras.push(arg.clone());
        } else {
            pozycyjne.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return blad_glowny(prog, &format!("unrecognized arguments: {}", extras.join(" ")));
    }
    let polecenie_wynik = match polecenie {
        "status" => {
            if !pozycyjne.is_empty() {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne.join(" ")));
            }
            Polecenie::Status { json }
        }
        "zainstaluj" => {
            if pozycyjne.is_empty() {
                return blad_polecenia(prog, polecenie, "the following arguments are required: apk");
            }
            if pozycyjne.len() > 1 {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne[1..].join(" ")));
            }
            Polecenie::Zainstaluj {
                apk: pozycyjne.remove(0),
            }
        }
        "otworz" => {
            if pozycyjne.is_empty() {
                return blad_polecenia(prog, polecenie, "the following arguments are required: cel");
            }
            if pozycyjne.len() > 1 {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne[1..].join(" ")));
            }
            Polecenie::Otworz {
                cel: pozycyjne.remove(0),
            }
        }
        "zrzut" => {
            if pozycyjne.is_empty() {
                return blad_polecenia(prog, polecenie, "the following arguments are required: plik");
            }
            if pozycyjne.len() > 1 {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne[1..].join(" ")));
            }
            Polecenie::Zrzut {
                plik: pozycyjne.remove(0),
            }
        }
        "logi" => {
            if !pozycyjne.is_empty() {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne.join(" ")));
            }
            Polecenie::Logi { pakiet, linie }
        }
        "wrogie" => {
            let mut braki = Vec::new();
            if pozycyjne.is_empty() {
                braki.push("cel");
            }
            if pozycyjne.len() < 2 {
                braki.push("outdir");
            }
            if !braki.is_empty() {
                return blad_polecenia(
                    prog,
                    polecenie,
                    &format!("the following arguments are required: {}", braki.join(", ")),
                );
            }
            if pozycyjne.len() > 2 {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne[2..].join(" ")));
            }
            Polecenie::Wrogie {
                cel: pozycyjne.remove(0),
                outdir: pozycyjne.remove(0),
                tylko,
            }
        }
        _ => {
            if !pozycyjne.is_empty() {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", pozycyjne.join(" ")));
            }
            Polecenie::Przywroc
        }
    };
    WynikParsowania::Polecenie(polecenie_wynik)
}

/// Parsowanie argumentów CLI jak `argparse` z oryginału.
pub fn parsuj(argv: &[String], prog: &str) -> WynikParsowania {
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" || arg == "--help" {
            return WynikParsowania::Pomoc(help_glowny(prog));
        }
        if arg == "--" {
            i += 1;
            break;
        }
        if arg.starts_with('-') && arg != "-" {
            i += 1;
            continue;
        }
        break;
    }
    let Some(cmd) = argv.get(i) else {
        return blad_glowny(prog, "the following arguments are required: cmd");
    };
    match cmd.as_str() {
        "status" | "zainstaluj" | "otworz" | "zrzut" | "logi" | "wrogie" | "przywroc" => {
            parsuj_polecenie(prog, cmd, &argv[i + 1..])
        }
        _ => blad_glowny(
            prog,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'status', 'zainstaluj', 'otworz', 'zrzut', 'logi', 'wrogie', 'przywroc')",
                system::repr_napisu(cmd)
            ),
        ),
    }
}

/// Wynik `main`: kod z wyjściem, wyjście argparse (`SystemExit`) albo nieprzechwycony błąd z wyjściem.
#[derive(Debug)]
pub enum WynikMain {
    Kod { kod: i32, wyjscia: Vec<Wypis> },
    Wyjscie { kod: i32, tekst: String, blad: bool },
    Blad { wyjscia: Vec<Wypis>, blad: BladUrzadzenia },
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if WINDOWS { tekst.replace('\\', "/") } else { tekst }
}

fn wybrana_linia<'b>(linie: &[&'b str], n: i64) -> Vec<&'b str> {
    let dl = linie.len();
    let start = if n > 0 {
        dl.saturating_sub(n as usize)
    } else if n == 0 {
        0
    } else {
        let s = n.checked_neg().unwrap_or(i64::MAX);
        usize::try_from(s).unwrap_or(usize::MAX).min(dl)
    };
    linie[start..].to_vec()
}

fn wykonaj_polecenie(
    polecenie: Polecenie,
    adb: &mut dyn Urzadzenie,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    wyjscia: &mut Vec<Wypis>,
) -> Result<i32, BladUrzadzenia> {
    match polecenie {
        Polecenie::Status { json } => {
            let info = status(adb)?;
            let tekst = if json {
                dumps(&info, false, false, Some(2))
            } else {
                let serial = info
                    .get("serial")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let android = info
                    .get("android")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let sdk = info.get("sdk").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let model = info
                    .get("model")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let ekran = info
                    .get("ekran")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let gestosc = info
                    .get("gestosc")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let expo = if info.get("expo_go").map(prawdziwa).unwrap_or(false) {
                    "tak"
                } else {
                    "nie"
                };
                let dlaczego = info
                    .get("telefon")
                    .and_then(|v| v.get("dlaczego"))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                format!(
                    "✓ {serial}: Android {android} (SDK {sdk}), {model}, {ekran} @{gestosc} dpi, Expo Go: {expo}, {dlaczego}"
                )
            };
            wyjscia.push(Wypis { tekst, blad: false });
            let zalegle = adb.zalegle()?;
            Ok(if !zalegle.is_empty() { 4 } else { 0 })
        }
        inne => {
            adb.polacz()?;
            match inne {
                Polecenie::Przywroc => {
                    let zalegle = adb.zalegle()?;
                    if !zalegle.is_empty() {
                        wyjscia.push(Wypis {
                            tekst: komunikat_zmian(&zalegle),
                            blad: true,
                        });
                        return Ok(4);
                    }
                    let przywrocone = adb.przywrocone_zalegle()?;
                    let tekst = if !przywrocone.is_empty() {
                        format!("Przywrócone: {}", przywrocone.join(", "))
                    } else {
                        "Nic do przywrócenia: urządzenie ma ustawienia sprzed testów.".to_owned()
                    };
                    wyjscia.push(Wypis { tekst, blad: false });
                    Ok(0)
                }
                Polecenie::Zainstaluj { apk } => {
                    let args = vec!["install".to_owned(), "-r".to_owned(), "-g".to_owned(), apk];
                    let out = match adb.run(&args, 300, false)? {
                        WynikAdb::Tekst(s) => s,
                        WynikAdb::Bajty(b) => String::from_utf8_lossy(&b).into_owned(),
                    };
                    wyjscia.push(Wypis {
                        tekst: system::py_strip(&out).to_owned(),
                        blad: false,
                    });
                    Ok(0)
                }
                Polecenie::Otworz { cel } => {
                    let out = otworz(adb, &cel)?;
                    wyjscia.push(Wypis {
                        tekst: out,
                        blad: false,
                    });
                    Ok(0)
                }
                Polecenie::Zrzut { plik } => {
                    let plik = system::pathlib(OsStr::new(&plik));
                    let p = zrzut(adb, &plik)?;
                    wyjscia.push(Wypis {
                        tekst: as_posix(&p),
                        blad: false,
                    });
                    Ok(0)
                }
                Polecenie::Logi { pakiet, linie } => {
                    let out = adb.sh("logcat -d -v brief *:W", 30)?;
                    let wszystkie = jarvo_fundament::tekst::linie(&out);
                    let filtr: Vec<&str> = wszystkie
                        .into_iter()
                        .filter(|l| {
                            let p = pakiet.as_deref().filter(|s| !s.is_empty());
                            match p {
                                None => true,
                                Some(p) => l.contains(p) || l.contains("ReactNativeJS"),
                            }
                        })
                        .collect();
                    let wybrane = wybrana_linia(&filtr, linie);
                    wyjscia.push(Wypis {
                        tekst: wybrane.join("\n"),
                        blad: false,
                    });
                    Ok(0)
                }
                Polecenie::Wrogie { cel, outdir, tylko } => {
                    let lista: Option<Vec<String>> = tylko
                        .filter(|s| !s.is_empty())
                        .map(|s| s.split(',').map(str::to_owned).collect());
                    let outdir = system::pathlib(OsStr::new(&outdir));
                    let r = wrogie(adb, &cel, &outdir, lista.as_deref(), czekaj_s, przerwanie)?;
                    let podsumowanie = r.get("podsumowanie").map(tekst_pythona).unwrap_or_default();
                    wyjscia.push(Wypis {
                        tekst: podsumowanie,
                        blad: false,
                    });
                    let zmienione: Vec<String> = r
                        .get("telefon_zmieniony")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(tekst_pythona).collect())
                        .unwrap_or_default();
                    if !zmienione.is_empty() {
                        wyjscia.push(Wypis {
                            tekst: komunikat_zmian(&zmienione),
                            blad: true,
                        });
                        return Ok(4);
                    }
                    let blad = r
                        .get("wyniki")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .any(|w| w.get("status").and_then(Value::as_str) == Some("blad"))
                        })
                        .unwrap_or(false);
                    Ok(if blad { 1 } else { 0 })
                }
                _ => Ok(0),
            }
        }
    }
}

/// Wykonanie polecenia CLI na gotowym obiekcie adb (wiążącym z Pythona albo atrapie).
pub fn main_z_adb(
    polecenie: Polecenie,
    adb: &mut dyn Urzadzenie,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> WynikMain {
    let mut wyjscia: Vec<Wypis> = Vec::new();
    let wynik = wykonaj_polecenie(polecenie, adb, czekaj_s, przerwanie, &mut wyjscia);
    match wynik {
        Ok(kod) => WynikMain::Kod { kod, wyjscia },
        Err(BladUrzadzenia::Brak(msg)) => {
            let zalegle: Vec<String> = match adb.serial() {
                Ok(Some(s)) if !s.is_empty() => match zalegle_przywrocenia(adb) {
                    Ok(lista) => lista.iter().map(opis).collect(),
                    Err(b) => return WynikMain::Blad { wyjscia, blad: b },
                },
                Ok(_) => Vec::new(),
                Err(b) => return WynikMain::Blad { wyjscia, blad: b },
            };
            let mut tekst = format!("✗ {msg}");
            if !zalegle.is_empty() {
                tekst.push_str(&format!(
                    "\nUwaga: zaległe przywrócenia ustawień z przerwanego testu ({}) wykona następne polecenie, gdy telefon będzie podłączony.",
                    zalegle.join(", ")
                ));
            }
            wyjscia.push(Wypis { tekst, blad: true });
            WynikMain::Kod { kod: 3, wyjscia }
        }
        Err(BladUrzadzenia::Zmieniony(msg)) => {
            wyjscia.push(Wypis {
                tekst: format!("✗ {msg}"),
                blad: true,
            });
            WynikMain::Kod { kod: 4, wyjscia }
        }
        Err(BladUrzadzenia::Runtime(msg)) => {
            wyjscia.push(Wypis {
                tekst: format!("✗ {msg}"),
                blad: true,
            });
            WynikMain::Kod { kod: 1, wyjscia }
        }
        Err(BladUrzadzenia::Przerwanie(_)) => {
            wyjscia.push(Wypis {
                tekst: "\nPrzerwane (zmienione ustawienia przywrócone albo zapisane w dzienniku przywróceń)."
                    .to_owned(),
                blad: true,
            });
            WynikMain::Kod { kod: 130, wyjscia }
        }
        Err(inny) => WynikMain::Blad { wyjscia, blad: inny },
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[derive(Default)]
    struct Atrapa {
        serial: Option<String>,
        korzen: Option<PathBuf>,
        plik: Option<PathBuf>,
        odpowiedzi: Vec<(String, Result<String, String>)>,
        polecenia: Vec<String>,
        zalegle: Vec<String>,
        zrzut: Option<Vec<u8>>,
    }

    /// Najkrótszy zapis, który ma początek i koniec obrazu PNG.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\xaeB`\x82";

    impl Urzadzenie for Atrapa {
        fn sh(&mut self, polecenie: &str, _timeout: i64) -> Result<String, BladUrzadzenia> {
            self.polecenia.push(polecenie.to_owned());
            for (wzor, wynik) in &self.odpowiedzi {
                if polecenie.contains(wzor) {
                    return match wynik {
                        Ok(s) => Ok(s.clone()),
                        Err(msg) => Err(BladUrzadzenia::Runtime(msg.clone())),
                    };
                }
            }
            Ok(String::new())
        }

        fn run(&mut self, _args: &[String], _timeout: i64, _binarnie: bool) -> Result<WynikAdb, BladUrzadzenia> {
            Ok(WynikAdb::Bajty(self.zrzut.clone().unwrap_or_else(|| PNG.to_vec())))
        }

        fn polacz(&mut self) -> Result<(), BladUrzadzenia> {
            Ok(())
        }

        fn serial(&mut self) -> Result<Option<String>, BladUrzadzenia> {
            Ok(self.serial.clone())
        }

        fn korzen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
            Ok(self.korzen.clone())
        }

        fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
            Ok(self.plik.clone())
        }

        fn zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
            Ok(self.zalegle.clone())
        }

        fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn polecenia_przywrocenia_granice_ksztaltow() {
        assert_eq!(
            polecenia_przywrocenia("font_scale", "12.123456").unwrap(),
            vec!["settings put system font_scale 12.123456"]
        );
        assert!(polecenia_przywrocenia("font_scale", "12.1234567").is_err());
        assert_eq!(
            polecenia_przywrocenia("wm_density", "320").unwrap(),
            vec!["wm density 320"]
        );
        assert_eq!(
            polecenia_przywrocenia("demo", "1").unwrap(),
            vec!["am broadcast -a com.android.systemui.demo -e command exit"]
        );
        assert_eq!(
            polecenia_przywrocenia("samolot", "1").unwrap(),
            vec!["cmd connectivity airplane-mode enable"]
        );
        let blad = polecenia_przywrocenia("uprawnienie", "pl.x android.permission.CAMERA;reboot").unwrap_err();
        assert!(matches!(
            &blad,
            BladUrzadzenia::ValueError(tekst)
                if tekst == "nieznane ustawienie albo wartość w dzienniku przywróceń: uprawnienie='pl.x android.permission.CAMERA;reboot'"
        ));
    }

    #[test]
    fn przywroc_wpisy_po_zniknieciu_urzadzenia_nie_probuje_reszty() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("android-przywroc.json");
        let lista = serde_json::json!([
            {"id": "w1", "ustawienie": "wifi", "wartosc": "1", "sprawdz": true},
            {"id": "s1", "ustawienie": "samolot", "wartosc": "0", "sprawdz": true}
        ]);
        let wpisy = lista.as_array().unwrap().clone();
        let dane = serde_json::json!({"S1": lista});
        fs::write(&plik, dumps(&dane, false, false, Some(2))).unwrap();
        let mut adb = Atrapa {
            serial: Some("S1".to_owned()),
            plik: Some(plik.clone()),
            odpowiedzi: vec![("airplane-mode disable".to_owned(), Err("device not found".to_owned()))],
            ..Atrapa::default()
        };
        let nieudane = przywroc_wpisy(&mut adb, &wpisy).unwrap();
        assert_eq!(nieudane.len(), 2);
        assert!(
            adb.polecenia
                .iter()
                .any(|p| p == "cmd connectivity airplane-mode disable")
        );
        assert!(!adb.polecenia.iter().any(|p| p == "svc wifi enable"));
        assert!(plik.exists());
    }

    #[test]
    fn zmien_wpis_cofa_gdy_polecenie_nie_zmienilo_wartosci() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("android-przywroc.json");
        let mut adb = Atrapa {
            serial: Some("S1".to_owned()),
            plik: Some(plik.clone()),
            odpowiedzi: vec![
                ("pm revoke".to_owned(), Err("odmowa".to_owned())),
                (
                    "dumpsys package".to_owned(),
                    Ok("      android.permission.CAMERA: granted=true".to_owned()),
                ),
            ],
            ..Atrapa::default()
        };
        let mut wpisy = Vec::new();
        let blad = zmien_wpis(
            &mut adb,
            &mut wpisy,
            "test",
            "uprawnienie",
            "pl.x android.permission.CAMERA",
            &["pm revoke pl.x android.permission.CAMERA".to_owned()],
            true,
        )
        .unwrap_err();
        assert!(matches!(blad, BladUrzadzenia::Runtime(_)));
        assert!(wpisy.is_empty());
        assert!(!plik.exists());
    }

    #[test]
    fn scenariusz_przerwanie_czekania_przywraca_ustawienie() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("android-przywroc.json");
        let mut adb = Atrapa {
            serial: Some("S1".to_owned()),
            plik: Some(plik.clone()),
            odpowiedzi: vec![
                ("font_scale".to_owned(), Ok("1.15".to_owned())),
                ("wm size".to_owned(), Ok("Physical size: 1080x2340\n".to_owned())),
            ],
            ..Atrapa::default()
        };
        let outdir = t.sciezka().join("out");
        let mut licznik = 0;
        let mut przerwanie = || -> io::Result<()> {
            licznik += 1;
            if licznik >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            } else {
                Ok(())
            }
        };
        let blad = scenariusz(
            &mut adb,
            "duza-czcionka",
            "pl.x",
            &outdir,
            Some(&serde_json::json!({"jednorazowe": false, "przez_siec": false, "dlaczego": "telefon"})),
            10.0,
            &mut przerwanie,
        )
        .unwrap_err();
        assert!(matches!(blad, BladUrzadzenia::Przerwanie(_)));
        assert!(adb.polecenia.iter().any(|p| p == "settings put system font_scale 1.15"));
        assert!(!plik.exists());
    }

    #[test]
    fn uszkodzony_zrzut_to_blad_a_nie_plik() {
        let t = Katalog::nowy();
        for zly in [&b"Error: no display"[..], b"", &PNG[..PNG.len() - 4]] {
            let plik = t.sciezka().join("zly.png");
            let mut adb = Atrapa {
                zrzut: Some(zly.to_vec()),
                ..Atrapa::default()
            };
            let blad = zrzut(&mut adb, &plik).unwrap_err();
            assert!(
                matches!(&blad, BladUrzadzenia::Runtime(m) if m.contains("PNG")),
                "{blad:?}"
            );
            assert!(!plik.exists());
        }
        let plik = t.sciezka().join("dobry.png");
        zrzut(&mut Atrapa::default(), &plik).unwrap();
        assert_eq!(fs::read(&plik).unwrap(), PNG);
    }

    #[cfg(unix)]
    #[test]
    fn kod_bledu_adb_liczy_sie_tez_dla_danych_binarnych() {
        let dane = AdbDane {
            korzen: None,
            serial: Some("S1".to_owned()),
            adb: "false".to_owned(),
            env: None,
            plik_przywrocen: None,
            polaczony: true,
            przywrocone_zalegle: Vec::new(),
            zalegle: Vec::new(),
        };
        let blad = run_adb(&dane, &["exec-out".to_owned()], 30, true, &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, BladUrzadzenia::Runtime(_)));
    }

    #[test]
    fn literowka_w_tylko_to_blad_z_lista_testow() {
        let parsuj_tylko = |tylko: &str| {
            parsuj(
                &["wrogie", "pl.x", "out", "--tylko", tylko].map(str::to_owned),
                "jarvo skrypt urzadzenie",
            )
        };
        for (tylko, zla) in [("xyz", "'xyz'"), ("ciemny,duza-czcionk", "'duza-czcionk'")] {
            match parsuj_tylko(tylko) {
                WynikParsowania::Blad(t) => {
                    assert!(t.contains(&format!("argument --tylko: invalid choice: {zla}")), "{t}");
                    assert!(t.contains("start, duza-czcionka, maly-ekran"), "{t}");
                }
                inne => panic!("oczekiwano błędu: {inne:?}"),
            }
        }
        for tylko in ["duza-czcionka,ciemny", ""] {
            assert!(matches!(parsuj_tylko(tylko), WynikParsowania::Polecenie(_)), "{tylko}");
        }
    }

    #[test]
    fn nowy_id_ma_format_uuid4() {
        let a = nowy_id().unwrap();
        let b = nowy_id().unwrap();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_eq!(a.as_bytes()[12], b'4');
        assert!(matches!(a.as_bytes()[16], b'8' | b'9' | b'a' | b'b'));
        assert_ne!(a, b);
    }

    #[test]
    fn parser_pomoc_i_bledy() {
        let pomoc = parsuj(&["--help".to_owned()], "jarvo skrypt urzadzenie");
        match pomoc {
            WynikParsowania::Pomoc(t) => assert!(t.starts_with("usage: jarvo skrypt urzadzenie")),
            inne => panic!("oczekiwano pomocy: {inne:?}"),
        }
        let blad = parsuj(&["nieznane".to_owned()], "jarvo skrypt urzadzenie");
        match blad {
            WynikParsowania::Blad(t) => {
                assert!(t.contains("argument cmd: invalid choice: 'nieznane'"));
            }
            inne => panic!("oczekiwano błędu: {inne:?}"),
        }
        let blad = parsuj(&["wrogie".to_owned(), "a".to_owned()], "jarvo skrypt urzadzenie");
        match blad {
            WynikParsowania::Blad(t) => {
                assert!(t.contains("the following arguments are required: outdir"));
            }
            inne => panic!("oczekiwano błędu: {inne:?}"),
        }
        let logi = parsuj(
            &["logi".to_owned(), "--linie".to_owned(), "x".to_owned()],
            "jarvo skrypt urzadzenie",
        );
        match logi {
            WynikParsowania::Blad(t) => assert!(t.contains("invalid int value: 'x'")),
            inne => panic!("oczekiwano błędu: {inne:?}"),
        }
    }
}
