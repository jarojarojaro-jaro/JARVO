//! Autostart nadzorcy Jarva (docs/NATYWNIE.md: H22, c2 "Autostart", N08 `jarvo autostart on/off/status`, D08).
//!
//! Windows: zadanie Harmonogramu `Jarvo-<SID>` z XML w UTF-16, zapasowy wpis HKCU Run.
//! macOS: LaunchAgent `pl.jarvo.nadzorca.plist` w `~/Library/LaunchAgents`.
//! Linux: jednostka `jarvo.service` w katalogu menedżera `systemd --user`.
//! Logika bez Pythona; wiązanie PyO3 w `rust/jarvo-py/src/autostart.rs`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::prawdziwa;
use crate::otoczenie::{Bez, Otoczenie};
use crate::przenosne;
use crate::sciezki::{self, LINUX, MACOS, Uklad, WINDOWS};
use crate::system;
use crate::zmiany_hosta::{self, Rejestr};

/// Polecenie systemu używane przez funkcje autostartu.
pub type Wykonaj<'a, E> = dyn FnMut(&[String]) -> Result<(i32, String), E> + 'a;
/// Log komunikatów autostartu.
pub type Log<'a, E> = dyn FnMut(&str) -> Result<(), E> + 'a;

/// Znane systemy.
pub const SYSTEMY: [&str; 3] = ["windows", "macos", "linux"];
/// Znacznik w opisie zadania i w nagłówku jednostki.
pub const ZNACZNIK: &str = "[jarvo-autostart]";
/// Przestrzeń nazw schematu Harmonogramu zadań.
pub const NS: &str = "http://schemas.microsoft.com/windows/2004/02/mit/task";
/// Opóźnienie wyzwalacza logowania.
pub const OPOZNIENIE: &str = "PT15S";
/// Powtarzanie wyzwalacza czasu.
pub const CO_ILE: &str = "PT5M";
/// Stały początek cyklu.
pub const POCZATEK_CYKLU: &str = "2026-01-01T00:00:00";
/// Etykieta LaunchAgenta.
pub const ETYKIETA: &str = "pl.jarvo.nadzorca";
/// Nazwa jednostki systemd.
pub const JEDNOSTKA: &str = "jarvo";
/// Czas na zatrzymanie nadzorcy.
pub const LIMIT_ZATRZYMANIA: i64 = 45;
/// Klucz HKCU Run.
pub const KLUCZ_RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Ścieżka launchctl.
pub const LAUNCHCTL: &str = "/bin/launchctl";
/// Przerwa między próbami bootstrap launchctl.
pub const PRZERWA_LAUNCHCTL: f64 = 1.0;
/// Wynik SCHED_S_TASK_RUNNING w kolumnie Last Result.
pub const WYNIK_DZIALA: &str = "267009";
/// Domyślne wartości ustawień Harmonogramu (eksport ich nie zapisuje).
pub const DOMYSLNE: [(&str, &str); 5] = [
    ("MultipleInstancesPolicy", "IgnoreNew"),
    ("DisallowStartIfOnBatteries", "true"),
    ("StopIfGoingOnBatteries", "true"),
    ("ExecutionTimeLimit", "PT72H"),
    ("Priority", "7"),
];
/// Polskie nazwy wyzwalaczy w opisie stanu.
pub const WYZWALACZE: [(&str, &str); 3] = [
    ("LogonTrigger", "logowanie"),
    ("SessionStateChangeTrigger", "odblokowanie sesji"),
    ("TimeTrigger", "co 5 minut"),
];
/// Katalogi XDG, od których zależy układ Jarva na Linuksie.
pub const XDG: [(&str, &[&str]); 4] = [
    ("XDG_DATA_HOME", &[".local", "share"]),
    ("XDG_STATE_HOME", &[".local", "state"]),
    ("XDG_CACHE_HOME", &[".cache"]),
    ("XDG_CONFIG_HOME", &[".config"]),
];
/// Wzór nazwy zmiennej środowiska.
pub const WZOR_NAZWA_ZMIENNEJ: &str = r"[A-Za-z_][A-Za-z0-9_]*";

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for e in elementy {
        wynik.push(e);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst(p: &Path) -> String {
    zmiany_hosta::sciezka_tekst(&system::pathlib(p.as_os_str()))
}

fn sciezka_py(s: &str) -> PathBuf {
    system::pathlib(zmiany_hosta::sciezka_z_tekstu(s).as_os_str())
}

fn dom_sciezka(dom: Option<&Path>) -> Result<PathBuf, Blad> {
    match dom {
        Some(d) => Ok(system::pathlib(d.as_os_str())),
        None => system::dom(),
    }
}

fn wartosc_tekst(v: &Value) -> String {
    crate::manifest::tekst_pythona(v)
}

fn blad_autostartu(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Autostart, tekst)
}

fn wartosc_prawdziwa(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", crate::manifest::typ_pythona(inne)),
        )),
    }
}

fn pole_napis<'a>(v: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    match pole(v, klucz)? {
        Value::String(s) => Ok(s),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, got {}", crate::manifest::typ_pythona(inne)),
        )),
    }
}

fn mapa_get<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(klucz),
        _ => None,
    }
}

fn tablica_napisow(lista: &[String]) -> Value {
    Value::Array(lista.iter().map(|s| Value::String(s.clone())).collect())
}

fn napisy_z_value(v: Option<&Value>) -> Result<Vec<String>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(lista)) => lista
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                inne => Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, got {}", crate::manifest::typ_pythona(inne)),
                )),
            })
            .collect(),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", crate::manifest::typ_pythona(inne)),
        )),
    }
}

fn linie_py(tekst: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0;
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut i = 0;
    while i < znaki.len() {
        let (indeks, z) = znaki[i];
        let lamie = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if lamie {
            wynik.push(&tekst[start..indeks]);
            let mut nastepny = indeks + z.len_utf8();
            if z == '\r' && i + 1 < znaki.len() && znaki[i + 1].1 == '\n' {
                nastepny += 1;
                i += 1;
            }
            start = nastepny;
        }
        i += 1;
    }
    if start < tekst.len() {
        wynik.push(&tekst[start..]);
    }
    wynik
}

/// Pierwszy niepusty wiersz wyjścia programu, do komunikatu (najwyżej 300 znaków).
pub fn linia(tekst: &str) -> String {
    for w in linie_py(tekst) {
        let s = system::py_strip(w);
        if !s.is_empty() {
            return s.chars().take(300).collect();
        }
    }
    "brak komunikatu".to_owned()
}

/// `system_biezacy`: windows, macos albo linux.
pub fn system_biezacy() -> Result<&'static str, Blad> {
    if WINDOWS {
        Ok("windows")
    } else if MACOS {
        Ok("macos")
    } else if LINUX {
        Ok("linux")
    } else {
        Err(blad_autostartu("Autostart Jarva działa na Windows, macOS i Linuksie."))
    }
}

/// `_system`: pusty albo None wybiera bieżący system; nieznany to ValueError.
pub fn system_wybierz(system: Option<&str>) -> Result<String, Blad> {
    let s = match system {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => system_biezacy()?.to_owned(),
    };
    if !SYSTEMY.contains(&s.as_str()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("system {}: znane są {}", system::repr_napisu(&s), SYSTEMY.join(", ")),
        ));
    }
    Ok(s)
}

fn windows_pelna(sciezka: &str) -> bool {
    let b = sciezka.as_bytes();
    let (dysk, korzen) = if (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic())
        || b.starts_with(b"\\\\")
        || b.starts_with(b"//")
    {
        (true, 2)
    } else {
        (false, 0)
    };
    let bezwzgledna = if b.first().is_some_and(|c| *c == b'\\' || *c == b'/') {
        true
    } else if dysk {
        b.get(korzen).is_some_and(|c| *c == b'\\' || *c == b'/')
    } else {
        false
    };
    dysk && bezwzgledna
}

fn posix_pelna(sciezka: &str) -> bool {
    sciezka.starts_with('/')
}

/// `_argv`: argumenty jako napisy, pełna ścieżka programu, bez znaków nowej linii i NUL.
pub fn sprawdz_argv(argv: &[String], system: &str) -> Result<Vec<String>, Blad> {
    if argv.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "autostart: puste polecenie"));
    }
    let pelna = if system == "windows" {
        windows_pelna(&argv[0])
    } else {
        posix_pelna(&argv[0])
    };
    if !pelna {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "autostart: program musi mieć pełną ścieżkę, a jest {}",
                system::repr_napisu(&argv[0])
            ),
        ));
    }
    for a in argv {
        if a.contains('\0') || a.contains('\r') || a.contains('\n') {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "autostart: argument ze znakiem nowego wiersza albo NUL: {}",
                    system::repr_napisu(a)
                ),
            ));
        }
        if system == "windows" && a.contains('%') {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "autostart: Harmonogram rozwija %ZMIENNE% w poleceniu, a argument ma znak %: {}",
                    system::repr_napisu(a)
                ),
            ));
        }
    }
    Ok(argv.to_vec())
}

pub fn klucz_korzenia(p: &Path) -> Result<String, Blad> {
    let abs = system::abspath(p.as_os_str()).map_err(Blad::bez_sciezki)?;
    let norm = system::normcase(abs.as_os_str());
    Ok(zmiany_hosta::tekst_z_os(&norm))
}

pub fn przyrostek(u: &Uklad, env: &HashMap<String, OsString>) -> Result<String, Blad> {
    let bez = Bez {
        otoczenie: env,
        nazwa: "JARVO_ROOT",
    };
    let domyslny = match sciezki::uklad(&bez) {
        Ok(d) => Some(d.root),
        Err(_) => None,
    };
    let klucz = klucz_korzenia(&u.root)?;
    if let Some(domyslny) = domyslny
        && klucz_korzenia(&domyslny)? == klucz
    {
        return Ok(String::new());
    }
    let suma = zmiany_hosta::sha_napisu(&klucz)?;
    Ok(format!("-{}", &suma[..8]))
}

fn casefold(s: &str) -> String {
    zmiany_hosta::casefold(s)
}

fn sid_podobny(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix("S-1-") else {
        return false;
    };
    let czesci: Vec<&str> = reszta.split('-').collect();
    czesci.len() >= 2
        && czesci
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|z| z.is_ascii_digit()))
}

pub fn konto_w_nazwie(kto: &str) -> Result<String, Blad> {
    if sid_podobny(kto) {
        return Ok(kto.to_owned());
    }
    let po = kto.replace('\\', "-");
    let mut czytelne = String::new();
    let mut w_ciagu = false;
    for z in po.chars() {
        let ok = z.is_ascii_alphanumeric() || z == '.' || z == '-';
        if ok {
            czytelne.push(z);
            w_ciagu = false;
        } else if !w_ciagu {
            czytelne.push('_');
            w_ciagu = true;
        }
    }
    let czytelne: String = czytelne
        .trim_matches(|z| z == '_' || z == '.')
        .chars()
        .take(40)
        .collect();
    let widoczne = if czytelne.is_empty() { "konto" } else { &czytelne };
    let suma = zmiany_hosta::sha_napisu(&casefold(kto))?;
    Ok(format!("{widoczne}-{}", &suma[..suma.len().min(8)]))
}

/// Windows: "Jarvo-<SID>" albo z przyrostkiem korzenia (JARVO_ROOT).
pub fn nazwa_zadania(u: &Uklad, env: &HashMap<String, OsString>, kto: &str) -> Result<String, Blad> {
    Ok(format!("Jarvo-{}{}", konto_w_nazwie(kto)?, przyrostek(u, env)?))
}

/// macOS: etykieta LaunchAgenta.
pub fn etykieta_agenta(u: &Uklad, env: &HashMap<String, OsString>) -> Result<String, Blad> {
    Ok(format!("{ETYKIETA}{}", przyrostek(u, env)?))
}

/// Linux: jednostka systemd --user.
pub fn nazwa_jednostki(u: &Uklad, env: &HashMap<String, OsString>) -> Result<String, Blad> {
    Ok(format!("{JEDNOSTKA}{}.service", przyrostek(u, env)?))
}

/// Środowisko LaunchAgenta i jednostki systemd z chwili instalacji.
pub fn zmienne_uslugi(
    u: &Uklad,
    system: &str,
    env: &HashMap<String, OsString>,
    dom: Option<&Path>,
) -> Result<Vec<(String, String)>, Blad> {
    let mut wynik = Vec::new();
    if system == "macos" || env.zmienna("JARVO_ROOT").is_some() || !przyrostek(u, env)?.is_empty() {
        wynik.push(("JARVO_ROOT".to_owned(), tekst(&u.root)));
    }
    for (nazwa, domyslna) in XDG {
        if let Some(w) = env.zmienna(nazwa) {
            let abs = system::abspath(w.as_os_str()).map_err(Blad::bez_sciezki)?;
            wynik.push((nazwa.to_owned(), tekst(&abs)));
        } else if system == "linux" {
            let dom = dom_sciezka(dom)?;
            let p = zlacz_wiele(&dom, domyslna);
            wynik.push((nazwa.to_owned(), tekst(&p)));
        }
    }
    Ok(wynik)
}

fn nazwa_zmiennej_ok(nazwa: &str) -> bool {
    let b = nazwa.as_bytes();
    if b.is_empty() {
        return false;
    }
    let pierwsza = b[0].is_ascii_alphabetic() || b[0] == b'_';
    pierwsza && b[1..].iter().all(|z| z.is_ascii_alphanumeric() || *z == b'_')
}

/// `_zmienne`: walidacja zmiennych środowiska usługi.
pub fn zmienne(zmienne: Option<&[(String, String)]>) -> Result<Vec<(String, String)>, Blad> {
    let mut wynik = Vec::new();
    if let Some(zmienne) = zmienne {
        for (nazwa, wartosc) in zmienne {
            if !nazwa_zmiennej_ok(nazwa) || wartosc.contains('\0') || wartosc.contains('\r') || wartosc.contains('\n') {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("autostart: zmienna środowiska {nazwa}={}", system::repr_napisu(wartosc)),
                ));
            }
            wynik.push((nazwa.clone(), wartosc.clone()));
        }
    }
    Ok(wynik)
}

/// Pusty stan autostartu.
pub fn pusty_stan(system: &str, nazwa: &str, plik: Option<&Path>) -> Value {
    let mut m = Map::new();
    m.insert("system".to_owned(), Value::String(system.to_owned()));
    m.insert("mechanizm".to_owned(), Value::Null);
    m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("plik".to_owned(), plik.map_or(Value::Null, |p| Value::String(tekst(p))));
    m.insert("wlaczony".to_owned(), Value::Bool(false));
    m.insert("nasz".to_owned(), Value::Bool(false));
    m.insert("dziala".to_owned(), Value::Null);
    m.insert("pid".to_owned(), Value::Null);
    Value::Object(m)
}

/// Jeden wiersz dla `jarvo status`.
pub fn opis(s: &Value) -> Result<String, Blad> {
    let mechanizm = mapa_get(s, "mechanizm").filter(|v| prawdziwa(v)).map(wartosc_tekst);
    let blad = mapa_get(s, "blad").filter(|v| prawdziwa(v)).map(wartosc_tekst);
    let Some(mechanizm) = mechanizm else {
        let mut wynik = "wyłączony".to_owned();
        if let Some(blad) = blad {
            wynik.push_str(&format!(" ({blad})"));
        }
        return Ok(wynik);
    };
    let nazwa_mech = match mechanizm.as_str() {
        "harmonogram" => "zadanie Harmonogramu",
        "run" => "wpis HKCU Run",
        "launchagent" => "LaunchAgent",
        "systemd" => "usługa systemd --user",
        _ => {
            return Err(Blad::komunikat(Rodzaj::BrakKlucza, mechanizm));
        }
    };
    let nazwa = pole_napis(s, "nazwa")?;
    let mut czesci = vec![format!("{nazwa_mech} {nazwa}")];
    if mechanizm == "run" {
        czesci.push("bez podtrzymania po awarii".to_owned());
    }
    match mapa_get(s, "nasz") {
        None | Some(Value::Null) => czesci.push("nie wiadomo, czy założył go Jarvo".to_owned()),
        Some(v) if !prawdziwa(v) => czesci.push("nie założył go Jarvo".to_owned()),
        Some(_) if !wartosc_prawdziwa(mapa_get(s, "blad")) => {
            let wylaczone_w_systemie = match mapa_get(s, "wylaczone_w_systemie") {
                Some(v) => prawdziwa(v),
                None => !wartosc_prawdziwa(mapa_get(s, "wlaczony")),
            };
            let mut wylaczone: Vec<String> = Vec::new();
            if wylaczone_w_systemie {
                wylaczone.push("wyłączone w systemie".to_owned());
            }
            if let Some(v) = mapa_get(s, "wylaczone_wyzwalacze")
                && prawdziwa(v)
            {
                let lista = napisy_z_value(Some(v)).unwrap_or_default();
                let nazwy: Vec<String> = lista
                    .iter()
                    .map(|w| {
                        WYZWALACZE
                            .iter()
                            .find(|(k, _)| *k == w.as_str())
                            .map_or_else(|| w.clone(), |(_, opis)| (*opis).to_owned())
                    })
                    .collect();
                wylaczone.push(format!("wyłączone wyzwalacze: {}", nazwy.join(", ")));
            }
            if !wylaczone.is_empty() {
                czesci.push(format!("{} (włączy je jarvo autostart on)", wylaczone.join(", ")));
            }
        }
        Some(_) => {}
    }
    match mapa_get(s, "dziala") {
        Some(Value::Bool(true)) => {
            let pid = pole(s, "pid")?;
            if prawdziwa(pid) {
                czesci.push(format!("działa, pid {}", wartosc_tekst(pid)));
            } else {
                czesci_push_dziala(&mut czesci);
            }
        }
        Some(Value::Bool(false)) => czesci.push("nie działa".to_owned()),
        _ => {}
    }
    if wartosc_prawdziwa(mapa_get(s, "linger")) {
        czesci.push("także bez logowania (linger)".to_owned());
    }
    if let Some(b) = mapa_get(s, "blad").filter(|v| prawdziwa(v)) {
        czesci.push(wartosc_tekst(b));
    }
    let stan = if wartosc_prawdziwa(mapa_get(s, "wlaczony")) && wartosc_prawdziwa(mapa_get(s, "nasz")) {
        "włączony"
    } else {
        "nieaktywny"
    };
    Ok(format!("{stan} ({})", czesci.join(", ")))
}

fn czesci_push_dziala(czesci: &mut Vec<String>) {
    czesci.push("działa".to_owned());
}

/// `_schtasks`: pełna ścieżka schtasks.exe (z SystemRoot albo C:\Windows).
pub fn schtasks() -> String {
    let root = std::env::var("SystemRoot")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| r"C:\Windows".to_owned());
    nt_join(&nt_join(&root, "System32"), "schtasks.exe")
}

fn nt_join(a: &str, b: &str) -> String {
    if b.starts_with('\\') || b.starts_with('/') || (b.len() >= 2 && b.as_bytes()[1] == b':') {
        return b.to_owned();
    }
    if a.is_empty() {
        return b.to_owned();
    }
    if a.ends_with('\\') || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}\\{b}")
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    pub type Handle = *mut c_void;
    #[link(name = "kernel32")]
    // SAFETY: deklaracje funkcji systemowych z poprawnymi sygnaturami typów C.
    unsafe extern "system" {
        pub fn GetCurrentProcess() -> Handle;
        pub fn CloseHandle(h: Handle) -> i32;
        pub fn LocalFree(h: *mut c_void) -> *mut c_void;
    }
    #[link(name = "advapi32")]
    // SAFETY: deklaracje funkcji systemowych z poprawnymi sygnaturami typów C.
    unsafe extern "system" {
        pub fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        pub fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
        pub fn ConvertSidToStringSidW(sid: *mut c_void, string: *mut *mut u16) -> i32;
    }
}

/// SID bieżącego użytkownika z tokenu procesu.
pub fn sid() -> Result<String, Blad> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        let mut token: win::Handle = std::ptr::null_mut();
        // SAFETY: uchwyt bieżącego procesu i wskaźnik na lokalny token.
        let ok = unsafe { win::OpenProcessToken(win::GetCurrentProcess(), 0x0008, &mut token) };
        if ok == 0 {
            return Err(Blad::bez_sciezki(io::Error::last_os_error()));
        }
        let wynik = (|| -> Result<String, Blad> {
            let mut n: u32 = 0;
            // SAFETY: pytanie o rozmiar bufora z pustym wskaźnikiem jest dozwolone.
            unsafe {
                win::GetTokenInformation(token, 1, std::ptr::null_mut(), 0, &mut n);
            }
            if n == 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            let mut bufor = vec![0u8; n as usize];
            // SAFETY: bufor ma długość n bajtów podaną przez poprzednie wywołanie.
            let ok = unsafe { win::GetTokenInformation(token, 1, bufor.as_mut_ptr().cast::<c_void>(), n, &mut n) };
            if ok == 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            // SAFETY: bufor zawiera wskaźnik SID z danymi o poprawnej długości.
            let sid_ptr = unsafe { std::ptr::read_unaligned(bufor.as_ptr().cast::<*mut c_void>()) };
            let mut tekst_sid: *mut u16 = std::ptr::null_mut();
            // SAFETY: wskaźnik SID z tokenu, a wynik zwalniamy LocalFree.
            let ok = unsafe { win::ConvertSidToStringSidW(sid_ptr, &mut tekst_sid) };
            if ok == 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            let mut dlugosc = 0usize;
            // SAFETY: tekst_sid to napis zakończony zerem zwrócony przez ConvertSidToStringSidW.
            unsafe {
                while *tekst_sid.add(dlugosc) != 0 {
                    dlugosc += 1;
                }
            }
            // SAFETY: wycinek obejmuje dlugosc jednostek przed zakończeniem zerem.
            let wynik = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(tekst_sid, dlugosc) });
            // SAFETY: pamiec przydzielona przez system funkcją ConvertSidToStringSidW.
            unsafe {
                win::LocalFree(tekst_sid.cast());
            }
            Ok(wynik)
        })();
        // SAFETY: token otwarty przez OpenProcessToken zamykamy raz.
        unsafe {
            win::CloseHandle(token);
        }
        return wynik;
    }
    #[cfg(not(windows))]
    {
        Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "module 'ctypes' has no attribute 'WinDLL'",
        ))
    }
}

/// SID bieżącego użytkownika albo zapas DOMENA\użytkownik z otoczenia procesu.
pub fn uzytkownik_windows() -> Result<String, Blad> {
    if WINDOWS {
        match sid() {
            Ok(sid) => return Ok(sid),
            Err(Blad::System { .. }) => {}
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::System, ..
            }) => {}
            Err(e) => return Err(e),
        }
    }
    let kto = std::env::var("USERNAME").unwrap_or_default();
    let domena = std::env::var("USERDOMAIN").unwrap_or_default();
    if kto.is_empty() {
        return Err(blad_autostartu(
            "Nie wiem, kim jest bieżący użytkownik Windows (brak SID i USERNAME).",
        ));
    }
    Ok(if domena.is_empty() {
        kto
    } else {
        format!("{domena}\\{kto}")
    })
}

fn escape_xml_tekst(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn escape_xml_atrybut(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#09;")
}

struct Element {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn nowy(tag: &str, attrs: &[(&str, &str)]) -> Self {
        Element {
            tag: tag.to_owned(),
            attrs: attrs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            text: String::new(),
            children: Vec::new(),
        }
    }

    fn dodaj(&mut self, tag: &str, tekst: Option<&str>) -> &mut Element {
        let mut e = Element::nowy(tag, &[]);
        if let Some(t) = tekst {
            e.text = t.to_owned();
        }
        self.children.push(e);
        self.children.last_mut().unwrap()
    }
}

fn serializuj_xml(e: &Element, poziom: usize, out: &mut String) {
    out.push('<');
    out.push_str(&e.tag);
    for (k, v) in &e.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape_xml_atrybut(v));
        out.push('"');
    }
    if !e.children.is_empty() {
        out.push_str(">\n");
        for c in &e.children {
            out.push_str(&"  ".repeat(poziom + 1));
            serializuj_xml(c, poziom + 1, out);
            out.push('\n');
        }
        out.push_str(&"  ".repeat(poziom));
        out.push_str("</");
        out.push_str(&e.tag);
        out.push('>');
    } else if e.text.is_empty() {
        out.push_str(" />");
    } else {
        out.push('>');
        out.push_str(&escape_xml_tekst(&e.text));
        out.push_str("</");
        out.push_str(&e.tag);
        out.push('>');
    }
}

fn list2cmdline(argv: &[String]) -> String {
    let mut wynik = String::new();
    for arg in argv {
        if !wynik.is_empty() {
            wynik.push(' ');
        }
        let needquote = arg.contains(' ') || arg.contains('\t') || arg.is_empty();
        if needquote {
            wynik.push('"');
        }
        let mut bs = 0usize;
        for z in arg.chars() {
            match z {
                '\\' => bs += 1,
                '"' => {
                    for _ in 0..bs * 2 {
                        wynik.push('\\');
                    }
                    bs = 0;
                    wynik.push_str("\\\"");
                }
                z => {
                    for _ in 0..bs {
                        wynik.push('\\');
                    }
                    bs = 0;
                    wynik.push(z);
                }
            }
        }
        for _ in 0..bs {
            wynik.push('\\');
        }
        if needquote {
            for _ in 0..bs {
                wynik.push('\\');
            }
            wynik.push('"');
        }
    }
    wynik
}

fn xml_tekst(argv: &[String], uzytkownik: &str, katalog: Option<&Path>, zapasowe: bool, odcisk: &str) -> String {
    let mut task = Element::nowy("Task", &[("version", "1.2"), ("xmlns", NS)]);
    {
        let info = task.dodaj("RegistrationInfo", None);
        info.dodaj("Author", Some("Jarvo"));
        let opis =
            format!("Jarvo: nadzorca procesów (jarvo serwis) po zalogowaniu i po awarii. {ZNACZNIK} odcisk={odcisk}");
        info.dodaj("Description", Some(&opis));
    }
    {
        let wyzwalacze = task.dodaj("Triggers", None);
        let t = wyzwalacze.dodaj("LogonTrigger", None);
        t.dodaj("Enabled", Some("true"));
        t.dodaj("UserId", Some(uzytkownik));
        t.dodaj("Delay", Some(OPOZNIENIE));
        if zapasowe {
            let t = wyzwalacze.dodaj("SessionStateChangeTrigger", None);
            t.dodaj("Enabled", Some("true"));
            t.dodaj("UserId", Some(uzytkownik));
            t.dodaj("StateChange", Some("SessionUnlock"));
            let t = wyzwalacze.dodaj("TimeTrigger", None);
            t.dodaj("Enabled", Some("true"));
            t.dodaj("StartBoundary", Some(POCZATEK_CYKLU));
            let powtorz = t.dodaj("Repetition", None);
            powtorz.dodaj("Interval", Some(CO_ILE));
            powtorz.dodaj("StopAtDurationEnd", Some("false"));
        }
    }
    {
        let princip = task.dodaj("Principals", None);
        let kto = princip.dodaj("Principal", None);
        kto.attrs.push(("id".to_owned(), "Author".to_owned()));
        kto.dodaj("UserId", Some(uzytkownik));
        kto.dodaj("LogonType", Some("InteractiveToken"));
        kto.dodaj("RunLevel", Some("LeastPrivilege"));
    }
    {
        let ust = task.dodaj("Settings", None);
        for (nazwa, wartosc) in [
            ("MultipleInstancesPolicy", "IgnoreNew"),
            ("DisallowStartIfOnBatteries", "false"),
            ("StopIfGoingOnBatteries", "false"),
            ("AllowHardTerminate", "true"),
            ("StartWhenAvailable", "true"),
            ("RunOnlyIfNetworkAvailable", "false"),
        ] {
            ust.dodaj(nazwa, Some(wartosc));
        }
        let bez = ust.dodaj("IdleSettings", None);
        bez.dodaj("StopOnIdleEnd", Some("false"));
        bez.dodaj("RestartOnIdle", Some("false"));
        for (nazwa, wartosc) in [
            ("AllowStartOnDemand", "true"),
            ("Enabled", "true"),
            ("Hidden", "false"),
            ("RunOnlyIfIdle", "false"),
            ("WakeToRun", "false"),
            ("ExecutionTimeLimit", "PT0S"),
            ("Priority", "5"),
        ] {
            ust.dodaj(nazwa, Some(wartosc));
        }
        let ponow = ust.dodaj("RestartOnFailure", None);
        ponow.dodaj("Interval", Some("PT1M"));
        ponow.dodaj("Count", Some("999"));
    }
    {
        let mut akcje = Element::nowy("Actions", &[]);
        akcje.attrs.push(("Context".to_owned(), "Author".to_owned()));
        let mut exec = Element::nowy("Exec", &[]);
        exec.dodaj("Command", Some(&argv[0]));
        if argv.len() > 1 {
            let argumenty = list2cmdline(&argv[1..]);
            exec.dodaj("Arguments", Some(&argumenty));
        }
        if let Some(k) = katalog {
            exec.dodaj("WorkingDirectory", Some(&tekst(k)));
        }
        akcje.children.push(exec);
        task.children.push(akcje);
    }
    let mut out = String::new();
    serializuj_xml(&task, 0, &mut out);
    format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n{out}\n")
}

/// `_xml`: definicja zadania Harmonogramu jako tekst XML.
pub fn xml(argv: &[String], uzytkownik: &str, katalog: Option<&Path>, zapasowe: bool, odcisk: &str) -> String {
    xml_tekst(argv, uzytkownik, katalog, zapasowe, odcisk)
}

pub fn xml_i_odcisk(
    argv: &[String],
    uzytkownik: &str,
    katalog: Option<&Path>,
    zapasowe: bool,
) -> Result<(Vec<u8>, String), Blad> {
    let argv = sprawdz_argv(argv, "windows")?;
    let bez = xml_tekst(&argv, uzytkownik, katalog, zapasowe, "");
    let odcisk = zmiany_hosta::sha_napisu(&bez)?;
    let odcisk = odcisk[..12].to_owned();
    let pelny = xml_tekst(&argv, uzytkownik, katalog, zapasowe, &odcisk);
    let mut dane = vec![0xff, 0xfe];
    for u in pelny.encode_utf16() {
        dane.extend_from_slice(&u.to_le_bytes());
    }
    Ok((dane, odcisk))
}

/// `xml_zadania`: definicja zadania w UTF-16 z BOM.
pub fn xml_zadania(argv: &[String], uzytkownik: &str, katalog: Option<&Path>, zapasowe: bool) -> Result<Vec<u8>, Blad> {
    Ok(xml_i_odcisk(argv, uzytkownik, katalog, zapasowe)?.0)
}

fn dekoduj_encje(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        if znaki[i] == '&'
            && let Some(koniec) = (i + 1..znaki.len()).find(|&j| znaki[j] == ';')
        {
            let encja: String = znaki[i + 1..koniec].iter().collect();
            let zamiana = match encja.as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if encja.starts_with("#x") || encja.starts_with("#X") => encja
                    .get(2..)
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .and_then(char::from_u32),
                _ => encja
                    .strip_prefix('#')
                    .and_then(|s| s.parse::<u32>().ok())
                    .and_then(char::from_u32),
            };
            if let Some(z) = zamiana {
                out.push(z);
                i = koniec + 1;
                continue;
            }
        }
        out.push(znaki[i]);
        i += 1;
    }
    out
}

fn lokalna_nazwa(tag: &str) -> &str {
    tag.rsplit(':').next().unwrap_or(tag)
}

struct ParserXml<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> ParserXml<'a> {
    fn nowy(s: &'a str) -> Self {
        ParserXml { s, i: 0 }
    }

    fn reszta(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn biale(&mut self) {
        while let Some(z) = self.reszta().chars().next() {
            if system::py_isspace(z) {
                self.i += z.len_utf8();
            } else {
                break;
            }
        }
    }

    fn do_konca(&mut self, wzor: &str) -> Option<()> {
        let pozycja = self.reszta().find(wzor)?;
        self.i += pozycja + wzor.len();
        Some(())
    }

    fn nazwa(&mut self) -> String {
        let start = self.i;
        while let Some(z) = self.reszta().chars().next() {
            if system::py_isspace(z) || z == '/' || z == '>' || z == '=' {
                break;
            }
            self.i += z.len_utf8();
        }
        self.s[start..self.i].to_owned()
    }

    fn atrybuty(&mut self) -> Result<Vec<(String, String)>, ()> {
        let mut wynik = Vec::new();
        loop {
            self.biale();
            let reszta = self.reszta();
            if reszta.is_empty() {
                return Err(());
            }
            if reszta.starts_with('>') || reszta.starts_with("/>") {
                return Ok(wynik);
            }
            let nazwa = self.nazwa();
            if nazwa.is_empty() {
                return Err(());
            }
            self.biale();
            if !self.reszta().starts_with('=') {
                return Err(());
            }
            self.i += 1;
            self.biale();
            let cudzyslow = match self.reszta().chars().next() {
                Some('"') => '"',
                Some('\'') => '\'',
                _ => return Err(()),
            };
            self.i += 1;
            let start = self.i;
            while let Some(z) = self.reszta().chars().next() {
                if z == cudzyslow {
                    break;
                }
                self.i += z.len_utf8();
            }
            if !self.reszta().starts_with(cudzyslow) {
                return Err(());
            }
            let wartosc = dekoduj_encje(&self.s[start..self.i]);
            self.i += cudzyslow.len_utf8();
            wynik.push((nazwa, wartosc));
        }
    }

    fn parsuj(&mut self) -> Result<Element, ()> {
        let mut stack: Vec<Element> = Vec::new();
        let mut korzen: Option<Element> = None;
        loop {
            if self.i >= self.s.len() {
                if stack.is_empty() {
                    return korzen.ok_or(());
                }
                return Err(());
            }
            let reszta = self.reszta();
            if reszta.starts_with("<?") {
                self.do_konca("?>").ok_or(())?;
                continue;
            }
            if reszta.starts_with("<!--") {
                self.do_konca("-->").ok_or(())?;
                continue;
            }
            if reszta.starts_with("<![CDATA[") {
                self.i += 9;
                let start = self.i;
                let reszta_cdata = self.reszta();
                let koniec = reszta_cdata.find("]]>").ok_or(())?;
                let tekst = &self.s[start..start + koniec];
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(tekst);
                }
                self.i = start + koniec + 3;
                continue;
            }
            if reszta.starts_with("<!") {
                self.do_konca(">").ok_or(())?;
                continue;
            }
            if reszta.starts_with("</") {
                self.i += 2;
                let nazwa = self.nazwa();
                self.biale();
                if !self.reszta().starts_with('>') {
                    return Err(());
                }
                self.i += 1;
                let element = stack.pop().ok_or(())?;
                if lokalna_nazwa(&element.tag) != lokalna_nazwa(&nazwa) {
                    return Err(());
                }
                if let Some(top) = stack.last_mut() {
                    top.children.push(element);
                } else {
                    if korzen.is_some() {
                        return Err(());
                    }
                    korzen = Some(element);
                }
                continue;
            }
            if reszta.starts_with('<') {
                self.i += 1;
                let nazwa = self.nazwa();
                if nazwa.is_empty() {
                    return Err(());
                }
                let atrybuty = self.atrybuty()?;
                let mut element = Element {
                    tag: lokalna_nazwa(&nazwa).to_owned(),
                    attrs: atrybuty,
                    text: String::new(),
                    children: Vec::new(),
                };
                if self.reszta().starts_with("/>") {
                    self.i += 2;
                    if let Some(top) = stack.last_mut() {
                        top.children.push(element);
                    } else {
                        if korzen.is_some() {
                            return Err(());
                        }
                        korzen = Some(element);
                    }
                } else if self.reszta().starts_with('>') {
                    self.i += 1;
                    element.text.clear();
                    stack.push(element);
                } else {
                    return Err(());
                }
                continue;
            }
            let start = self.i;
            while let Some(z) = self.reszta().chars().next() {
                if z == '<' {
                    break;
                }
                self.i += z.len_utf8();
            }
            let tekst = dekoduj_encje(&self.s[start..self.i]);
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&tekst);
            } else if !system::py_strip(&tekst).is_empty() {
                return Err(());
            }
        }
    }
}

fn parsuj_xml(tekst: &str) -> Result<Element, ()> {
    let bez = tekst.trim_start_matches('\u{feff}');
    let mut parser = ParserXml::nowy(bez);
    parser.parsuj()
}

fn znajdz_dziecko<'a>(e: &'a Element, tag: &str) -> Option<&'a Element> {
    e.children.iter().find(|c| c.tag == tag)
}

fn znajdz_sciezke<'a>(e: &'a Element, sciezka: &[&str]) -> Option<&'a Element> {
    let mut biezacy = e;
    for czesc in sciezka {
        biezacy = znajdz_dziecko(biezacy, czesc)?;
    }
    Some(biezacy)
}

fn pole_xml(e: &Element, sciezka: &[&str], domyslna: &str) -> String {
    match znajdz_sciezke(e, sciezka) {
        Some(el) => system::py_strip(&el.text).to_owned(),
        None => domyslna.to_owned(),
    }
}

fn pusty_xml() -> Value {
    let mut m = Map::new();
    m.insert("opis".to_owned(), Value::String(String::new()));
    m.insert("polecenie".to_owned(), Value::String(String::new()));
    m.insert("argumenty".to_owned(), Value::String(String::new()));
    m.insert("wlaczone".to_owned(), Value::Bool(true));
    let mut ust = Map::new();
    for (k, v) in DOMYSLNE {
        ust.insert(k.to_owned(), Value::String(v.to_owned()));
    }
    m.insert("ustawienia".to_owned(), Value::Object(ust));
    m.insert("wyzwalacze".to_owned(), Value::Array(Vec::new()));
    m.insert("wylaczone_wyzwalacze".to_owned(), Value::Array(Vec::new()));
    Value::Object(m)
}

/// `_czytaj_xml`: najważniejsze pola z eksportu `schtasks /Query /XML`.
pub fn czytaj_xml(tekst: &str) -> Value {
    let Ok(korzen) = parsuj_xml(tekst) else {
        return pusty_xml();
    };
    let opis = pole_xml(&korzen, &["RegistrationInfo", "Description"], "");
    let polecenie = pole_xml(&korzen, &["Actions", "Exec", "Command"], "");
    let argumenty = pole_xml(&korzen, &["Actions", "Exec", "Arguments"], "");
    let wlaczone = pole_xml(&korzen, &["Settings", "Enabled"], "true").to_lowercase() != "false";
    let mut ust = Map::new();
    for (k, d) in DOMYSLNE {
        let w = pole_xml(&korzen, &["Settings", k], d);
        ust.insert(k.to_owned(), Value::String(w));
    }
    let interwal = pole_xml(&korzen, &["Settings", "RestartOnFailure", "Interval"], "");
    let licznik = pole_xml(&korzen, &["Settings", "RestartOnFailure", "Count"], "");
    ust.insert("RestartOnFailureInterval".to_owned(), Value::String(interwal));
    ust.insert("RestartOnFailureCount".to_owned(), Value::String(licznik));
    let mut wyzwalacze = Vec::new();
    let mut wylaczone = Vec::new();
    if let Some(trig) = znajdz_dziecko(&korzen, "Triggers") {
        for t in &trig.children {
            wyzwalacze.push(Value::String(t.tag.clone()));
            let enabled = pole_xml(t, &["Enabled"], "true");
            if enabled.to_lowercase() == "false" {
                wylaczone.push(Value::String(t.tag.clone()));
            }
        }
    }
    let mut m = Map::new();
    m.insert("opis".to_owned(), Value::String(opis));
    m.insert("polecenie".to_owned(), Value::String(polecenie));
    m.insert("argumenty".to_owned(), Value::String(argumenty));
    m.insert("wlaczone".to_owned(), Value::Bool(wlaczone));
    m.insert("ustawienia".to_owned(), Value::Object(ust));
    m.insert("wyzwalacze".to_owned(), Value::Array(wyzwalacze));
    m.insert("wylaczone_wyzwalacze".to_owned(), Value::Array(wylaczone));
    Value::Object(m)
}

fn csv_parsuj(tekst: &str) -> Vec<Vec<String>> {
    let tekst = tekst.replace('\r', "");
    let mut wiersze = Vec::new();
    let mut pola = Vec::new();
    let mut pole = String::new();
    let mut w_cudzyslowie = false;
    let znaki: Vec<char> = tekst.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        if w_cudzyslowie && z == '"' {
            if i + 1 < znaki.len() && znaki[i + 1] == '"' {
                pole.push('"');
                i += 2;
                continue;
            }
            w_cudzyslowie = false;
        } else if w_cudzyslowie {
            pole.push(z);
        } else if z == '"' {
            w_cudzyslowie = true;
        } else if z == ',' {
            pola.push(std::mem::take(&mut pole));
        } else if z == '\n' {
            pola.push(std::mem::take(&mut pole));
            wiersze.push(std::mem::take(&mut pola));
        } else {
            pole.push(z);
        }
        i += 1;
    }
    if !pole.is_empty() || !pola.is_empty() {
        pola.push(pole);
        wiersze.push(pola);
    }
    wiersze
}

/// `_zadanie`: ("jest", pola) / ("brak", None) / ("nieczytelne", powód) / ("blad", powód).
pub fn zadanie<E: From<Blad>>(wykonaj: &mut Wykonaj<'_, E>, nazwa: &str) -> Result<(String, Option<Value>), E> {
    let sch = schtasks();
    let (kod, wyj) = wykonaj(&[sch.clone(), "/Query".into(), "/TN".into(), nazwa.into(), "/XML".into()])?;
    if kod == 0 && wyj.contains("<Task") {
        return Ok(("jest".to_owned(), Some(czytaj_xml(&wyj))));
    }
    let (kod_listy, lista) = wykonaj(&[sch, "/Query".into(), "/FO".into(), "CSV".into(), "/NH".into()])?;
    if kod_listy != 0 {
        let zrodlo = if kod != 0 { wyj } else { lista };
        return Ok(("blad".to_owned(), Some(Value::String(linia(&zrodlo)))));
    }
    let szukane = format!("\\{}", casefold(nazwa));
    for wiersz in csv_parsuj(&lista) {
        if let Some(pierwsze) = wiersz.first()
            && casefold(system::py_strip(pierwsze)) == szukane
        {
            return Ok(("nieczytelne".to_owned(), Some(Value::String(linia(&wyj)))));
        }
    }
    Ok(("brak".to_owned(), None))
}

/// `_dziala_windows`: czy zadanie jest uruchomione.
pub fn dziala_windows<E: From<Blad>>(wykonaj: &mut Wykonaj<'_, E>, nazwa: &str) -> Result<Option<bool>, E> {
    let sch = schtasks();
    let (kod, wyj) = wykonaj(&[
        sch,
        "/Query".into(),
        "/TN".into(),
        nazwa.into(),
        "/FO".into(),
        "CSV".into(),
        "/V".into(),
        "/NH".into(),
    ])?;
    if kod != 0 {
        return Ok(None);
    }
    for wiersz in csv_parsuj(&wyj) {
        if wiersz.len() > 6 {
            let wynik =
                system::py_strip(&wiersz[6]) == WYNIK_DZIALA || casefold(system::py_strip(&wiersz[3])) == "running";
            return Ok(Some(wynik));
        }
    }
    Ok(None)
}

pub fn run_nasz(wartosc: &str, u: &Uklad) -> bool {
    let w = casefold(wartosc);
    w.contains(&casefold(&tekst(&u.program))) || w.contains(&casefold(&tekst(&u.root)))
}

pub fn usun_run<E: From<Blad>>(u: &Uklad, nazwa: &str, rejestr: &dyn Rejestr<E>) -> Result<bool, E> {
    let obecna = rejestr.czytaj(KLUCZ_RUN, nazwa)?;
    let Some((wartosc, _)) = obecna else {
        return Ok(false);
    };
    if !run_nasz(&wartosc, u) {
        return Ok(false);
    }
    rejestr.usun(KLUCZ_RUN, nazwa)?;
    Ok(true)
}

/// Włącza autostart na Windows (Harmonogram, zapasowo wpis HKCU Run).
#[allow(clippy::too_many_arguments)]
pub fn windows_wlacz<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    wykonaj: &mut Wykonaj<'_, E>,
    start: bool,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    kto: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let nazwa = nazwa_zadania(u, env, kto).map_err(E::from)?;
    let plik = zlacz(&zlacz(&u.stan, "autostart"), &format!("{nazwa}.xml"));
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("windows".to_owned()));
    wynik.insert("mechanizm".to_owned(), Value::String("harmonogram".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
    wynik.insert("plik".to_owned(), Value::String(tekst(&plik)));
    wynik.insert("zmieniony".to_owned(), Value::Bool(false));
    wynik.insert("uruchomiony".to_owned(), Value::Null);
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    let (jest, z) = zadanie(wykonaj, &nazwa)?;
    if jest == "nieczytelne" {
        let powod = z.map(|v| wartosc_tekst(&v)).unwrap_or_default();
        return Err(E::from(blad_autostartu(format!(
            "W Harmonogramie zadań jest zadanie {nazwa}, ale jego definicji nie da się odczytać ({powod}), więc go \
             nie nadpisuję. Sprawdź je w taskschd.msc (starą kopię Jarva usuń) i włącz autostart jeszcze raz."
        ))));
    }
    if jest == "jest" {
        let z = z.as_ref().unwrap();
        if !pole_napis(z, "opis").map_err(E::from)?.contains(ZNACZNIK) {
            return Err(E::from(blad_autostartu(format!(
                "W Harmonogramie zadań jest już zadanie {nazwa}, którego nie założył Jarvo. Zmień jego nazwę albo je \
                 usuń (taskschd.msc) i włącz autostart jeszcze raz."
            ))));
        }
    }
    let wylaczone = if jest == "jest" {
        let z = z.as_ref().unwrap();
        let wlaczone = z.get("wlaczone").is_some_and(prawdziwa);
        let wyzw = napisy_z_value(z.get("wylaczone_wyzwalacze")).map_err(E::from)?;
        !wlaczone || !wyzw.is_empty()
    } else {
        false
    };
    let mut powody: Vec<String> = Vec::new();
    let mut zapasowe = true;
    let mut zarejestrowane = false;
    for proba in 0..2 {
        if proba > 0 {
            zapasowe = false;
        }
        let (xml, odcisk) = xml_i_odcisk(argv, kto, Some(&u.root), zapasowe).map_err(E::from)?;
        let mut szczegoly = Map::new();
        szczegoly.insert("tryb".to_owned(), Value::String("harmonogram".to_owned()));
        szczegoly.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
        szczegoly.insert("odcisk".to_owned(), Value::String(odcisk.clone()));
        zmiany_hosta::dopisz::<E>(u, "autostart-windows", Value::Object(szczegoly), przerwanie)?;
        if jest == "jest" {
            let z = z.as_ref().unwrap();
            let opis = pole_napis(z, "opis").map_err(E::from)?;
            if opis.contains(&format!("odcisk={odcisk}")) {
                if !wylaczone {
                    zarejestrowane = true;
                    break;
                }
                let wyzw = napisy_z_value(z.get("wylaczone_wyzwalacze")).map_err(E::from)?;
                if wyzw.is_empty() {
                    let sch = schtasks();
                    let (kod, wyj) = wykonaj(&[sch, "/Change".into(), "/TN".into(), nazwa.clone(), "/ENABLE".into()])?;
                    if kod == 0 {
                        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
                        zarejestrowane = true;
                        break;
                    }
                    powody.push(linia(&wyj));
                }
            }
        }
        przenosne::zapisz_atomowo(&plik, &xml, None, 20).map_err(E::from)?;
        let sch = schtasks();
        let (kod, wyj) = wykonaj(&[
            sch,
            "/Create".into(),
            "/TN".into(),
            nazwa.clone(),
            "/XML".into(),
            tekst(&plik),
            "/F".into(),
        ])?;
        if kod == 0 {
            wynik.insert("zmieniony".to_owned(), Value::Bool(true));
            zarejestrowane = true;
            break;
        }
        powody.push(linia(&wyj));
    }
    if !zarejestrowane {
        let powod = powody.first().cloned().unwrap_or_default();
        return windows_run(u, argv, &nazwa, rejestr, &powod, &mut wynik, przerwanie);
    }
    let zmieniony = wynik.get("zmieniony").is_some_and(prawdziwa);
    if wylaczone
        && zmieniony
        && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi")
    {
        uwagi.push(Value::String(format!(
            "Zadanie {nazwa} było wyłączone w Harmonogramie: włączone z powrotem."
        )));
    }
    if !zapasowe {
        let powod = if powody.is_empty() {
            String::new()
        } else {
            format!(": {}", powody[0])
        };
        let uwaga = format!(
            "Harmonogram nie przyjął zapasowych wyzwalaczy (odblokowanie sesji, co 5 minut{powod}). Zostaje start po \
             zalogowaniu; czy po awarii Harmonogram podniesie nadzorcę sam, nie wiadomo, więc gdy serwis nie działa, \
             uruchom go: jarvo up."
        );
        if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
            uwagi.push(Value::String(uwaga));
        }
    }
    if let Some(r) = rejestr
        && usun_run(u, &nazwa, r)?
    {
        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
    }
    let zmieniony = wynik.get("zmieniony").is_some_and(prawdziwa);
    let kiedy = if zapasowe {
        "po zalogowaniu, po odblokowaniu i co 5 minut, gdy nadzorca nie działa"
    } else {
        "po zalogowaniu"
    };
    let komunikat = format!(
        "Autostart {}: zadanie Harmonogramu {nazwa} ({kiedy}).",
        if zmieniony { "włączony" } else { "bez zmian" }
    );
    wynik.insert("komunikat".to_owned(), Value::String(komunikat));
    if start {
        let sch = schtasks();
        let (kod, wyj) = wykonaj(&[sch, "/Run".into(), "/TN".into(), nazwa.clone()])?;
        wynik.insert("uruchomiony".to_owned(), Value::Bool(kod == 0));
        if kod != 0
            && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi")
        {
            uwagi.push(Value::String(format!(
                "Zadanie jest, ale nie wystartowało: {}",
                linia(&wyj)
            )));
        }
    }
    Ok(Value::Object(wynik))
}

/// Zapas gdy polityka blokuje Harmonogram: wpis HKCU Run.
#[allow(clippy::too_many_arguments)]
pub fn windows_run<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    nazwa: &str,
    rejestr: Option<&dyn Rejestr<E>>,
    powod: &str,
    wynik: &mut Map<String, Value>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let Some(r) = rejestr else {
        return Err(E::from(blad_autostartu(format!("Harmonogram zadań odmówił: {powod}"))));
    };
    let wartosc = list2cmdline(argv);
    let obecna = r.czytaj(KLUCZ_RUN, nazwa)?;
    if let Some((obecna_wartosc, _)) = &obecna
        && obecna_wartosc != &wartosc
        && !run_nasz(obecna_wartosc, u)
    {
        return Err(E::from(blad_autostartu(format!(
            "Harmonogram zadań odmówił ({powod}), a wpis HKCU Run {nazwa} należy do innego programu: zostawiam \
             go i autostartu nie włączam."
        ))));
    }
    let mut szczegoly = Map::new();
    szczegoly.insert("tryb".to_owned(), Value::String("run".to_owned()));
    szczegoly.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    szczegoly.insert("wartosc".to_owned(), Value::String(wartosc.clone()));
    zmiany_hosta::dopisz::<E>(u, "autostart-windows", Value::Object(szczegoly), przerwanie)?;
    if obecna.is_none() || obecna.as_ref().is_some_and(|(w, _)| w != &wartosc) {
        r.zapisz(KLUCZ_RUN, nazwa, &wartosc, zmiany_hosta::REG_SZ)?;
        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
    }
    wynik.insert("mechanizm".to_owned(), Value::String("run".to_owned()));
    wynik.insert("uruchomiony".to_owned(), Value::Bool(false));
    wynik.insert(
        "komunikat".to_owned(),
        Value::String(format!(
            "Autostart przez wpis HKCU Run {nazwa}: Harmonogram zadań odmówił ({powod})."
        )),
    );
    if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
        uwagi.push(Value::String(
            "Nadzorca wstanie po zalogowaniu, ale po awarii sam już nie wstanie, a teraz trzeba go uruchomić osobno."
                .to_owned(),
        ));
    }
    Ok(Value::Object(wynik.clone()))
}

/// Wyłącza autostart na Windows.
pub fn windows_wylacz<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    kto: &str,
) -> Result<Value, E> {
    let nazwa = nazwa_zadania(u, env, kto).map_err(E::from)?;
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("windows".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
    wynik.insert("usuniety".to_owned(), Value::Bool(false));
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    if let Some(r) = rejestr
        && usun_run(u, &nazwa, r)?
    {
        wynik.insert("usuniety".to_owned(), Value::Bool(true));
    }
    let (jest, z) = zadanie(wykonaj, &nazwa)?;
    if jest == "blad" || jest == "nieczytelne" {
        let powod = z.map(|v| wartosc_tekst(&v)).unwrap_or_default();
        if !wynik.get("usuniety").is_some_and(prawdziwa) {
            return Err(E::from(blad_autostartu(format!(
                "Nie mogę sprawdzić zadania {nazwa} w Harmonogramie: {powod}"
            ))));
        }
        if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
            uwagi.push(Value::String(format!(
                "Zadania {nazwa} w Harmonogramie nie mogę sprawdzić ({powod}): zostaje."
            )));
        }
    } else if jest == "jest" {
        let z = z.as_ref().unwrap();
        if pole_napis(z, "opis").map_err(E::from)?.contains(ZNACZNIK) {
            let sch = schtasks();
            let (kod, wyj) = wykonaj(&[sch, "/Delete".into(), "/TN".into(), nazwa.clone(), "/F".into()])?;
            if kod != 0 {
                return Err(E::from(blad_autostartu(format!(
                    "schtasks /Delete /TN {nazwa}: {}",
                    linia(&wyj)
                ))));
            }
            wynik.insert("usuniety".to_owned(), Value::Bool(true));
        } else if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
            uwagi.push(Value::String(format!(
                "Zadanie {nazwa} w Harmonogramie nie jest Jarva: zostawiam je."
            )));
        }
    }
    if wynik.get("usuniety").is_some_and(prawdziwa)
        && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi")
    {
        uwagi.push(Value::String(
            "Działający nadzorca pracuje dalej, aż zatrzyma go `jarvo stop` albo wylogowanie.".to_owned(),
        ));
    }
    Ok(Value::Object(wynik))
}

/// Stan autostartu na Windows.
pub fn windows_stan<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    kto: &str,
) -> Result<Value, E> {
    let nazwa = nazwa_zadania(u, env, kto).map_err(E::from)?;
    let plik = zlacz(&zlacz(&u.stan, "autostart"), &format!("{nazwa}.xml"));
    let mut wynik = match pusty_stan("windows", &nazwa, Some(&plik)) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    wynik.insert("ustawienia".to_owned(), Value::Object(Map::new()));
    let (jest, z) = zadanie(wykonaj, &nazwa)?;
    if jest == "jest" {
        let z = z.as_ref().unwrap();
        let wyzw = napisy_z_value(z.get("wyzwalacze")).map_err(E::from)?;
        let wylaczone = napisy_z_value(z.get("wylaczone_wyzwalacze")).map_err(E::from)?;
        let sam_start = wyzw.len() > wylaczone.len();
        let wlaczone = z.get("wlaczone").is_some_and(prawdziwa);
        let dziala = dziala_windows(wykonaj, &nazwa)?;
        wynik.insert("mechanizm".to_owned(), Value::String("harmonogram".to_owned()));
        wynik.insert("wlaczony".to_owned(), Value::Bool(wlaczone && sam_start));
        wynik.insert("wylaczone_w_systemie".to_owned(), Value::Bool(!wlaczone));
        wynik.insert(
            "nasz".to_owned(),
            Value::Bool(pole_napis(z, "opis").map_err(E::from)?.contains(ZNACZNIK)),
        );
        wynik.insert(
            "ustawienia".to_owned(),
            z.get("ustawienia")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new())),
        );
        wynik.insert("wyzwalacze".to_owned(), tablica_napisow(&wyzw));
        wynik.insert("wylaczone_wyzwalacze".to_owned(), tablica_napisow(&wylaczone));
        wynik.insert(
            "polecenie".to_owned(),
            Value::String(pole_napis(z, "polecenie").map_err(E::from)?.to_owned()),
        );
        wynik.insert(
            "argumenty".to_owned(),
            Value::String(pole_napis(z, "argumenty").map_err(E::from)?.to_owned()),
        );
        wynik.insert("dziala".to_owned(), dziala.map_or(Value::Null, Value::Bool));
        return Ok(Value::Object(wynik));
    }
    if jest == "nieczytelne" {
        let powod = z.map(|v| wartosc_tekst(&v)).unwrap_or_default();
        wynik.insert("mechanizm".to_owned(), Value::String("harmonogram".to_owned()));
        wynik.insert("nasz".to_owned(), Value::Null);
        wynik.insert(
            "blad".to_owned(),
            Value::String(format!("definicji zadania nie da się odczytać: {powod}")),
        );
        return Ok(Value::Object(wynik));
    }
    if jest == "blad" {
        let powod = z.map(|v| wartosc_tekst(&v)).unwrap_or_default();
        wynik.insert(
            "blad".to_owned(),
            Value::String(format!("Harmonogram nie odpowiada: {powod}")),
        );
    }
    if let Some(r) = rejestr
        && let Some((wartosc, _)) = r.czytaj(KLUCZ_RUN, &nazwa)?
    {
        wynik.insert("mechanizm".to_owned(), Value::String("run".to_owned()));
        wynik.insert("wlaczony".to_owned(), Value::Bool(true));
        wynik.insert("nasz".to_owned(), Value::Bool(run_nasz(&wartosc, u)));
    }
    Ok(Value::Object(wynik))
}

/// Cofnięcie wpisu autostartu Windows z dziennika.
pub fn cofnij_windows<E: From<Blad>>(
    s: &Value,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
) -> Result<(String, String), E> {
    let nazwa = pole_napis(s, "nazwa").map_err(E::from)?;
    if mapa_get(s, "tryb").and_then(Value::as_str) == Some("run") {
        let Some(r) = rejestr else {
            return Ok((
                "pominiete".to_owned(),
                format!("wpis HKCU Run {nazwa}: rejestr jest tylko na Windows"),
            ));
        };
        let obecna = r.czytaj(KLUCZ_RUN, nazwa)?;
        let Some((wartosc, _)) = obecna else {
            return Ok(("brak".to_owned(), format!("wpis HKCU Run {nazwa}: już go nie ma")));
        };
        if wartosc != pole_napis(s, "wartosc").map_err(E::from)? {
            return Ok((
                "nie-nasze".to_owned(),
                format!("wpis HKCU Run {nazwa}: zmieniony po instalacji, zostaje"),
            ));
        }
        r.usun(KLUCZ_RUN, nazwa)?;
        return Ok(("cofniete".to_owned(), format!("wpis HKCU Run {nazwa}: usunięty")));
    }
    let (jest, z) = zadanie(wykonaj, nazwa)?;
    if jest == "brak" {
        return Ok((
            "brak".to_owned(),
            format!("zadanie Harmonogramu {nazwa}: już go nie ma"),
        ));
    }
    if jest != "jest" {
        let powod = z.map(|v| wartosc_tekst(&v)).unwrap_or_default();
        return Ok((
            "blad".to_owned(),
            format!("zadanie Harmonogramu {nazwa}: nie mogę go sprawdzić ({powod})"),
        ));
    }
    let z = z.as_ref().unwrap();
    let odcisk = pole_napis(s, "odcisk").map_err(E::from)?;
    if !pole_napis(z, "opis")
        .map_err(E::from)?
        .contains(&format!("odcisk={odcisk}"))
    {
        return Ok((
            "nie-nasze".to_owned(),
            format!("zadanie Harmonogramu {nazwa}: to już inna definicja, zostaje"),
        ));
    }
    let sch = schtasks();
    let (kod, wyj) = wykonaj(&[sch, "/Delete".into(), "/TN".into(), nazwa.to_owned(), "/F".into()])?;
    if kod != 0 {
        return Ok((
            "blad".to_owned(),
            format!("schtasks /Delete /TN {nazwa}: {}", linia(&wyj)),
        ));
    }
    Ok(("cofniete".to_owned(), format!("zadanie Harmonogramu {nazwa}: usunięte")))
}

/// `_uid`: identyfikator użytkownika POSIX albo 0 poza nim.
pub fn uid() -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: getuid nie przyjmuje wskaźników i zawsze zwraca identyfikator.
        unsafe { libc::getuid() as i64 }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// `_plik_agenta`: `~/Library/LaunchAgents/<etykieta>.plist`.
pub fn plik_agenta(dom: Option<&Path>, etykieta: &str) -> Result<PathBuf, Blad> {
    let dom = dom_sciezka(dom)?;
    Ok(zlacz_wiele(
        &dom,
        &["Library", "LaunchAgents", &format!("{etykieta}.plist")],
    ))
}

fn plist_escape(s: &str) -> Result<String, Blad> {
    let kody = zmiany_hosta::kody_z_napisu(s);
    if kody
        .iter()
        .any(|&k| k <= 0x08 || k == 0x0b || k == 0x0c || (0x0e..=0x1f).contains(&k))
    {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "strings can't contain control characters; use bytes instead",
        ));
    }
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    Ok(escape_xml_tekst(&s))
}

fn plist_serializuj(v: &Value, poziom: usize, out: &mut String) -> Result<(), Blad> {
    let wciecie = "\t".repeat(poziom);
    match v {
        Value::String(s) => {
            out.push_str(&wciecie);
            out.push_str("<string>");
            out.push_str(&plist_escape(s)?);
            out.push_str("</string>");
        }
        Value::Bool(b) => {
            out.push_str(&wciecie);
            out.push_str(if *b { "<true/>" } else { "<false/>" });
        }
        Value::Number(_) => {
            out.push_str(&wciecie);
            out.push_str("<integer>");
            out.push_str(&crate::manifest::tekst_pythona(v));
            out.push_str("</integer>");
        }
        Value::Array(lista) => {
            if lista.is_empty() {
                out.push_str(&wciecie);
                out.push_str("<array/>");
                return Ok(());
            }
            out.push_str(&wciecie);
            out.push_str("<array>\n");
            for x in lista {
                plist_serializuj(x, poziom + 1, out)?;
                out.push('\n');
            }
            out.push_str(&wciecie);
            out.push_str("</array>");
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                out.push_str(&wciecie);
                out.push_str("<dict/>");
                return Ok(());
            }
            out.push_str(&wciecie);
            out.push_str("<dict>\n");
            for (k, x) in mapa {
                out.push_str(&"\t".repeat(poziom + 1));
                out.push_str("<key>");
                out.push_str(&plist_escape(k)?);
                out.push_str("</key>\n");
                plist_serializuj(x, poziom + 1, out)?;
                out.push('\n');
            }
            out.push_str(&wciecie);
            out.push_str("</dict>");
        }
        _ => {
            out.push_str(&wciecie);
            out.push_str("<string></string>");
        }
    }
    Ok(())
}

/// `plist_agenta`: LaunchAgent nadzorcy w formacie plist XML.
pub fn plist_agenta(
    argv: &[String],
    u: &Uklad,
    etykieta: &str,
    zmienne: Option<&[(String, String)]>,
) -> Result<Vec<u8>, Blad> {
    let argv = sprawdz_argv(argv, "macos")?;
    let log = tekst(&zlacz(&u.logi, "autostart.log"));
    let mut dane = Map::new();
    dane.insert("Label".to_owned(), Value::String(etykieta.to_owned()));
    dane.insert("ProgramArguments".to_owned(), tablica_napisow(&argv));
    dane.insert("WorkingDirectory".to_owned(), Value::String(tekst(&u.root)));
    dane.insert("RunAtLoad".to_owned(), Value::Bool(true));
    let mut keep = Map::new();
    keep.insert("SuccessfulExit".to_owned(), Value::Bool(false));
    dane.insert("KeepAlive".to_owned(), Value::Object(keep));
    dane.insert("ThrottleInterval".to_owned(), Value::Number(30.into()));
    dane.insert("ExitTimeOut".to_owned(), Value::Number(LIMIT_ZATRZYMANIA.into()));
    dane.insert("StandardOutPath".to_owned(), Value::String(log.clone()));
    dane.insert("StandardErrorPath".to_owned(), Value::String(log));
    if zmienne.is_some_and(|z| !z.is_empty()) {
        let zm = crate::autostart::zmienne(zmienne)?;
        let mut mapa = Map::new();
        for (k, v) in zm {
            mapa.insert(k, Value::String(v));
        }
        dane.insert("EnvironmentVariables".to_owned(), Value::Object(mapa));
    }
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
    );
    out.push_str("<plist version=\"1.0\">\n");
    plist_serializuj(&Value::Object(dane), 0, &mut out)?;
    out.push_str("\n</plist>\n");
    zmiany_hosta::napis_do_utf8(&out)
}

fn spij(sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    if !sekundy.is_finite() || sekundy <= 0.0 {
        return Ok(());
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    loop {
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        przerwanie().map_err(Blad::bez_sciezki)?;
        let zostalo = koniec.saturating_duration_since(teraz);
        thread::sleep(zostalo.min(Duration::from_millis(10)));
    }
}

/// `_bootstrap`: launchctl bootstrap z ponawianiem i przerwą.
pub fn bootstrap<E: From<Blad>>(
    wykonaj: &mut Wykonaj<'_, E>,
    domena: &str,
    plik: &Path,
    proby: i64,
    przerwa: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), E> {
    let mut kod = 1;
    let mut wyj = String::new();
    for i in 0..proby {
        let (k, w) = wykonaj(&[
            LAUNCHCTL.to_owned(),
            "bootstrap".to_owned(),
            domena.to_owned(),
            tekst(plik),
        ])?;
        kod = k;
        wyj = w;
        if kod == 0 {
            break;
        }
        if i < proby - 1 {
            spij(przerwa, przerwanie).map_err(E::from)?;
        }
    }
    Ok((kod, wyj))
}

/// `_wylaczony_w_launchd`: czy usługa jest wyłączona w launchd.
pub fn wylaczony_w_launchd<E: From<Blad>>(
    wykonaj: &mut Wykonaj<'_, E>,
    domena: &str,
    etykieta: &str,
) -> Result<Option<bool>, E> {
    let (kod, wyj) = wykonaj(&[LAUNCHCTL.to_owned(), "print-disabled".to_owned(), domena.to_owned()])?;
    if kod != 0 {
        return Ok(None);
    }
    let szukany = format!("\"{etykieta}\"");
    for linia in linie_py(&wyj) {
        let s = system::py_strip(linia);
        if !s.starts_with(&szukany) {
            continue;
        }
        let reszta = &s[szukany.len()..];
        let reszta = system::py_strip(reszta);
        let Some(reszta) = reszta.strip_prefix("=>") else {
            continue;
        };
        let wartosc = system::py_strip(reszta);
        let slowo: String = wartosc
            .chars()
            .take_while(|z| z.is_alphanumeric() || *z == '_')
            .collect();
        if slowo.is_empty() {
            continue;
        }
        let male = slowo.to_lowercase();
        return Ok(Some(male == "disabled" || male == "true"));
    }
    Ok(Some(false))
}

fn plist_label(dane: &[u8]) -> Option<String> {
    let tekst = String::from_utf8_lossy(dane);
    let korzen = parsuj_xml(&tekst).ok()?;
    let dict = znajdz_dziecko(&korzen, "dict")?;
    let mut i = 0;
    while i + 1 < dict.children.len() {
        let klucz = &dict.children[i];
        let wartosc = &dict.children[i + 1];
        if klucz.tag == "key" && klucz.text == "Label" && wartosc.tag == "string" {
            return Some(wartosc.text.clone());
        }
        i += 2;
    }
    None
}

/// Włącza autostart na macOS (LaunchAgent).
#[allow(clippy::too_many_arguments)]
pub fn macos_wlacz<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    wykonaj: &mut Wykonaj<'_, E>,
    start: bool,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
    uid: i64,
    przerwa: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let et = etykieta_agenta(u, env).map_err(E::from)?;
    let plik = plik_agenta(dom, &et).map_err(E::from)?;
    let zm = zmienne_uslugi(u, "macos", env, dom).map_err(E::from)?;
    let dane = plist_agenta(argv, u, &et, Some(&zm)).map_err(E::from)?;
    let domena = format!("gui/{uid}");
    let cel = format!("{domena}/{et}");
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("macos".to_owned()));
    wynik.insert("mechanizm".to_owned(), Value::String("launchagent".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(et.clone()));
    wynik.insert("plik".to_owned(), Value::String(tekst(&plik)));
    wynik.insert("zmieniony".to_owned(), Value::Bool(false));
    wynik.insert("uruchomiony".to_owned(), Value::Null);
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    let mut szczegoly = Map::new();
    szczegoly.insert("etykieta".to_owned(), Value::String(et.clone()));
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&plik)));
    szczegoly.insert("sha256".to_owned(), Value::String(zmiany_hosta::sha_bajtow(&dane)));
    zmiany_hosta::dopisz::<E>(u, "autostart-macos", Value::Object(szczegoly), przerwanie)?;
    let zaladowany = wykonaj(&[LAUNCHCTL.to_owned(), "print".to_owned(), cel.clone()])?.0 == 0;
    let rowny = plik.is_file()
        && fs::read(&plik)
            .map_err(|e| E::from(Blad::systemu(e, &plik)))?
            .as_slice()
            == dane.as_slice();
    if !rowny {
        fs::create_dir_all(&u.logi).map_err(|e| E::from(Blad::systemu(e, &u.logi)))?;
        przenosne::zapisz_atomowo(&plik, &dane, Some(0o644), 20).map_err(E::from)?;
        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
    }
    if wylaczony_w_launchd(wykonaj, &domena, &et)?.is_some_and(|w| w) {
        let (kod, wyj) = wykonaj(&[LAUNCHCTL.to_owned(), "enable".to_owned(), cel.clone()])?;
        if kod != 0 {
            return Err(E::from(blad_autostartu(format!(
                "LaunchAgent {et} jest wyłączony w launchd (launchctl disable), a launchctl enable {cel} odmówił: {}",
                linia(&wyj)
            ))));
        }
        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
        if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
            uwagi.push(Value::String(format!(
                "LaunchAgent {et} był wyłączony w launchd (launchctl disable): włączony z powrotem."
            )));
        }
    }
    let zmieniony = wynik.get("zmieniony").is_some_and(prawdziwa);
    wynik.insert(
        "komunikat".to_owned(),
        Value::String(format!(
            "Autostart {}: LaunchAgent {et} ({}).",
            if zmieniony { "włączony" } else { "bez zmian" },
            tekst(&plik)
        )),
    );
    if !start {
        if (zmieniony || !zaladowany)
            && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi")
        {
            uwagi.push(Value::String(
                "LaunchAgent wczyta się przy następnym logowaniu.".to_owned(),
            ));
        }
        return Ok(Value::Object(wynik));
    }
    if zaladowany && rowny {
        let (kod, _) = wykonaj(&[LAUNCHCTL.to_owned(), "kickstart".to_owned(), cel])?;
        wynik.insert("uruchomiony".to_owned(), Value::Bool(kod == 0));
        return Ok(Value::Object(wynik));
    }
    if zaladowany {
        let _ = wykonaj(&[LAUNCHCTL.to_owned(), "bootout".to_owned(), cel])?;
    }
    let (kod, wyj) = bootstrap(wykonaj, &domena, &plik, 3, przerwa, przerwanie)?;
    if kod != 0 {
        return Err(E::from(blad_autostartu(format!(
            "launchctl bootstrap {domena} {}: {}. Plik zostaje i wczyta się przy następnym logowaniu.",
            tekst(&plik),
            linia(&wyj)
        ))));
    }
    wynik.insert("uruchomiony".to_owned(), Value::Bool(true));
    if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
        uwagi.push(Value::String(
            "macOS może pokazać powiadomienie o elementach działających w tle: to Jarvo.".to_owned(),
        ));
    }
    Ok(Value::Object(wynik))
}

/// Wyłącza autostart na macOS.
pub fn macos_wylacz<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
    uid: i64,
) -> Result<Value, E> {
    let et = etykieta_agenta(u, env).map_err(E::from)?;
    let plik = plik_agenta(dom, &et).map_err(E::from)?;
    let cel = format!("gui/{uid}/{et}");
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("macos".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(et));
    wynik.insert("usuniety".to_owned(), Value::Bool(false));
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    if wykonaj(&[LAUNCHCTL.to_owned(), "print".to_owned(), cel.clone()])?.0 == 0 {
        let (kod, wyj) = wykonaj(&[LAUNCHCTL.to_owned(), "bootout".to_owned(), cel.clone()])?;
        if kod != 0
            && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi")
        {
            uwagi.push(Value::String(format!("launchctl bootout {cel}: {}", linia(&wyj))));
        }
        wynik.insert("usuniety".to_owned(), Value::Bool(true));
    }
    if plik.is_file() {
        fs::remove_file(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
        wynik.insert("usuniety".to_owned(), Value::Bool(true));
    }
    Ok(Value::Object(wynik))
}

/// Stan autostartu na macOS.
pub fn macos_stan<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
    uid: i64,
) -> Result<Value, E> {
    let et = etykieta_agenta(u, env).map_err(E::from)?;
    let plik = plik_agenta(dom, &et).map_err(E::from)?;
    let domena = format!("gui/{uid}");
    let mut wynik = match pusty_stan("macos", &et, Some(&plik)) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if plik.is_file() {
        let nasz = match fs::read(&plik) {
            Ok(dane) => plist_label(&dane).as_deref() == Some(et.as_str()),
            Err(_) => false,
        };
        let wylaczony = wylaczony_w_launchd(wykonaj, &domena, &et)?;
        wynik.insert("mechanizm".to_owned(), Value::String("launchagent".to_owned()));
        wynik.insert("wlaczony".to_owned(), Value::Bool(wylaczony != Some(true)));
        wynik.insert("nasz".to_owned(), Value::Bool(nasz));
    }
    let (kod, wyj) = wykonaj(&[LAUNCHCTL.to_owned(), "print".to_owned(), format!("{domena}/{et}")])?;
    if kod == 0 {
        let mut stan = None;
        let mut pid = None;
        for linia in linie_py(&wyj) {
            let s = system::py_strip(linia);
            if let Some(reszta) = s.strip_prefix("state = ") {
                let wartosc: String = reszta.chars().take_while(|z| !system::py_isspace(*z)).collect();
                if !wartosc.is_empty() {
                    stan = Some(wartosc);
                }
            } else if let Some(reszta) = s.strip_prefix("pid = ") {
                let cyfry: String = reszta.chars().take_while(|z| z.is_ascii_digit()).collect();
                if !cyfry.is_empty() {
                    pid = cyfry.parse::<i64>().ok();
                }
            }
        }
        wynik.insert("dziala".to_owned(), Value::Bool(stan.as_deref() == Some("running")));
        wynik.insert("pid".to_owned(), pid.map_or(Value::Null, |p| Value::Number(p.into())));
    } else if wynik.get("mechanizm").is_some_and(prawdziwa) {
        wynik.insert("dziala".to_owned(), Value::Bool(false));
    }
    Ok(Value::Object(wynik))
}

/// Cofnięcie LaunchAgenta z dziennika.
pub fn cofnij_macos<E: From<Blad>>(s: &Value, wykonaj: &mut Wykonaj<'_, E>, uid: i64) -> Result<(String, String), E> {
    let plik = sciezka_py(pole_napis(s, "sciezka").map_err(E::from)?);
    let etykieta = pole_napis(s, "etykieta").map_err(E::from)?;
    if !plik.is_file() {
        return Ok(("brak".to_owned(), format!("LaunchAgent {etykieta}: pliku już nie ma")));
    }
    let dane = fs::read(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
    if zmiany_hosta::sha_bajtow(&dane) != pole_napis(s, "sha256").map_err(E::from)? {
        return Ok((
            "nie-nasze".to_owned(),
            format!("LaunchAgent {etykieta}: plik zmieniony po instalacji, zostaje"),
        ));
    }
    let _ = wykonaj(&[
        LAUNCHCTL.to_owned(),
        "bootout".to_owned(),
        format!("gui/{uid}/{etykieta}"),
    ])?;
    fs::remove_file(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
    Ok(("cofniete".to_owned(), format!("LaunchAgent {etykieta}: usunięty")))
}

/// `_systemctl`: pełna ścieżka systemctl.
pub fn systemctl() -> String {
    match system::ktory(std::ffi::OsStr::new("systemctl"), None) {
        Some(p) => p.to_string_lossy().into_owned(),
        None => "/usr/bin/systemctl".to_owned(),
    }
}

/// `_loginctl`: pełna ścieżka loginctl.
pub fn loginctl() -> String {
    match system::ktory(std::ffi::OsStr::new("loginctl"), None) {
        Some(p) => p.to_string_lossy().into_owned(),
        None => "/usr/bin/loginctl".to_owned(),
    }
}

/// `_menedzer`: środowisko menedżera usług użytkownika.
pub fn menedzer<E: From<Blad>>(wykonaj: &mut Wykonaj<'_, E>) -> Result<(Option<HashMap<String, String>>, String), E> {
    let (kod, wyj) = wykonaj(&[systemctl(), "--user".into(), "show-environment".into()])?;
    if kod != 0 {
        return Ok((None, wyj));
    }
    let mut mapa = HashMap::new();
    for linia in wyj.split('\n') {
        if let Some((nazwa, wartosc)) = linia.split_once('=')
            && nazwa_zmiennej_ok(nazwa)
        {
            mapa.insert(nazwa.to_owned(), wartosc.to_owned());
        }
    }
    Ok((Some(mapa), wyj))
}

fn czy_bezwzgledna(p: &str) -> bool {
    if WINDOWS {
        let b = p.as_bytes();
        if b.first().is_some_and(|c| *c == b'\\' || *c == b'/') {
            return true;
        }
        b.len() >= 3 && b[1] == b':' && b[0].is_ascii_alphabetic() && (b[2] == b'\\' || b[2] == b'/')
    } else {
        p.starts_with('/')
    }
}

/// `_kandydaci_jednostek`: katalogi jednostek użytkownika do sprawdzenia.
pub fn kandydaci_jednostek(
    env: &HashMap<String, OsString>,
    dom: Option<&Path>,
    menedzer: Option<&HashMap<String, String>>,
) -> Result<Vec<PathBuf>, Blad> {
    let mut wynik: Vec<PathBuf> = Vec::new();
    let bazy = [
        env.zmienna("XDG_CONFIG_HOME").map(|v| v.to_string_lossy().into_owned()),
        menedzer.and_then(|m| m.get("XDG_CONFIG_HOME")).cloned(),
    ];
    for baza in bazy {
        if let Some(baza) = baza
            && !baza.is_empty()
            && czy_bezwzgledna(&baza)
        {
            let p = zlacz_wiele(
                &system::pathlib(zmiany_hosta::sciezka_z_tekstu(&baza).as_os_str()),
                &["systemd", "user"],
            );
            if !wynik.contains(&p) {
                wynik.push(p);
            }
        }
    }
    let domyslny = zlacz_wiele(&dom_sciezka(dom)?, &[".config", "systemd", "user"]);
    if !wynik.contains(&domyslny) {
        wynik.push(domyslny);
    }
    Ok(wynik)
}

/// `_katalog_jednostek`: katalog, w którym menedżer naprawdę szuka jednostki.
pub fn katalog_jednostek<E: From<Blad>>(
    wykonaj: &mut Wykonaj<'_, E>,
    env: &HashMap<String, OsString>,
    dom: Option<&Path>,
    menedzer: Option<&HashMap<String, String>>,
    nazwa: &str,
) -> Result<PathBuf, E> {
    let kandydaci = kandydaci_jednostek(env, dom, menedzer).map_err(E::from)?;
    let Some(menedzer) = menedzer else {
        return Ok(kandydaci
            .iter()
            .find(|k| k.join(nazwa).exists())
            .cloned()
            .unwrap_or_else(|| kandydaci[0].clone()));
    };
    let (kod, wyj) = wykonaj(&[
        systemctl(),
        "--user".into(),
        "show".into(),
        "--property=UnitPath".into(),
    ])?;
    let sciezki_menedzera = if kod == 0 {
        let s = system::py_strip(&wyj);
        let s = s.strip_prefix("UnitPath=").unwrap_or(s);
        format!(" {s} ")
    } else {
        String::new()
    };
    for k in &kandydaci {
        if sciezki_menedzera.contains(&format!(" {} ", tekst(k))) {
            return Ok(k.clone());
        }
    }
    let baza = menedzer.get("XDG_CONFIG_HOME").cloned().unwrap_or_default();
    let podstawa = if czy_bezwzgledna(&baza) && !baza.is_empty() {
        system::pathlib(zmiany_hosta::sciezka_z_tekstu(&baza).as_os_str())
    } else {
        zlacz(&dom_sciezka(dom).map_err(E::from)?, ".config")
    };
    Ok(zlacz_wiele(&podstawa, &["systemd", "user"]))
}

/// `_obca_jednostka`: dlaczego nie wolno zapisać jednostki (None: wolno).
pub fn obca_jednostka<E: From<Blad>>(
    wykonaj: &mut Wykonaj<'_, E>,
    plik: &Path,
    nazwa: &str,
) -> Result<Option<String>, E> {
    let rada = "Cudzej jednostki Jarvo nie nadpisuje: zmień jej nazwę albo ją usuń i włącz autostart jeszcze raz.";
    if plik.is_file() {
        let dane = fs::read(plik).map_err(|e| E::from(Blad::systemu(e, plik)))?;
        if !String::from_utf8_lossy(&dane).contains(ZNACZNIK) {
            return Ok(Some(format!(
                "w {} jest już jednostka {nazwa}, której nie założył Jarvo. {rada}",
                tekst(plik)
            )));
        }
    }
    let (kod, wyj) = wykonaj(&[
        systemctl(),
        "--user".into(),
        "show".into(),
        nazwa.to_owned(),
        "--property=FragmentPath".into(),
    ])?;
    let fragment = if kod == 0 {
        let s = system::py_strip(&wyj);
        let s = s.strip_prefix("FragmentPath=").unwrap_or(s);
        system::py_strip(s).to_owned()
    } else {
        String::new()
    };
    if fragment == "/dev/null" {
        return Ok(Some(format!(
            "usługa {nazwa} jest zamaskowana (systemctl --user mask). Odblokuj ją: systemctl --user unmask {nazwa} i \
             włącz autostart jeszcze raz."
        )));
    }
    if !fragment.is_empty() {
        let fp = sciezka_py(&fragment);
        if fp != system::pathlib(plik.as_os_str()) {
            let nasza = match fs::read(&fp) {
                Ok(dane) => String::from_utf8_lossy(&dane).contains(ZNACZNIK),
                Err(e) if e.kind() == io::ErrorKind::NotFound => true,
                Err(_) => false,
            };
            if !nasza {
                return Ok(Some(format!(
                    "menedżer usług ma już jednostkę {nazwa} w {fragment}, której nie założył Jarvo, a nasza by ją \
                     przesłoniła. {rada}"
                )));
            }
        }
    }
    Ok(None)
}

/// `_slowo_systemd`: jedno słowo wiersza systemd w cudzysłowie.
pub fn slowo_systemd(s: &str, dolar: bool) -> String {
    let s = s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    let s = if dolar { s.replace('$', "$$") } else { s };
    format!("\"{s}\"")
}

/// `jednostka_systemd`: treść jednostki systemd --user.
pub fn jednostka_systemd(argv: &[String], u: &Uklad, zmienne: Option<&[(String, String)]>) -> Result<String, Blad> {
    let argv = sprawdz_argv(argv, "linux")?;
    let root = tekst(&u.root);
    if root != system::py_strip(&root) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "autostart: korzeń ze spacją na brzegu: {}Path({})",
                if WINDOWS { "Windows" } else { "Posix" },
                system::repr_napisu(&root)
            ),
        ));
    }
    let mut linie: Vec<String> = vec![
        format!(
            "# {ZNACZNIK} Jarvo: nadzorca procesów (jarvo serwis). Zapisuje go `jarvo autostart on`, usuwa `jarvo autostart off`."
        ),
        "[Unit]".to_owned(),
        "Description=Jarvo: nadzorca procesów (jarvo serwis)".to_owned(),
        String::new(),
        "[Service]".to_owned(),
        "Type=simple".to_owned(),
        format!(
            "ExecStart={}",
            argv.iter()
                .map(|a| slowo_systemd(a, true))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        format!("WorkingDirectory={}", root.replace('%', "%%")),
    ];
    for (k, v) in crate::autostart::zmienne(zmienne)? {
        linie.push(format!("Environment={}", slowo_systemd(&format!("{k}={v}"), false)));
    }
    linie.extend(
        [
            "Restart=on-failure",
            "RestartSec=10",
            "KillMode=mixed",
            "TimeoutStopSec=45",
            "",
            "[Install]",
            "WantedBy=default.target",
            "",
        ]
        .iter()
        .map(|s| (*s).to_owned()),
    );
    Ok(linie.join("\n"))
}

/// `_bez_busa`: komunikat braku usług systemd użytkownika.
pub fn bez_busa(wyj: &str) -> String {
    format!(
        "Brak usług systemd użytkownika: `systemctl --user` nie odpowiada ({}). Tak bywa w WSL bez systemd, w \
         kontenerze, w sesji z su albo sudo i w systemie bez systemd. Zaloguj się zwykłą sesją (pulpit, konsola albo \
         ssh) i włącz autostart jeszcze raz; do tego czasu (a bez systemd zawsze) nadzorcę uruchamia jarvo up.",
        linia(wyj)
    )
}

/// Włącza autostart na Linuksie (jednostka systemd --user).
#[allow(clippy::too_many_arguments)]
pub fn linux_wlacz<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    wykonaj: &mut Wykonaj<'_, E>,
    start: bool,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let nazwa = nazwa_jednostki(u, env).map_err(E::from)?;
    let (menedzer, wyj) = menedzer(wykonaj)?;
    let Some(menedzer) = menedzer else {
        return Err(E::from(blad_autostartu(bez_busa(&wyj))));
    };
    let plik = zlacz(&katalog_jednostek(wykonaj, env, dom, Some(&menedzer), &nazwa)?, &nazwa);
    if let Some(powod) = obca_jednostka(wykonaj, &plik, &nazwa)? {
        return Err(E::from(blad_autostartu(format!("Autostartu nie włączam: {powod}"))));
    }
    let zm = zmienne_uslugi(u, "linux", env, dom).map_err(E::from)?;
    let tresc = jednostka_systemd(argv, u, Some(&zm)).map_err(E::from)?;
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("linux".to_owned()));
    wynik.insert("mechanizm".to_owned(), Value::String("systemd".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
    wynik.insert("plik".to_owned(), Value::String(tekst(&plik)));
    wynik.insert("zmieniony".to_owned(), Value::Bool(false));
    wynik.insert("uruchomiony".to_owned(), Value::Null);
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    let mut szczegoly = Map::new();
    szczegoly.insert("jednostka".to_owned(), Value::String(nazwa.clone()));
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&plik)));
    szczegoly.insert(
        "sha256".to_owned(),
        Value::String(zmiany_hosta::sha_napisu(&tresc).map_err(E::from)?),
    );
    zmiany_hosta::dopisz::<E>(u, "autostart-linux", Value::Object(szczegoly), przerwanie)?;
    let tresc_bajty = zmiany_hosta::napis_do_utf8(&tresc).map_err(E::from)?;
    let rowny = plik.is_file()
        && fs::read(&plik)
            .map_err(|e| E::from(Blad::systemu(e, &plik)))?
            .as_slice()
            == tresc_bajty.as_slice();
    if !rowny {
        przenosne::zapisz_atomowo(&plik, &tresc_bajty, Some(0o644), 20).map_err(E::from)?;
        wynik.insert("zmieniony".to_owned(), Value::Bool(true));
        let (kod, wyj) = wykonaj(&[systemctl(), "--user".into(), "daemon-reload".into()])?;
        if kod != 0 {
            return Err(E::from(blad_autostartu(format!(
                "systemctl --user daemon-reload: {}",
                linia(&wyj)
            ))));
        }
    }
    let polecenie: Vec<String> = if start {
        vec!["enable".into(), "--now".into(), nazwa.clone()]
    } else {
        vec!["enable".into(), nazwa.clone()]
    };
    let mut wywolanie = vec![systemctl(), "--user".into()];
    wywolanie.extend(polecenie.clone());
    let (kod, wyj) = wykonaj(&wywolanie)?;
    if kod != 0 {
        return Err(E::from(blad_autostartu(format!(
            "systemctl --user {}: {}. Szczegóły: systemctl --user status {nazwa}",
            polecenie.join(" "),
            linia(&wyj)
        ))));
    }
    wynik.insert(
        "uruchomiony".to_owned(),
        if start { Value::Bool(true) } else { Value::Null },
    );
    let zmieniony = wynik.get("zmieniony").is_some_and(prawdziwa);
    wynik.insert(
        "komunikat".to_owned(),
        Value::String(format!(
            "Autostart {}: usługa systemd użytkownika {nazwa} (systemctl --user status {nazwa}).",
            if zmieniony { "włączony" } else { "bez zmian" }
        )),
    );
    if zmieniony && let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
        uwagi.push(Value::String(
            "Usługa działa w sesji zalogowanego użytkownika; start bez logowania tylko z lingerem, na wyraźne życzenie."
                .to_owned(),
        ));
    }
    Ok(Value::Object(wynik))
}

pub fn usun_jednostke<E: From<Blad>>(wykonaj: &mut Wykonaj<'_, E>, plik: &Path, nazwa: &str) -> Result<(), E> {
    let _ = wykonaj(&[
        systemctl(),
        "--user".into(),
        "disable".into(),
        "--now".into(),
        nazwa.to_owned(),
    ])?;
    let link = zlacz_wiele(
        &system::pathlib(plik.parent().unwrap_or(Path::new(".")).as_os_str()),
        &["default.target.wants", nazwa],
    );
    if link.is_symlink() {
        fs::remove_file(&link).map_err(|e| E::from(Blad::systemu(e, &link)))?;
    }
    fs::remove_file(plik).map_err(|e| E::from(Blad::systemu(e, plik)))?;
    let _ = wykonaj(&[systemctl(), "--user".into(), "daemon-reload".into()])?;
    Ok(())
}

/// Wyłącza autostart na Linuksie.
pub fn linux_wylacz<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
) -> Result<Value, E> {
    let nazwa = nazwa_jednostki(u, env).map_err(E::from)?;
    let (menedzer, _) = menedzer(wykonaj)?;
    let plik = zlacz(
        &katalog_jednostek(wykonaj, env, dom, menedzer.as_ref(), &nazwa)?,
        &nazwa,
    );
    let mut wynik = Map::new();
    wynik.insert("system".to_owned(), Value::String("linux".to_owned()));
    wynik.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
    wynik.insert("usuniety".to_owned(), Value::Bool(false));
    wynik.insert("uwagi".to_owned(), Value::Array(Vec::new()));
    if !plik.is_file() {
        return Ok(Value::Object(wynik));
    }
    let dane = fs::read(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
    if !String::from_utf8_lossy(&dane).contains(ZNACZNIK) {
        if let Some(Value::Array(uwagi)) = wynik.get_mut("uwagi") {
            uwagi.push(Value::String(format!(
                "Jednostka {} nie jest Jarva: zostawiam ją.",
                tekst(&plik)
            )));
        }
        return Ok(Value::Object(wynik));
    }
    usun_jednostke(wykonaj, &plik, &nazwa)?;
    wynik.insert("usuniety".to_owned(), Value::Bool(true));
    Ok(Value::Object(wynik))
}

/// Stan autostartu na Linuksie.
pub fn linux_stan<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    dom: Option<&Path>,
    env: &HashMap<String, OsString>,
    kto_posix: &str,
) -> Result<Value, E> {
    let nazwa = nazwa_jednostki(u, env).map_err(E::from)?;
    let (menedzer, _) = menedzer(wykonaj)?;
    let plik = zlacz(
        &katalog_jednostek(wykonaj, env, dom, menedzer.as_ref(), &nazwa)?,
        &nazwa,
    );
    let mut wynik = match pusty_stan("linux", &nazwa, Some(&plik)) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    wynik.insert("bus".to_owned(), Value::Bool(menedzer.is_some()));
    if plik.is_file() {
        let dane = fs::read(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
        wynik.insert("mechanizm".to_owned(), Value::String("systemd".to_owned()));
        wynik.insert(
            "nasz".to_owned(),
            Value::Bool(String::from_utf8_lossy(&dane).contains(ZNACZNIK)),
        );
        if menedzer.is_some() {
            let (_, wyj) = wykonaj(&[systemctl(), "--user".into(), "is-enabled".into(), nazwa.clone()])?;
            wynik.insert("wlaczony".to_owned(), Value::Bool(system::py_strip(&wyj) == "enabled"));
            let (_, wyj) = wykonaj(&[systemctl(), "--user".into(), "is-active".into(), nazwa.clone()])?;
            let dziala = system::py_strip(&wyj) == "active";
            wynik.insert("dziala".to_owned(), Value::Bool(dziala));
            if dziala {
                let (kod, wyj) = wykonaj(&[
                    systemctl(),
                    "--user".into(),
                    "show".into(),
                    nazwa.clone(),
                    "--property=MainPID".into(),
                    "--value".into(),
                ])?;
                let t = system::py_strip(&wyj);
                let pid = if kod == 0 && !t.is_empty() && t.chars().all(|z| z.is_ascii_digit()) && t != "0" {
                    t.parse::<i64>()
                        .ok()
                        .map(|p| Value::Number(p.into()))
                        .unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                wynik.insert("pid".to_owned(), pid);
            }
        } else {
            wynik.insert(
                "blad".to_owned(),
                Value::String("brak usług systemd użytkownika (user bus)".to_owned()),
            );
        }
    }
    wynik.insert(
        "linger".to_owned(),
        match linger(wykonaj, kto_posix)? {
            Some(b) => Value::Bool(b),
            None => Value::Null,
        },
    );
    Ok(Value::Object(wynik))
}

/// Cofnięcie jednostki systemd z dziennika.
pub fn cofnij_linux<E: From<Blad>>(s: &Value, wykonaj: &mut Wykonaj<'_, E>) -> Result<(String, String), E> {
    let plik = sciezka_py(pole_napis(s, "sciezka").map_err(E::from)?);
    let nazwa = pole_napis(s, "jednostka").map_err(E::from)?;
    if !plik.is_file() {
        return Ok(("brak".to_owned(), format!("jednostka {nazwa}: pliku już nie ma")));
    }
    let dane = fs::read(&plik).map_err(|e| E::from(Blad::systemu(e, &plik)))?;
    if zmiany_hosta::sha_bajtow(&dane) != pole_napis(s, "sha256").map_err(E::from)? {
        return Ok((
            "nie-nasze".to_owned(),
            format!("jednostka {nazwa}: plik zmieniony po instalacji, zostaje"),
        ));
    }
    usun_jednostke(wykonaj, &plik, nazwa)?;
    Ok((
        "cofniete".to_owned(),
        format!("jednostka systemd --user {nazwa}: usunięta"),
    ))
}

fn uzytkownik_posix_fallback(env: &dyn Fn(&str) -> Option<String>) -> Result<String, Blad> {
    for nazwa in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
        if let Some(v) = env(nazwa)
            && !v.is_empty()
        {
            return Ok(v);
        }
    }
    Err(Blad::komunikat(Rodzaj::System, "No username set in the environment"))
}

/// `_uzytkownik_posix`: nazwa bieżącego użytkownika POSIX (pwd, potem getpass.getuser z Pythona 3.13).
pub fn uzytkownik_posix() -> Result<String, Blad> {
    #[cfg(unix)]
    {
        // SAFETY: getuid nie przyjmuje wskaźników i zawsze zwraca identyfikator.
        let uid = unsafe { libc::getuid() };
        let mut rozmiar = 4096usize;
        loop {
            // SAFETY: zera to poprawna wartość struktury passwd przed wypełnieniem.
            let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
            let mut bufor: Vec<libc::c_char> = vec![0; rozmiar];
            let mut wynik: *mut libc::passwd = std::ptr::null_mut();
            // SAFETY: getpwuid_r dostaje poprawne wskaźniki na strukturę, bufor i wynik.
            let kod = unsafe { libc::getpwuid_r(uid, &mut pwd, bufor.as_mut_ptr(), bufor.len(), &mut wynik) };
            if kod == libc::ERANGE && rozmiar < (1 << 20) {
                rozmiar *= 2;
                continue;
            }
            if kod == 0 && !wynik.is_null() && !pwd.pw_name.is_null() {
                // SAFETY: pw_name wskazuje napis zakończony zerem w buforze, który jeszcze żyje.
                let nazwa = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) };
                let s = zmiany_hosta::napis_z_surrogateescape(nazwa.to_bytes());
                if !s.is_empty() {
                    return Ok(s);
                }
            }
            break;
        }
    }
    uzytkownik_posix_fallback(&|nazwa| std::env::var_os(nazwa).map(|v| zmiany_hosta::tekst_z_os(&v)))
}

/// `_linger`: czy użytkownik ma włączony linger.
pub fn linger<E: From<Blad>>(wykonaj: &mut Wykonaj<'_, E>, kto: &str) -> Result<Option<bool>, E> {
    let (kod, wyj) = wykonaj(&[
        loginctl(),
        "show-user".into(),
        kto.to_owned(),
        "--property=Linger".into(),
        "--value".into(),
    ])?;
    if kod == 0 {
        Ok(Some(system::py_strip(&wyj).to_lowercase() == "yes"))
    } else {
        Ok(None)
    }
}

/// Włącza autostart nadzorcy (wybór systemu, log komunikatów).
#[allow(clippy::too_many_arguments)]
pub fn wlacz<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    wykonaj: &mut Wykonaj<'_, E>,
    start: bool,
    system: Option<&str>,
    dom: Option<&Path>,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    log: Option<&mut Log<'_, E>>,
    kto_windows: &str,
    uid: i64,
    przerwa: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let s = system_wybierz(system).map_err(E::from)?;
    let argv = sprawdz_argv(argv, &s).map_err(E::from)?;
    let wynik = if s == "windows" {
        windows_wlacz(u, &argv, wykonaj, start, rejestr, env, kto_windows, przerwanie)?
    } else if s == "macos" {
        macos_wlacz(u, &argv, wykonaj, start, dom, env, uid, przerwa, przerwanie)?
    } else {
        linux_wlacz(u, &argv, wykonaj, start, dom, env, przerwanie)?
    };
    if let Some(log) = log {
        if let Some(k) = mapa_get(&wynik, "komunikat").filter(|v| prawdziwa(v)) {
            let linia = wartosc_tekst(k);
            log(&linia)?;
        }
        if let Some(Value::Array(uwagi)) = mapa_get(&wynik, "uwagi") {
            for uwaga in uwagi {
                if prawdziwa(uwaga) {
                    log(&wartosc_tekst(uwaga))?;
                }
            }
        }
    }
    Ok(wynik)
}

/// Wyłącza autostart nadzorcy.
#[allow(clippy::too_many_arguments)]
pub fn wylacz<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    system: Option<&str>,
    dom: Option<&Path>,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    log: Option<&mut Log<'_, E>>,
    kto_windows: &str,
    uid: i64,
) -> Result<Value, E> {
    let s = system_wybierz(system).map_err(E::from)?;
    let wynik = if s == "windows" {
        windows_wylacz(u, wykonaj, rejestr, env, kto_windows)?
    } else if s == "macos" {
        macos_wylacz(u, wykonaj, dom, env, uid)?
    } else {
        linux_wylacz(u, wykonaj, dom, env)?
    };
    if let Some(log) = log {
        let usuniety = wynik.get("usuniety").is_some_and(prawdziwa);
        let nazwa = pole_napis(&wynik, "nazwa").map_err(E::from)?;
        let komunikat = if usuniety {
            format!("Autostart wyłączony ({nazwa}).")
        } else {
            "Autostart nie był włączony.".to_owned()
        };
        log(&komunikat)?;
        if let Some(Value::Array(uwagi)) = mapa_get(&wynik, "uwagi") {
            for uwaga in uwagi {
                log(&wartosc_tekst(uwaga))?;
            }
        }
    }
    Ok(wynik)
}

/// Stan autostartu dla `jarvo status` i doctora.
#[allow(clippy::too_many_arguments)]
pub fn stan<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    system: Option<&str>,
    dom: Option<&Path>,
    rejestr: Option<&dyn Rejestr<E>>,
    env: &HashMap<String, OsString>,
    kto_windows: &str,
    kto_posix: &str,
    uid: i64,
) -> Result<Value, E> {
    let s = system_wybierz(system).map_err(E::from)?;
    let mut wynik = if s == "windows" {
        windows_stan(u, wykonaj, rejestr, env, kto_windows)?
    } else if s == "macos" {
        macos_stan(u, wykonaj, dom, env, uid)?
    } else {
        linux_stan(u, wykonaj, dom, env, kto_posix)?
    };
    let opis_tekst = opis(&wynik).map_err(E::from)?;
    if let Value::Object(mapa) = &mut wynik {
        mapa.insert("opis".to_owned(), Value::String(opis_tekst));
    }
    Ok(wynik)
}

/// Cofnięcie jednego wpisu autostartu z dziennika.
pub fn cofnij_wpis<E: From<Blad>>(
    u: &Uklad,
    wpis: &Value,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
) -> Result<(String, String), E> {
    cofnij_wpis_z_uid(u, wpis, wykonaj, rejestr, uid())
}

/// `cofnij_wpis` z jawnym uid dla autostartu macOS (monkeypatch `_uid` w module autostart).
pub fn cofnij_wpis_z_uid<E: From<Blad>>(
    _u: &Uklad,
    wpis: &Value,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
    uid: i64,
) -> Result<(String, String), E> {
    let rodzaj = pole_napis(wpis, "rodzaj").map_err(E::from)?;
    let s = pole(wpis, "szczegoly").map_err(E::from)?;
    if rodzaj == "autostart-windows" {
        return cofnij_windows(s, wykonaj, rejestr);
    }
    if rodzaj == "autostart-macos" {
        return cofnij_macos(s, wykonaj, uid);
    }
    if rodzaj == "autostart-linux" {
        return cofnij_linux(s, wykonaj);
    }
    Ok(("blad".to_owned(), format!("{rodzaj}: to nie wpis autostartu")))
}

#[cfg(test)]
#[allow(clippy::type_complexity)]
mod testy {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;

    use crate::testowe::Katalog;

    const SID: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";
    const SID_DRUGI: &str = "S-1-5-21-1111111111-2222222222-3333333333-1002";
    const WYLACZONE: &str = "<Settings>\r\n    <Enabled>false</Enabled>";
    const ARGV_POSIX: [&str; 5] = [
        "/opt/jarvo/program/python/bin/python3",
        "-I",
        "-X",
        "utf8",
        "/opt/jarvo/program/app/1.0/jarvo/start.py",
    ];

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("j");
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    fn argv_posix() -> Vec<String> {
        let mut a: Vec<String> = ARGV_POSIX.iter().map(|s| (*s).to_owned()).collect();
        a.push("serwis".to_owned());
        a
    }

    fn argv_windows(u: &Uklad) -> Vec<String> {
        vec![
            r"C:\Jarvo\python\pythonw.exe".to_owned(),
            "-I".to_owned(),
            "-X".to_owned(),
            "utf8".to_owned(),
            tekst(&u.program.join("app").join("1.0").join("jarvo").join("start.py")),
            "serwis".to_owned(),
        ]
    }

    fn env_pusty() -> HashMap<String, OsString> {
        HashMap::new()
    }

    fn env_pary(pary: &[(&str, &Path)]) -> HashMap<String, OsString> {
        pary.iter()
            .map(|(k, v)| ((*k).to_owned(), v.as_os_str().to_os_string()))
            .collect()
    }

    fn napis(s: &str) -> Value {
        Value::String(s.to_owned())
    }

    #[derive(Default)]
    struct RejestrTest {
        wartosci: RefCell<HashMap<(String, String), (String, i64)>>,
    }

    impl Rejestr<Blad> for RejestrTest {
        fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, Blad> {
            Ok(self
                .wartosci
                .borrow()
                .get(&(klucz.to_owned(), nazwa.to_owned()))
                .cloned())
        }

        fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), Blad> {
            self.wartosci
                .borrow_mut()
                .insert((klucz.to_owned(), nazwa.to_owned()), (wartosc.to_owned(), typ));
            Ok(())
        }

        fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), Blad> {
            self.wartosci.borrow_mut().remove(&(klucz.to_owned(), nazwa.to_owned()));
            Ok(())
        }

        fn oglos(&self) -> Result<(), Blad> {
            Ok(())
        }
    }

    fn nazwa_programu(p: &str) -> String {
        p.rsplit(['/', '\\'])
            .next()
            .unwrap_or(p)
            .to_lowercase()
            .trim_end_matches(".exe")
            .to_owned()
    }

    struct Host {
        dom: PathBuf,
        polecenia: RefCell<Vec<Vec<String>>>,
        zadania: RefCell<HashMap<String, String>>,
        dzialajace: RefCell<HashSet<String>>,
        odmowa_create: Cell<bool>,
        odmowa_zapasowych: Cell<bool>,
        odmowa_change: Cell<bool>,
        odmowa_delete: Cell<bool>,
        nieczytelne: RefCell<HashSet<String>>,
        harmonogram_padl: Cell<bool>,
        agenci: RefCell<HashMap<String, String>>,
        wylaczeni_agenci: RefCell<HashSet<String>>,
        odmowa_bootstrap: Cell<bool>,
        bus: Cell<bool>,
        konfig: RefCell<Option<PathBuf>>,
        env_menedzera: RefCell<HashMap<String, String>>,
        obce_fragmenty: RefCell<HashMap<String, String>>,
        wlaczone: RefCell<HashSet<String>>,
        aktywne: RefCell<HashSet<String>>,
        linger: Cell<bool>,
    }

    impl Host {
        fn nowy(dom: PathBuf) -> Self {
            Host {
                dom,
                polecenia: RefCell::new(Vec::new()),
                zadania: RefCell::new(HashMap::new()),
                dzialajace: RefCell::new(HashSet::new()),
                odmowa_create: Cell::new(false),
                odmowa_zapasowych: Cell::new(false),
                odmowa_change: Cell::new(false),
                odmowa_delete: Cell::new(false),
                nieczytelne: RefCell::new(HashSet::new()),
                harmonogram_padl: Cell::new(false),
                agenci: RefCell::new(HashMap::new()),
                wylaczeni_agenci: RefCell::new(HashSet::new()),
                odmowa_bootstrap: Cell::new(false),
                bus: Cell::new(true),
                konfig: RefCell::new(None),
                env_menedzera: RefCell::new(HashMap::new()),
                obce_fragmenty: RefCell::new(HashMap::new()),
                wlaczone: RefCell::new(HashSet::new()),
                aktywne: RefCell::new(HashSet::new()),
                linger: Cell::new(false),
            }
        }

        fn katalog_jednostek(&self) -> PathBuf {
            self.konfig
                .borrow()
                .clone()
                .unwrap_or_else(|| self.dom.join(".config").join("systemd").join("user"))
        }

        fn wylacz_zadanie(&self, nazwa: &str) {
            let mut z = self.zadania.borrow_mut();
            if let Some(tekst) = z.get_mut(nazwa) {
                *tekst = tekst.replacen("<Settings>", WYLACZONE, 1);
            }
        }

        fn wykonaj(&self, argv: &[String]) -> Result<(i32, String), Blad> {
            self.polecenia.borrow_mut().push(argv.to_vec());
            let a: Vec<String> = argv.iter().skip(1).cloned().collect();
            match nazwa_programu(&argv[0]).as_str() {
                "schtasks" => self.schtasks(&a),
                "launchctl" => self.launchctl(&a),
                "systemctl" => self.systemctl(&a),
                "loginctl" => self.loginctl(&a),
                inne => Ok((127, format!("nie ma programu {inne}"))),
            }
        }

        fn schtasks(&self, a: &[String]) -> Result<(i32, String), Blad> {
            let nazwa = a.iter().position(|x| x == "/TN").and_then(|i| a.get(i + 1)).cloned();
            if a.first().map(String::as_str) == Some("/Query") && self.harmonogram_padl.get() {
                return Ok((1, "ERROR: Usługa Harmonogram zadań nie jest dostępna.\r\n".to_owned()));
            }
            if a.first().map(String::as_str) == Some("/Create") {
                let plik = a
                    .iter()
                    .position(|x| x == "/XML")
                    .and_then(|i| a.get(i + 1))
                    .cloned()
                    .unwrap_or_default();
                let dane = fs::read(&plik).map_err(|e| Blad::systemu(e, Path::new(plik.as_str())))?;
                let mut tekst = String::from_utf16(
                    &dane[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect::<Vec<_>>(),
                )
                .unwrap_or_default();
                if self.odmowa_create.get()
                    || (self.odmowa_zapasowych.get() && tekst.contains("SessionStateChangeTrigger"))
                {
                    return Ok((1, "ERROR: Odmowa dostępu.\r\n".to_owned()));
                }
                tekst = tekst.replace("\n", "\r\n");
                self.zadania.borrow_mut().insert(nazwa.unwrap_or_default(), tekst);
                return Ok((0, "SUCCESS".to_owned()));
            }
            if a.first().map(String::as_str) == Some("/Query") && nazwa.is_none() {
                let z = self.zadania.borrow();
                let mut lista = String::new();
                for n in z.keys() {
                    lista.push_str(&format!("\"\\{n}\",\"N/A\",\"Ready\"\r\n"));
                }
                return Ok((0, lista));
            }
            let Some(nazwa) = nazwa else {
                return Ok((1, "ERROR: brak nazwy.\r\n".to_owned()));
            };
            let istnieje = self.zadania.borrow().contains_key(&nazwa);
            if !istnieje {
                return Ok((1, "ERROR: Nie można odnaleźć określonego pliku.\r\n".to_owned()));
            }
            if a.first().map(String::as_str) == Some("/Query") && a.iter().any(|x| x == "/XML") {
                if self.nieczytelne.borrow().contains(&nazwa) {
                    return Ok((1, "ERROR: Odmowa dostępu.\r\n".to_owned()));
                }
                return Ok((0, self.zadania.borrow().get(&nazwa).cloned().unwrap_or_default()));
            }
            if a.first().map(String::as_str) == Some("/Query") {
                let dziala = self.dzialajace.borrow().contains(&nazwa);
                let zadanie = self.zadania.borrow().get(&nazwa).cloned().unwrap_or_default();
                let status = if dziala {
                    "Running"
                } else if zadanie.contains(WYLACZONE) {
                    "Disabled"
                } else {
                    "Ready"
                };
                let pola = [
                    "HOST".to_owned(),
                    format!("\\{nazwa}"),
                    "N/A".to_owned(),
                    status.to_owned(),
                    "Interactive only".to_owned(),
                    "N/A".to_owned(),
                    (if dziala { "267009" } else { "267011" }).to_owned(),
                    "Jarvo".to_owned(),
                ];
                return Ok((
                    0,
                    pola.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(",") + "\r\n",
                ));
            }
            if a.first().map(String::as_str) == Some("/Change") {
                if self.odmowa_change.get() {
                    return Ok((1, "ERROR: Odmowa dostępu.\r\n".to_owned()));
                }
                let mut z = self.zadania.borrow_mut();
                if let Some(t) = z.get_mut(&nazwa) {
                    *t = t.replacen(WYLACZONE, "<Settings>", 1);
                }
                return Ok((0, "SUCCESS".to_owned()));
            }
            if a.first().map(String::as_str) == Some("/Run") {
                self.dzialajace.borrow_mut().insert(nazwa);
                return Ok((0, "SUCCESS".to_owned()));
            }
            if a.first().map(String::as_str) == Some("/Delete") {
                if self.odmowa_delete.get() {
                    return Ok((1, "ERROR: Odmowa dostępu.\r\n".to_owned()));
                }
                self.zadania.borrow_mut().remove(&nazwa);
                return Ok((0, "SUCCESS".to_owned()));
            }
            Ok((1, "ERROR: nieznane polecenie\r\n".to_owned()))
        }

        fn launchctl(&self, a: &[String]) -> Result<(i32, String), Blad> {
            if a.first().map(String::as_str) == Some("print-disabled") {
                let mut tekst = String::from("disabled services = {\n");
                let wyl = self.wylaczeni_agenci.borrow();
                for et in wyl.iter() {
                    tekst.push_str(&format!("\t\"{et}\" => disabled\n"));
                }
                tekst.push_str("\"com.openssh.ssh-agent\" => enabled\n}\n");
                return Ok((0, tekst));
            }
            let ostatni = a.last().cloned().unwrap_or_default();
            let et = ostatni.rsplit('/').next().unwrap_or(&ostatni).to_owned();
            match a.first().map(String::as_str).unwrap_or("") {
                "enable" => {
                    self.wylaczeni_agenci.borrow_mut().remove(&et);
                    Ok((0, String::new()))
                }
                "bootstrap" => {
                    let plik = a.get(2).cloned().unwrap_or_default();
                    let dane = fs::read(&plik).map_err(|e| Blad::systemu(e, Path::new(&plik)))?;
                    let etykieta = plist_label(&dane).unwrap_or_default();
                    if self.odmowa_bootstrap.get() {
                        return Ok((5, "Bootstrap failed: 5: Input/output error\n".to_owned()));
                    }
                    if self.wylaczeni_agenci.borrow().contains(&etykieta) {
                        return Ok((119, "Bootstrap failed: 119: Service is disabled\n".to_owned()));
                    }
                    if self.agenci.borrow().contains_key(&etykieta) {
                        return Ok((37, "Bootstrap failed: 37: Operation already in progress\n".to_owned()));
                    }
                    self.agenci.borrow_mut().insert(etykieta, plik);
                    Ok((0, String::new()))
                }
                "print" => {
                    if !self.agenci.borrow().contains_key(&et) {
                        return Ok((
                            113,
                            format!("Could not find service \"{et}\" in domain for user gui: 501\n"),
                        ));
                    }
                    Ok((0, format!("{ostatni} = {{\n\tstate = running\n\n\tpid = 4242\n}}\n")))
                }
                "bootout" => {
                    self.agenci.borrow_mut().remove(&et);
                    Ok((0, String::new()))
                }
                "kickstart" => Ok((0, String::new())),
                _ => Ok((1, "ERROR: nieznane launchctl\n".to_owned())),
            }
        }

        fn systemctl(&self, a: &[String]) -> Result<(i32, String), Blad> {
            let a: Vec<String> = if a.first().map(String::as_str) == Some("--user") {
                a[1..].to_vec()
            } else {
                a.to_vec()
            };
            if !self.bus.get() {
                return Ok((1, "Failed to connect to bus: No medium found\n".to_owned()));
            }
            match a.first().map(String::as_str).unwrap_or("") {
                "show-environment" => {
                    let mut tekst = format!("HOME={}\nLANG=pl_PL.UTF-8\n", tekst(&self.dom));
                    for (k, v) in self.env_menedzera.borrow().iter() {
                        tekst.push_str(&format!("{k}={v}\n"));
                    }
                    Ok((0, tekst))
                }
                "daemon-reload" => Ok((0, String::new())),
                "show" => {
                    let wlasciwosc = a
                        .iter()
                        .find(|x| x.starts_with("--property="))
                        .map(|x| x.split_once('=').map(|p| p.1.to_owned()).unwrap_or_default())
                        .unwrap_or_default();
                    if wlasciwosc == "UnitPath" {
                        let k = self.katalog_jednostek();
                        return Ok((
                            0,
                            format!(
                                "UnitPath={}.control /run/systemd/user {} /usr/lib/systemd/user\n",
                                tekst(&k),
                                tekst(&k)
                            ),
                        ));
                    }
                    let nazwa = a.get(1).cloned().unwrap_or_default();
                    if wlasciwosc == "FragmentPath" {
                        let wlasny = self.katalog_jednostek().join(&nazwa);
                        let fragment = self.obce_fragmenty.borrow().get(&nazwa).cloned().unwrap_or_else(|| {
                            if wlasny.is_file() {
                                tekst(&wlasny)
                            } else {
                                String::new()
                            }
                        });
                        return Ok((0, format!("FragmentPath={fragment}\n")));
                    }
                    let pid = if self.aktywne.borrow().contains(&nazwa) {
                        "4343"
                    } else {
                        "0"
                    };
                    Ok((0, format!("{pid}\n")))
                }
                "enable" => {
                    let nazwa = a.last().cloned().unwrap_or_default();
                    if !self.katalog_jednostek().join(&nazwa).is_file() {
                        return Ok((1, format!("Failed to enable unit: Unit file {nazwa} does not exist.\n")));
                    }
                    self.wlaczone.borrow_mut().insert(nazwa.clone());
                    if a.iter().any(|x| x == "--now") {
                        self.aktywne.borrow_mut().insert(nazwa);
                    }
                    Ok((0, String::new()))
                }
                "disable" => {
                    let nazwa = a.last().cloned().unwrap_or_default();
                    self.wlaczone.borrow_mut().remove(&nazwa);
                    if a.iter().any(|x| x == "--now") {
                        self.aktywne.borrow_mut().remove(&nazwa);
                    }
                    Ok((0, String::new()))
                }
                "is-enabled" => {
                    let nazwa = a.last().cloned().unwrap_or_default();
                    if self.wlaczone.borrow().contains(&nazwa) {
                        Ok((0, "enabled\n".to_owned()))
                    } else {
                        Ok((1, "disabled\n".to_owned()))
                    }
                }
                "is-active" => {
                    let nazwa = a.last().cloned().unwrap_or_default();
                    if self.aktywne.borrow().contains(&nazwa) {
                        Ok((0, "active\n".to_owned()))
                    } else {
                        Ok((3, "inactive\n".to_owned()))
                    }
                }
                _ => Ok((1, "ERROR: nieznane systemctl\n".to_owned())),
            }
        }

        fn loginctl(&self, a: &[String]) -> Result<(i32, String), Blad> {
            if a.first().map(String::as_str) == Some("show-user") {
                Ok((0, if self.linger.get() { "yes\n" } else { "no\n" }.to_owned()))
            } else {
                Ok((0, String::new()))
            }
        }
    }

    fn wykonaj_host(host: &Host) -> impl FnMut(&[String]) -> Result<(i32, String), Blad> + '_ {
        |argv| host.wykonaj(argv)
    }

    #[test]
    fn system_i_argv() {
        let s = system_biezacy().unwrap();
        assert_eq!(
            s,
            if WINDOWS {
                "windows"
            } else if MACOS {
                "macos"
            } else {
                "linux"
            }
        );
        assert_eq!(system_wybierz(None).unwrap(), s);
        assert_eq!(system_wybierz(Some("windows")).unwrap(), "windows");
        assert!(
            system_wybierz(Some("plan9"))
                .unwrap_err()
                .to_string()
                .contains("znane są")
        );
        assert!(
            sprawdz_argv(&[], "linux")
                .unwrap_err()
                .to_string()
                .contains("puste polecenie")
        );
        assert!(
            sprawdz_argv(&["python3".into()], "linux")
                .unwrap_err()
                .to_string()
                .contains("pełną ścieżkę")
        );
        assert!(
            sprawdz_argv(&["/x/python".into(), "a\nb".into()], "linux")
                .unwrap_err()
                .to_string()
                .contains("nowego wiersza")
        );
        assert!(
            sprawdz_argv(&[r"C:\x\pythonw.exe".into(), "%TEMP%".into()], "windows")
                .unwrap_err()
                .to_string()
                .contains("rozwija")
        );
        assert!(sprawdz_argv(&[r"C:\x\pythonw.exe".into(), "ok".into()], "windows").is_ok());
        assert!(sprawdz_argv(&["/x/python".into(), "ok".into()], "linux").is_ok());
        assert_eq!(linia(""), "brak komunikatu");
        assert_eq!(linia("\r\n  pierwsza linia  \r\ndruga"), "pierwsza linia");
        assert_eq!(schtasks(), r"C:\Windows\System32\schtasks.exe");
        assert!(!systemctl().is_empty());
        assert!(!loginctl().is_empty());
        assert!(uid() >= 0);
    }

    #[test]
    fn nazwy_z_przyrostkiem_dla_jarvo_root_i_konta() {
        let t = Katalog::nowy();
        let proba_root = t.sciezka().join("proba");
        let env_proba = env_pary(&[("JARVO_ROOT", &proba_root)]);
        let proba = sciezki::uklad(&env_proba).unwrap();
        let puste = env_pusty();
        let nazwa = nazwa_zadania(&proba, &puste, SID).unwrap();
        assert!(nazwa.starts_with(&format!("Jarvo-{SID}-")));
        assert_eq!(nazwa.len(), format!("Jarvo-{SID}-").len() + 8);
        assert_eq!(nazwa, nazwa_zadania(&proba, &puste, SID).unwrap());
        let inna = sciezki::uklad(&env_pary(&[("JARVO_ROOT", &t.sciezka().join("inna"))])).unwrap();
        assert_ne!(nazwa, nazwa_zadania(&inna, &puste, SID).unwrap());
        assert_ne!(nazwa, nazwa_zadania(&proba, &puste, SID_DRUGI).unwrap());
        let skrot = nazwa.rsplit('-').next().unwrap();
        assert_eq!(
            etykieta_agenta(&proba, &puste).unwrap(),
            format!("pl.jarvo.nadzorca-{skrot}")
        );
        assert_eq!(
            nazwa_jednostki(&proba, &puste).unwrap(),
            format!("jarvo-{skrot}.service")
        );
        let dane = t.sciezka().join("dane");
        let lad = t.sciezka().join("lad");
        let env = env_pary(&[("XDG_DATA_HOME", &dane), ("LOCALAPPDATA", &lad)]);
        let domyslny = sciezki::uklad(&env).unwrap();
        assert_eq!(nazwa_zadania(&domyslny, &env, SID).unwrap(), format!("Jarvo-{SID}"));
        assert_eq!(etykieta_agenta(&domyslny, &env).unwrap(), "pl.jarvo.nadzorca");
        assert_eq!(nazwa_jednostki(&domyslny, &env).unwrap(), "jarvo.service");
        let env_jawny = env_pary(&[
            ("JARVO_ROOT", &domyslny.root),
            ("XDG_DATA_HOME", &dane),
            ("LOCALAPPDATA", &lad),
        ]);
        let u_jawny = sciezki::uklad(&env_jawny).unwrap();
        assert_eq!(
            nazwa_zadania(&u_jawny, &env_jawny, SID).unwrap(),
            format!("Jarvo-{SID}")
        );
        let michal = nazwa_zadania(&domyslny, &env, "DOM\\Michał Żółć").unwrap();
        assert!(michal.starts_with("Jarvo-DOM-Micha-"));
        assert_ne!(michal, nazwa_zadania(&domyslny, &env, "DOM\\Michaś Żółć").unwrap());
    }

    #[test]
    fn zmienne_uslugi_korzen_i_xdg() {
        let t = Katalog::nowy();
        let dom = t.sciezka().join("dom");
        let dane = t.sciezka().join("dane");
        let cache = t.sciezka().join("cache");
        let lad = t.sciezka().join("lad");
        let env = env_pary(&[
            ("XDG_DATA_HOME", &dane),
            ("XDG_CACHE_HOME", &cache),
            ("LOCALAPPDATA", &lad),
        ]);
        let domyslny = sciezki::uklad(&env).unwrap();
        let linux = zmienne_uslugi(&domyslny, "linux", &env, Some(&dom)).unwrap();
        let mapa: HashMap<String, String> = linux.into_iter().collect();
        assert_eq!(mapa.get("XDG_DATA_HOME").unwrap(), &tekst(&dane));
        assert_eq!(
            mapa.get("XDG_STATE_HOME").unwrap(),
            &tekst(&dom.join(".local").join("state"))
        );
        assert_eq!(mapa.get("XDG_CACHE_HOME").unwrap(), &tekst(&cache));
        assert_eq!(mapa.get("XDG_CONFIG_HOME").unwrap(), &tekst(&dom.join(".config")));
        assert!(!mapa.contains_key("JARVO_ROOT"));
        let macos = zmienne_uslugi(&domyslny, "macos", &env, Some(&dom)).unwrap();
        let mapa: HashMap<String, String> = macos.into_iter().collect();
        assert_eq!(mapa.get("JARVO_ROOT").unwrap(), &tekst(&domyslny.root));
        assert_eq!(mapa.get("XDG_DATA_HOME").unwrap(), &tekst(&dane));
        assert_eq!(mapa.get("XDG_CACHE_HOME").unwrap(), &tekst(&cache));
        assert!(!mapa.contains_key("XDG_CONFIG_HOME"));
        let proba_root = t.sciezka().join("proba");
        let env_proby = env_pary(&[
            ("JARVO_ROOT", &proba_root),
            ("XDG_DATA_HOME", &dane),
            ("LOCALAPPDATA", &lad),
        ]);
        let proba = sciezki::uklad(&env_proby).unwrap();
        let z = zmienne_uslugi(&proba, "linux", &env_proby, Some(&dom)).unwrap();
        let mapa: HashMap<String, String> = z.into_iter().collect();
        assert_eq!(mapa.get("JARVO_ROOT").unwrap(), &tekst(&proba.root));
        assert_eq!(mapa.get("XDG_DATA_HOME").unwrap(), &tekst(&dane));
        let env_jawny = env_pary(&[
            ("JARVO_ROOT", &domyslny.root),
            ("XDG_DATA_HOME", &dane),
            ("LOCALAPPDATA", &lad),
        ]);
        let u_jawny = sciezki::uklad(&env_jawny).unwrap();
        let z = zmienne_uslugi(&u_jawny, "linux", &env_jawny, Some(&dom)).unwrap();
        assert!(
            z.iter()
                .any(|(k, v)| k.as_str() == "JARVO_ROOT" && v == &tekst(&domyslny.root))
        );
        assert_eq!(nazwa_jednostki(&u_jawny, &env_jawny).unwrap(), "jarvo.service");
        assert_eq!(
            zmienne(Some(&[("A".into(), "b".into())])).unwrap(),
            [("A".to_owned(), "b".to_owned())]
        );
        assert!(
            zmienne(Some(&[("ZŁA NAZWA".into(), "x".into())]))
                .unwrap_err()
                .to_string()
                .contains("zmienna środowiska")
        );
        assert!(
            zmienne(Some(&[("X".into(), "a\nb".into())]))
                .unwrap_err()
                .to_string()
                .contains("zmienna środowiska")
        );
    }

    #[test]
    fn xml_zadania_utf16_wyzwalacze_i_ustawienia() {
        let argv = vec![
            r"C:\Program Files\Jarvo\python\pythonw.exe".to_owned(),
            "-I".to_owned(),
            "-X".to_owned(),
            "utf8".to_owned(),
            r"C:\Jarvo\app\1.0\jarvo\start.py".to_owned(),
            "serwis".to_owned(),
            "z \"cudzysłowem\"".to_owned(),
            "ukośnik\\".to_owned(),
        ];
        let dane = xml_zadania(&argv, SID, Some(Path::new(r"C:\Jarvo")), true).unwrap();
        assert_eq!(&dane[..2], b"\xff\xfe");
        let jednostki: Vec<u16> = dane[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let tekst = String::from_utf16(&jednostki).unwrap();
        assert!(tekst.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"));
        assert!(tekst.contains(&format!("xmlns=\"{NS}\"")));
        assert!(tekst.contains("version=\"1.2\""));
        let p_log = tekst.find("<LogonTrigger>").unwrap();
        let p_ses = tekst.find("<SessionStateChangeTrigger>").unwrap();
        let p_czas = tekst.find("<TimeTrigger>").unwrap();
        assert!(p_log < p_ses && p_ses < p_czas);
        let p_en = tekst.find("<Enabled>true</Enabled>").unwrap();
        let p_user = tekst.find(&format!("<UserId>{SID}</UserId>")).unwrap();
        let p_delay = tekst.find("<Delay>PT15S</Delay>").unwrap();
        assert!(p_en < p_user && p_user < p_delay);
        assert!(tekst.contains("<StateChange>SessionUnlock</StateChange>"));
        assert!(tekst.contains("<Interval>PT5M</Interval>"));
        for (k, v) in [
            ("DisallowStartIfOnBatteries", "false"),
            ("StopIfGoingOnBatteries", "false"),
            ("ExecutionTimeLimit", "PT0S"),
            ("MultipleInstancesPolicy", "IgnoreNew"),
            ("Priority", "5"),
            ("AllowStartOnDemand", "true"),
        ] {
            assert!(tekst.contains(&format!("<{k}>{v}</{k}>")), "{k}");
        }
        assert!(tekst.contains("<Interval>PT1M</Interval>"));
        assert!(tekst.contains("<Count>999</Count>"));
        assert!(tekst.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(tekst.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(tekst.contains(&format!("<Command>{}</Command>", argv[0])));
        let argumenty = list2cmdline(&argv[1..]);
        assert!(tekst.contains(&format!("<Arguments>{}</Arguments>", escape_xml_tekst(&argumenty))));
        assert!(tekst.contains(r"<WorkingDirectory>C:\Jarvo</WorkingDirectory>"));
        assert!(tekst.contains(ZNACZNIK) && tekst.contains("nadzorca procesów"));
        assert_eq!(
            xml_zadania(&argv, SID, Some(Path::new(r"C:\Jarvo")), true).unwrap(),
            dane
        );
        let bez_ogon = xml_zadania(&argv[..argv.len() - 1], SID, None, true).unwrap();
        let jednostki: Vec<u16> = bez_ogon[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let tekst2 = String::from_utf16(&jednostki).unwrap();
        let odcisk = tekst
            .split("odcisk=")
            .nth(1)
            .unwrap()
            .chars()
            .take(12)
            .collect::<String>();
        assert!(!tekst2.contains(&format!("odcisk={odcisk}")));
        let tylko_logowanie = xml_zadania(&argv, SID, None, false).unwrap();
        let jednostki: Vec<u16> = tylko_logowanie[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let tekst3 = String::from_utf16(&jednostki).unwrap();
        assert!(tekst3.contains("<LogonTrigger>") && !tekst3.contains("<TimeTrigger>"));
        assert!(
            xml_zadania(&["pythonw.exe".into(), "x".into()], SID, None, true)
                .unwrap_err()
                .to_string()
                .contains("pełną ścieżkę")
        );
        assert!(
            xml_zadania(&[r"C:\x\pythonw.exe".into(), "%TEMP%".into()], SID, None, true)
                .unwrap_err()
                .to_string()
                .contains('%')
        );
    }

    #[test]
    fn czytaj_xml_wylaczone_zadanie_i_wyzwalacze() {
        let tekst = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.2\" xmlns=\"{NS}\">\
             <RegistrationInfo><Description>opis</Description></RegistrationInfo><Triggers>\
             <LogonTrigger><Enabled>false</Enabled><UserId>HOST\\ola</UserId></LogonTrigger>\
             <TimeTrigger><StartBoundary>2026-01-01T00:00:00</StartBoundary></TimeTrigger></Triggers>\
             <Settings><Enabled>false</Enabled><Priority>5</Priority></Settings></Task>"
        );
        let z = czytaj_xml(&tekst);
        assert_eq!(z["wlaczone"], false);
        assert_eq!(
            z["wyzwalacze"],
            Value::Array(vec![napis("LogonTrigger"), napis("TimeTrigger")])
        );
        assert_eq!(z["wylaczone_wyzwalacze"], Value::Array(vec![napis("LogonTrigger")]));
        assert_eq!(z["ustawienia"]["Priority"], "5");
        assert_eq!(z["ustawienia"]["MultipleInstancesPolicy"], "IgnoreNew");
        let bez = czytaj_xml(&tekst.replace("<Enabled>false</Enabled>", ""));
        assert_eq!(bez["wlaczone"], true);
        assert_eq!(bez["wylaczone_wyzwalacze"], Value::Array(Vec::new()));
        let pusty = czytaj_xml(&format!("<Task xmlns=\"{NS}\"><Triggers/></Task>"));
        assert_eq!(pusty["wyzwalacze"], Value::Array(Vec::new()));
        assert_eq!(pusty["wlaczone"], true);
        assert_eq!(czytaj_xml("to nie XML")["opis"], "");
    }

    #[test]
    fn plist_agenta_i_plik_agenta() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dane = plist_agenta(&argv_posix(), &u, ETYKIETA, None).unwrap();
        let xml = String::from_utf8(dane).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("<key>Label</key>"));
        assert!(xml.contains("<string>pl.jarvo.nadzorca</string>"));
        assert!(xml.contains("<key>ProgramArguments</key>"));
        assert!(xml.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(xml.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert!(xml.contains("<key>ThrottleInterval</key>\n\t<integer>30</integer>"));
        assert!(xml.contains("<key>ExitTimeOut</key>\n\t<integer>45</integer>"));
        let log = tekst(&u.logi.join("autostart.log"));
        assert!(xml.contains(&format!("<key>StandardOutPath</key>\n\t<string>{log}</string>")));
        assert!(xml.contains(&format!("<key>StandardErrorPath</key>\n\t<string>{log}</string>")));
        assert!(xml.contains(&format!(
            "<key>WorkingDirectory</key>\n\t<string>{}</string>",
            tekst(&u.root)
        )));
        assert!(!xml.contains("ProcessType"));
        assert!(!xml.contains("EnvironmentVariables"));
        let zmienne = vec![
            ("JARVO_ROOT".to_owned(), tekst(&u.root)),
            ("XDG_CONFIG_HOME".to_owned(), "/Users/ola/.config".to_owned()),
        ];
        let proba = plist_agenta(&argv_posix(), &u, "pl.jarvo.nadzorca-1", Some(&zmienne)).unwrap();
        let tekst2 = String::from_utf8(proba.clone()).unwrap();
        assert!(tekst2.contains("<string>pl.jarvo.nadzorca-1</string>"));
        assert!(tekst2.contains("<key>EnvironmentVariables</key>"));
        assert_eq!(plist_label(&proba).as_deref(), Some("pl.jarvo.nadzorca-1"));
        assert!(
            plist_agenta(&["python3".into(), "-m".into(), "jarvo".into()], &u, ETYKIETA, None)
                .unwrap_err()
                .to_string()
                .contains("pełną ścieżkę")
        );
        let zle = vec![("ZŁA NAZWA".to_owned(), "x".to_owned())];
        assert!(
            plist_agenta(&argv_posix(), &u, ETYKIETA, Some(&zle))
                .unwrap_err()
                .to_string()
                .contains("zmienna środowiska")
        );
        let dom = t.sciezka().join("dom");
        assert_eq!(
            plik_agenta(Some(&dom), "pl.jarvo.nadzorca").unwrap(),
            dom.join("Library").join("LaunchAgents").join("pl.jarvo.nadzorca.plist")
        );
    }

    #[test]
    fn jednostka_systemd_cytowanie_i_ustawienia() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let argv = vec![
            "/home/ola/.local/share/jarvo/program/python/bin/python3".to_owned(),
            "-I".to_owned(),
            "-c".to_owned(),
            "print(\"100% $HOME \\ ok\")".to_owned(),
            "z spacją".to_owned(),
            "it's".to_owned(),
            "${X}".to_owned(),
        ];
        let jednostka = jednostka_systemd(&argv, &u, None).unwrap();
        assert!(jednostka.starts_with(&format!("# {ZNACZNIK}")));
        assert!(jednostka.ends_with('\n'));
        assert!(jednostka.contains("ExecStart="));
        assert!(jednostka.contains("%%") && jednostka.contains("$$"));
        assert!(jednostka.contains("Type=simple"));
        assert!(jednostka.contains("Restart=on-failure"));
        assert!(jednostka.contains("KillMode=mixed"));
        assert!(jednostka.contains("TimeoutStopSec=45"));
        assert!(jednostka.contains("WantedBy=default.target"));
        assert!(jednostka.contains(&format!("WorkingDirectory={}", tekst(&u.root))));
        assert!(!jednostka.contains("Environment="));
        let zmienne = vec![
            ("JARVO_ROOT".to_owned(), tekst(&u.root)),
            (
                "XDG_DATA_HOME".to_owned(),
                "/home/ola/dane 100% $HOME \"x\" \\".to_owned(),
            ),
        ];
        let z = jednostka_systemd(&argv, &u, Some(&zmienne)).unwrap();
        assert!(z.contains("Environment="));
        assert!(z.contains("100%% $HOME \\\"x\\\" \\\\"));
        assert_eq!(slowo_systemd("a\"b\\c%$", true), "\"a\\\"b\\\\c%%$$\"");
        assert_eq!(slowo_systemd("a\"b\\c%$", false), "\"a\\\"b\\\\c%%$\"");
        assert!(
            jednostka_systemd(&[argv[0].clone(), "a\nb".into()], &u, None)
                .unwrap_err()
                .to_string()
                .contains("nowego wiersza")
        );
        let zle = vec![("X".to_owned(), "a\nb".to_owned())];
        assert!(
            jednostka_systemd(&argv, &u, Some(&zle))
                .unwrap_err()
                .to_string()
                .contains("zmienna środowiska")
        );
        let zle = vec![("X Y".to_owned(), "a".to_owned())];
        assert!(
            jednostka_systemd(&argv, &u, Some(&zle))
                .unwrap_err()
                .to_string()
                .contains("zmienna środowiska")
        );
    }

    #[test]
    fn opis_i_pusty_stan() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let p = u.stan.join("autostart").join("x.xml");
        let s = pusty_stan("linux", "jarvo.service", Some(&p));
        assert_eq!(s["system"], "linux");
        assert_eq!(s["mechanizm"], Value::Null);
        assert_eq!(s["wlaczony"], false);
        assert_eq!(s["dziala"], Value::Null);
        assert_eq!(opis(&s).unwrap(), "wyłączony");
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), Value::Null);
        m.insert("blad".to_owned(), napis("brak busa"));
        assert_eq!(opis(&Value::Object(m)).unwrap(), "wyłączony (brak busa)");
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), napis("harmonogram"));
        m.insert("nazwa".to_owned(), napis("Jarvo-SID"));
        m.insert("wlaczony".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Bool(true));
        m.insert("dziala".to_owned(), Value::Bool(true));
        m.insert("pid".to_owned(), Value::Number(4242.into()));
        let o = opis(&Value::Object(m)).unwrap();
        assert!(o.starts_with("włączony"));
        assert!(o.contains("działa, pid 4242"));
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), napis("harmonogram"));
        m.insert("nazwa".to_owned(), napis("Jarvo-SID"));
        m.insert("wlaczony".to_owned(), Value::Bool(false));
        m.insert("wylaczone_w_systemie".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Bool(true));
        let o = opis(&Value::Object(m)).unwrap();
        assert!(o.starts_with("nieaktywny"));
        assert!(o.contains("wyłączone w systemie (włączy je jarvo autostart on)"));
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), Value::Null);
        m.insert("mechanizm".to_owned(), napis("harmonogram"));
        m.insert("nazwa".to_owned(), napis("Jarvo-SID"));
        m.insert("wlaczony".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Bool(true));
        m.insert(
            "wylaczone_wyzwalacze".to_owned(),
            Value::Array(vec![napis("LogonTrigger")]),
        );
        let o = opis(&Value::Object(m)).unwrap();
        assert!(o.contains("wyłączone wyzwalacze: logowanie (włączy je jarvo autostart on)"));
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), napis("run"));
        m.insert("nazwa".to_owned(), napis("Jarvo-SID"));
        m.insert("wlaczony".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Bool(true));
        let o = opis(&Value::Object(m)).unwrap();
        assert!(o.contains("bez podtrzymania po awarii"));
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), napis("launchagent"));
        m.insert("nazwa".to_owned(), napis("et"));
        m.insert("wlaczony".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Null);
        assert!(
            opis(&Value::Object(m))
                .unwrap()
                .contains("nie wiadomo, czy założył go Jarvo")
        );
        let mut m = Map::new();
        m.insert("mechanizm".to_owned(), napis("systemd"));
        m.insert("nazwa".to_owned(), napis("jarvo.service"));
        m.insert("wlaczony".to_owned(), Value::Bool(true));
        m.insert("nasz".to_owned(), Value::Bool(false));
        m.insert("linger".to_owned(), Value::Bool(true));
        let o = opis(&Value::Object(m)).unwrap();
        assert!(o.contains("nie założył go Jarvo"));
        assert!(o.contains("także bez logowania (linger)"));
    }

    #[test]
    fn windows_wlacz_stan_wylacz_i_cofnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom);
        let r = RejestrTest::default();
        let env = env_pusty();
        let argv = argv_windows(&u);
        let nazwa = nazwa_zadania(&u, &env, SID).unwrap();
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let w = windows_wlacz(&u, &argv, &mut wykonaj, true, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w["mechanizm"], "harmonogram");
        assert_eq!(w["zmieniony"], true);
        assert_eq!(w["uruchomiony"], true);
        assert_eq!(w["nazwa"], nazwa.as_str());
        assert!(host.zadania.borrow().contains_key(&nazwa));
        let wpisy = zmiany_hosta::wpisy(&u).unwrap();
        assert_eq!(wpisy.len(), 1);
        assert_eq!(wpisy[0]["rodzaj"], "autostart-windows");
        assert_eq!(wpisy[0]["szczegoly"]["tryb"], "harmonogram");
        let s = windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(s["mechanizm"], "harmonogram");
        assert_eq!(s["wlaczony"], true);
        assert_eq!(s["nasz"], true);
        assert_eq!(s["dziala"], true);
        assert_eq!(s["ustawienia"]["MultipleInstancesPolicy"], "IgnoreNew");
        assert_eq!(s["ustawienia"]["ExecutionTimeLimit"], "PT0S");
        assert_eq!(s["wyzwalacze"].as_array().unwrap().len(), 3);
        let w2 = windows_wlacz(&u, &argv, &mut wykonaj, false, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w2["zmieniony"], false);
        assert_eq!(zmiany_hosta::wpisy(&u).unwrap().len(), 1);
        host.wylacz_zadanie(&nazwa);
        let s = windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(s["wlaczony"], false);
        assert_eq!(s["wylaczone_w_systemie"], true);
        let o = opis(&s).unwrap();
        assert!(o.contains("wyłączone w systemie (włączy je jarvo autostart on)"));
        host.polecenia.borrow_mut().clear();
        let w3 = windows_wlacz(&u, &argv, &mut wykonaj, true, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w3["zmieniony"], true);
        assert!(w3["uwagi"][0].as_str().unwrap().contains("było wyłączone"));
        assert!(host.polecenia.borrow().iter().any(|c| c.iter().any(|x| x == "/Change")));
        assert_eq!(
            windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap()["wlaczony"],
            true
        );
        host.odmowa_change.set(true);
        host.wylacz_zadanie(&nazwa);
        let w4 = windows_wlacz(&u, &argv, &mut wykonaj, false, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w4["zmieniony"], true);
        assert_eq!(
            windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap()["wlaczony"],
            true
        );
        let wy = windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(wy["usuniety"], true);
        assert!(!host.zadania.borrow().contains_key(&nazwa));
        assert_eq!(
            windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap()["usuniety"],
            false
        );
        let s = windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(s["mechanizm"], Value::Null);
        assert_eq!(opis(&s).unwrap(), "wyłączony");
    }

    #[test]
    fn windows_obce_nieczytelne_i_run() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let host = Host::nowy(t.sciezka().join("dom"));
        let r = RejestrTest::default();
        let env = env_pusty();
        let argv = argv_windows(&u);
        let nazwa = nazwa_zadania(&u, &env, SID).unwrap();
        let obce = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.2\" xmlns=\"{NS}\">\
             <RegistrationInfo><Description>moje</Description></RegistrationInfo></Task>"
        );
        host.zadania.borrow_mut().insert(nazwa.clone(), obce.clone());
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let blad = windows_wlacz(&u, &argv, &mut wykonaj, true, Some(&r), &env, SID, &mut p).unwrap_err();
        assert!(blad.to_string().contains("nie założył Jarvo"));
        let wy = windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(wy["usuniety"], false);
        assert_eq!(host.zadania.borrow().get(&nazwa).unwrap(), &obce);
        assert!(wy["uwagi"][0].as_str().unwrap().contains("nie jest Jarva"));
        assert!(zmiany_hosta::wpisy(&u).unwrap().is_empty());
        host.zadania.borrow_mut().clear();
        host.nieczytelne.borrow_mut().insert(nazwa.clone());
        host.zadania
            .borrow_mut()
            .insert(nazwa.clone(), "<Task>nieczytelne</Task>".to_owned());
        let blad = windows_wlacz(&u, &argv, &mut wykonaj, true, Some(&r), &env, SID, &mut p).unwrap_err();
        assert!(blad.to_string().contains("nie da się odczytać"));
        let blad = windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap_err();
        assert!(blad.to_string().contains("Nie mogę sprawdzić"));
        let s = windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(s["mechanizm"], "harmonogram");
        assert_eq!(s["nasz"], Value::Null);
        assert!(opis(&s).unwrap().contains("nie wiadomo"));
        host.zadania.borrow_mut().clear();
        host.nieczytelne.borrow_mut().clear();
        host.harmonogram_padl.set(true);
        host.odmowa_create.set(true);
        let w = windows_wlacz(&u, &argv, &mut wykonaj, false, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w["mechanizm"], "run");
        assert_eq!(w["uruchomiony"], false);
        let (wartosc, typ) = r.czytaj(KLUCZ_RUN, &nazwa).unwrap().unwrap();
        assert_eq!(wartosc, list2cmdline(&argv));
        assert_eq!(typ, zmiany_hosta::REG_SZ);
        let s = windows_stan(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(s["mechanizm"], "run");
        assert_eq!(s["nasz"], true);
        let wy = windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap();
        assert_eq!(wy["usuniety"], true);
        assert!(r.czytaj(KLUCZ_RUN, &nazwa).unwrap().is_none());
        assert!(wy["uwagi"][0].as_str().unwrap().contains("nie mogę sprawdzić"));
        let blad = windows_wylacz(&u, &mut wykonaj, Some(&r), &env, SID).unwrap_err();
        assert!(blad.to_string().contains("Nie mogę sprawdzić"));
    }

    #[test]
    fn windows_cofnij_wpis_i_bez_zapasowych() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let host = Host::nowy(t.sciezka().join("dom"));
        let r = RejestrTest::default();
        let env = env_pusty();
        let argv = argv_windows(&u);
        let nazwa = nazwa_zadania(&u, &env, SID).unwrap();
        host.odmowa_zapasowych.set(true);
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let w = windows_wlacz(&u, &argv, &mut wykonaj, false, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w["zmieniony"], true);
        assert!(w["uwagi"][0].as_str().unwrap().contains("zapasowych"));
        assert!(w["uwagi"][0].as_str().unwrap().contains("jarvo up"));
        assert!(
            !host
                .zadania
                .borrow()
                .get(&nazwa)
                .unwrap()
                .contains("SessionStateChangeTrigger")
        );
        let wpis = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        let (wynik, opis) = cofnij_wpis(&u, &wpis, &mut wykonaj, Some(&r)).unwrap();
        assert_eq!(wynik, "cofniete");
        assert!(opis.contains("usunięte"));
        assert!(!host.zadania.borrow().contains_key(&nazwa));
        let wpis_zly = Value::Object(
            [
                ("rodzaj".to_owned(), napis("inny")),
                ("szczegoly".to_owned(), Value::Object(Map::new())),
            ]
            .into_iter()
            .collect(),
        );
        let (wynik, opis) = cofnij_wpis(&u, &wpis_zly, &mut wykonaj, Some(&r)).unwrap();
        assert_eq!(wynik, "blad");
        assert!(opis.contains("to nie wpis autostartu"));
        host.odmowa_zapasowych.set(false);
        host.odmowa_create.set(true);
        let w = windows_wlacz(&u, &argv, &mut wykonaj, false, Some(&r), &env, SID, &mut p).unwrap();
        assert_eq!(w["mechanizm"], "run");
        let wpisy: Vec<String> = zmiany_hosta::wpisy(&u)
            .unwrap()
            .iter()
            .map(|x| x["szczegoly"]["tryb"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(wpisy, ["harmonogram", "harmonogram", "run"]);
        let wpis_run = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        host.odmowa_delete.set(true);
        let (wynik, _) = cofnij_wpis(&u, &wpis_run, &mut wykonaj, Some(&r)).unwrap();
        assert_eq!(wynik, "cofniete");
        assert!(r.czytaj(KLUCZ_RUN, &nazwa).unwrap().is_none());
    }

    #[test]
    fn macos_wlacz_stan_wylacz_i_cofnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let env = env_pusty();
        let argv = argv_posix();
        let et = etykieta_agenta(&u, &env).unwrap();
        let plik = dom.join("Library").join("LaunchAgents").join(format!("{et}.plist"));
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let w = macos_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w["mechanizm"], "launchagent");
        assert_eq!(w["plik"], tekst(&plik));
        assert_eq!(w["zmieniony"], true);
        assert_eq!(w["uruchomiony"], true);
        assert!(plik.is_file());
        assert!(u.logi.is_dir());
        let dane = fs::read(&plik).unwrap();
        assert_eq!(plist_label(&dane).as_deref(), Some(et.as_str()));
        let s = macos_stan(&u, &mut wykonaj, Some(&dom), &env, 501).unwrap();
        assert_eq!(s["mechanizm"], "launchagent");
        assert_eq!(s["wlaczony"], true);
        assert_eq!(s["nasz"], true);
        assert_eq!(s["dziala"], true);
        assert_eq!(s["pid"], 4242);
        let w2 = macos_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w2["zmieniony"], false);
        let mut argv2 = argv.clone();
        argv2.push("--gadatliwie".to_owned());
        let w3 = macos_wlacz(&u, &argv2, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w3["zmieniony"], true);
        host.agenci.borrow_mut().clear();
        host.wylaczeni_agenci.borrow_mut().insert(et.clone());
        let s = macos_stan(&u, &mut wykonaj, Some(&dom), &env, 501).unwrap();
        assert_eq!(s["wlaczony"], false);
        assert!(opis(&s).unwrap().contains("wyłączone w systemie"));
        let w4 = macos_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w4["zmieniony"], true);
        assert!(w4["uwagi"][0].as_str().unwrap().contains("włączony z powrotem"));
        let wy = macos_wylacz(&u, &mut wykonaj, Some(&dom), &env, 501).unwrap();
        assert_eq!(wy["usuniety"], true);
        assert!(!plik.exists());
        assert_eq!(
            opis(&macos_stan(&u, &mut wykonaj, Some(&dom), &env, 501).unwrap()).unwrap(),
            "wyłączony"
        );
        let wpis = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        let (wynik, _) = cofnij_wpis(&u, &wpis, &mut wykonaj, None).unwrap();
        assert_eq!(wynik, "brak");
        let stary = "{\n\t\"pl.jarvo.nadzorca\" => true\n\t\"com.inny\" => false\n}\n";
        let mut z_stary = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, stary.to_owned())) };
        assert_eq!(
            wylaczony_w_launchd(&mut z_stary, "gui/501", "pl.jarvo.nadzorca").unwrap(),
            Some(true)
        );
        assert_eq!(
            wylaczony_w_launchd(&mut z_stary, "gui/501", "com.inny").unwrap(),
            Some(false)
        );
        assert_eq!(
            wylaczony_w_launchd(&mut z_stary, "gui/501", "pl.jarvo").unwrap(),
            Some(false)
        );
        let mut z_bledny = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((1, String::new())) };
        assert_eq!(wylaczony_w_launchd(&mut z_bledny, "gui/501", "pl.jarvo").unwrap(), None);
    }

    #[test]
    fn macos_bootstrap_nieudany_i_cofnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        host.odmowa_bootstrap.set(true);
        let env = env_pusty();
        let argv = argv_posix();
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let blad = macos_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap_err();
        assert!(blad.to_string().contains("bootstrap"));
        let et = etykieta_agenta(&u, &env).unwrap();
        let plik = dom.join("Library").join("LaunchAgents").join(format!("{et}.plist"));
        assert!(plik.is_file());
        assert_eq!(
            host.polecenia
                .borrow()
                .iter()
                .filter(|p| p.iter().any(|x| x == "bootstrap"))
                .count(),
            3
        );
        host.odmowa_bootstrap.set(false);
        let w = macos_wlacz(&u, &argv, &mut wykonaj, false, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w["zmieniony"], false);
        let w = macos_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, 501, 0.0, &mut p).unwrap();
        assert_eq!(w["uruchomiony"], true);
        let wpis = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        let (wynik, opis) = cofnij_wpis(&u, &wpis, &mut wykonaj, None).unwrap();
        assert_eq!(wynik, "cofniete");
        assert!(opis.contains("usunięty"));
        assert!(!plik.exists());
    }

    #[test]
    fn linux_wlacz_stan_wylacz_i_cofnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let env = env_pusty();
        let argv = argv_posix();
        let nazwa = nazwa_jednostki(&u, &env).unwrap();
        let plik = dom.join(".config").join("systemd").join("user").join(&nazwa);
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let w = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(w["mechanizm"], "systemd");
        assert_eq!(w["plik"], tekst(&plik));
        assert_eq!(w["zmieniony"], true);
        assert_eq!(w["uruchomiony"], true);
        assert!(plik.is_file());
        let tresc = fs::read_to_string(&plik).unwrap();
        assert!(tresc.contains(&format!("JARVO_ROOT={}", tekst(&u.root))));
        assert!(tresc.contains("Environment="));
        let s = linux_stan(&u, &mut wykonaj, Some(&dom), &env, "ola").unwrap();
        assert_eq!(s["mechanizm"], "systemd");
        assert_eq!(s["wlaczony"], true);
        assert_eq!(s["nasz"], true);
        assert_eq!(s["dziala"], true);
        assert_eq!(s["pid"], 4343);
        assert_eq!(s["bus"], true);
        assert_eq!(s["linger"], false);
        let w2 = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(w2["zmieniony"], false);
        host.wlaczone.borrow_mut().remove(&nazwa);
        let s = linux_stan(&u, &mut wykonaj, Some(&dom), &env, "ola").unwrap();
        assert_eq!(s["wlaczony"], false);
        assert!(opis(&s).unwrap().contains("wyłączone w systemie"));
        linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert!(host.wlaczone.borrow().contains(&nazwa));
        let wy = linux_wylacz(&u, &mut wykonaj, Some(&dom), &env).unwrap();
        assert_eq!(wy["usuniety"], true);
        assert!(!plik.exists());
        assert!(!host.aktywne.borrow().contains(&nazwa));
        host.bus.set(false);
        let blad = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap_err();
        assert!(blad.to_string().contains("Brak usług systemd użytkownika"));
        assert!(!plik.exists());
        host.bus.set(true);
        let wpis = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        let (wynik, _) = cofnij_wpis(&u, &wpis, &mut wykonaj, None).unwrap();
        assert_eq!(wynik, "brak");
    }

    #[test]
    fn linux_cudza_jednostka_maska_i_przeslanianie() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let env = env_pusty();
        let argv = argv_posix();
        let nazwa = nazwa_jednostki(&u, &env).unwrap();
        let plik = host.katalog_jednostek().join(&nazwa);
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        let obca = "[Service]\nExecStart=/usr/bin/moja-usluga\n";
        fs::write(&plik, obca).unwrap();
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let blad = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap_err();
        assert!(blad.to_string().contains("nie założył Jarvo"));
        assert_eq!(fs::read_to_string(&plik).unwrap(), obca);
        assert!(zmiany_hosta::wpisy(&u).unwrap().is_empty());
        let wy = linux_wylacz(&u, &mut wykonaj, Some(&dom), &env).unwrap();
        assert_eq!(wy["usuniety"], false);
        assert!(wy["uwagi"][0].as_str().unwrap().contains("nie jest Jarva"));
        let s = linux_stan(&u, &mut wykonaj, Some(&dom), &env, "ola").unwrap();
        assert_eq!(s["nasz"], false);
        fs::remove_file(&plik).unwrap();
        let inna = t.sciezka().join("etc").join(&nazwa);
        fs::create_dir_all(inna.parent().unwrap()).unwrap();
        fs::write(&inna, obca).unwrap();
        host.obce_fragmenty.borrow_mut().insert(nazwa.clone(), tekst(&inna));
        let blad = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap_err();
        assert!(blad.to_string().contains("przesłoniła"));
        host.obce_fragmenty
            .borrow_mut()
            .insert(nazwa.clone(), "/dev/null".to_owned());
        let blad = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap_err();
        assert!(blad.to_string().contains("unmask"));
        assert!(!plik.exists());
        host.obce_fragmenty
            .borrow_mut()
            .insert(nazwa.clone(), tekst(&t.sciezka().join("usuniety").join(&nazwa)));
        let w = linux_wlacz(&u, &argv, &mut wykonaj, false, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(w["zmieniony"], true);
        assert!(plik.is_file());
        linux_wylacz(&u, &mut wykonaj, Some(&dom), &env).unwrap();
        assert!(!plik.exists());
        host.obce_fragmenty.borrow_mut().clear();
        fs::write(&inna, format!("# {ZNACZNIK} stara kopia Jarva\n[Service]\n")).unwrap();
        host.obce_fragmenty.borrow_mut().insert(nazwa.clone(), tekst(&inna));
        let w = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(w["zmieniony"], true);
        assert!(plik.is_file());
    }

    #[test]
    fn linux_katalog_jednostek_wedlug_menedzera() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let konfig_powloki = t.sciezka().join("konfig-powloki");
        let env = env_pary(&[("XDG_CONFIG_HOME", &konfig_powloki)]);
        let argv = argv_posix();
        let nazwa = nazwa_jednostki(&u, &env).unwrap();
        let plik = dom.join(".config").join("systemd").join("user").join(&nazwa);
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let w = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(w["plik"], tekst(&plik));
        assert!(host.wlaczone.borrow().contains(&nazwa));
        let tresc = fs::read_to_string(&plik).unwrap();
        assert!(tresc.contains(&format!("XDG_CONFIG_HOME={}", tekst(&konfig_powloki))));
        host.bus.set(false);
        let s = linux_stan(&u, &mut wykonaj, Some(&dom), &env, "ola").unwrap();
        assert_eq!(s["plik"], tekst(&plik));
        assert_eq!(s["mechanizm"], "systemd");
        assert!(opis(&s).unwrap().contains("user bus"));
        assert_eq!(
            linux_wylacz(&u, &mut wykonaj, Some(&dom), &env).unwrap()["usuniety"],
            true
        );
        assert!(!plik.exists());
        host.bus.set(true);
        let konfig_menedzera = t.sciezka().join("konfig-menedzera");
        host.konfig.replace(Some(konfig_menedzera.join("systemd").join("user")));
        host.env_menedzera
            .borrow_mut()
            .insert("XDG_CONFIG_HOME".to_owned(), tekst(&konfig_menedzera));
        let w = linux_wlacz(&u, &argv, &mut wykonaj, true, Some(&dom), &env, &mut p).unwrap();
        assert_eq!(
            w["plik"],
            tekst(&konfig_menedzera.join("systemd").join("user").join(&nazwa))
        );
    }

    #[test]
    fn pomocnicze_nazwy_korzen_xml_i_walidacja() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let env = env_pusty();
        let klucz = klucz_korzenia(&u.root).unwrap();
        assert!(klucz.contains("j"));
        let pr = przyrostek(&u, &env).unwrap();
        assert!(pr.is_empty() || pr.starts_with('-'));
        assert_eq!(konto_w_nazwie(SID).unwrap(), SID);
        let konto = konto_w_nazwie("DOM\\Michał Żółć").unwrap();
        assert!(konto.starts_with("DOM-Micha-"));
        let argv = argv_windows(&u);
        let xml1 = xml(&argv, SID, Some(&u.root), true, "abc");
        assert!(xml1.contains("odcisk=abc"));
        let (dane, odcisk) = xml_i_odcisk(&argv, SID, Some(&u.root), true).unwrap();
        assert_eq!(dane, xml_zadania(&argv, SID, Some(&u.root), true).unwrap());
        assert_eq!(odcisk.len(), 12);
        assert_ne!(xml_i_odcisk(&argv, SID, None, true).unwrap().1, odcisk);
        let uz = uzytkownik_windows();
        match uz {
            Ok(s) => assert!(!s.is_empty()),
            Err(e) => assert!(e.to_string().contains("użytkownik")),
        }
        assert!(run_nasz(&tekst(&u.root), &u));
        assert!(!run_nasz("/inny/program", &u));
        assert!(bez_busa("brak").contains("Brak usług systemd użytkownika"));
    }

    #[test]
    fn zadanie_dziala_usun_run_linger_menedzer_kandydaci_bootstrap() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let mut wykonaj = wykonaj_host(&host);
        assert_eq!(zadanie::<Blad>(&mut wykonaj, "nie-ma").unwrap().0, "brak");
        let xml = xml_zadania(&argv_windows(&u), SID, Some(&u.root), true).unwrap();
        let nazwa = nazwa_zadania(&u, &env_pusty(), SID).unwrap();
        host.zadania.borrow_mut().insert(
            nazwa.clone(),
            String::from_utf16(
                &xml[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect::<Vec<_>>(),
            )
            .unwrap(),
        );
        assert_eq!(zadanie::<Blad>(&mut wykonaj, &nazwa).unwrap().0, "jest");
        let mut dzialaj = |a: &[String]| -> Result<(i32, String), Blad> {
            if a.iter().any(|x| x == "/V") {
                Ok((
                    0,
                    "\"HOST\",\"\\\\X\",\"N/A\",\"Running\",\"Interactive only\",\"N/A\",\"267009\",\"Jarvo\"\r\n"
                        .to_owned(),
                ))
            } else {
                Ok((1, String::new()))
            }
        };
        assert_eq!(dziala_windows::<Blad>(&mut dzialaj, "X").unwrap(), Some(true));
        let r = RejestrTest::default();
        r.zapisz(
            KLUCZ_RUN,
            "X",
            &format!("{} --serwis", tekst(&u.root)),
            zmiany_hosta::REG_SZ,
        )
        .unwrap();
        assert!(usun_run::<Blad>(&u, "X", &r).unwrap());
        assert!(r.czytaj(KLUCZ_RUN, "X").unwrap().is_none());
        let mut l_yes = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, "yes\n".to_owned())) };
        assert_eq!(linger::<Blad>(&mut l_yes, "ola").unwrap(), Some(true));
        let mut l_nie = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((1, String::new())) };
        assert_eq!(linger::<Blad>(&mut l_nie, "ola").unwrap(), None);
        let mut m_ok =
            |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, "HOME=/dom\nLANG=pl_PL.UTF-8\n".to_owned())) };
        let (mapa, _) = menedzer::<Blad>(&mut m_ok).unwrap();
        assert_eq!(mapa.unwrap().get("HOME").map(String::as_str), Some("/dom"));
        let mut m_nie = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((1, "brak".to_owned())) };
        assert!(menedzer::<Blad>(&mut m_nie).unwrap().0.is_none());
        let env = env_pary(&[("XDG_CONFIG_HOME", &t.sciezka().join("konfig"))]);
        let kandydaci = kandydaci_jednostek(&env, Some(&dom), None).unwrap();
        assert!(kandydaci.iter().any(|p| p.ends_with("systemd/user")));
        let mut proby = 0;
        let mut b_nie = |_a: &[String]| -> Result<(i32, String), Blad> {
            proby += 1;
            Ok((5, "blad".to_owned()))
        };
        let mut p = || Ok(());
        assert_eq!(
            bootstrap::<Blad>(&mut b_nie, "gui/1", &dom.join("a.plist"), 3, 0.0, &mut p)
                .unwrap()
                .0,
            5
        );
        assert_eq!(proby, 3);
        let mut b_ok = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        assert_eq!(
            bootstrap::<Blad>(&mut b_ok, "gui/1", &dom.join("a.plist"), 3, 0.0, &mut p)
                .unwrap()
                .0,
            0
        );
    }

    #[test]
    fn poziomy_wlacz_wylacz_stan_i_cofnij_wpis_linux() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let host = Host::nowy(dom.clone());
        let env = env_pusty();
        let argv = argv_posix();
        let mut p = || Ok(());
        let mut wykonaj = wykonaj_host(&host);
        let mut logi = Vec::new();
        let mut log = |s: &str| -> Result<(), Blad> {
            logi.push(s.to_owned());
            Ok(())
        };
        let w = wlacz::<Blad>(
            &u,
            &argv,
            &mut wykonaj,
            true,
            Some("linux"),
            Some(&dom),
            None,
            &env,
            Some(&mut log),
            "",
            0,
            0.0,
            &mut p,
        )
        .unwrap();
        assert_eq!(w["mechanizm"], "systemd");
        assert!(!logi.is_empty());
        let s = stan::<Blad>(&u, &mut wykonaj, Some("linux"), Some(&dom), None, &env, "", "ola", 0).unwrap();
        assert_eq!(s["wlaczony"], true);
        let wpis = zmiany_hosta::wpisy(&u).unwrap().pop().unwrap();
        let (wynik, _) = cofnij_wpis::<Blad>(&u, &wpis, &mut wykonaj, None).unwrap();
        assert_eq!(wynik, "cofniete");
        let w2 = wlacz::<Blad>(
            &u,
            &argv,
            &mut wykonaj,
            false,
            Some("linux"),
            Some(&dom),
            None,
            &env,
            None,
            "",
            0,
            0.0,
            &mut p,
        )
        .unwrap();
        assert_eq!(w2["zmieniony"], true);
        let wy = wylacz::<Blad>(&u, &mut wykonaj, Some("linux"), Some(&dom), None, &env, None, "", 0).unwrap();
        assert_eq!(wy["usuniety"], true);
        assert!(!host.aktywne.borrow().contains(&nazwa_jednostki(&u, &env).unwrap()));
        #[cfg(unix)]
        assert!(!uzytkownik_posix().unwrap().is_empty());
        #[cfg(not(unix))]
        let _ = uzytkownik_posix();
    }

    #[test]
    fn pelny_casefold_i_nazwy() {
        assert_eq!(zmiany_hosta::casefold("ẞßﬁςİ"), "ssssfiσi\u{307}");
        assert_eq!(zmiany_hosta::casefold("zażółć"), "zażółć");
        assert_eq!(konto_w_nazwie("ẞ").unwrap(), "konto-a31fe965");
        assert_eq!(konto_w_nazwie("ẞﬁ").unwrap(), "konto-7b0a22fa");
        let u = Uklad {
            root: PathBuf::from("/tmp/ẞ"),
            program: PathBuf::from("/tmp/ﬁ"),
            dane: PathBuf::from("/tmp/dane"),
            stan: PathBuf::from("/tmp/stan"),
            logi: PathBuf::from("/tmp/logi"),
            cache: PathBuf::from("/tmp/cache"),
            build: PathBuf::from("/tmp/build"),
        };
        assert!(run_nasz("/TMP/SS/x", &u));
        assert!(run_nasz("/TMP/FI/x", &u));
        assert!(!run_nasz("/TMP/INNY/x", &u));
    }

    #[test]
    fn xml_bajt_w_bajt_jak_elementtree() {
        let argv = vec![
            r"C:\Program Files\Jarvo\python\pythonw.exe".to_owned(),
            "-I".to_owned(),
            "-X".to_owned(),
            "utf8".to_owned(),
            r"C:\Jarvo\app\1.0\jarvo\start.py".to_owned(),
            "serwis".to_owned(),
            "z \"cudzysłowem\"".to_owned(),
            "ukośnik\\".to_owned(),
        ];
        let oczekiwany = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Jarvo</Author>
    <Description>Jarvo: nadzorca procesów (jarvo serwis) po zalogowaniu i po awarii. [jarvo-autostart] odcisk=abc</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>S-1-5-21-1111111111-2222222222-3333333333-1001</UserId>
      <Delay>PT15S</Delay>
    </LogonTrigger>
    <SessionStateChangeTrigger>
      <Enabled>true</Enabled>
      <UserId>S-1-5-21-1111111111-2222222222-3333333333-1001</UserId>
      <StateChange>SessionUnlock</StateChange>
    </SessionStateChangeTrigger>
    <TimeTrigger>
      <Enabled>true</Enabled>
      <StartBoundary>2026-01-01T00:00:00</StartBoundary>
      <Repetition>
        <Interval>PT5M</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </TimeTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>S-1-5-21-1111111111-2222222222-3333333333-1001</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>C:\Program Files\Jarvo\python\pythonw.exe</Command>
      <Arguments>-I -X utf8 C:\Jarvo\app\1.0\jarvo\start.py serwis "z \"cudzysłowem\"" ukośnik\</Arguments>
      <WorkingDirectory>C:\Jarvo</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#;
        assert_eq!(xml(&argv, SID, Some(Path::new(r"C:\Jarvo")), true, "abc"), oczekiwany);
        let bez_odcisku = xml(&argv, SID, Some(Path::new(r"C:\Jarvo")), true, "");
        let odcisk = zmiany_hosta::sha_napisu(&bez_odcisku).unwrap()[..12].to_owned();
        let pelny = oczekiwany.replace("odcisk=abc", &format!("odcisk={odcisk}"));
        let mut oczekiwane_bajty = vec![0xff, 0xfe];
        for u in pelny.encode_utf16() {
            oczekiwane_bajty.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(
            xml_zadania(&argv, SID, Some(Path::new(r"C:\Jarvo")), true).unwrap(),
            oczekiwane_bajty
        );
        assert_eq!(
            xml_i_odcisk(&argv, SID, Some(Path::new(r"C:\Jarvo")), true).unwrap().1,
            odcisk
        );
    }

    #[test]
    fn plist_bajt_w_bajt_jak_plistlib() {
        let u = Uklad {
            root: PathBuf::from("/tmp/jarvo"),
            program: PathBuf::from("/tmp/jarvo/program"),
            dane: PathBuf::from("/tmp/jarvo/dane"),
            stan: PathBuf::from("/tmp/jarvo/stan"),
            logi: PathBuf::from("/tmp/jarvo/logi"),
            cache: PathBuf::from("/tmp/jarvo/cache"),
            build: PathBuf::from("/tmp/jarvo/build"),
        };
        let argv = argv_posix();
        let oczekiwany = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>pl.jarvo.nadzorca</string>
	<key>ProgramArguments</key>
	<array>
		<string>/opt/jarvo/program/python/bin/python3</string>
		<string>-I</string>
		<string>-X</string>
		<string>utf8</string>
		<string>/opt/jarvo/program/app/1.0/jarvo/start.py</string>
		<string>serwis</string>
	</array>
	<key>WorkingDirectory</key>
	<string>/tmp/jarvo</string>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>30</integer>
	<key>ExitTimeOut</key>
	<integer>45</integer>
	<key>StandardOutPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
	<key>StandardErrorPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
</dict>
</plist>
"#;
        assert_eq!(
            String::from_utf8(plist_agenta(&argv, &u, ETYKIETA, None).unwrap()).unwrap(),
            oczekiwany
        );
        let zmienne = vec![
            ("JARVO_ROOT".to_owned(), "/tmp/jarvo".to_owned()),
            ("XDG_CONFIG_HOME".to_owned(), "/Users/ola/.config".to_owned()),
        ];
        let z_zmiennymi = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>pl.jarvo.nadzorca</string>
	<key>ProgramArguments</key>
	<array>
		<string>/opt/jarvo/program/python/bin/python3</string>
		<string>-I</string>
		<string>-X</string>
		<string>utf8</string>
		<string>/opt/jarvo/program/app/1.0/jarvo/start.py</string>
		<string>serwis</string>
	</array>
	<key>WorkingDirectory</key>
	<string>/tmp/jarvo</string>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>30</integer>
	<key>ExitTimeOut</key>
	<integer>45</integer>
	<key>StandardOutPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
	<key>StandardErrorPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
	<key>EnvironmentVariables</key>
	<dict>
		<key>JARVO_ROOT</key>
		<string>/tmp/jarvo</string>
		<key>XDG_CONFIG_HOME</key>
		<string>/Users/ola/.config</string>
	</dict>
</dict>
</plist>
"#;
        assert_eq!(
            String::from_utf8(plist_agenta(&argv, &u, ETYKIETA, Some(&zmienne)).unwrap()).unwrap(),
            z_zmiennymi
        );
        let cr = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>a
b
c	"&amp;&lt;&gt;</string>
	<key>ProgramArguments</key>
	<array>
		<string>/opt/jarvo/program/python/bin/python3</string>
		<string>-I</string>
		<string>-X</string>
		<string>utf8</string>
		<string>/opt/jarvo/program/app/1.0/jarvo/start.py</string>
		<string>serwis</string>
	</array>
	<key>WorkingDirectory</key>
	<string>/tmp/jarvo</string>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>30</integer>
	<key>ExitTimeOut</key>
	<integer>45</integer>
	<key>StandardOutPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
	<key>StandardErrorPath</key>
	<string>/tmp/jarvo/logi/autostart.log</string>
</dict>
</plist>
"#;
        assert_eq!(
            String::from_utf8(plist_agenta(&argv, &u, "a\r\nb\rc\t\"&<>", None).unwrap()).unwrap(),
            cr
        );
        let mut zly = u;
        zly.logi = PathBuf::from("/tmp/jarvo/logi\x01");
        assert!(
            plist_agenta(&argv, &zly, ETYKIETA, None)
                .unwrap_err()
                .to_string()
                .contains("control characters")
        );
    }

    #[test]
    fn uzytkownik_posix_zapas_z_otoczenia_i_blad() {
        let logname = uzytkownik_posix_fallback(&|n| (n == "LOGNAME").then(|| "ola".to_owned())).unwrap();
        assert_eq!(logname, "ola");
        let user = uzytkownik_posix_fallback(&|n| (n == "USER").then(|| "jan".to_owned())).unwrap();
        assert_eq!(user, "jan");
        let pusty = uzytkownik_posix_fallback(&|_| Some(String::new()));
        assert!(
            pusty
                .unwrap_err()
                .to_string()
                .contains("No username set in the environment")
        );
        let brak = uzytkownik_posix_fallback(&|_| None);
        assert!(brak.is_err());
    }
}
