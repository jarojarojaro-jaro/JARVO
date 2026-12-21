//! `jarvo stan [temat…]`: stan tej instalacji jednym poleceniem, tylko odczyt i bez modelu (docs/NATYWNIE.md c4).
//!
//! Po co: agent, który pyta „co tu działa, kiedy i na czym”, składał odpowiedź z kilkunastu `ls`, `grep`, `systemctl`
//! i skryptów pisanych na miejscu, a każde takie wywołanie wysyła modelowi cały kontekst od nowa. Jedno polecenie daje te
//! same fakty w kilku tysiącach znaków: godzinę, serwis i adresy panelu, rutyny wszystkich profili i zegary systemu,
//! skarbiec i progi kompilacji, flotę z listą zadań i limitami, sprzęt, porty z procesem i usługą oraz własne polecenia
//! agenta z `<dane>/jarvo/polecenia`. Każda część czyta swoje źródło osobno: błąd jednej nie zabiera reszty.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use rusqlite::params;
use rusqlite::types::Value as WartoscSql;
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{float_json, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json};
use crate::fundament::proces;
use crate::fundament::sciezka::{nazwa_path, tekst_sciezki, zlacz, zlacz_wiele};
use crate::fundament::sqlite;
use crate::fundament::tekst;
use crate::przenosne::{self, Kodowanie};
use crate::sciezki::Uklad;
use crate::system;

pub const TEMATY: [&str; 10] = [
    "serwis",
    "rutyny",
    "raporty",
    "wiedza",
    "flota",
    "poczekalnia",
    "telefony",
    "sprzet",
    "porty",
    "polecenia",
];
pub const INNE_NAZWY: [(&str, &str); 20] = [
    ("panel", "serwis"),
    ("siec", "serwis"),
    ("sieć", "serwis"),
    ("zegary", "rutyny"),
    ("cron", "rutyny"),
    ("kopia", "rutyny"),
    ("harmonogram", "rutyny"),
    ("mozg", "wiedza"),
    ("mózg", "wiedza"),
    ("skarbiec", "wiedza"),
    ("agenci", "flota"),
    ("zadania", "flota"),
    ("skille", "poczekalnia"),
    ("zgody", "poczekalnia"),
    ("telefon", "telefony"),
    ("sprzęt", "sprzet"),
    ("cpu", "sprzet"),
    ("port", "porty"),
    ("uslugi", "porty"),
    ("usługi", "porty"),
];
pub const NAJWYZEJ_RAPORTOW: usize = 8;
pub const DNI: [&str; 7] = [
    "poniedziałek",
    "wtorek",
    "środa",
    "czwartek",
    "piątek",
    "sobota",
    "niedziela",
];
pub const STANY_OTWARTE: [&str; 6] = ["running", "ready", "todo", "blocked", "review", "triage"];
pub const NAZWY_STANOW: [(&str, &str); 6] = [
    ("running", "w toku"),
    ("ready", "gotowe do startu"),
    ("todo", "czeka"),
    ("blocked", "zablokowane"),
    ("review", "do oceny"),
    ("triage", "do rozpisania"),
];
pub const NAJWYZEJ_ZADAN: i64 = 12;

/// Opisy części w kolejności `CZESCI`: temat, tytuł, źródło.
pub const OPISY_CZESCI: [(&str, &str, &str); 10] = [
    (
        "serwis",
        "serwis i panel",
        "nadzorca serwisu i panel, jak `jarvo status`",
    ),
    (
        "rutyny",
        "co działa samo i kiedy",
        "profiles/*/cron/jobs.json, `systemctl --user list-timers`, `crontab -l`",
    ),
    ("raporty", "raporty rutyn", "jarvo/state/raporty.db"),
    (
        "wiedza",
        "skarbiec wiedzy",
        "skarbiec i indeks, jak `jarvo wiedza status`; progi z wiedza.py",
    ),
    (
        "flota",
        "flota i lista zadań",
        "profiles/*/config.yaml (model, delegation), config.yaml (kanban), kanban.db, jarvo/konfig/sesje.json",
    ),
    (
        "poczekalnia",
        "zmiany czekające na zgodę",
        "profiles/*/pending/*/*.json",
    ),
    ("telefony", "telefony floty", "jak `jarvo telefon status`"),
    ("sprzet", "sprzęt", "/proc, /sys, `systemctl --user show jarvo.service`"),
    (
        "porty",
        "porty i kto na nich słucha",
        "`ss -ltnp`, /proc/<pid>, opisy usług systemd",
    ),
    ("polecenia", "własne polecenia", "jarvo/polecenia"),
];

/// Błąd operacji modułu `stan`: błąd rdzenia albo błąd SQLite z klasą wyjątku Pythona.
#[derive(Debug)]
pub enum BladStan {
    Rdzen(Blad),
    Sqlite { klasa: &'static str, tekst: String },
}

impl From<Blad> for BladStan {
    fn from(blad: Blad) -> Self {
        BladStan::Rdzen(blad)
    }
}

impl fmt::Display for BladStan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladStan::Rdzen(blad) => write!(f, "{blad}"),
            BladStan::Sqlite { tekst, .. } => f.write_str(tekst),
        }
    }
}

/// Błąd modułu jako wyjątek Pythona (albo własny błąd rdzenia w testach).
pub trait BladModulu: Sized {
    fn z_rdzenia(blad: Blad) -> Self;
    fn z_sqlite(klasa: &'static str, tekst: String) -> Self;
    fn z_stanu(blad: BladStan) -> Self {
        match blad {
            BladStan::Rdzen(blad) => Self::z_rdzenia(blad),
            BladStan::Sqlite { klasa, tekst } => Self::z_sqlite(klasa, tekst),
        }
    }
    fn nazwa_typu(&self) -> String;
    fn komunikat(&self) -> String;
}

fn nazwa_typu_bladu(blad: &Blad) -> String {
    let nazwa = match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            io::ErrorKind::Interrupted => "InterruptedError",
            io::ErrorKind::TimedOut => "TimeoutError",
            io::ErrorKind::ConnectionRefused => "ConnectionRefusedError",
            io::ErrorKind::ConnectionReset => "ConnectionResetError",
            io::ErrorKind::BrokenPipe => "BrokenPipeError",
            _ => "OSError",
        },
        Blad::Komunikat { rodzaj, .. } => match rodzaj {
            Rodzaj::System => "OSError",
            Rodzaj::BrakPliku => "FileNotFoundError",
            Rodzaj::PlikIstnieje => "FileExistsError",
            Rodzaj::Zajety => "BlockingIOError",
            Rodzaj::Nieosiagalne => "AssertionError",
            Rodzaj::BrakDomu => "RuntimeError",
            Rodzaj::ZlaWartosc => "ValueError",
            Rodzaj::BrakKlucza => "KeyError",
            Rodzaj::ZlyTyp => "TypeError",
            Rodzaj::BrakAtrybutu => "AttributeError",
            Rodzaj::Uklad => "BladUkladu",
            Rodzaj::BrakNarzedzia => "BrakNarzedzia",
            Rodzaj::Venv => "BladVenvu",
            Rodzaj::Pobieranie => "BladPobierania",
            Rodzaj::BadZip => "BadZipFile",
            Rodzaj::Tar => "ReadError",
            Rodzaj::Tesseract => "BladTesseracta",
            Rodzaj::Hermes => "BladHermesa",
        },
        Blad::Utf8 { .. } => "UnicodeDecodeError",
        Blad::Json { .. } => "JSONDecodeError",
    };
    nazwa.to_owned()
}

impl BladModulu for BladStan {
    fn z_rdzenia(blad: Blad) -> Self {
        BladStan::Rdzen(blad)
    }

    fn z_sqlite(klasa: &'static str, tekst: String) -> Self {
        BladStan::Sqlite { klasa, tekst }
    }

    fn nazwa_typu(&self) -> String {
        match self {
            BladStan::Rdzen(blad) => nazwa_typu_bladu(blad),
            BladStan::Sqlite { klasa, .. } => klasa.rsplit('.').next().unwrap_or(klasa).to_owned(),
        }
    }

    fn komunikat(&self) -> String {
        match self {
            BladStan::Rdzen(blad) => blad.to_string(),
            BladStan::Sqlite { tekst, .. } => tekst.clone(),
        }
    }
}

fn blad_sqlite(blad: rusqlite::Error) -> BladStan {
    let klasa = match blad.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => "sqlite3.DatabaseError",
        Some(rusqlite::ErrorCode::ConstraintViolation) => "sqlite3.IntegrityError",
        Some(_) => "sqlite3.OperationalError",
        None => "sqlite3.DatabaseError",
    };
    BladStan::Sqlite {
        klasa,
        tekst: blad.to_string(),
    }
}

/// Odczyt bazy tylko do odczytu z czekaniem na zajętą bazę (do 2 s), przerywalnym sygnałem wołającego.
fn czytaj_baze<E, T>(
    baza: &Path,
    przerwanie: &mut Przerwanie<'_, E>,
    mut czytaj: impl FnMut(&rusqlite::Connection) -> rusqlite::Result<T>,
) -> Result<Result<T, rusqlite::Error>, E> {
    const LIMIT: Duration = Duration::from_secs(2);
    const KROK: Duration = Duration::from_millis(50);
    let start = Instant::now();
    loop {
        przerwanie()?;
        let c = match sqlite::otworz_ro(baza, KROK) {
            Ok(c) => c,
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) && start.elapsed() < LIMIT => {
                std::thread::sleep(KROK);
                continue;
            }
            Err(e) => return Ok(Err(e)),
        };
        loop {
            przerwanie()?;
            match czytaj(&c) {
                Ok(w) => return Ok(Ok(w)),
                Err(e)
                    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) && start.elapsed() < LIMIT =>
                {
                    std::thread::sleep(KROK);
                }
                Err(e) => return Ok(Err(e)),
            }
        }
    }
}

/// Wywołanie programu z systemu (`Wolaj`: lista argumentów, wynik to wyjście albo pusty napis).
pub type Wolaj<'a, E> = dyn FnMut(&[String]) -> Result<String, E> + 'a;
/// Sprawdzenie sygnału Pythona (`py.check_signals`): Ctrl+C daje `KeyboardInterrupt`.
pub type Przerwanie<'a, E> = dyn FnMut() -> Result<(), E> + 'a;
/// Sen (`time.sleep`), przerywalny sygnałem wołającego.
pub type Sen<'a, E> = dyn FnMut(f64) -> Result<(), E> + 'a;

/// Wyjście programu z systemu albo pusty napis (brak programu, błąd, przekroczony czas).
pub fn wolaj_z_przerwaniem<E>(
    argv: &[String],
    czas: f64,
    przerwanie: &mut Przerwanie<'_, E>,
    sen: &mut Sen<'_, E>,
) -> Result<String, E> {
    if argv.is_empty() {
        return Ok(String::new());
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let limit = crate::fundament::limit_czasu(czas);
    let wynik = proces::wynik(&mut cmd, limit, false, None, przerwanie, sen)?;
    Ok(match wynik {
        Ok(Some(out)) => proces::tekst(&out.stdout),
        Ok(None) | Err(_) => String::new(),
    })
}

fn lista_argow(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

#[derive(Debug, Clone, Copy)]
struct Czas {
    rok: i32,
    miesiac: u32,
    dzien: u32,
    godzina: u32,
    minuta: u32,
    /// 0 = poniedziałek, jak `time.struct_time.tm_wday` w Pythonie.
    wday: usize,
}

fn dni_cywilne(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = (if y >= 0 { y } else { y - 399 }).div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(miesiac);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(not(any(unix, windows)))]
fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }).div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = y + i64::from(miesiac <= 2);
    (rok as i32, miesiac as u32, dzien as u32)
}

fn dni_w_miesiacu(rok: i32, miesiac: u32) -> u32 {
    match miesiac {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if dni_cywilne(rok + 1, 1, 1) - dni_cywilne(rok, 1, 1) == 366 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(unix)]
fn czas_lokalny(sek: f64) -> Option<Czas> {
    if !sek.is_finite() {
        return None;
    }
    let czas = sek as libc::time_t;
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
    if unsafe { libc::localtime_r(&czas, &mut tm) }.is_null() {
        return None;
    }
    Some(Czas {
        rok: tm.tm_year + 1900,
        miesiac: (tm.tm_mon + 1) as u32,
        dzien: tm.tm_mday as u32,
        godzina: tm.tm_hour as u32,
        minuta: tm.tm_min as u32,
        wday: ((tm.tm_wday + 6) % 7) as usize,
    })
}

#[cfg(windows)]
fn epoch_do_filetime(sek: f64) -> Option<windows_sys::Win32::Foundation::FILETIME> {
    use windows_sys::Win32::Foundation::FILETIME;
    if !sek.is_finite() {
        return None;
    }
    let ticks = (sek.trunc() as i128 + 11_644_473_600i128).checked_mul(10_000_000)?;
    if !(0..=i128::from(u64::MAX)).contains(&ticks) {
        return None;
    }
    let ticks = ticks as u64;
    Some(FILETIME {
        dwLowDateTime: (ticks & 0xffff_ffff) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    })
}

#[cfg(windows)]
fn filetime_do_sek(ft: &windows_sys::Win32::Foundation::FILETIME) -> i64 {
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    ((ticks as i128 - 116_444_736_000i128 * 10_000_000) / 10_000_000) as i64
}

#[cfg(windows)]
fn czas_lokalny(sek: f64) -> Option<Czas> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft = epoch_do_filetime(sek)?;
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na lokalne struktury i uchwyt czasu.
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) } == 0 {
        return None;
    }
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: null oznacza bieżącą strefę czasową; wskaźniki na lokalne struktury.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return None;
    }
    Some(Czas {
        rok: i32::from(local.wYear),
        miesiac: u32::from(local.wMonth),
        dzien: u32::from(local.wDay),
        godzina: u32::from(local.wHour),
        minuta: u32::from(local.wMinute),
        wday: (usize::from(local.wDayOfWeek) + 6) % 7,
    })
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny(sek: f64) -> Option<Czas> {
    if !sek.is_finite() {
        return None;
    }
    let sek = sek.trunc() as i64;
    let dni = sek.div_euclid(86_400);
    let reszta = sek.rem_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    Some(Czas {
        rok,
        miesiac,
        dzien,
        godzina: (reszta / 3600) as u32,
        minuta: ((reszta % 3600) / 60) as u32,
        wday: (dni + 3).rem_euclid(7) as usize,
    })
}

#[cfg(unix)]
fn nazwa_strefy(sek: f64) -> String {
    use std::ffi::CString;
    if !sek.is_finite() {
        return String::new();
    }
    let czas = sek as libc::time_t;
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
    if unsafe { libc::localtime_r(&czas, &mut tm) }.is_null() {
        return String::new();
    }
    let Ok(format) = CString::new("%Z") else {
        return String::new();
    };
    let mut bufor = [0u8; 64];
    // SAFETY: bufor i format są poprawne, strftime pisze do bufora.
    let n = unsafe { libc::strftime(bufor.as_mut_ptr().cast(), bufor.len(), format.as_ptr(), &tm) };
    if n == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&bufor[..n]).into_owned()
    }
}

#[cfg(windows)]
fn nazwa_strefy(_sek: f64) -> String {
    use windows_sys::Win32::System::SystemServices::TIME_ZONE_ID_DAYLIGHT;
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // SAFETY: zerowa struktura strefy czasowej jest poprawna przed wypełnieniem.
    let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: GetTimeZoneInformation wypełnia podaną strukturę.
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let nazwa = if id == TIME_ZONE_ID_DAYLIGHT {
        &tz.DaylightName
    } else {
        &tz.StandardName
    };
    let koniec = nazwa.iter().position(|&c| c == 0).unwrap_or(nazwa.len());
    String::from_utf16_lossy(&nazwa[..koniec])
}

#[cfg(not(any(unix, windows)))]
fn nazwa_strefy(_sek: f64) -> String {
    "UTC".to_owned()
}

#[cfg(unix)]
fn lokalny_epoch(rok: i32, miesiac: u32, dzien: u32, godzina: u32, minuta: u32, sekunda: u32) -> Option<i64> {
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = rok - 1900;
    tm.tm_mon = miesiac as i32 - 1;
    tm.tm_mday = dzien as i32;
    tm.tm_hour = godzina as i32;
    tm.tm_min = minuta as i32;
    tm.tm_sec = sekunda as i32;
    tm.tm_isdst = -1;
    // SAFETY: mktime przyjmuje wskaźnik na lokalną strukturę tm.
    let t = unsafe { libc::mktime(&mut tm) };
    Some(t as i64)
}

#[cfg(windows)]
fn lokalny_epoch(rok: i32, miesiac: u32, dzien: u32, godzina: u32, minuta: u32, sekunda: u32) -> Option<i64> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    let st = SYSTEMTIME {
        wYear: rok as u16,
        wMonth: miesiac as u16,
        wDayOfWeek: 0,
        wDay: dzien as u16,
        wHour: godzina as u16,
        wMinute: minuta as u16,
        wSecond: sekunda as u16,
        wMilliseconds: 0,
    };
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: null oznacza bieżącą strefę czasową; wskaźniki na lokalne struktury.
    if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &st, &mut utc) } == 0 {
        return None;
    }
    // SAFETY: zerowa struktura FILETIME jest poprawna przed wypełnieniem.
    let mut ft: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na lokalne struktury.
    if unsafe { SystemTimeToFileTime(&utc, &mut ft) } == 0 {
        return None;
    }
    Some(filetime_do_sek(&ft))
}

#[cfg(not(any(unix, windows)))]
fn lokalny_epoch(rok: i32, miesiac: u32, dzien: u32, godzina: u32, minuta: u32, sekunda: u32) -> Option<i64> {
    let dni = dni_cywilne(rok, miesiac, dzien);
    Some(dni * 86_400 + i64::from(godzina) * 3600 + i64::from(minuta) * 60 + i64::from(sekunda))
}

fn data_dm(c: &Czas) -> String {
    format!("{:02}.{:02}", c.dzien, c.miesiac)
}

fn godzina_hm(c: &Czas) -> String {
    format!("{:02}:{:02}", c.godzina, c.minuta)
}

fn format_czas_strefa(sek: f64, c: &Czas) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} {}",
        c.rok,
        c.miesiac,
        c.dzien,
        c.godzina,
        c.minuta,
        nazwa_strefy(sek)
    )
}

/// Pora względem dziś: „dziś 14:00”, „jutro 07:50”, dalej dzień tygodnia i data.
pub fn kiedy(ts: f64, teraz: f64) -> String {
    if ts == 0.0 {
        return "nigdy".to_owned();
    }
    let Some(t) = czas_lokalny(ts) else {
        return "nigdy".to_owned();
    };
    let Some(d) = czas_lokalny(teraz) else {
        return "nigdy".to_owned();
    };
    let godz = godzina_hm(&t);
    let dni = dni_cywilne(t.rok, t.miesiac, t.dzien) - dni_cywilne(d.rok, d.miesiac, d.dzien);
    match dni {
        -1 => format!("wczoraj {godz}"),
        0 => format!("dziś {godz}"),
        1 => format!("jutro {godz}"),
        _ => format!("{} {} {godz}", DNI[t.wday], data_dm(&t)),
    }
}

fn parsuj_cyfry(b: &[u8], start: usize, dlugosc: usize) -> Option<u32> {
    let koniec = start.checked_add(dlugosc)?;
    if koniec > b.len() {
        return None;
    }
    let mut n = 0u32;
    for &c in &b[start..koniec] {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u32::from(c - b'0');
    }
    Some(n)
}

fn parsuj_iso(tekst: &str) -> Option<f64> {
    let b = tekst.as_bytes();
    if b.len() < 10 {
        return None;
    }
    let rok = parsuj_cyfry(b, 0, 4)? as i32;
    if b[4] != b'-' || b[7] != b'-' || !(1..=9999).contains(&rok) {
        return None;
    }
    let miesiac = parsuj_cyfry(b, 5, 2)?;
    let dzien = parsuj_cyfry(b, 8, 2)?;
    if !(1..=12).contains(&miesiac) || dzien == 0 || dzien > dni_w_miesiacu(rok, miesiac) {
        return None;
    }
    let mut i = 10;
    let mut godzina = 0u32;
    let mut minuta = 0u32;
    let mut sekunda = 0u32;
    let mut mikrosekundy = 0i64;
    let mut offset: Option<i64> = None;
    if i < b.len() {
        // Python 3.11+ przyjmuje dowolny jeden znak między datą a czasem.
        i += 1;
        if i + 5 > b.len() {
            return None;
        }
        godzina = parsuj_cyfry(b, i, 2)?;
        i += 2;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        minuta = parsuj_cyfry(b, i, 2)?;
        i += 2;
        if b.get(i) == Some(&b':') {
            i += 1;
            sekunda = parsuj_cyfry(b, i, 2)?;
            i += 2;
            if matches!(b.get(i), Some(b'.' | b',')) {
                i += 1;
                let poczatek = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == poczatek {
                    return None;
                }
                let cyfry = &b[poczatek..i];
                let mut wartosc = 0i64;
                for c in cyfry.iter().take(6) {
                    wartosc = wartosc * 10 + i64::from(c - b'0');
                }
                for _ in cyfry.len().min(6)..6 {
                    wartosc *= 10;
                }
                mikrosekundy = wartosc;
            }
        }
        if i < b.len() {
            match b[i] {
                b'Z' | b'z' => {
                    offset = Some(0);
                    i += 1;
                }
                b'+' | b'-' => {
                    let znak = if b[i] == b'-' { -1i64 } else { 1 };
                    i += 1;
                    let h = parsuj_cyfry(b, i, 2)?;
                    i += 2;
                    let mut m = 0u32;
                    let mut s = 0u32;
                    if b.get(i) == Some(&b':') {
                        i += 1;
                        m = parsuj_cyfry(b, i, 2)?;
                        i += 2;
                        if b.get(i) == Some(&b':') {
                            i += 1;
                            s = parsuj_cyfry(b, i, 2)?;
                            i += 2;
                        }
                    } else if i + 2 <= b.len() && b[i].is_ascii_digit() {
                        m = parsuj_cyfry(b, i, 2)?;
                        i += 2;
                    }
                    if h > 23 || m > 59 || s > 59 {
                        return None;
                    }
                    offset = Some(znak * (i64::from(h) * 3600 + i64::from(m) * 60 + i64::from(s)));
                }
                _ => return None,
            }
        }
        if i != b.len() || godzina > 23 || minuta > 59 || sekunda > 59 {
            return None;
        }
    }
    let dni = dni_cywilne(rok, miesiac, dzien);
    let baza = dni * 86_400 + i64::from(godzina) * 3600 + i64::from(minuta) * 60 + i64::from(sekunda);
    let sekundy = match offset {
        Some(offset) => (baza - offset) as f64,
        None => lokalny_epoch(rok, miesiac, dzien, godzina, minuta, sekunda)? as f64,
    };
    Some(sekundy + mikrosekundy as f64 / 1_000_000.0)
}

/// `datetime.fromisoformat(str(napis)).timestamp()`; zły zapis to `0.0` (jak `ValueError` w Pythonie).
pub fn iso_timestamp(tekst: &str) -> f64 {
    parsuj_iso(tekst).unwrap_or(0.0)
}

fn iso_z_wartosci(v: Option<&Value>) -> f64 {
    let tekst = match v {
        Some(v) => tekst_pythona(v),
        None => "None".to_owned(),
    };
    iso_timestamp(&tekst)
}

/// Wartość `klucz` z bloku najwyższego poziomu `sekcja:` w pliku YAML, bez biblioteki (polecenie `jarvo` biegnie
/// na Pythonie instalatora, a PyYAML jest tylko w środowisku Hermesa); brak pliku albo klucza to pusty napis.
pub fn z_yaml(p: &Path, sekcja: &str, klucz: &str) -> Result<String, Blad> {
    let tekst = match przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(blad @ Blad::Utf8 { .. }) => return Err(blad),
        Err(_) => return Ok(String::new()),
    };
    let wzor = format!(r"(?m)^{}:[ \t]*\n((?:[ \t]+.*\n?|[ \t]*\n)*)", regex::escape(sekcja));
    let Ok(blok_re) = Regex::new(&wzor) else {
        return Ok(String::new());
    };
    let Some(blok) = blok_re.captures(&tekst).and_then(|c| c.get(1)) else {
        return Ok(String::new());
    };
    let wzor = format!(r"(?m)^[ \t]+{}:[ \t]*([^#\n]*)", regex::escape(klucz));
    let Ok(klucz_re) = Regex::new(&wzor) else {
        return Ok(String::new());
    };
    let Some(wartosc) = klucz_re.captures(blok.as_str()).and_then(|c| c.get(1)) else {
        return Ok(String::new());
    };
    Ok(system::py_strip(wartosc.as_str())
        .trim_matches(|c| c == '\'' || c == '"')
        .to_owned())
}

fn pobierz<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    mapa.get(klucz).filter(|v| !v.is_null())
}

fn prawdziwe(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn nazwa_stanu(status: &str) -> &str {
    NAZWY_STANOW
        .iter()
        .find(|(k, _)| *k == status)
        .map_or(status, |(_, v)| *v)
}

fn iterowalne(v: &Value) -> Result<Vec<Value>, BladStan> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(tekst) => Ok(tekst.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(BladStan::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn lista_plikow_profili(dane: &Path, reszta: &[&str]) -> Vec<(String, PathBuf)> {
    let katalog = zlacz(dane, "profiles");
    let Ok(wpisy) = fs::read_dir(&katalog) else {
        return Vec::new();
    };
    let mut pliki = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let plik = zlacz_wiele(&wpis.path(), reszta);
        if plik.exists() {
            pliki.push((nazwa, plik));
        }
    }
    pliki.sort_by(|a, b| {
        let ka = system::normcase(std::ffi::OsStr::new(a.0.as_str()));
        let kb = system::normcase(std::ffi::OsStr::new(b.0.as_str()));
        ka.cmp(&kb)
    });
    pliki
}

/// JSON z pliku dowolnej wartości (`json.loads(p.read_text(encoding="utf-8"))`); brak pliku, błąd odczytu,
/// dekodowania albo JSON to `None`.
fn wczytaj_wartosc_json(p: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).ok()?;
    serde_json::from_str(&tekst).ok()
}

fn tekst_z_pliku(p: &str) -> String {
    match fs::read(p) {
        Ok(dane) => przenosne::nowe_linie(&String::from_utf8_lossy(&dane)).into_owned(),
        Err(_) => String::new(),
    }
}

static RE_MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"model name\s*:\s*(.+)").unwrap());
static RE_MEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\w+):\s+(\d+) kB").unwrap());
static RE_QUOTA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([\d.]+)(ms|s)$").unwrap());
static RE_SS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\(\("([^"]+)",pid=(\d+)"#).unwrap());
static RE_SERVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([^/\n]+\.service)").unwrap());

fn cpu_count() -> Option<i64> {
    #[cfg(unix)]
    {
        // SAFETY: sysconf nie przyjmuje wskaźników.
        let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        (n > 0).then_some(n as i64)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
        // SAFETY: GetActiveProcessorCount nie przyjmuje wskaźników.
        let n = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        (n > 0).then_some(i64::from(n))
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::thread::available_parallelism().ok().map(|n| n.get() as i64)
    }
}

fn dysk(p: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        // SAFETY: zerowa struktura statvfs jest poprawna przed wypełnieniem; wskaźnik na napis C.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: statvfs wypełnia strukturę dla poprawnej ścieżki.
        if unsafe { libc::statvfs(c.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        let frsize = u128::from(stat.f_frsize);
        let total = u128::from(stat.f_blocks).saturating_mul(frsize);
        let free = u128::from(stat.f_bavail).saturating_mul(frsize);
        Some((
            u64::try_from(total).unwrap_or(u64::MAX),
            u64::try_from(free).unwrap_or(u64::MAX),
        ))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let sciezka: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free_avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free_total: u64 = 0;
        // SAFETY: wskaźnik na napis zakończony zerem i lokalne zmienne.
        if unsafe { GetDiskFreeSpaceExW(sciezka.as_ptr(), &mut free_avail, &mut total, &mut free_total) } == 0 {
            return None;
        }
        Some((total, free_avail))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        None
    }
}

// SAFETY: `sysinfo` to funkcja libc Linuksa, której crate `libc` nie deklaruje.
#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn sysinfo(info: *mut libc::sysinfo) -> libc::c_int;
}

fn loadavg() -> Option<(f64, f64, f64)> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: zerowa struktura sysinfo jest poprawna przed wypełnieniem przez sysinfo.
        let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
        // SAFETY: sysinfo wypełnia podaną lokalną strukturę.
        if unsafe { sysinfo(&mut info) } != 0 {
            return None;
        }
        let skala = 65536.0;
        Some((
            info.loads[0] as f64 / skala,
            info.loads[1] as f64 / skala,
            info.loads[2] as f64 / skala,
        ))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let mut obciazenia = [0f64; 3];
        // SAFETY: bufor ma miejsce na trzy wartości.
        if unsafe { libc::getloadavg(obciazenia.as_mut_ptr(), 3) } == 3 {
            Some((obciazenia[0], obciazenia[1], obciazenia[2]))
        } else {
            None
        }
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn pole<'a>(pary: Option<&'a [(String, String)]>, klucz: &str) -> &'a str {
    pary.and_then(|p| p.iter().find(|(k, _)| k == klucz).map(|(_, v)| v.as_str()))
        .unwrap_or("")
}

#[derive(Debug, Clone)]
struct WlasciwosciWpis {
    nazwa: String,
    pola: Vec<(String, String)>,
}

fn wlasciwosci<E: BladModulu>(
    wolaj: &mut Wolaj<'_, E>,
    jednostki: &[String],
    pola: &[&str],
) -> Result<Vec<WlasciwosciWpis>, E> {
    if jednostki.is_empty() {
        return Ok(Vec::new());
    }
    let mut arg = vec!["systemctl".to_owned(), "--user".to_owned(), "show".to_owned()];
    for jednostka in jednostki {
        if !jednostka.is_empty() {
            arg.push(jednostka.clone());
        }
    }
    arg.push("-p".to_owned());
    arg.push("Id".to_owned());
    for pole in pola {
        arg.push("-p".to_owned());
        arg.push((*pole).to_owned());
    }
    let out = wolaj(&arg)?;
    let mut wynik: Vec<WlasciwosciWpis> = Vec::new();
    for blok in out.split("\n\n") {
        let mut pary: Vec<(String, String)> = Vec::new();
        for linia in tekst::linie(blok) {
            if let Some((klucz, wartosc)) = linia.split_once('=') {
                if let Some(pozycja) = pary.iter().position(|(k, _)| k == klucz) {
                    pary[pozycja].1 = wartosc.to_owned();
                } else {
                    pary.push((klucz.to_owned(), wartosc.to_owned()));
                }
            }
        }
        if let Some(id) = pary.iter().find(|(k, _)| k == "Id").map(|(_, v)| v.clone())
            && !id.is_empty()
        {
            if let Some(pozycja) = wynik.iter().position(|wpis| wpis.nazwa == id) {
                wynik[pozycja].pola = pary;
            } else {
                wynik.push(WlasciwosciWpis { nazwa: id, pola: pary });
            }
        }
    }
    Ok(wynik)
}

fn znajdz<'a>(lista: &'a [WlasciwosciWpis], klucz: &str) -> Option<&'a [(String, String)]> {
    lista
        .iter()
        .find(|wpis| wpis.nazwa == klucz)
        .map(|wpis| wpis.pola.as_slice())
}

/// Zadania cron Hermesa ze wszystkich profili (`<dane>/profiles/*/cron/jobs.json`).
pub fn rutyny_profili(u: &Uklad, teraz: f64) -> Result<Vec<String>, BladStan> {
    let mut w = Vec::new();
    for (profil, plik) in lista_plikow_profili(&u.dane, &["cron", "jobs.json"]) {
        let dane = wczytaj_wartosc_json(&plik).unwrap_or(Value::Null);
        let jobs = match dane {
            Value::Object(mapa) => mapa.get("jobs").cloned().unwrap_or(Value::Null),
            inne => inne,
        };
        if !prawdziwa(&jobs) {
            continue;
        }
        let jobs = iterowalne(&jobs)?;
        for j in jobs {
            let Value::Object(mapa) = j else {
                continue;
            };
            let sched = pobierz(&mapa, "schedule");
            let harm_val = if prawdziwe(pobierz(&mapa, "schedule_display")) {
                pobierz(&mapa, "schedule_display")
            } else {
                match sched {
                    Some(Value::Object(sm)) => {
                        let expr = sm.get("expr").filter(|v| prawdziwa(v));
                        if expr.is_some() {
                            expr
                        } else {
                            sm.get("display").filter(|v| prawdziwa(v))
                        }
                    }
                    Some(v) if prawdziwa(v) => Some(v),
                    _ => None,
                }
            };
            let harm = harm_val.map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
            let wlaczona = prawdziwe(pobierz(&mapa, "enabled"))
                && !matches!(pobierz(&mapa, "state"), Some(Value::String(s)) if s == "paused");
            let czasy = if wlaczona {
                let ostatnio = kiedy(iso_z_wartosci(pobierz(&mapa, "last_run_at")), teraz);
                let status = match pobierz(&mapa, "last_status") {
                    Some(v) if prawdziwa(v) => format!(" ({})", tekst_pythona(v)),
                    _ => String::new(),
                };
                let nastepnie = kiedy(iso_z_wartosci(pobierz(&mapa, "next_run_at")), teraz);
                format!("włączona · ostatnio {ostatnio}{status} · następnie {nastepnie}")
            } else {
                let od = iso_z_wartosci(pobierz(&mapa, "paused_at"));
                let mut czasy = String::from("wstrzymana");
                if od != 0.0
                    && let Some(c) = czas_lokalny(od)
                {
                    czasy.push_str(&format!(" od {}", data_dm(&c)));
                }
                if let Some(v) = pobierz(&mapa, "paused_reason")
                    && prawdziwa(v)
                {
                    let surowy = tekst_pythona(v);
                    let zbity = system::py_split(&surowy).collect::<Vec<_>>().join(" ");
                    let skrot: String = zbity.chars().take(90).collect();
                    czasy.push_str(&format!(" ({skrot})"));
                }
                czasy.push_str(", sama nie ruszy");
                czasy
            };
            let wybor = match pobierz(&mapa, "name") {
                Some(v) if prawdziwa(v) => Some(v),
                _ => pobierz(&mapa, "id"),
            };
            let nazwa = wybor.map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
            w.push(format!("{profil}: {nazwa} · {harm} · {czasy}"));
        }
    }
    Ok(w)
}

/// Zegary użytkownika z systemd (`~/.config/systemd/user`): opis jednostki, ostatni i następny bieg.
pub fn zegary_systemu<E: BladModulu>(wolaj: &mut Wolaj<'_, E>, teraz: f64) -> Result<Vec<String>, E> {
    let surowa = wolaj(&lista_argow(&[
        "systemctl",
        "--user",
        "list-timers",
        "--all",
        "--no-pager",
        "--output=json",
    ]))?;
    let tekst = if surowa.is_empty() { "[]" } else { surowa.as_str() };
    let lista: Value = match serde_json::from_str(tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let elementy = match &lista {
        Value::Array(_) | Value::Object(_) | Value::String(_) => iterowalne(&lista).map_err(E::z_stanu)?,
        _ => {
            return Err(E::z_rdzenia(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(&lista)),
            )));
        }
    };
    let mut czasy: Vec<(String, Value)> = Vec::new();
    for x in elementy {
        let Value::Object(mapa) = &x else {
            continue;
        };
        let Some(unit) = mapa.get("unit").filter(|v| prawdziwa(v)) else {
            continue;
        };
        let klucz = tekst_pythona(unit);
        if let Some(pozycja) = czasy.iter().position(|(k, _)| k == &klucz) {
            czasy[pozycja].1 = x;
        } else {
            czasy.push((klucz, x));
        }
    }
    if czasy.is_empty() {
        return Ok(Vec::new());
    }
    let aktywuje = |x: &Value| -> String {
        let Value::Object(mapa) = x else {
            return String::new();
        };
        match mapa.get("activates") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        }
    };
    let mut jednostki: Vec<String> = czasy.iter().map(|(n, _)| n.clone()).collect();
    for (_, x) in &czasy {
        jednostki.push(aktywuje(x));
    }
    let opisy = wlasciwosci(wolaj, &jednostki, &["Description", "FragmentPath"])?;
    let dom = system::dom().map_err(E::z_rdzenia)?;
    let wlasne = tekst_sciezki(&zlacz_wiele(&dom, &[".config", "systemd", "user"]));
    let mut w = Vec::new();
    for (nazwa, x) in &czasy {
        let o = znajdz(&opisy, nazwa);
        if !pole(o, "FragmentPath").starts_with(&wlasne) {
            continue;
        }
        let aktywuje = aktywuje(x);
        let robi = pole(znajdz(&opisy, &aktywuje), "Description");
        let opis = pole(o, "Description");
        let opis = if !opis.is_empty() {
            opis
        } else if !aktywuje.is_empty() {
            aktywuje.as_str()
        } else {
            ""
        };
        let uruchamia = if !robi.is_empty() && robi != pole(o, "Description") {
            format!(" · uruchamia: {robi}")
        } else {
            String::new()
        };
        let last = liczba_lub_zero(x, "last").map_err(E::z_rdzenia)?;
        let next = liczba_lub_zero(x, "next").map_err(E::z_rdzenia)?;
        w.push(format!(
            "{nazwa} · {opis}{uruchamia} · ostatnio {} · następnie {}",
            kiedy(last / 1_000_000.0, teraz),
            kiedy(next / 1_000_000.0, teraz)
        ));
    }
    Ok(w)
}

fn liczba_lub_zero(x: &Value, klucz: &str) -> Result<f64, Blad> {
    let Value::Object(mapa) = x else {
        return Ok(0.0);
    };
    match pobierz(mapa, klucz) {
        Some(v) if prawdziwa(v) => match v {
            Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
            Value::Bool(_) => Ok(1.0),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unsupported operand type(s) for /: '{}' and 'float'", typ_pythona(inne)),
            )),
        },
        _ => Ok(0.0),
    }
}

pub fn czesc_rutyny<E: BladModulu>(u: &Uklad, wolaj: &mut Wolaj<'_, E>, teraz: f64) -> Result<Vec<String>, E> {
    let mut w = vec!["rutyny agentów (cron Hermesa, działają z serwisem):".to_owned()];
    for x in rutyny_profili(u, teraz).map_err(E::z_stanu)? {
        w.push(format!("  {x}"));
    }
    let zegary = zegary_systemu(wolaj, teraz)?;
    if !zegary.is_empty() {
        w.push("zegary systemu (systemd --user):".to_owned());
        for x in zegary {
            w.push(format!("  {x}"));
        }
    }
    let cron_txt = wolaj(&lista_argow(&["crontab", "-l"]))?;
    let cron: Vec<&str> = tekst::linie(&cron_txt)
        .into_iter()
        .filter(|x| {
            let s = system::py_strip(x);
            !s.is_empty() && !s.starts_with('#')
        })
        .collect();
    w.push(format!(
        "crontab użytkownika: {}",
        if cron.is_empty() {
            "pusty".to_owned()
        } else {
            cron.join("; ")
        }
    ));
    Ok(w)
}

fn zadania<E: BladModulu>(baza: &Path, przerwanie: &mut Przerwanie<'_, E>) -> Result<Vec<String>, E> {
    if !baza.is_file() {
        return Ok(vec!["lista zadań: brak bazy".to_owned()]);
    }
    let wynik = czytaj_baze(baza, przerwanie, |c| {
        let liczby: Vec<(WartoscSql, i64)> = {
            let mut stmt = c.prepare("select status, count(*) from tasks group by status")?;
            let wiersze = stmt.query_map([], |r| Ok((r.get::<_, WartoscSql>(0)?, r.get::<_, i64>(1)?)))?;
            wiersze.collect::<Result<Vec<_>, _>>()?
        };
        let znaki = vec!["?"; STANY_OTWARTE.len()].join(",");
        let sql = format!(
            "select id, status, assignee, title from tasks where status in ({znaki}) \
             order by case status when 'running' then 0 else 1 end, created_at desc limit ?"
        );
        let mut parametry: Vec<WartoscSql> = STANY_OTWARTE
            .iter()
            .map(|s| WartoscSql::Text((*s).to_owned()))
            .collect();
        parametry.push(WartoscSql::Integer(NAJWYZEJ_ZADAN));
        let mut stmt = c.prepare(&sql)?;
        let wiersze = stmt.query_map(rusqlite::params_from_iter(parametry), |r| {
            Ok((
                r.get::<_, WartoscSql>(0)?,
                r.get::<_, WartoscSql>(1)?,
                r.get::<_, WartoscSql>(2)?,
                r.get::<_, WartoscSql>(3)?,
            ))
        })?;
        let otwarte = wiersze.collect::<Result<Vec<_>, _>>()?;
        let czesci: Vec<String> = liczby
            .iter()
            .filter(|(s, _)| match s {
                WartoscSql::Text(tekst) => STANY_OTWARTE.contains(&tekst.as_str()),
                _ => false,
            })
            .map(|(s, n)| format!("{} {n}", nazwa_stanu(&tekst_sqlita(s))))
            .collect();
        let lista = if czesci.is_empty() {
            "nic otwartego".to_owned()
        } else {
            czesci.join(", ")
        };
        let done = liczby
            .iter()
            .find(|(s, _)| matches!(s, WartoscSql::Text(t) if t == "done"))
            .map(|(_, n)| *n)
            .unwrap_or(0);
        let mut w = vec![format!("lista zadań: {lista}, zakończone {done}")];
        for (i, s, a, t) in otwarte {
            let id = tekst_sqlita(&i);
            let status = tekst_sqlita(&s);
            let agent = if prawdziwa_sqlita(&a) {
                tekst_sqlita(&a)
            } else {
                "bez agenta".to_owned()
            };
            let tytul = if prawdziwa_sqlita(&t) {
                tekst_sqlita(&t)
            } else {
                String::new()
            };
            let tytul = system::py_split(&tytul).collect::<Vec<_>>().join(" ");
            let tytul: String = tytul.chars().take(90).collect();
            w.push(format!("  {id} · {} · {agent} · {tytul}", nazwa_stanu(&status)));
        }
        Ok(w)
    })?;
    Ok(match wynik {
        Ok(w) => w,
        Err(e) => vec![format!("lista zadań: nie udało się odczytać ({e})")],
    })
}

fn tekst_sqlita(v: &WartoscSql) -> String {
    match v {
        WartoscSql::Null => "None".to_owned(),
        WartoscSql::Integer(i) => i.to_string(),
        WartoscSql::Real(f) => repr_float(*f),
        WartoscSql::Text(s) => s.clone(),
        WartoscSql::Blob(b) => format!("b'{}'", String::from_utf8_lossy(b)),
    }
}

fn prawdziwa_sqlita(v: &WartoscSql) -> bool {
    match v {
        WartoscSql::Null => false,
        WartoscSql::Integer(i) => *i != 0,
        WartoscSql::Real(f) => *f != 0.0,
        WartoscSql::Text(s) => !s.is_empty(),
        WartoscSql::Blob(b) => !b.is_empty(),
    }
}

pub fn czesc_flota<E: BladModulu>(u: &Uklad, przerwanie: &mut Przerwanie<'_, E>) -> Result<Vec<String>, E> {
    let mut w = Vec::new();
    let mut modele: Vec<(String, Vec<String>)> = Vec::new();
    for (profil, plik) in lista_plikow_profili(&u.dane, &["config.yaml"]) {
        if profil == "jarvo-lekki" {
            continue;
        }
        let model = z_yaml(&plik, "model", "default").map_err(E::z_rdzenia)?;
        let model = if model.is_empty() { "?".to_owned() } else { model };
        if let Some(pozycja) = modele.iter().position(|(m, _)| m == &model) {
            modele[pozycja].1.push(profil);
        } else {
            modele.push((model, vec![profil]));
        }
    }
    for (model, agenci) in modele {
        w.push(format!("agenci ({}) na {model}: {}", agenci.len(), agenci.join(", ")));
    }
    let sesje = wczytaj_json(&zlacz_wiele(&u.jarvo_dane(), &["konfig", "sesje.json"]));
    if let Value::Object(mapa) = sesje
        && !mapa.is_empty()
    {
        let mut elementy = Vec::new();
        for (k, v) in &mapa {
            let Value::Object(vm) = v else {
                continue;
            };
            let nazwa = match pobierz(vm, "nazwa") {
                Some(n) if prawdziwa(n) => tekst_pythona(n),
                _ => k.clone(),
            };
            let opis = match pobierz(vm, "panel") {
                Some(p) if prawdziwa(p) => {
                    let Value::Object(pm) = p else {
                        return Err(E::z_rdzenia(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(p)),
                        )));
                    };
                    match pobierz(pm, "opis") {
                        Some(o) if prawdziwa(o) => Some(tekst_pythona(o)),
                        _ => None,
                    }
                }
                _ => None,
            };
            elementy.push(format!(
                "{k} = {nazwa}{}",
                opis.map(|o| format!(" ({o})")).unwrap_or_default()
            ));
        }
        w.push(format!(
            "sesje omp (osobne programy, rozmówcy w panelu): {}",
            elementy.join(", ")
        ));
    }
    let max_in = z_yaml(&zlacz(&u.dane, "config.yaml"), "kanban", "max_in_progress").map_err(E::z_rdzenia)?;
    let max_per =
        z_yaml(&zlacz(&u.dane, "config.yaml"), "kanban", "max_in_progress_per_profile").map_err(E::z_rdzenia)?;
    let dzieci = z_yaml(
        &zlacz_wiele(&u.dane, &["profiles", "jarvo", "config.yaml"]),
        "delegation",
        "max_concurrent_children",
    )
    .map_err(E::z_rdzenia)?;
    let mut limity = Vec::new();
    if !max_in.is_empty() {
        limity.push(format!("zadań naraz najwyżej {max_in}"));
    }
    if !max_per.is_empty() {
        limity.push(format!("na jednego agenta {max_per}"));
    }
    if !dzieci.is_empty() {
        limity.push(format!("podagentów Jarva naraz {dzieci}"));
    }
    if !limity.is_empty() {
        w.push(format!("limity: {}", limity.join(", ")));
    }
    w.extend(zadania(&zlacz(&u.dane, "kanban.db"), przerwanie)?);
    Ok(w)
}

pub fn czesc_sprzet<E: BladModulu>(u: &Uklad, wolaj: &mut Wolaj<'_, E>) -> Result<Vec<String>, E> {
    let mut w = Vec::new();
    let model = RE_MODEL
        .captures(&tekst_z_pliku("/proc/cpuinfo"))
        .and_then(|c| c.get(1))
        .map(|m| system::py_strip(m.as_str()).to_owned())
        .unwrap_or_default();
    let nazwa = system::py_strip(&tekst_z_pliku("/sys/class/dmi/id/product_name")).to_owned();
    let cpu = cpu_count();
    let watki = match cpu {
        Some(n) => format!("wątki CPU: {n}"),
        None => "wątki CPU: None".to_owned(),
    };
    let mut czesci = Vec::new();
    if !nazwa.is_empty() {
        czesci.push(nazwa);
    }
    if !model.is_empty() {
        czesci.push(model);
    }
    czesci.push(watki);
    w.push(czesci.join(" · "));
    let mem_tekst = tekst_z_pliku("/proc/meminfo");
    let mut mem: HashMap<String, String> = HashMap::new();
    for caps in RE_MEM.captures_iter(&mem_tekst) {
        if let (Some(k), Some(v)) = (caps.get(1), caps.get(2)) {
            mem.insert(k.as_str().to_owned(), v.as_str().to_owned());
        }
    }
    if let Some(total) = mem.get("MemTotal").filter(|s| !s.is_empty()) {
        let total = total.parse::<u128>().map(|v| v as f64).unwrap_or(0.0);
        let wolne = mem
            .get("MemAvailable")
            .and_then(|s| s.parse::<u128>().ok())
            .map(|v| v as f64)
            .unwrap_or(0.0);
        w.push(format!(
            "RAM {:.0} GB, wolne {:.0} GB",
            total / 1_048_576.0,
            wolne / 1_048_576.0
        ));
    }
    if let Some((total, wolne)) = dysk(&u.dane) {
        w.push(format!(
            "dysk z danymi: wolne {:.0} GB z {:.0} GB",
            wolne as f64 / 1_073_741_824.0,
            total as f64 / 1_073_741_824.0
        ));
    }
    if let Some((l1, l5, l15)) = loadavg() {
        let watki_liczba = cpu.unwrap_or(0);
        let dzielnik = if watki_liczba == 0 { 1 } else { watki_liczba };
        let watki_str = match cpu {
            Some(n) => n.to_string(),
            None => "None".to_owned(),
        };
        w.push(format!(
            "obciążenie (1, 5, 15 min): {l1:.1}, {l5:.1}, {l15:.1} przy {watki_str} wątkach, \
             czyli teraz ok. {:.0}% CPU",
            100.0 * l1 / dzielnik as f64
        ));
    }
    let kwota = wlasciwosci(wolaj, &["jarvo.service".to_owned()], &["CPUQuotaPerSecUSec"])?;
    let kwota_wartosc = pole(znajdz(&kwota, "jarvo.service"), "CPUQuotaPerSecUSec");
    if let Some(caps) = RE_QUOTA.captures(kwota_wartosc) {
        let liczba = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let Ok(wartosc) = liczba.parse::<f64>() else {
            return Err(E::z_rdzenia(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: '{liczba}'"),
            )));
        };
        let jednostka = caps.get(2).map(|m| m.as_str()).unwrap_or("s");
        let proc = wartosc * if jednostka == "s" { 100.0 } else { 0.1 };
        let watki_str = match cpu {
            Some(n) => n.to_string(),
            None => "None".to_owned(),
        };
        w.push(format!(
            "limit CPU serwisu Jarva (systemd CPUQuota): {proc:.0}%, czyli {:.1} z {watki_str} wątków",
            proc / 100.0
        ));
    }
    if let Ok(wpisy) = fs::read_dir("/dev/dri")
        && wpisy
            .flatten()
            .any(|wpis| wpis.file_name().to_string_lossy().starts_with("renderD"))
    {
        w.push("układ graficzny: jest węzeł /dev/dri (kodowanie wideo sprzętowo)".to_owned());
    }
    Ok(w)
}

struct Port {
    lokalny: bool,
    program: String,
    pid: u32,
    usluga: String,
    katalog: String,
}

struct GrupaPortow {
    zasieg: String,
    program: String,
    usluga: String,
    katalog: String,
    numery: Vec<String>,
}

pub fn czesc_porty<E: BladModulu>(wolaj: &mut Wolaj<'_, E>) -> Result<Vec<String>, E> {
    let ss = wolaj(&lista_argow(&["ss", "-ltnpH"]))?;
    let mut porty: BTreeMap<u32, Port> = BTreeMap::new();
    for linia in tekst::linie(&ss) {
        let pola: Vec<&str> = system::py_split(linia).collect();
        if pola.len() < 4 || !pola[3].contains(':') {
            continue;
        }
        let Some((adres, port)) = pola[3].rsplit_once(':') else {
            continue;
        };
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(numer) = port.parse::<u32>() else {
            continue;
        };
        let m = RE_SS.captures(linia);
        let wpis = porty.entry(numer).or_insert_with(|| Port {
            lokalny: true,
            program: String::new(),
            pid: 0,
            usluga: String::new(),
            katalog: String::new(),
        });
        let adres = adres.trim_matches(|c| c == '[' || c == ']');
        wpis.lokalny = wpis.lokalny && matches!(adres, "127.0.0.1" | "::1" | "127.0.0.53" | "127.0.0.54");
        if let Some(c) = m {
            wpis.program = c.get(1).map(|g| g.as_str().to_owned()).unwrap_or_default();
            wpis.pid = c.get(2).and_then(|g| g.as_str().parse::<u32>().ok()).unwrap_or(0);
        }
    }
    for wpis in porty.values_mut() {
        wpis.usluga.clear();
        wpis.katalog.clear();
        if wpis.pid != 0 {
            if let Ok(cg) = fs::read_to_string(format!("/proc/{}/cgroup", wpis.pid)) {
                let cg = przenosne::nowe_linie(&cg);
                if let Some(usluga) = RE_SERVICE.find_iter(&cg).last() {
                    wpis.usluga = usluga.as_str().to_owned();
                }
            }
            if let Ok(katalog) = fs::read_link(format!("/proc/{}/cwd", wpis.pid)) {
                wpis.katalog = katalog.to_string_lossy().into_owned();
            }
        }
    }
    let mut uslugi: Vec<String> = porty
        .values()
        .filter(|x| !x.usluga.is_empty())
        .map(|x| x.usluga.clone())
        .collect();
    uslugi.sort();
    uslugi.dedup();
    let opisy = wlasciwosci(wolaj, &uslugi, &["Description"])?;
    let dom = system::dom().map_err(E::z_rdzenia)?;
    let dom = tekst_sciezki(&dom);
    let mut grupy: Vec<GrupaPortow> = Vec::new();
    for (port, x) in &porty {
        if x.pid == 0 {
            continue;
        }
        let opis = pole(znajdz(&opisy, &x.usluga), "Description");
        let usluga = if x.usluga.is_empty() {
            String::new()
        } else if opis.is_empty() {
            x.usluga.clone()
        } else {
            format!("{} ({opis})", x.usluga)
        };
        let katalog = if x.katalog.is_empty() || x.katalog == "/" {
            String::new()
        } else {
            x.katalog.replace(&dom, "~")
        };
        let zasieg = if x.lokalny { "tylko ten komputer" } else { "w sieci" };
        if let Some(pozycja) = grupy
            .iter()
            .position(|g| g.zasieg == zasieg && g.program == x.program && g.usluga == usluga && g.katalog == katalog)
        {
            grupy[pozycja].numery.push(port.to_string());
        } else {
            grupy.push(GrupaPortow {
                zasieg: zasieg.to_owned(),
                program: x.program.clone(),
                usluga,
                katalog,
                numery: vec![port.to_string()],
            });
        }
    }
    let mut w = Vec::new();
    for grupa in grupy {
        let czesci = [
            grupa.numery.join(", "),
            grupa.zasieg,
            grupa.program,
            grupa.usluga,
            grupa.katalog,
        ];
        w.push(
            czesci
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        );
    }
    if w.is_empty() {
        Ok(vec!["nie udało się odczytać portów (brak `ss`)".to_owned()])
    } else {
        Ok(w)
    }
}

pub fn katalog_polecen(u: &Uklad) -> PathBuf {
    zlacz(&u.jarvo_dane(), "polecenia")
}

fn pierwszy_komentarz(linia: &str) -> Option<String> {
    let bez_przodu = linia.trim_start_matches(system::py_isspace);
    if bez_przodu.starts_with("#!") {
        return None;
    }
    let reszta = if let Some(r) = bez_przodu.strip_prefix('#') {
        r
    } else if let Some(r) = bez_przodu.strip_prefix("\"\"\"") {
        r
    } else {
        bez_przodu.strip_prefix("//")?
    };
    let reszta = reszta.trim_start_matches(system::py_isspace);
    let bez_konca = reszta.trim_end_matches(system::py_isspace);
    if bez_konca.is_empty() {
        return None;
    }
    let bez_triple = if bez_konca.ends_with("\"\"\"") && bez_konca.len() > 3 {
        &bez_konca[..bez_konca.len() - 3]
    } else {
        bez_konca
    };
    let wynik = system::py_strip(bez_triple);
    if wynik.is_empty() { None } else { Some(wynik.to_owned()) }
}

pub fn czesc_polecenia(u: &Uklad) -> Vec<String> {
    let kat = katalog_polecen(u);
    let mut wpisy = Vec::new();
    if kat.is_dir()
        && let Ok(iter) = fs::read_dir(&kat)
    {
        for wpis in iter.flatten() {
            wpisy.push(wpis.path());
        }
    }
    wpisy.sort_by(|a, b| {
        let na = nazwa_path(a);
        let nb = nazwa_path(b);
        let ka = system::normcase(std::ffi::OsStr::new(na.as_str()));
        let kb = system::normcase(std::ffi::OsStr::new(nb.as_str()));
        ka.cmp(&kb)
    });
    let mut w = Vec::new();
    for p in wpisy {
        if !p.is_file() {
            continue;
        }
        let nazwa = nazwa_path(&p);
        if nazwa.starts_with('.') || nazwa.starts_with('_') {
            continue;
        }
        let mut opis = String::new();
        if let Ok(dane) = fs::read(&p) {
            let surowy = String::from_utf8_lossy(&dane);
            let zawartosc = przenosne::nowe_linie(&surowy);
            for linia in tekst::linie(&zawartosc).into_iter().take(8) {
                if let Some(m) = pierwszy_komentarz(linia)
                    && !m.is_empty()
                {
                    opis = m;
                    break;
                }
            }
        }
        w.push(format!(
            "{} · {}",
            tekst_sciezki(&p),
            if opis.is_empty() {
                "bez opisu (pierwszy komentarz pliku)"
            } else {
                opis.as_str()
            }
        ));
    }
    if w.is_empty() {
        vec![format!(
            "brak; skrypt zapisany w {} z opisem w pierwszym komentarzu pojawi się tutaj",
            tekst_sciezki(&kat)
        )]
    } else {
        w
    }
}

pub fn czesc_raporty<E: BladModulu>(
    u: &Uklad,
    teraz: f64,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<Vec<String>, E> {
    let mut w = vec!["raporty rutyn czyta się w panelu: w rozmowie agenta i w zakładce Aktualizacje".to_owned()];
    let baza = zlacz_wiele(&u.jarvo_dane(), &["state", "raporty.db"]);
    if !baza.is_file() {
        w.push("żadnego raportu jeszcze nie ma".to_owned());
        return Ok(w);
    }
    let wynik = czytaj_baze(&baza, przerwanie, |c| {
        let mut stmt = c.prepare("select profil, nazwa, ts, blad from raporty order by ts desc limit ?")?;
        let wiersze = stmt.query_map(params![NAJWYZEJ_RAPORTOW as i64], |r| {
            Ok((
                r.get::<_, WartoscSql>(0)?,
                r.get::<_, WartoscSql>(1)?,
                r.get::<_, WartoscSql>(2)?,
                r.get::<_, WartoscSql>(3)?,
            ))
        })?;
        wiersze.collect::<Result<Vec<_>, _>>()
    })?;
    let wiersze = match wynik {
        Ok(w) => w,
        Err(e) => return Err(E::z_stanu(blad_sqlite(e))),
    };
    for (profil, nazwa, ts, blad) in wiersze {
        let ts = match ts {
            WartoscSql::Integer(i) => i as f64,
            WartoscSql::Real(f) => f,
            _ => 0.0,
        };
        let blad = if prawdziwa_sqlita(&blad) { " · BŁĄD" } else { "" };
        w.push(format!(
            "  {} · {} · {}{blad}",
            kiedy(ts, teraz),
            tekst_sqlita(&profil),
            tekst_sqlita(&nazwa)
        ));
    }
    Ok(w)
}

pub fn czesc_poczekalnia(u: &Uklad, teraz: f64) -> Result<Vec<String>, BladStan> {
    let mut wpisy: Vec<(f64, String)> = Vec::new();
    let profile = zlacz(&u.dane, "profiles");
    if let Ok(iter) = fs::read_dir(&profile) {
        for profil_wpis in iter.flatten() {
            let profil = profil_wpis.file_name().to_string_lossy().into_owned();
            let pending = zlacz(&profil_wpis.path(), "pending");
            let Ok(podsystemy) = fs::read_dir(&pending) else {
                continue;
            };
            for podsystem_wpis in podsystemy.flatten() {
                let podsystem = podsystem_wpis.file_name().to_string_lossy().into_owned();
                let Ok(pliki) = fs::read_dir(podsystem_wpis.path()) else {
                    continue;
                };
                for plik_wpis in pliki.flatten() {
                    let nazwa_pliku = plik_wpis.file_name().to_string_lossy().into_owned();
                    if !nazwa_pliku.ends_with(".json") {
                        continue;
                    }
                    let p = plik_wpis.path();
                    let dane = wczytaj_wartosc_json(&p);
                    let mapa = match dane.filter(prawdziwa) {
                        Some(Value::Object(m)) => m,
                        Some(inne) => {
                            return Err(BladStan::from(Blad::komunikat(
                                Rodzaj::BrakAtrybutu,
                                format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                            )));
                        }
                        None => Map::new(),
                    };
                    let od = match pobierz(&mapa, "created_at") {
                        Some(v) if prawdziwa(v) => float_json(v)?,
                        _ => 0.0,
                    };
                    let subsystem = match pobierz(&mapa, "subsystem") {
                        Some(v) if prawdziwa(v) => tekst_pythona(v),
                        _ => podsystem.clone(),
                    };
                    let stem = Path::new(nazwa_pliku.as_str())
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let id = match pobierz(&mapa, "id") {
                        Some(v) if prawdziwa(v) => tekst_pythona(v),
                        _ => stem,
                    };
                    let summary = match pobierz(&mapa, "summary") {
                        Some(v) if prawdziwa(v) => tekst_pythona(v),
                        _ => String::new(),
                    };
                    let summary = system::py_split(&summary).collect::<Vec<_>>().join(" ");
                    let summary: String = summary.chars().take(90).collect();
                    let czeka = kiedy(od, teraz);
                    wpisy.push((
                        od,
                        format!("{profil} · {subsystem} · {id} · {summary} · czeka od {czeka}"),
                    ));
                }
            }
        }
    }
    if wpisy.is_empty() {
        return Ok(vec![
            "nic nie czeka; zmiana skilla przez skill_manage trafia tu do zgody właściciela".to_owned(),
        ]);
    }
    wpisy.sort_by(|a, b| {
        match b.0.partial_cmp(&a.0) {
            Some(ord) => ord,
            None => std::cmp::Ordering::Equal,
        }
        .then_with(|| b.1.cmp(&a.1))
    });
    let mut w = vec![format!("czeka {}, najnowsze:", wpisy.len())];
    for (_, x) in wpisy.iter().take(NAJWYZEJ_RAPORTOW) {
        w.push(format!("  {x}"));
    }
    w.push("zatwierdza albo odrzuca właściciel (`/skills pending`); do tego czasu zmiana nie jest zapisana".to_owned());
    Ok(w)
}

/// Progi kompilacji skarbca (`wiedza/wiedza.py`): nocna godzina i minuta, spokój i wiek najstarszego szkicu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgiWiedzy {
    pub noc: (i64, i64),
    pub spokoj_s: i64,
    pub najstarszy_s: i64,
}

/// Zależności modułu, których nie przenosimy samodzielnie: `jarvo.cli`, `jarvo.wiedza_cli`, `jarvo.telefon`.
pub trait Zaleznosci<E> {
    type Ot;

    fn serwis_status(&mut self, u: &Uklad, ot: &Self::Ot) -> Result<String, E>;
    fn wiedza_status(&mut self, u: &Uklad, ot: &Self::Ot) -> Result<(i64, String), E>;
    fn wiedza_progi(&mut self, u: &Uklad) -> Result<ProgiWiedzy, E>;
    fn telefony_status(&mut self, u: &Uklad, ot: &Self::Ot) -> Result<String, E>;
}

pub fn czesc_serwis<E, Z: Zaleznosci<E>>(u: &Uklad, ot: &Z::Ot, zaleznosci: &mut Z) -> Result<Vec<String>, E> {
    let opis = zaleznosci.serwis_status(u, ot)?;
    let pomin = [
        "Jarvo:",
        "  Hermes:",
        "  narzędzia:",
        "  autostart:",
        "  porty:",
        "  nakładka:",
    ];
    let mut w = Vec::new();
    for linia in tekst::linie(&opis) {
        if pomin.iter().any(|p| linia.starts_with(*p)) {
            continue;
        }
        w.push(system::py_strip(linia).to_owned());
    }
    Ok(w)
}

pub fn czesc_wiedza<E, Z: Zaleznosci<E>>(u: &Uklad, ot: &Z::Ot, zaleznosci: &mut Z) -> Result<Vec<String>, E> {
    let (kod, wyjscie) = zaleznosci.wiedza_status(u, ot)?;
    let mut w: Vec<String> = tekst::linie(&wyjscie)
        .into_iter()
        .map(|x| system::py_strip(x).to_owned())
        .filter(|x| !x.is_empty())
        .collect();
    if kod != 0 {
        return Ok(w);
    }
    let progi = zaleznosci.wiedza_progi(u)?;
    let noc = format!("{:02}:{:02}", progi.noc.0, progi.noc.1);
    w.push(format!(
        "szkic staje się notatką przy kompilacji: gdy najnowszy szkic ma {} min albo najstarszy {} min, \
         a pełny przebieg nocny jest o {noc}",
        progi.spokoj_s.div_euclid(60),
        progi.najstarszy_s.div_euclid(60)
    ));
    Ok(w)
}

pub fn czesc_telefony<E, Z: Zaleznosci<E>>(u: &Uklad, ot: &Z::Ot, zaleznosci: &mut Z) -> Result<Vec<String>, E> {
    let wyjscie = zaleznosci.telefony_status(u, ot)?;
    let mut w: Vec<String> = tekst::linie(&wyjscie)
        .into_iter()
        .map(|x| system::py_strip(x).to_owned())
        .filter(|x| !x.is_empty())
        .collect();
    w.push("nazwy i stan telefonów na żywo: narzędzia `mcp__phone__list_phones` i `mcp__phone__ping`".to_owned());
    Ok(w)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpisCzesci {
    pub tytul: String,
    pub zrodlo: String,
}

/// Dostęp do części z `CZESCI` (w wiązaniu prawdziwy słownik Pythona z możliwością podmiany w testach).
pub trait Czesci<E> {
    type Funkcja;

    fn pobierz(&mut self, temat: &str) -> Result<(OpisCzesci, Self::Funkcja), E>;
    fn uruchom(&mut self, funkcja: Self::Funkcja) -> Result<Vec<String>, E>;
    fn opis_bledu(&self, blad: &E) -> String;
    /// Czy błąd części złapać i pokazać w raporcie (`except Exception`); `BaseException` (Ctrl+C) idzie dalej.
    fn lapac(&self, blad: &E) -> bool;
}

pub fn raport<E, C: Czesci<E>>(u: &Uklad, tematy: &[String], teraz: f64, czesci: &mut C) -> Result<String, E> {
    let c = czas_lokalny(teraz).unwrap_or(Czas {
        rok: 1970,
        miesiac: 1,
        dzien: 1,
        godzina: 0,
        minuta: 0,
        wday: 3,
    });
    let mut w = vec![format!(
        "Jarvo stan · {} {} · odczyt na żywo w tej chwili, źródło przy każdej części (ścieżki względem {})",
        DNI[c.wday],
        format_czas_strefa(teraz, &c),
        tekst_sciezki(&u.dane)
    )];
    let wybrane: Vec<&str> = if tematy.is_empty() {
        TEMATY.to_vec()
    } else {
        tematy.iter().map(String::as_str).collect()
    };
    for temat in wybrane {
        let (opis, funkcja) = czesci.pobierz(temat)?;
        w.push(format!("\n## {temat}: {} (źródło: {})", opis.tytul, opis.zrodlo));
        match czesci.uruchom(funkcja) {
            Ok(linie) => {
                if linie.is_empty() {
                    w.push("(pusto)".to_owned());
                } else {
                    w.extend(linie);
                }
            }
            Err(blad) => {
                if czesci.lapac(&blad) {
                    w.push(format!("(nie udało się odczytać: {})", czesci.opis_bledu(&blad)));
                } else {
                    return Err(blad);
                }
            }
        }
    }
    Ok(w.join("\n"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tematy {
    pub zle: Vec<String>,
    pub tematy: Vec<String>,
}

pub fn wybierz_tematy(casefold: &[String]) -> Tematy {
    let tematy: Vec<String> = casefold
        .iter()
        .map(|x| {
            INNE_NAZWY
                .iter()
                .find(|(k, _)| *k == x.as_str())
                .map_or_else(|| x.clone(), |(_, v)| (*v).to_owned())
        })
        .collect();
    let zle: Vec<String> = tematy
        .iter()
        .filter(|x| !TEMATY.contains(&x.as_str()))
        .cloned()
        .collect();
    let tematy = if zle.is_empty() {
        let mut out = Vec::new();
        for t in tematy {
            if !out.contains(&t) {
                out.push(t);
            }
        }
        out
    } else {
        Vec::new()
    };
    Tematy { zle, tematy }
}

pub fn komunikat_tematow(zle: &[String]) -> String {
    format!(
        "(tematu {} nie ma; tematy: {}; niżej cały stan)",
        zle.join(", "),
        TEMATY.join(", ")
    )
}

pub fn teraz() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[test]
    fn iso_czasu_i_kiedy() {
        assert_eq!(iso_timestamp("2026-11-24T13:43:00+00:00"), 1_795_527_780.0);
        assert_eq!(iso_timestamp("2026-11-24T15:43:00+02:00"), 1_795_527_780.0);
        assert_eq!(iso_timestamp("2026-11-24T13:43:00Z"), 1_795_527_780.0);
        assert_eq!(iso_timestamp("2026-02-30T00:00:00+00:00"), 0.0);
        assert_eq!(iso_timestamp("nie-data"), 0.0);
        assert_eq!(kiedy(0.0, 1_795_527_780.0), "nigdy");
        let teraz = 1_795_527_780.0;
        assert!(kiedy(teraz, teraz).starts_with("dziś "));
    }

    #[test]
    fn z_yaml_czyta_blok_i_klucz() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("config.yaml");
        fs::write(
            &p,
            "model:\n  provider: commandcode # komentarz\n  default: \"dostawca/model-x\"\nkanban:\n  max_in_progress: 3\n",
        )
        .unwrap();
        assert_eq!(z_yaml(&p, "model", "provider").unwrap(), "commandcode");
        assert_eq!(z_yaml(&p, "model", "default").unwrap(), "dostawca/model-x");
        assert_eq!(z_yaml(&p, "kanban", "max_in_progress").unwrap(), "3");
        assert_eq!(z_yaml(&p, "model", "brak").unwrap(), "");
        assert_eq!(z_yaml(&t.sciezka().join("nie-ma"), "model", "default").unwrap(), "");
        fs::write(&p, b"model:\n  default: \xff\n").unwrap();
        assert!(matches!(z_yaml(&p, "model", "default"), Err(Blad::Utf8 { .. })));
    }

    #[test]
    fn wolaj_limituje_czas_i_przerywa() {
        #[cfg(unix)]
        {
            let mut bez = || Ok::<(), &'static str>(());
            let mut sen = |s: f64| {
                std::thread::sleep(Duration::from_secs_f64(s));
                Ok(())
            };
            let out = wolaj_z_przerwaniem::<&'static str>(
                &lista_argow(&["sh", "-c", "printf 'a\\r\\nb'"]),
                5.0,
                &mut bez,
                &mut sen,
            )
            .unwrap();
            assert_eq!(out, "a\nb");
            let mut przerwij = || Err("przerwano");
            let wynik = wolaj_z_przerwaniem::<&'static str>(
                &lista_argow(&["sh", "-c", "sleep 5"]),
                10.0,
                &mut przerwij,
                &mut sen,
            );
            assert!(matches!(wynik, Err("przerwano")));
            let out =
                wolaj_z_przerwaniem::<&'static str>(&lista_argow(&["sh", "-c", "sleep 5"]), 0.02, &mut bez, &mut sen)
                    .unwrap();
            assert_eq!(out, "");
        }
    }

    #[test]
    fn zadania_i_raporty_bez_bazy() {
        let t = Katalog::nowy();
        let u = Uklad::z_pol([
            t.sciezka().to_path_buf(),
            t.sciezka().join("program"),
            t.sciezka().join("dane"),
            t.sciezka().join("stan"),
            t.sciezka().join("logi"),
            t.sciezka().join("cache"),
            t.sciezka().join("build"),
        ]);
        let mut przerwanie = || Ok::<(), BladStan>(());
        assert_eq!(
            zadania(&zlacz(&u.dane, "kanban.db"), &mut przerwanie).unwrap(),
            vec!["lista zadań: brak bazy".to_owned()]
        );
        let raporty = czesc_raporty(&u, 0.0, &mut przerwanie).unwrap();
        assert!(raporty.iter().any(|x| x.contains("żadnego raportu jeszcze nie ma")));
        let wpisy = czesc_poczekalnia(&u, 0.0).unwrap();
        assert!(wpisy[0].starts_with("nic nie czeka"));
    }

    #[test]
    fn rutyny_oba_formaty_jobs_i_bledy_json() {
        let t = Katalog::nowy();
        let u = Uklad::z_pol([
            t.sciezka().to_path_buf(),
            t.sciezka().join("program"),
            t.sciezka().join("dane"),
            t.sciezka().join("stan"),
            t.sciezka().join("logi"),
            t.sciezka().join("cache"),
            t.sciezka().join("build"),
        ]);
        let alfa = zlacz_wiele(&u.dane, &["profiles", "alfa", "cron"]);
        let beta = zlacz_wiele(&u.dane, &["profiles", "beta", "cron"]);
        fs::create_dir_all(&alfa).unwrap();
        fs::create_dir_all(&beta).unwrap();
        fs::write(
            zlacz(&alfa, "jobs.json"),
            r#"{"jobs":[{"name":"Alfa","enabled":false,"schedule_display":"co dzień"}]}"#,
        )
        .unwrap();
        fs::write(
            zlacz(&beta, "jobs.json"),
            r#"[1,{"id":"Beta","enabled":false,"schedule_display":"co tydzień"}]"#,
        )
        .unwrap();
        let wpisy = rutyny_profili(&u, 0.0).unwrap();
        assert_eq!(
            wpisy,
            vec![
                "alfa: Alfa · co dzień · wstrzymana, sama nie ruszy".to_owned(),
                "beta: Beta · co tydzień · wstrzymana, sama nie ruszy".to_owned(),
            ]
        );
        assert_eq!(nazwa_stanu("review"), "do oceny");

        let pending = zlacz_wiele(&u.dane, &["profiles", "alfa", "pending", "skills"]);
        fs::create_dir_all(&pending).unwrap();
        fs::write(zlacz(&pending, "ab12.json"), "[]").unwrap();
        let wpisy = czesc_poczekalnia(&u, 0.0).unwrap();
        assert!(wpisy[1].contains("alfa · skills · ab12 ·  · czeka od nigdy"));
        fs::write(zlacz(&pending, "ab12.json"), "[1]").unwrap();
        let blad = czesc_poczekalnia(&u, 0.0).unwrap_err();
        assert_eq!(blad.nazwa_typu(), "AttributeError");
        assert_eq!(blad.komunikat(), "'list' object has no attribute 'get'");

        fs::write(zlacz(&alfa, "jobs.json"), "5").unwrap();
        let blad = rutyny_profili(&u, 0.0).unwrap_err();
        assert_eq!(blad.nazwa_typu(), "TypeError");
        assert_eq!(blad.komunikat(), "'int' object is not iterable");
    }

    #[test]
    fn glob_profili_i_pending_uwzglednia_nazwy_z_kropka() {
        let t = Katalog::nowy();
        let u = Uklad::z_pol([
            t.sciezka().to_path_buf(),
            t.sciezka().join("program"),
            t.sciezka().join("dane"),
            t.sciezka().join("stan"),
            t.sciezka().join("logi"),
            t.sciezka().join("cache"),
            t.sciezka().join("build"),
        ]);
        let profil = zlacz_wiele(&u.dane, &["profiles", ".ukryty"]);
        fs::create_dir_all(zlacz(&profil, "cron")).unwrap();
        fs::write(
            zlacz_wiele(&profil, &["cron", "jobs.json"]),
            r#"[{"name":"Ukryta","enabled":false,"schedule_display":"co dzień"}]"#,
        )
        .unwrap();
        fs::write(zlacz(&profil, "config.yaml"), "model:\n  default: ukryty/model\n").unwrap();
        let pending = zlacz_wiele(&profil, &["pending", ".skills"]);
        fs::create_dir_all(&pending).unwrap();
        fs::write(zlacz(&pending, ".zmiana.json"), r#"{"summary":"ukryta zmiana"}"#).unwrap();
        fs::write(zlacz(&pending, "pomijana.txt"), "{}").unwrap();

        assert_eq!(
            rutyny_profili(&u, 0.0).unwrap(),
            vec![".ukryty: Ukryta · co dzień · wstrzymana, sama nie ruszy".to_owned()]
        );
        let mut przerwanie = || Ok::<(), BladStan>(());
        let flota = czesc_flota(&u, &mut przerwanie).unwrap();
        assert!(flota.contains(&"agenci (1) na ukryty/model: .ukryty".to_owned()));
        let czekajace = czesc_poczekalnia(&u, 0.0).unwrap();
        assert!(
            czekajace
                .iter()
                .any(|x| x.contains(".ukryty · .skills · .zmiana · ukryta zmiana · czeka od nigdy"))
        );
        assert!(!czekajace.iter().any(|x| x.contains("pomijana")));
    }

    #[test]
    fn pierwszy_komentarz_i_tematy() {
        assert_eq!(pierwszy_komentarz("#!/bin/sh"), None::<String>);
        assert_eq!(pierwszy_komentarz("#   opis   "), Some("opis".to_owned()));
        assert_eq!(pierwszy_komentarz("// \"\"\"opis\"\"\""), Some("\"\"\"opis".to_owned()));
        let wybor = wybierz_tematy(&[
            "zadania".to_owned(),
            "flota".to_owned(),
            "kopia".to_owned(),
            "zly".to_owned(),
        ]);
        assert_eq!(wybor.zle, vec!["zly".to_owned()]);
        assert!(wybor.tematy.is_empty());
        let wybor = wybierz_tematy(&["zadania".to_owned(), "flota".to_owned(), "kopia".to_owned()]);
        assert_eq!(wybor.tematy, vec!["flota".to_owned(), "rutyny".to_owned()]);
    }

    struct CzesciTest;

    impl Czesci<String> for CzesciTest {
        type Funkcja = &'static str;

        fn pobierz(&mut self, temat: &str) -> Result<(OpisCzesci, &'static str), String> {
            if temat == "brak" {
                return Err("KeyError".to_owned());
            }
            Ok((
                OpisCzesci {
                    tytul: "tytuł".to_owned(),
                    zrodlo: "źródło".to_owned(),
                },
                if temat == "pusty" { "pusty" } else { "blad" },
            ))
        }

        fn uruchom(&mut self, funkcja: &'static str) -> Result<Vec<String>, String> {
            if funkcja == "blad" {
                Err("ZeroDivisionError: division by zero".to_owned())
            } else {
                Ok(Vec::new())
            }
        }

        fn opis_bledu(&self, blad: &String) -> String {
            blad.clone()
        }

        fn lapac(&self, _blad: &String) -> bool {
            true
        }
    }

    #[test]
    fn raport_lapie_blad_jednej_czesci_i_puste() {
        let t = Katalog::nowy();
        let u = Uklad::z_pol([
            t.sciezka().to_path_buf(),
            t.sciezka().join("program"),
            t.sciezka().join("dane"),
            t.sciezka().join("stan"),
            t.sciezka().join("logi"),
            t.sciezka().join("cache"),
            t.sciezka().join("build"),
        ]);
        let r = raport::<String, _>(&u, &["blad".to_owned(), "pusty".to_owned()], 0.0, &mut CzesciTest).unwrap();
        assert!(r.contains("## blad: tytuł (źródło: źródło)"));
        assert!(r.contains("(nie udało się odczytać: ZeroDivisionError: division by zero)"));
        assert!(r.contains("## pusty: tytuł (źródło: źródło)\n(pusto)"));
    }
}
