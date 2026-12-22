//! Wspólne narzędzia Twórcy aplikacji: grzeczne HTTP (uczciwy User-Agent, robots.txt, pauza na host, pamięć
//! odpowiedzi), daty, wynik kontroli i zapis raportów (profiles/jarvo-mobile/scripts/mobile_lib.py).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, FileTimes};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::{sen_z_przerwaniem, sprawdz_przerwanie};

pub const UA: &str = "Mozilla/5.0 (compatible; jarvo-mobile/1.0; +https://jarvo.pl)";
pub const PAUZA_DOMYSLNA: f64 = 0.3;
pub const PAUZY_HOSTOW: [(&str, f64); 3] = [
    ("itunes.apple.com", 4.0),
    ("play.google.com", 1.5),
    ("apps.apple.com", 1.0),
];
pub const LIMITY_ZWALNIAJ: [&str; 1] = ["itunes.apple.com"];
pub const OZNAKI_BLOKADY: [&str; 7] = [
    "_Incapsula_Resource",
    "cf-chl",
    "Dostęp zablokowany",
    "Access Blocked",
    "Request unsuccessful",
    "/sorry/index",
    "unusual traffic",
];
pub const EAS_CLI_DOMYSLNE: &str = "eas-cli@24.7.0";
pub const MIESIACE_PL: [(&str, i64); 13] = [
    ("sty", 1),
    ("lut", 2),
    ("mar", 3),
    ("kwi", 4),
    ("maj", 5),
    ("cze", 6),
    ("lip", 7),
    ("sie", 8),
    ("wrz", 9),
    ("paź", 10),
    ("paz", 10),
    ("lis", 11),
    ("gru", 12),
];
pub const ZNAK: [(&str, &str); 6] = [
    ("ok", "✓"),
    ("blad", "✗"),
    ("ostrz", "⚠"),
    ("brak_danych", "?"),
    ("info", "ℹ"),
    ("nd", "—"),
];
pub const WAGA: [(&str, i64); 6] = [
    ("blad", 0),
    ("ostrz", 1),
    ("brak_danych", 2),
    ("info", 3),
    ("ok", 4),
    ("nd", 5),
];
pub const ZNAKI_CMD: &str = "&|<>^%!\"\r\n";

/// Odpowiedź HTTP z adresem końcowym i listą przekierowań.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Odpowiedz {
    pub kod: i64,
    pub tresc: String,
    pub url: String,
    pub typ: String,
    pub przekierowania: Vec<String>,
}

/// Parametry `pobierz` i `json_z`.
#[derive(Debug, Clone)]
pub struct Opcje {
    pub pamiec_h: f64,
    pub timeout: i64,
    pub max_mb: i64,
    pub naglowki: Vec<(String, String)>,
    pub max_przekierowan: i64,
    pub roboty: bool,
}

impl Default for Opcje {
    fn default() -> Self {
        Self {
            pamiec_h: 6.0,
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty: false,
        }
    }
}

/// Nagłówek obrazu: typ, wymiary, alfa i liczba bajtów pliku.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoObrazu {
    pub typ: Option<String>,
    pub szer: i64,
    pub wys: i64,
    pub alfa: bool,
    pub bajty: usize,
}

/// Data kalendarzowa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

/// Liczniki zapytań HTTP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Licznik {
    pub zapytania: u64,
    pub z_pamieci: u64,
    pub bledy: u64,
}

/// Błąd `bez_wsadu` i `polecenie`: wyjście skryptu albo indeks listy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BladPolecenia {
    Wyjscie(String),
    Indeks(String),
}

static OSTATNIE: LazyLock<Mutex<HashMap<String, f64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ROBOTY: LazyLock<Mutex<HashMap<String, Option<Robots>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static LICZNIK_STAN: LazyLock<Mutex<Licznik>> = LazyLock::new(|| Mutex::new(Licznik::default()));

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn dodaj_licznik(zmiana: impl FnOnce(&mut Licznik)) {
    zmiana(&mut zablokuj(&LICZNIK_STAN));
}

pub fn licznik() -> Licznik {
    *zablokuj(&LICZNIK_STAN)
}

pub fn podsumowanie() -> String {
    let l = licznik();
    format!("zapytań {}, z pamięci {}, błędów {}", l.zapytania, l.z_pamieci, l.bledy)
}

pub fn pauza_s() -> Result<f64, Blad> {
    let tekst = match std::env::var("MOBILE_PAUZA") {
        Ok(v) => v,
        Err(std::env::VarError::NotPresent) => return Ok(PAUZA_DOMYSLNA),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "could not convert string to float"));
        }
    };
    parsuj::<f64>(&tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(&tekst)),
        )
    })
}

pub fn eas_cli() -> String {
    match std::env::var_os("JARVO_EAS_CLI") {
        Some(v) => v.to_string_lossy().into_owned(),
        None => EAS_CLI_DOMYSLNE.to_owned(),
    }
}

pub fn cache_path() -> Result<PathBuf, Blad> {
    if let Some(v) = std::env::var_os("MOBILE_CACHE") {
        return Ok(system::pathlib(&v));
    }
    let dom = system::dom()?;
    Ok(system::pathlib(dom.join(".cache").join("jarvo-mobile").as_os_str()))
}

pub fn dzis() -> Result<Data, Blad> {
    match std::env::var("MOBILE_DZIS") {
        Ok(v) if !v.is_empty() => parsuj_date_iso(&v).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("Invalid isoformat string: {}", system::repr_napisu(&v)),
            )
        }),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(dzis_lokalne()),
        Err(std::env::VarError::NotUnicode(_)) => Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Invalid isoformat string")),
    }
}

fn dzis_lokalne() -> Data {
    #[cfg(unix)]
    {
        let sekundy = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as libc::time_t,
            Err(e) => -(e.duration().as_secs() as libc::time_t),
        };
        // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźnik na lokalne zmienne, localtime_r wypełnia tm dla poprawnego czasu.
        if !unsafe { libc::localtime_r(&sekundy, &mut tm) }.is_null()
            && let Some(d) = Data::nowa(
                tm.tm_year + 1900,
                u32::try_from(tm.tm_mon + 1).unwrap_or(1),
                u32::try_from(tm.tm_mday).unwrap_or(1),
            )
        {
            return d;
        }
        data_z_dni(sekundy.div_euclid(86_400)).unwrap_or(Data {
            rok: 1970,
            miesiac: 1,
            dzien: 1,
        })
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźnik na lokalną strukturę.
        unsafe { GetLocalTime(&mut st) };
        Data::nowa(st.wYear as i32, st.wMonth as u32, st.wDay as u32).unwrap_or(Data {
            rok: 1970,
            miesiac: 1,
            dzien: 1,
        })
    }
}

fn przestepny(rok: i32) -> bool {
    (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0
}

fn dni_w_miesiacu(rok: i32, miesiac: u32) -> u32 {
    match miesiac {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if przestepny(rok) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn dni_od_epoki(rok: i32, miesiac: i64, dzien: i64) -> i64 {
    let y = if miesiac <= 2 {
        i64::from(rok) - 1
    } else {
        i64::from(rok)
    };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (miesiac + if miesiac > 2 { -3 } else { 9 }) + 2) / 5 + dzien - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn data_z_dni(z: i64) -> Option<Data> {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    Data::nowa(i32::try_from(y).ok()?, u32::try_from(m).ok()?, u32::try_from(d).ok()?)
}

fn pierwszy_poniedzialek(rok: i32) -> i64 {
    let jan4 = dni_od_epoki(rok, 1, 4);
    let dzien_tygodnia = (jan4 + 3).rem_euclid(7) + 1;
    jan4 - (dzien_tygodnia - 1)
}

fn data_iso_tygodnia(rok: i32, tydzien: u32, dzien: u32) -> Option<Data> {
    if !(1..=9999).contains(&rok) || tydzien == 0 || tydzien > 53 || !(1..=7).contains(&dzien) {
        return None;
    }
    let poczatek = pierwszy_poniedzialek(rok);
    let nastepny = pierwszy_poniedzialek(rok + 1);
    let tygodni = (nastepny - poczatek) / 7;
    if i64::from(tydzien) > tygodni {
        return None;
    }
    data_z_dni(poczatek + i64::from(tydzien - 1) * 7 + i64::from(dzien - 1))
}

fn parsuj_date_iso(s: &str) -> Option<Data> {
    if !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    let cyfry = |a: &[u8]| a.iter().all(|c| c.is_ascii_digit());
    match b.len() {
        10 if b[4] == b'-' && b[7] == b'-' && cyfry(&b[0..4]) && cyfry(&b[5..7]) && cyfry(&b[8..10]) => {
            let rok = s[0..4].parse::<i32>().ok()?;
            let miesiac = s[5..7].parse::<u32>().ok()?;
            let dzien = s[8..10].parse::<u32>().ok()?;
            Data::nowa(rok, miesiac, dzien)
        }
        8 if cyfry(b) => {
            let rok = s[0..4].parse::<i32>().ok()?;
            let miesiac = s[4..6].parse::<u32>().ok()?;
            let dzien = s[6..8].parse::<u32>().ok()?;
            Data::nowa(rok, miesiac, dzien)
        }
        10 if b[4] == b'-'
            && (b[5] == b'W' || b[5] == b'w')
            && b[8] == b'-'
            && cyfry(&b[0..4])
            && cyfry(&b[6..8])
            && cyfry(&b[9..10]) =>
        {
            let rok = s[0..4].parse::<i32>().ok()?;
            let tydzien = s[6..8].parse::<u32>().ok()?;
            let dzien = s[9..10].parse::<u32>().ok()?;
            data_iso_tygodnia(rok, tydzien, dzien)
        }
        8 if (b[4] == b'W' || b[4] == b'w') && cyfry(&b[0..4]) && cyfry(&b[5..7]) && cyfry(&b[7..8]) => {
            let rok = s[0..4].parse::<i32>().ok()?;
            let tydzien = s[5..7].parse::<u32>().ok()?;
            let dzien = s[7..8].parse::<u32>().ok()?;
            data_iso_tygodnia(rok, tydzien, dzien)
        }
        _ => None,
    }
}

impl Data {
    pub fn nowa(rok: i32, miesiac: u32, dzien: u32) -> Option<Self> {
        if !(1..=9999).contains(&rok) || !(1..=12).contains(&miesiac) {
            return None;
        }
        if dzien == 0 || dzien > dni_w_miesiacu(rok, miesiac) {
            return None;
        }
        Some(Self { rok, miesiac, dzien })
    }

    pub fn dni_od_epoki(self) -> i64 {
        dni_od_epoki(self.rok, i64::from(self.miesiac), i64::from(self.dzien))
    }
}

static DATA_PL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\d{1,2})\s+([a-ząćęłńóśźż]{3,})\.?\s+(20\d\d)").unwrap());

pub fn data_pl(tekst: &str) -> Option<Data> {
    let m = DATA_PL_RE.captures(tekst)?;
    let dzien = parsuj::<u32>(m.get(1)?.as_str())?;
    let nazwa = m.get(2)?.as_str().to_lowercase();
    let klucz: String = nazwa.chars().take(3).collect();
    let miesiac = MIESIACE_PL
        .iter()
        .find(|(k, _)| *k == klucz)
        .and_then(|(_, v)| u32::try_from(*v).ok())?;
    let rok = parsuj::<i32>(m.get(3)?.as_str())?;
    Data::nowa(rok, miesiac, dzien)
}

pub fn data_iso(tekst: &str) -> Option<Data> {
    let s: String = tekst.chars().take(10).collect();
    parsuj_date_iso(&s)
}

pub fn dni_temu(d: Data, dzis: Data) -> i64 {
    dzis.dni_od_epoki() - d.dni_od_epoki()
}

pub fn md_komorka(tekst: &str) -> String {
    let s = tekst.replace('|', "\\|").replace('\n', " ");
    system::py_strip(&s).to_owned()
}

pub fn program(nazwa: &str) -> String {
    match przenosne::program(OsStr::new(nazwa), None) {
        Some(p) => p.to_string_lossy().into_owned(),
        None => nazwa.to_owned(),
    }
}

pub fn bez_wsadu(argv: &[String], os_name: &str) -> Result<(), BladPolecenia> {
    if os_name == "nt"
        && let Some(pierwszy) = argv.first()
    {
        let pierwszy = pierwszy.to_lowercase();
        if (pierwszy.ends_with(".cmd") || pierwszy.ends_with(".bat"))
            && let Some(zle) = argv[1..].iter().find(|a| a.chars().any(|c| ZNAKI_CMD.contains(c)))
        {
            let nazwa = nazwa_path(Path::new(&argv[0]));
            let skrot: String = zle.chars().take(60).collect();
            let tekst = format!(
                "✗ {nazwa} to plik wsadowy cmd.exe, a argument {} ma znaki, które cmd.exe wykonałby jako polecenie (& | < > ^ % ! \"). Podaj go bez nich (np. w pliku).",
                system::repr_napisu(&skrot)
            );
            return Err(BladPolecenia::Wyjscie(tekst));
        }
    }
    Ok(())
}

pub fn polecenie(argv: &[String], os_name: &str) -> Result<Vec<String>, BladPolecenia> {
    let Some((pierwszy, reszta)) = argv.split_first() else {
        return Err(BladPolecenia::Indeks("list index out of range".to_owned()));
    };
    let mut wynik = Vec::with_capacity(argv.len());
    wynik.push(program(pierwszy));
    wynik.extend(reszta.iter().cloned());
    bez_wsadu(&wynik, os_name)?;
    Ok(wynik)
}

pub fn czytaj_json(p: &Path) -> Value {
    let Ok(tekst) = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10) else {
        return Value::Object(Map::new());
    };
    jarvo_fundament::json::loads(&tekst).unwrap_or_else(|_| Value::Object(Map::new()))
}

fn zapisz_tekst_na_miejscu(cel: &Path, tekst: &str) -> Result<(), Blad> {
    let rodzic = rodzic_pathlib(cel);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    let mut plik = fs::File::create(cel).map_err(|e| Blad::systemu(e, cel))?;
    plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, cel))?;
    Ok(())
}

pub fn zapisz(sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    zapisz_tekst_na_miejscu(&p, tresc)?;
    Ok(p)
}

fn wycinek(dane: &[u8], poczatek: usize, koniec: usize) -> &[u8] {
    let poczatek = poczatek.min(dane.len());
    let koniec = koniec.min(dane.len()).max(poczatek);
    &dane[poczatek..koniec]
}

fn be_u64(bajty: &[u8]) -> u64 {
    bajty.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
}

pub fn obraz(sciezka: &Path) -> Result<InfoObrazu, Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    let dane = przenosne::czytaj(&p, 10)?;
    let mut info = InfoObrazu {
        typ: None,
        szer: 0,
        wys: 0,
        alfa: false,
        bajty: dane.len(),
    };
    if dane.starts_with(b"\x89PNG\r\n\x1a\n") {
        info.typ = Some("png".to_owned());
        info.szer = i64::try_from(be_u64(wycinek(&dane, 16, 20))).unwrap_or(0);
        info.wys = i64::try_from(be_u64(wycinek(&dane, 20, 24))).unwrap_or(0);
        let kolor = *dane
            .get(25)
            .ok_or_else(|| Blad::komunikat(Rodzaj::Indeks, "index out of range"))?;
        let mut alfa = kolor == 4 || kolor == 6;
        let mut i = 8usize;
        while i.saturating_add(8) <= dane.len() && !alfa {
            let n = usize::try_from(be_u64(wycinek(&dane, i, i + 4))).unwrap_or(usize::MAX);
            let nazwa = wycinek(&dane, i + 4, i + 8);
            if nazwa == b"tRNS" {
                alfa = true;
            }
            if nazwa == b"IDAT" || nazwa == b"IEND" {
                break;
            }
            i = i.saturating_add(12).saturating_add(n);
        }
        info.alfa = alfa;
    } else if dane.starts_with(b"\xff\xd8") {
        info.typ = Some("jpeg".to_owned());
        let mut i = 2usize;
        while i.saturating_add(9) < dane.len() {
            if dane[i] != 0xFF {
                i += 1;
                continue;
            }
            let znacznik = dane[i + 1];
            let n = usize::try_from(be_u64(wycinek(&dane, i + 2, i + 4))).unwrap_or(usize::MAX);
            if matches!(
                znacznik,
                0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
            ) {
                info.wys = i64::try_from(be_u64(wycinek(&dane, i + 5, i + 7))).unwrap_or(0);
                info.szer = i64::try_from(be_u64(wycinek(&dane, i + 7, i + 9))).unwrap_or(0);
                break;
            }
            i = i.saturating_add(2).saturating_add(n);
        }
    }
    Ok(info)
}

pub fn status_znany(status: &str) -> bool {
    ZNAK.iter().any(|(k, _)| *k == status)
}

#[derive(Debug, Clone, Default)]
struct WpisRobots {
    agenci: Vec<String>,
    reguly: Vec<(String, bool)>,
}

impl WpisRobots {
    fn applies_to(&self, useragent: &str) -> bool {
        let token = useragent.split('/').next().unwrap_or("").to_lowercase();
        for agent in &self.agenci {
            if agent == "*" {
                return true;
            }
            if token.contains(&agent.to_lowercase()) {
                return true;
            }
        }
        false
    }

    fn allowance(&self, sciezka: &str) -> bool {
        for (wzor, zgoda) in &self.reguly {
            if wzor == "*" || sciezka.starts_with(wzor) {
                return *zgoda;
            }
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
struct Robots {
    wpisy: Vec<WpisRobots>,
    domyslny: Option<WpisRobots>,
}

impl Robots {
    fn parsuj(linie: &[&str]) -> Self {
        let mut wynik = Robots::default();
        let mut stan = 0u8;
        let mut wpis = WpisRobots::default();
        fn dodaj(wynik: &mut Robots, wpis: WpisRobots) {
            if wpis.agenci.iter().any(|a| a == "*") {
                if wynik.domyslny.is_none() {
                    wynik.domyslny = Some(wpis);
                }
            } else {
                wynik.wpisy.push(wpis);
            }
        }
        for linia in linie {
            if linia.is_empty() {
                if stan == 1 {
                    wpis = WpisRobots::default();
                    stan = 0;
                } else if stan == 2 {
                    dodaj(&mut wynik, std::mem::take(&mut wpis));
                    stan = 0;
                }
            }
            let linia = match linia.find('#') {
                Some(i) => &linia[..i],
                None => linia,
            };
            let linia = system::py_strip(linia);
            if linia.is_empty() {
                continue;
            }
            if let Some((klucz, wartosc)) = linia.split_once(':') {
                let klucz = system::py_strip(klucz).to_lowercase();
                let wartosc = system::py_strip(wartosc);
                match klucz.as_str() {
                    "user-agent" => {
                        if stan == 2 {
                            dodaj(&mut wynik, std::mem::take(&mut wpis));
                        }
                        wpis.agenci.push(wartosc.to_owned());
                        stan = 1;
                    }
                    "disallow" | "allow" => {
                        if stan != 0 {
                            let mut zgoda = klucz == "allow";
                            if wartosc.is_empty() && !zgoda {
                                zgoda = true;
                            }
                            wpis.reguly.push((normalizuj_sciezke(wartosc), zgoda));
                            stan = 2;
                        }
                    }
                    "crawl-delay" | "request-rate" => {
                        if stan != 0 {
                            stan = 2;
                        }
                    }
                    "sitemap" => {}
                    _ => {}
                }
            }
        }
        if stan == 2 {
            dodaj(&mut wynik, wpis);
        }
        wynik
    }

    fn can_fetch(&self, useragent: &str, url: &str) -> bool {
        let p = podziel_url(url);
        let mut sciezka = p.path;
        if let Some(q) = p.query
            && !q.is_empty()
        {
            sciezka.push('?');
            sciezka.push_str(&q);
        }
        if let Some(f) = p.fragment
            && !f.is_empty()
        {
            sciezka.push('#');
            sciezka.push_str(&f);
        }
        if sciezka.is_empty() {
            sciezka.push('/');
        }
        let sciezka = normalizuj_sciezke(&sciezka);
        for wpis in &self.wpisy {
            if wpis.applies_to(useragent) {
                return wpis.allowance(&sciezka);
            }
        }
        if let Some(w) = &self.domyslny {
            return w.allowance(&sciezka);
        }
        true
    }
}

fn cyfra_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn normalizuj_kawalek(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut zdekodowane = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == b'%'
            && i + 2 < bajty.len()
            && let (Some(a), Some(b)) = (cyfra_hex(bajty[i + 1]), cyfra_hex(bajty[i + 2]))
        {
            zdekodowane.push(a * 16 + b);
            i += 3;
            continue;
        }
        zdekodowane.push(bajty[i]);
        i += 1;
    }
    let mut wynik = String::new();
    for b in zdekodowane {
        let bezpieczny = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/');
        if bezpieczny {
            wynik.push(char::from(b));
        } else {
            let _ = write!(wynik, "%{b:02X}");
        }
    }
    wynik
}

fn normalizuj_sciezke(calosc: &str) -> String {
    let (sciezka, zapytanie) = match calosc.split_once('?') {
        Some((s, q)) => (s, Some(q)),
        None => (calosc, None),
    };
    let mut wynik = normalizuj_kawalek(sciezka);
    if let Some(q) = zapytanie {
        wynik.push('?');
        let mut biezacy = String::new();
        for c in q.chars() {
            if c == '=' || c == '&' {
                if !biezacy.is_empty() {
                    wynik.push_str(&normalizuj_kawalek(&std::mem::take(&mut biezacy)));
                }
                wynik.push(c);
            } else {
                biezacy.push(c);
            }
        }
        if !biezacy.is_empty() {
            wynik.push_str(&normalizuj_kawalek(&biezacy));
        }
    }
    wynik
}

#[derive(Debug, Default)]
struct CzesciUrl {
    scheme: String,
    netloc: String,
    hostname: String,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn hostname_z_netloc(netloc: &str) -> String {
    let hostport = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    if let Some(reszta) = hostport.strip_prefix('[')
        && let Some(koniec) = reszta.find(']')
    {
        return reszta[..koniec].to_lowercase();
    }
    let host = match hostport.rsplit_once(':') {
        Some((h, _)) => h,
        None => hostport,
    };
    host.to_lowercase()
}

fn podziel_url(url: &str) -> CzesciUrl {
    let mut reszta = url;
    let mut scheme = String::new();
    let koniec_schematu = reszta.find(':').and_then(|i| {
        if i == 0 {
            return None;
        }
        let kandydat = &reszta[..i];
        let poprawny = kandydat.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && kandydat
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        poprawny.then_some(i)
    });
    if let Some(i) = koniec_schematu {
        scheme = reszta[..i].to_ascii_lowercase();
        reszta = &reszta[i + 1..];
    }
    let mut netloc = String::new();
    if reszta.starts_with("//") {
        let po = &reszta[2..];
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
        reszta = &po[koniec..];
    }
    let mut fragment = None;
    if let Some(i) = reszta.find('#') {
        fragment = Some(reszta[i + 1..].to_owned());
        reszta = &reszta[..i];
    }
    let mut query = None;
    if let Some(i) = reszta.find('?') {
        query = Some(reszta[i + 1..].to_owned());
        reszta = &reszta[..i];
    }
    let path = reszta.to_owned();
    let hostname = hostname_z_netloc(&netloc);
    CzesciUrl {
        scheme,
        netloc,
        hostname,
        path,
        query,
        fragment,
    }
}

pub fn domena(url: &str) -> String {
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let h = podziel_url(&url).hostname.to_lowercase();
    if let Some(bez) = h.strip_prefix("www.") {
        bez.to_owned()
    } else {
        h
    }
}

pub fn strona_glowna(url: &str) -> String {
    let url = system::py_strip(url);
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let p = podziel_url(&url);
    format!("{}://{}/", p.scheme, p.netloc)
}

fn urljoin(base: &str, loc: &str) -> String {
    if let Ok(b) = url::Url::parse(base)
        && let Ok(u) = b.join(loc)
    {
        return u.to_string();
    }
    if loc.contains("://") {
        loc.to_owned()
    } else {
        base.to_owned()
    }
}

fn czas_unix_f64() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn czas_systemowy_f64(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn czas_z_f64(sekundy: f64) -> SystemTime {
    if !sekundy.is_finite() {
        return UNIX_EPOCH;
    }
    if sekundy >= 0.0 {
        let d = Duration::try_from_secs_f64(sekundy).unwrap_or(Duration::MAX);
        UNIX_EPOCH.checked_add(d).unwrap_or(UNIX_EPOCH)
    } else {
        let d = Duration::try_from_secs_f64(-sekundy).unwrap_or(Duration::MAX);
        UNIX_EPOCH.checked_sub(d).unwrap_or(UNIX_EPOCH)
    }
}

fn klucz(url: &str, cache: &Path) -> PathBuf {
    let h = sha256_hex(url.as_bytes());
    let skrot = &h[..32];
    cache.join("http").join(&skrot[..2]).join(format!("{skrot}.json"))
}

fn naglowek<'a>(naglowki: &'a [(String, String)], nazwa: &str) -> Option<&'a str> {
    naglowki
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(nazwa))
        .map(|(_, v)| v.as_str())
}

type Naglowki = Vec<(String, String)>;
type OdpowiedzJedna = (i64, Vec<u8>, Naglowki, Option<String>);
type OdpowiedzOstatnia = (i64, Vec<u8>, Naglowki);

fn naglowki_odp(odp: &ureq::Response) -> Naglowki {
    let mut wynik = Vec::new();
    for nazwa in odp.headers_names() {
        if let Some(wartosc) = odp.header(nazwa.as_str()) {
            wynik.push((nazwa, wartosc.to_owned()));
        }
    }
    wynik
}

fn blad_polaczenia(url: &str, powod: impl std::fmt::Display) -> Blad {
    dodaj_licznik(|l| l.bledy += 1);
    Blad::komunikat(Rodzaj::Polaczenie, format!("{url}: {powod}"))
}

fn limit_odp(max_mb: i64) -> u64 {
    let limit = i128::from(max_mb) * 1_000_000 + 1;
    if limit < 0 {
        u64::MAX
    } else {
        u64::try_from(limit).unwrap_or(u64::MAX)
    }
}

fn czytaj_odp(odp: ureq::Response, limit: u64) -> io::Result<Vec<u8>> {
    let mut bufor = Vec::new();
    let mut czytnik = odp.into_reader().take(limit);
    czytnik.read_to_end(&mut bufor)?;
    Ok(bufor)
}

fn czekaj(host: &str, cache: &Path, pauza_s: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    let ograniczony = PAUZY_HOSTOW.iter().any(|(h, _)| *h == host);
    let pauza = PAUZY_HOSTOW
        .iter()
        .find(|(h, _)| *h == host)
        .map_or(pauza_s, |(_, p)| *p);
    let znacznik = ograniczony.then(|| cache.join("ostatnie").join(host));
    let teraz = czas_unix_f64();
    let start = {
        let mut mapa = zablokuj(&OSTATNIE);
        let mut poprzednie = mapa.get(host).copied().unwrap_or(0.0);
        if let Some(z) = &znacznik
            && z.is_file()
            && let Ok(meta) = fs::metadata(z)
            && let Ok(mtime) = meta.modified()
        {
            let m = czas_systemowy_f64(mtime);
            if m > poprzednie {
                poprzednie = m;
            }
        }
        let start = teraz.max(poprzednie + pauza);
        mapa.insert(host.to_owned(), start);
        if let Some(z) = &znacznik {
            if let Some(rodzic) = z.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
            }
            let plik = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(z)
                .map_err(|e| Blad::systemu(e, z))?;
            let czas = czas_z_f64(start);
            plik.set_times(FileTimes::new().set_accessed(czas).set_modified(czas))
                .map_err(|e| Blad::systemu(e, z))?;
        }
        start
    };
    if start > teraz {
        sen_z_przerwaniem(start - teraz, przerwanie)?;
    }
    Ok(())
}

fn jeden(
    url: &str,
    opcje: &Opcje,
    cache: &Path,
    pauza_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<OdpowiedzJedna, Blad> {
    czekaj(&podziel_url(url).netloc, cache, pauza_s, przerwanie)?;
    let mut naglowki = vec![
        ("User-Agent".to_owned(), UA.to_owned()),
        (
            "Accept".to_owned(),
            "application/json, text/html;q=0.9, */*;q=0.5".to_owned(),
        ),
        ("Accept-Language".to_owned(), "pl-PL,pl;q=0.9,en;q=0.5".to_owned()),
    ];
    for (k, v) in &opcje.naglowki {
        if let Some(slot) = naglowki.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(k)) {
            slot.1 = v.clone();
        } else {
            naglowki.push((k.clone(), v.clone()));
        }
    }
    let timeout = if opcje.timeout > 0 {
        Duration::from_secs(u64::try_from(opcje.timeout).unwrap_or(u64::MAX))
    } else {
        Duration::ZERO
    };
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .redirects(0)
        .build();
    dodaj_licznik(|l| l.zapytania += 1);
    let mut req = agent.get(url);
    for (k, v) in &naglowki {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(odp) => {
            let kod = i64::from(odp.status());
            let h = naglowki_odp(&odp);
            if (200..300).contains(&kod) {
                let surowe = czytaj_odp(odp, limit_odp(opcje.max_mb)).map_err(|e| blad_polaczenia(url, e))?;
                Ok((kod, surowe, h, None))
            } else {
                let loc = if matches!(kod, 301 | 302 | 303 | 307 | 308) {
                    naglowek(&h, "location").map(str::to_owned)
                } else {
                    None
                };
                let surowe = czytaj_odp(odp, 200_000).map_err(|e| blad_polaczenia(url, e))?;
                Ok((kod, surowe, h, loc))
            }
        }
        Err(ureq::Error::Status(kod, odp)) => {
            let kod = i64::from(kod);
            let h = naglowki_odp(&odp);
            let loc = if matches!(kod, 301 | 302 | 303 | 307 | 308) {
                naglowek(&h, "location").map(str::to_owned)
            } else {
                None
            };
            let surowe = czytaj_odp(odp, 200_000).map_err(|e| blad_polaczenia(url, e))?;
            Ok((kod, surowe, h, loc))
        }
        Err(e) => Err(blad_polaczenia(url, e)),
    }
}

fn odp_do_json(o: &Odpowiedz) -> Value {
    let mut m = Map::new();
    m.insert("kod".to_owned(), Value::Number(o.kod.into()));
    m.insert("tresc".to_owned(), Value::String(o.tresc.clone()));
    m.insert("url".to_owned(), Value::String(o.url.clone()));
    m.insert("typ".to_owned(), Value::String(o.typ.clone()));
    m.insert(
        "przekierowania".to_owned(),
        Value::Array(o.przekierowania.iter().cloned().map(Value::String).collect()),
    );
    Value::Object(m)
}

fn blad_json(tekst: &str, e: serde_json::Error) -> Blad {
    let pelny = e.to_string();
    let koncowka = format!(" at line {} column {}", e.line(), e.column());
    let komunikat = pelny.strip_suffix(&koncowka).unwrap_or(&pelny).to_owned();
    let mut pozycja = 0usize;
    let mut wiersz = 1usize;
    let mut kolumna = 1usize;
    for (i, c) in tekst.chars().enumerate() {
        if wiersz == e.line() && kolumna == e.column() {
            pozycja = i;
            break;
        }
        if c == '\n' {
            wiersz += 1;
            kolumna = 1;
        } else {
            kolumna += 1;
        }
    }
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn odp_z_json(tekst: &str) -> Result<Odpowiedz, Blad> {
    let v: Value = jarvo_fundament::json::loads(tekst).map_err(|e| blad_json(tekst, e))?;
    let obj = v
        .as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "Odpowiedz: dane to nie słownik"))?;
    let kod = obj
        .get("kod")
        .and_then(Value::as_i64)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "Odpowiedz: brak liczby kod"))?;
    let tekst_pola = |klucz: &str| -> Result<String, Blad> {
        obj.get(klucz)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("Odpowiedz: brak napisu {klucz}")))
    };
    let tresc = tekst_pola("tresc")?;
    let url = tekst_pola("url")?;
    let typ = match obj.get("typ") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "Odpowiedz: typ to nie napis")),
    };
    let przekierowania = match obj.get("przekierowania") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "Odpowiedz: przekierowania to nie lista napisów"))
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "Odpowiedz: przekierowania to nie lista",
            ));
        }
    };
    Ok(Odpowiedz {
        kod,
        tresc,
        url,
        typ,
        przekierowania,
    })
}

const ISO_8859_2: [u16; 128] = [
    0x0080, 0x0081, 0x0082, 0x0083, 0x0084, 0x0085, 0x0086, 0x0087, 0x0088, 0x0089, 0x008A, 0x008B, 0x008C, 0x008D,
    0x008E, 0x008F, 0x0090, 0x0091, 0x0092, 0x0093, 0x0094, 0x0095, 0x0096, 0x0097, 0x0098, 0x0099, 0x009A, 0x009B,
    0x009C, 0x009D, 0x009E, 0x009F, 0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7, 0x00A8, 0x0160,
    0x015E, 0x0164, 0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E, 0x015B, 0x02C7,
    0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

const WIN_1250: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0xFFFD, 0x201E, 0x2026, 0x2020, 0x2021, 0xFFFD, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164,
    0x017D, 0x0179, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x0161, 0x203A,
    0x015B, 0x0165, 0x017E, 0x017A, 0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B, 0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

const WIN_1252: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD,
    0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0xFFFD, 0x017E, 0x0178, 0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x00AA, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5,
    0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF, 0x00D0, 0x00D1, 0x00D2, 0x00D3,
    0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1,
    0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7, 0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF,
    0x00F0, 0x00F1, 0x00F2, 0x00F3, 0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD,
    0x00FE, 0x00FF,
];

fn dekoduj_tabele(bajty: &[u8], tabela: &[u16; 128]) -> String {
    bajty
        .iter()
        .map(|&b| {
            if b < 128 {
                char::from(b)
            } else {
                char::from_u32(u32::from(tabela[usize::from(b - 128)])).unwrap_or('\u{FFFD}')
            }
        })
        .collect()
}

fn normalizuj_kodowanie(nazwa: &str) -> String {
    let mut wynik = String::with_capacity(nazwa.len());
    let mut przerwa = false;
    for c in nazwa.chars() {
        if c.is_alphanumeric() || c == '.' {
            if przerwa && !wynik.is_empty() {
                wynik.push('_');
            }
            przerwa = false;
            wynik.push(c.to_ascii_lowercase());
        } else {
            przerwa = true;
        }
    }
    wynik
}

fn dekoduj(bajty: &[u8], nazwa: Option<&str>) -> Result<String, Blad> {
    let oryginal = nazwa.unwrap_or("utf-8");
    let kodowanie = normalizuj_kodowanie(oryginal);
    match kodowanie.as_str() {
        "utf_8" | "utf8" | "u8" | "utf" | "cp65001" | "utf8_ucs2" | "utf8_ucs4" => {
            Ok(String::from_utf8_lossy(bajty).into_owned())
        }
        "utf_8_sig" => {
            let bajty = bajty.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bajty);
            Ok(String::from_utf8_lossy(bajty).into_owned())
        }
        "ascii" | "us_ascii" | "ansi_x3.4_1968" | "ansi_x3.4_1986" | "ansi_x3_4_1968" | "646" | "cp367" | "csascii"
        | "ibm367" | "iso646_us" | "iso_646.irv_1991" | "iso_ir_6" | "us" => Ok(bajty
            .iter()
            .map(|&b| if b < 128 { char::from(b) } else { '\u{FFFD}' })
            .collect()),
        "latin_1" | "latin1" | "latin" | "l1" | "iso8859_1" | "iso_8859_1" | "iso_8859_1_1987" | "iso_ir_100"
        | "cp819" | "ibm819" | "csisolatin1" | "8859" | "iso8859" => Ok(bajty.iter().map(|&b| char::from(b)).collect()),
        "iso8859_2" | "iso_8859_2" | "iso_8859_2_1987" | "iso_ir_101" | "csisolatin2" | "l2" | "latin2" => {
            Ok(dekoduj_tabele(bajty, &ISO_8859_2))
        }
        "windows_1250" | "cp1250" | "1250" => Ok(dekoduj_tabele(bajty, &WIN_1250)),
        "windows_1252" | "cp1252" | "1252" => Ok(dekoduj_tabele(bajty, &WIN_1252)),
        _ => Err(Blad::komunikat(
            Rodzaj::Kodowanie,
            format!("unknown encoding: {oryginal}"),
        )),
    }
}

static CHARSET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"charset=([\w-]+)").unwrap());

pub fn pobierz(
    url: &str,
    opcje: &Opcje,
    cache: &Path,
    pauza_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Odpowiedz, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let plik = klucz(url, cache);
    if opcje.pamiec_h != 0.0 && plik.is_file() {
        let mtime = fs::metadata(&plik)
            .and_then(|m| m.modified())
            .map_err(|e| Blad::systemu(e, &plik))?;
        if czas_unix_f64() - czas_systemowy_f64(mtime) < opcje.pamiec_h * 3600.0 {
            dodaj_licznik(|l| l.z_pamieci += 1);
            let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10)?;
            return odp_z_json(&tekst);
        }
    }
    if opcje.roboty && !wolno(url, cache, pauza_s, przerwanie)? {
        let p = podziel_url(url);
        return Err(Blad::komunikat(
            Rodzaj::Blokada,
            format!("{}: robots.txt zabrania {}", p.netloc, p.path),
        ));
    }
    let mut teraz = url.to_owned();
    let mut droga: Vec<String> = Vec::new();
    let mut ostatni: Option<OdpowiedzOstatnia> = None;
    let kroki = opcje.max_przekierowan.max(0).saturating_add(1);
    for _ in 0..kroki {
        sprawdz_przerwanie(przerwanie)?;
        let (mut kod, mut surowe, mut naglowki, mut loc) = jeden(&teraz, opcje, cache, pauza_s, przerwanie)?;
        let host = podziel_url(&teraz).netloc;
        if kod == 429 || (kod == 403 && LIMITY_ZWALNIAJ.contains(&host.as_str())) {
            let poczekaj = naglowek(&naglowki, "retry-after").unwrap_or_default().to_owned();
            let sekundy = if !poczekaj.is_empty() && poczekaj.chars().all(|c| c.is_numeric()) {
                parsuj::<i64>(&poczekaj).unwrap_or(65)
            } else {
                65
            };
            let sekundy = sekundy.clamp(0, 120);
            sen_z_przerwaniem(sekundy as f64, przerwanie)?;
            (kod, surowe, naglowki, loc) = jeden(&teraz, opcje, cache, pauza_s, przerwanie)?;
        }
        if let Some(l) = loc {
            droga.push(teraz.clone());
            teraz = urljoin(&teraz, &l);
            ostatni = Some((kod, surowe, naglowki));
            continue;
        }
        ostatni = Some((kod, surowe, naglowki));
        break;
    }
    let (kod, surowe, naglowki) = ostatni.ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "brak odpowiedzi"))?;
    if i128::try_from(surowe.len()).unwrap_or(i128::MAX) > i128::from(opcje.max_mb) * 1_000_000 {
        return Err(Blad::komunikat(
            Rodzaj::Polaczenie,
            format!("{url}: odpowiedź większa niż {} MB", opcje.max_mb),
        ));
    }
    let typ = naglowek(&naglowki, "content-type").unwrap_or_default().to_owned();
    let charset = CHARSET_RE.captures(&typ).and_then(|m| m.get(1)).map(|m| m.as_str());
    let tresc = dekoduj(&surowe, charset)?;
    let poczatek = match tresc.chars().next() {
        None => true,
        Some(c) => {
            let mut bufor = [0u8; 4];
            let znak = c.encode_utf8(&mut bufor);
            c == '<' || system::py_strip(znak).is_empty()
        }
    };
    let oznaka = if poczatek {
        let frag: String = tresc.chars().take(6000).collect();
        OZNAKI_BLOKADY.iter().any(|o| frag.contains(o))
    } else {
        false
    };
    if kod == 403 || kod == 429 || oznaka {
        dodaj_licznik(|l| l.bledy += 1);
        let p = podziel_url(&teraz);
        return Err(Blad::komunikat(
            Rodzaj::Blokada,
            format!("{} odmówił ({}); nie obchodzimy ochrony, zgłoś blokadę", p.netloc, kod),
        ));
    }
    let odp = Odpowiedz {
        kod,
        tresc,
        url: teraz,
        typ,
        przekierowania: droga,
    };
    if opcje.pamiec_h != 0.0 && matches!(kod, 200 | 404 | 410) {
        let v = odp_do_json(&odp);
        let tekst = dumps(&v, false, false, None);
        zapisz_tekst_na_miejscu(&plik, &tekst)?;
    }
    Ok(odp)
}

pub fn json_z(
    url: &str,
    opcje: &Opcje,
    cache: &Path,
    pauza_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Value>, Blad> {
    let odp = pobierz(url, opcje, cache, pauza_s, przerwanie)?;
    if odp.kod != 200 {
        return Ok(None);
    }
    Ok(jarvo_fundament::json::loads(&odp.tresc).ok())
}

pub fn wolno(
    url: &str,
    cache: &Path,
    pauza_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, Blad> {
    let p = podziel_url(url);
    let host = format!("{}://{}", p.scheme, p.netloc);
    {
        let mapa = zablokuj(&ROBOTY);
        if let Some(wpis) = mapa.get(&host) {
            return Ok(match wpis {
                None => true,
                Some(r) => r.can_fetch(UA, url),
            });
        }
    }
    let wynik: Result<Option<Robots>, Blad> = {
        let robots_url = format!("{host}/robots.txt");
        let opcje = Opcje {
            pamiec_h: 24.0,
            ..Opcje::default()
        };
        match pobierz(&robots_url, &opcje, cache, pauza_s, przerwanie) {
            Ok(odp) => {
                let r = if odp.kod == 200 {
                    let l = linie(&odp.tresc);
                    Robots::parsuj(&l)
                } else {
                    Robots::parsuj(&[])
                };
                Ok(Some(r))
            }
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada,
                ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    };
    let wpis = wynik?;
    let rezultat = match &wpis {
        None => true,
        Some(r) => r.can_fetch(UA, url),
    };
    zablokuj(&ROBOTY).insert(host, wpis);
    Ok(rezultat)
}

#[cfg(test)]
mod testy {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn napis(s: &str) -> String {
        s.to_owned()
    }

    #[test]
    fn bez_wsadu_plik_wsadowy_i_polecenie() {
        let argv = vec![napis(r"C:\node\npm.CMD"), napis("view"), napis("a&calc")];
        let blad = bez_wsadu(&argv, "nt").unwrap_err();
        let BladPolecenia::Wyjscie(tekst) = blad else {
            panic!("oczekiwano SystemExit");
        };
        let nazwa = nazwa_path(Path::new(&argv[0]));
        assert_eq!(
            tekst,
            format!(
                "✗ {nazwa} to plik wsadowy cmd.exe, a argument 'a&calc' ma znaki, które cmd.exe wykonałby jako polecenie (& | < > ^ % ! \"). Podaj go bez nich (np. w pliku)."
            )
        );
        assert!(bez_wsadu(&argv, "posix").is_ok());
        let exe = vec![napis(r"C:\node\node.exe"), napis("-e"), napis("a&b|c")];
        assert!(bez_wsadu(&exe, "nt").is_ok());
        assert_eq!(
            polecenie(&[], "posix").unwrap_err(),
            BladPolecenia::Indeks("list index out of range".to_owned())
        );
    }

    #[test]
    fn daty_pl_iso_i_tygodniowe() {
        assert_eq!(
            data_pl("Ostatnia aktualizacja 28 wrz 2026"),
            Some(Data {
                rok: 2026,
                miesiac: 9,
                dzien: 28
            })
        );
        assert_eq!(
            data_pl("3 października 2025"),
            Some(Data {
                rok: 2025,
                miesiac: 10,
                dzien: 3
            })
        );
        assert_eq!(data_pl("brak"), None);
        assert_eq!(data_pl("31 lutego 2026"), None);
        assert_eq!(
            data_iso("2026-08-20T10:00:00Z"),
            Some(Data {
                rok: 2026,
                miesiac: 8,
                dzien: 20
            })
        );
        assert_eq!(
            data_iso("20260820"),
            Some(Data {
                rok: 2026,
                miesiac: 8,
                dzien: 20
            })
        );
        assert_eq!(
            data_iso("2026-W40-4"),
            Some(Data {
                rok: 2026,
                miesiac: 10,
                dzien: 1
            })
        );
        assert_eq!(data_iso("2026-02-29"), None);
        assert_eq!(
            dni_temu(
                Data {
                    rok: 2026,
                    miesiac: 9,
                    dzien: 28
                },
                Data {
                    rok: 2026,
                    miesiac: 10,
                    dzien: 1
                }
            ),
            3
        );
    }

    #[test]
    fn obraz_png_jpeg_i_uszkodzony() {
        let t = Katalog::nowy();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&10u32.to_be_bytes());
        png.extend_from_slice(&20u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&[0, 0, 0, 0]);
        let p = t.sciezka().join("a.png");
        fs::write(&p, &png).unwrap();
        let info = obraz(&p).unwrap();
        assert_eq!(
            info,
            InfoObrazu {
                typ: Some("png".to_owned()),
                szer: 10,
                wys: 20,
                alfa: true,
                bajty: png.len()
            }
        );
        png[25] = 2;
        png.extend_from_slice(&[0, 0, 0, 0]);
        png.extend_from_slice(b"tRNS");
        png.extend_from_slice(&[0, 0, 0, 0]);
        let p = t.sciezka().join("b.png");
        fs::write(&p, &png).unwrap();
        assert!(obraz(&p).unwrap().alfa);

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
        jpg.extend_from_slice(&500u16.to_be_bytes());
        jpg.extend_from_slice(&1024u16.to_be_bytes());
        jpg.extend_from_slice(&[0; 20]);
        let p = t.sciezka().join("c.jpg");
        fs::write(&p, &jpg).unwrap();
        let info = obraz(&p).unwrap();
        assert_eq!(info.typ.as_deref(), Some("jpeg"));
        assert_eq!((info.szer, info.wys, info.alfa), (1024, 500, false));

        let p = t.sciezka().join("d.bin");
        fs::write(&p, b"abc").unwrap();
        let info = obraz(&p).unwrap();
        assert_eq!(
            info,
            InfoObrazu {
                typ: None,
                szer: 0,
                wys: 0,
                alfa: false,
                bajty: 3
            }
        );
        let p = t.sciezka().join("e.png");
        fs::write(&p, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(matches!(
            obraz(&p),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Indeks,
                ..
            })
        ));
    }

    #[test]
    fn md_komorka_zapisz_i_czytaj_json() {
        assert_eq!(md_komorka(" a|b\nc "), "a\\|b c");
        let t = Katalog::nowy();
        let p = t.sciezka().join("katalog").join("raport.md");
        let zapisana = zapisz(&p, "treść\n").unwrap();
        assert_eq!(zapisana, p);
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(fs::read_to_string(&p).unwrap(), format!("treść{nl}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        }
        zapisz(&p, "nowa treść\n").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), format!("nowa treść{nl}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let katalog_jako_plik = t.sciezka().join("zapis-do-katalogu");
        fs::create_dir(&katalog_jako_plik).unwrap();
        assert!(matches!(zapisz(&katalog_jako_plik, "x"), Err(Blad::System { .. })));
        let j = t.sciezka().join("dane.json");
        fs::write(&j, b"{\"b\": 1, \"a\": [2]}").unwrap();
        assert_eq!(czytaj_json(&j), serde_json::json!({"b": 1, "a": [2]}));
        fs::write(&j, b"[1, 2]").unwrap();
        assert_eq!(czytaj_json(&j), serde_json::json!([1, 2]));
        fs::write(&j, b"{zle").unwrap();
        assert_eq!(czytaj_json(&j), serde_json::json!({}));
        assert_eq!(czytaj_json(&t.sciezka().join("brak.json")), serde_json::json!({}));
    }

    #[test]
    fn dekodowanie_charsetow_i_blad_nieznanego() {
        let polskie = b"Za\xbf\xf3\xb3\xe6";
        assert_eq!(dekoduj(polskie, Some("windows-1250")).unwrap(), "Zażółć");
        assert_eq!(dekoduj(polskie, Some("ISO-8859-2")).unwrap(), "Zażółć");
        assert_eq!(dekoduj(b"ok", Some("UTF_8")).unwrap(), "ok");
        assert_eq!(dekoduj(b"\xef\xbb\xbfok", Some("utf-8-sig")).unwrap(), "ok");
        assert_eq!(dekoduj(b"Za\xff", Some("utf-8")).unwrap(), "Za\u{fffd}");
        match dekoduj(b"x", Some("nie-znane")).unwrap_err() {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::Kodowanie);
                assert_eq!(tekst, "unknown encoding: nie-znane");
            }
            inne => panic!("oczekiwano błędu kodowania, jest {inne:?}"),
        }
    }

    #[test]
    fn adresy_i_robots() {
        assert_eq!(domena("www.Przykład.pl/sciezka"), "przykład.pl");
        assert_eq!(domena("https://user@www.x.pl:8080/a"), "x.pl");
        assert_eq!(domena("https://[::1]/"), "::1");
        assert_eq!(strona_glowna(" https://x.pl/a?b "), "https://x.pl/");
        assert_eq!(strona_glowna("x.pl/a"), "https://x.pl/");
        assert_eq!(urljoin("https://x.pl/a/b", "../c"), "https://x.pl/c");
        let robots = Robots::parsuj(&[
            "User-agent: *",
            "Allow: /zabronione/ok",
            "Disallow: /zabronione",
            "",
            "User-agent: Jarvo",
            "Disallow:",
        ]);
        assert!(!robots.can_fetch(UA, "https://x.pl/zabronione/a"));
        assert!(robots.can_fetch(UA, "https://x.pl/zabronione/ok/a"));
        assert!(robots.can_fetch(UA, "https://x.pl/zwykle"));
        let puste = Robots::parsuj(&["User-agent: *", "Disallow:"]);
        assert!(puste.can_fetch(UA, "https://x.pl/cokolwiek"));
        let wskaznik = Robots::parsuj(&["User-agent: *", "Disallow: /x"]);
        assert!(wskaznik.can_fetch("jarvo-mobile/1.0", "https://x.pl/y"));
    }

    struct Serwer {
        adres: String,
        stop: Arc<AtomicBool>,
        watek: Option<JoinHandle<()>>,
    }

    impl Drop for Serwer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(watek) = self.watek.take() {
                let _ = watek.join();
            }
        }
    }

    fn serwer() -> Serwer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let adres = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_watku = Arc::clone(&stop);
        let watek = thread::spawn(move || {
            let mut razy_429 = 0u32;
            while !stop_watku.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut strumien, _)) => {
                        strumien.set_nonblocking(false).unwrap();
                        strumien.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                        let mut bufor = Vec::new();
                        let mut kawalek = [0u8; 4096];
                        loop {
                            match strumien.read(&mut kawalek) {
                                Ok(0) => break,
                                Ok(n) => {
                                    bufor.extend_from_slice(&kawalek[..n]);
                                    if bufor.windows(4).any(|w| w == b"\r\n\r\n") || bufor.len() >= 65_536 {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let zadanie = String::from_utf8_lossy(&bufor);
                        let sciezka = zadanie
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, naglowki, cialo): (&str, &str, &[u8]) = match sciezka {
                            "/a" => ("302 Found", "Location: /b\r\n", b""),
                            "/b" => (
                                "200 OK",
                                "Content-Type: text/html; charset=utf-8\r\n",
                                "Zażółć".as_bytes(),
                            ),
                            "/block" => ("200 OK", "Content-Type: text/html\r\n", b"<html>cf-chl</html>"),
                            "/duzy" => (
                                "200 OK",
                                "Content-Type: text/plain\r\n",
                                b"012345678901234567890123456789",
                            ),
                            "/json-1250" => (
                                "200 OK",
                                "Content-Type: application/json; charset=windows-1250\r\n",
                                b"{\"nazwa\":\"Za\xbf\xf3\xb3\xe6 g\xea\x9cl\xb9 ja\x9f\xf1\"}",
                            ),
                            "/nieznany" => ("200 OK", "Content-Type: application/json; charset=nie-znane\r\n", b"{}"),
                            "/cache-perm" => ("200 OK", "Content-Type: text/plain\r\n", b"ok"),
                            "/429" => {
                                razy_429 += 1;
                                if razy_429 == 1 {
                                    ("429 Too Many Requests", "Retry-After: 0\r\n", b"zwolnij")
                                } else {
                                    ("200 OK", "Content-Type: text/plain\r\n", b"ok")
                                }
                            }
                            "/robots.txt" => (
                                "200 OK",
                                "Content-Type: text/plain\r\n",
                                b"User-agent: *\nDisallow: /blocked\n",
                            ),
                            "/blocked" => ("200 OK", "Content-Type: text/plain\r\n", b"nie"),
                            _ => ("404 Not Found", "Content-Type: text/plain\r\n", b"nie ma"),
                        };
                        let naglowek_odp = format!(
                            "HTTP/1.1 {status}\r\n{naglowki}Content-Length: {}\r\nConnection: close\r\n\r\n",
                            cialo.len()
                        );
                        let _ = strumien.write_all(naglowek_odp.as_bytes());
                        let _ = strumien.write_all(cialo);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Serwer {
            adres,
            stop,
            watek: Some(watek),
        }
    }

    #[test]
    fn http_przekierowanie_cache_blokada_robots_i_retry() {
        let s = serwer();
        let t = Katalog::nowy();
        let cache = t.sciezka().join("cache");
        let opcje = Opcje {
            timeout: 5,
            ..Opcje::default()
        };
        let mut nic = || Ok(());
        let url = format!("http://{}/a", s.adres);
        let odp = pobierz(&url, &opcje, &cache, 0.0, &mut nic).unwrap();
        assert_eq!(odp.kod, 200);
        assert_eq!(odp.tresc, "Zażółć");
        assert_eq!(odp.url, format!("http://{}/b", s.adres));
        assert_eq!(odp.przekierowania, vec![url.clone()]);
        assert_eq!(odp.typ, "text/html; charset=utf-8");
        let plik = klucz(&url, &cache);
        let dane: Value = jarvo_fundament::json::loads(&fs::read_to_string(&plik).unwrap()).unwrap();
        let klucze: Vec<&str> = dane.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["kod", "tresc", "url", "typ", "przekierowania"]);
        let przed = licznik().z_pamieci;
        let z_pamieci = pobierz(&url, &opcje, &cache, 0.0, &mut nic).unwrap();
        assert_eq!(z_pamieci.tresc, "Zażółć");
        assert_eq!(licznik().z_pamieci, przed + 1);

        let blok = format!("http://{}/block", s.adres);
        assert!(matches!(
            pobierz(&blok, &opcje, &cache, 0.0, &mut nic),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                ..
            })
        ));
        let maly = Opcje {
            max_mb: 0,
            ..opcje.clone()
        };
        let duzy = format!("http://{}/duzy", s.adres);
        let blad = pobierz(&duzy, &maly, &cache, 0.0, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                ..
            }
        ));
        assert!(blad.to_string().contains("większa niż 0 MB"));

        let z_robots = Opcje {
            roboty: true,
            ..opcje.clone()
        };
        let zabronione = format!("http://{}/blocked", s.adres);
        let blad = pobierz(&zabronione, &z_robots, &cache, 0.0, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                ..
            }
        ));
        assert!(blad.to_string().contains("robots.txt zabrania /blocked"));
        let dozwolone = format!("http://{}/b", s.adres);
        assert_eq!(pobierz(&dozwolone, &z_robots, &cache, 0.0, &mut nic).unwrap().kod, 200);

        let ponowienie = format!("http://{}/429", s.adres);
        let odp = pobierz(&ponowienie, &opcje, &cache, 0.0, &mut nic).unwrap();
        assert_eq!((odp.kod, odp.tresc.as_str()), (200, "ok"));
    }

    #[test]
    fn http_kodowanie_json_i_prawa_cache() {
        let s = serwer();
        let t = Katalog::nowy();
        let cache = t.sciezka().join("cache");
        let opcje = Opcje {
            timeout: 5,
            pamiec_h: 0.0,
            ..Opcje::default()
        };
        let mut nic = || Ok(());
        let url_json = format!("http://{}/json-1250", s.adres);
        let wartosc = json_z(&url_json, &opcje, &cache, 0.0, &mut nic).unwrap().unwrap();
        assert_eq!(wartosc["nazwa"], "Zażółć gęślą jaźń");
        let url_zly = format!("http://{}/nieznany", s.adres);
        match json_z(&url_zly, &opcje, &cache, 0.0, &mut nic).unwrap_err() {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::Kodowanie);
                assert_eq!(tekst, "unknown encoding: nie-znane");
            }
            inne => panic!("oczekiwano błędu kodowania, jest {inne:?}"),
        }
        let url_cache = format!("http://{}/cache-perm", s.adres);
        let plik = klucz(&url_cache, &cache);
        if let Some(rodzic) = plik.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(&plik, b"stare").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plik, fs::Permissions::from_mode(0o600)).unwrap();
        }
        {
            let plik_otwarty = fs::OpenOptions::new().write(true).open(&plik).unwrap();
            plik_otwarty
                .set_times(FileTimes::new().set_modified(UNIX_EPOCH))
                .unwrap();
        }
        let opcje_cache = Opcje {
            pamiec_h: 6.0,
            ..opcje.clone()
        };
        let odp = pobierz(&url_cache, &opcje_cache, &cache, 0.0, &mut nic).unwrap();
        assert_eq!(odp.tresc, "ok");
        let dane: Value = jarvo_fundament::json::loads(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(dane["tresc"], "ok");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&plik).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn czekanie_przerywalne_sygnalem() {
        let t = Katalog::nowy();
        let cache = t.sciezka();
        let host = "test-przerwanie.invalid";
        czekaj(host, cache, 5.0, &mut || Ok(())).unwrap();
        let start = std::time::Instant::now();
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(czekaj(host, cache, 5.0, &mut przerwanie).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
