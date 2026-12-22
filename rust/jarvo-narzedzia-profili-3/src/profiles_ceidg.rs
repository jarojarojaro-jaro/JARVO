//! CEIDG (Hurtownia danych CEIDG i Biznes.gov.pl, API v3, darmowy token): jednoosobowe działalności → sygnały Łowcy.
//!
//! Logika bez Pythona. Zależności z `lowca_lib` (kontakty, JSONL, licznik, słownik województw, wyjątek blokady)
//! przychodzą przez trait `Lowca`: wiązanie PyO3 woła prawdziwy moduł `lowca_lib` leniwie, bez kopiowania logiki.
//! HTTP idzie przez `ureq` bez przekierowań, z nagłówkiem `Authorization: Bearer` tylko do hosta API.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::sync::LazyLock;
use std::sync::mpsc;
use std::thread;
use std::time::UNIX_EPOCH;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament as fundament;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

/// Adresy API CEIDG v3: produkcja i środowisko testowe.
pub const API: [(&str, &str); 2] = [
    ("produkcja", "https://dane.biznes.gov.pl/api/ceidg/v3"),
    ("test", "https://test-dane.biznes.gov.pl/api/ceidg/v3"),
];
/// Adres wpisu w wyszukiwarce firm biznes.gov.pl.
pub const WPIS: &str = "https://www.biznes.gov.pl/pl/wyszukiwarka-firm/wpis/ceidg/{}";
/// Adres wyszukiwarki firm biznes.gov.pl.
pub const WYSZUKIWARKA: &str = "https://www.biznes.gov.pl/pl/wyszukiwarka-firm/";
/// Dozwolone statusy wpisu CEIDG.
pub const STATUSY: [&str; 5] = [
    "AKTYWNY",
    "WYKRESLONY",
    "ZAWIESZONY",
    "OCZEKUJE_NA_ROZPOCZECIE_DZIALANOSCI",
    "WYLACZNIE_W_FORMIE_SPOLKI",
];
/// Minimalny odstęp między zapytaniami (1000 zapytań na 60 min = 3,6 s, z zapasem).
pub const ODSTEP_S: f64 = 4.0;
/// Domyślna pauza po 429 liczona od ostatniego żądania.
pub const PAUZA_429_S: i64 = 180;
/// Dłuższe Retry-After oznacza wyczerpany limit godzinowy i stop zamiast czekania.
pub const MAX_PAUZA_429_S: i64 = 600;
/// Liczba ponowień po 429.
pub const PROBY_429: i32 = 2;
/// Odczekanie przed drugą i trzecią próbą po 5xx albo zerwanym połączeniu.
pub const PAUZY_5XX: [i64; 2] = [10, 30];
/// Firm na stronę `/firmy`.
pub const STRONA: i64 = 50;
/// Identyfikatorów na jedno `/firma?ids=…`.
pub const PARTIA_IDS: usize = 25;
/// Dni, przez które działalność jest „nowa”.
pub const NOWA_DNI: i64 = 30;
/// Limit odpowiedzi API w megabajtach.
pub const MAX_MB: usize = 20;
/// NIP używany w `sprawdz`.
pub const TEST_NIP: &str = "5250000251";
/// Wzór identyfikatora wpisu CEIDG (GUID).
pub const WZOR_GUID: &str = r"^[0-9A-Fa-f]{8}-(?:[0-9A-Fa-f]{4}-){3}[0-9A-Fa-f]{12}$";
/// Wzór pełnego kodu podklasy PKD.
pub const WZOR_PKD: &str = r"^\d{4}[A-Z]$";
/// Gdzie wpisać token CEIDG.
pub const GDZIE_TOKEN: &str = "Jarvo HQ: w lewym górnym rogu wybierz profil jarvo-lowca → Klucze → Własne klucze → Dodaj własny klucz, nazwa CEIDG_TOKEN. Token jest darmowy: dane.biznes.gov.pl, kroki w docs/LEADY.md („Token CEIDG”).";
/// Informacja o zgodzie na kontakt handlowy.
pub const ZGODA: &str = "e-mail i telefon z CEIDG to dane przedsiębiorcy (osoby fizycznej): informacja handlowa tymi kanałami wymaga jego wcześniejszej zgody (art. 398 PKE); nic nie zostało wysłane";

/// Pomoc główna CLI (`ceidg.py --help`), z `{prog}` do podmiany na nazwę programu.
pub const POMOC_TOP: &str = r#"usage: {prog} [-h] {szukaj,firma,sprawdz} ...

CEIDG (Hurtownia danych CEIDG i Biznes.gov.pl, API v3, darmowy token): jednoosobowe działalności → sygnały Łowcy.

    ceidg.py szukaj --pkd 43.31.Z,43.34.Z --miasto Gliwice [--woj ŚLĄSKIE] [--powiat …] [--gmina …] [--status AKTYWNY]
                    [--od-daty 2026-09-01] [--do-daty …] [--limit 100] [--bez-szczegolow] [-o sygnaly.jsonl]
    ceidg.py firma --nip 6311234567 | --regon 123456789 | --id <GUID> [--json] [-o sygnaly.jsonl]
    ceidg.py sprawdz                                          # jedno zapytanie: czy token działa (kod 2 = brak albo zły)
    ceidg.py szukaj|firma … --z-pliku odpowiedz.json          # offline: zapisana odpowiedź API zamiast sieci, bez tokenu

KRS to spółki, CEIDG to osoby fizyczne prowadzące działalność gospodarczą (JDG). `szukaj` pyta `/firmy` (filtry API:
pełne kody PKD, miasto, województwo, powiat, gmina, status, data rozpoczęcia; kolejne strony za `links.next`), potem
`/firma?ids=…` partiami po szczegóły: PKD i kontakt, który przedsiębiorca sam podał w rejestrze (telefon, e-mail, www).
Sygnały: `ceidg-nowa-firma` (działalność rozpoczęta najwyżej 30 dni przed stanem albo dopiero zaplanowana) i
`ceidg-firma` (sam wpis: dane i kontakt dla leada, nie powód „dlaczego teraz”). Każdy wiersz ma `zrodlo` (wpis
w wyszukiwarce firm biznes.gov.pl) i `stan_na` (dzień pobrania z rejestru).

Dane osobowe: przedsiębiorca jednoosobowy to osoba fizyczna, więc z odpowiedzi przechodzi tylko biała lista pól: nazwa
firmy, NIP, REGON, status i daty działalności, miejscowość, gmina, powiat, województwo, PKD oraz telefon, e-mail i www
podane w CEIDG. Nie przechodzą: imię i nazwisko właściciela jako osobne pola, ulica i numer (często adres domowy), adres
korespondencyjny i adresy dodatkowe, obywatelstwo, wspólność majątkowa, data zgonu, zakazy, upadłości, kuratorzy,
zarządca sukcesyjny, kwalifikacje, adres do e-Doręczeń, „inna forma kontaktu”. PESEL-u API v3 nie zwraca; gdyby się
pojawił, biała lista go nie przepuści. Odpowiedzi nie są zapisywane na dysku. Skrypt niczego nie wysyła; e-mail
i telefon z CEIDG to dane osoby: informacja handlowa tymi kanałami wymaga jej wcześniejszej zgody (art. 398 PKE).

Token: zmienna CEIDG_TOKEN (Jarvo HQ → profil jarvo-lowca → Klucze → Własne klucze; instrukcja w docs/LEADY.md).
Idzie tylko w nagłówku `Authorization: Bearer` do hosta API (bez przekierowań), nigdy do wyjścia, błędów ani pamięci.
Brak tokenu albo token odrzucony (401, 403): kod 2. Limit API: 1000 zapytań na 60 minut; skrypt robi co najmniej 4 s
przerwy między zapytaniami (≤ 900 na godzinę, mieści też dawny limit 50 na 3 minuty), na 429 czeka (Retry-After,
co najmniej 180 s) i ponawia dwa razy, potem kod 3; 5xx i zerwane połączenie: trzy próby z odczekaniem 10 i 30 s.

Źródła (sprawdzone 2026-10-05):
- https://dane.biznes.gov.pl: Hurtownia danych, rejestracja, wniosek o dostęp, token,
- https://akademia.biznes.gov.pl/hurtownia-danych-instrukcje-i-dokumentacja/: instrukcje i dokumentacja API,
- https://pliki.biznes.gov.pl/akademia/20260422/Dokumentacja_dla_integratorow_API_HD_v3.7z: „HD CEIDG, API v3 HD,
  Dokumentacja dla integratorów” v1.4 (27.11.2025) i OpenAPI `API HD v3.json` (endpointy, parametry, pola, kody, limit),
- https://pliki.biznes.gov.pl/akademia/Hurtownia_danych/HD%20CEIDG%20-%20API%20v2%20Hurtowni%20Danych%20-%20Dokumentacja%20dla%20integrator%C3%B3w%20v3.0.pdf:
  API v2 (limit 50 żądań na 3 minuty z przerwą 180 s od ostatniego żądania, optymalnie 3,6 s między zapytaniami).
Środowisko testowe: https://test-dane.biznes.gov.pl/api/ceidg/v3 (`--srodowisko test`, osobny token).

positional arguments:
  {szukaj,firma,sprawdz}
    szukaj              firmy po PKD, miejscu, statusie i dacie rozpoczęcia →
                        sygnały
    firma               wpis po NIP, REGON albo identyfikatorze
    sprawdz             jedno zapytanie: czy token działa

options:
  -h, --help            show this help message and exit
"#;

/// Pomoc podkomendy `szukaj`, z `{prog}` do podmiany.
pub const POMOC_SZUKAJ: &str = r#"usage: {prog} szukaj [-h] [--srodowisko {produkcja,test}]
                       [--z-pliku ODPOWIEDZ.json] [-o O] [--pkd PKD]
                       [--miasto MIASTO] [--woj WOJ] [--powiat POWIAT]
                       [--gmina GMINA] [--status STATUS] [--od-daty OD_DATY]
                       [--do-daty DO_DATY] [--limit LIMIT] [--bez-szczegolow]

options:
  -h, --help            show this help message and exit
  --srodowisko {produkcja,test}
                        test = test-dane.biznes.gov.pl (osobny token)
  --z-pliku ODPOWIEDZ.json
                        offline: zapisana odpowiedź API zamiast sieci (bez
                        tokenu)
  -o O                  dopisz sygnały do pliku JSONL (szukaj: domyślnie
                        wypisz)
  --pkd PKD             pełne kody podklas PKD po przecinku, np. 43.31.Z,4334Z
                        (nie prefiks działu)
  --miasto MIASTO       miejscowości po przecinku, jak w rejestrze (np.
                        Gliwice)
  --woj WOJ             województwa (nazwa albo kod PL24) po przecinku
  --powiat POWIAT       powiaty po przecinku
  --gmina GMINA         gminy po przecinku
  --status STATUS       statusy po przecinku: AKTYWNY, WYKRESLONY, ZAWIESZONY,
                        OCZEKUJE_NA_ROZPOCZECIE_DZIALANOSCI,
                        WYLACZNIE_W_FORMIE_SPOLKI (domyślnie AKTYWNY)
  --od-daty OD_DATY     data rozpoczęcia działalności od (RRRR-MM-DD)
  --do-daty DO_DATY     data rozpoczęcia działalności do (RRRR-MM-DD)
  --limit LIMIT         najwięcej firm (50 na stronę + szczegóły po 25: ok. 3
                        zapytania na 50)
  --bez-szczegolow      tylko lista z /firmy: bez PKD z wpisu i bez kontaktu
                        (taniej)
"#;

/// Pomoc podkomendy `firma`, z `{prog}` do podmiany.
pub const POMOC_FIRMA: &str = r#"usage: {prog} firma [-h] [--srodowisko {produkcja,test}]
                      [--z-pliku ODPOWIEDZ.json] [-o O] [--nip NIP]
                      [--regon REGON] [--id ID] [--json]

options:
  -h, --help            show this help message and exit
  --srodowisko {produkcja,test}
                        test = test-dane.biznes.gov.pl (osobny token)
  --z-pliku ODPOWIEDZ.json
                        offline: zapisana odpowiedź API zamiast sieci (bez
                        tokenu)
  -o O                  dopisz sygnały do pliku JSONL (szukaj: domyślnie
                        wypisz)
  --nip NIP
  --regon REGON
  --id ID               identyfikator wpisu CEIDG (GUID z `szczegoly.id`)
  --json
"#;

/// Pomoc podkomendy `sprawdz`, z `{prog}` do podmiany.
pub const POMOC_SPRAWDZ: &str = r#"usage: {prog} sprawdz [-h] [--srodowisko {produkcja,test}]

options:
  -h, --help            show this help message and exit
  --srodowisko {produkcja,test}
"#;

/// Nagłówki odpowiedzi HTTP małymi literami (wewnętrznie używany jest `retry-after`).
pub type Naglowki = BTreeMap<String, String>;
/// Wynik jednego GET: (kod, treść, nagłówki).
pub type WynikHttp = (i64, String, Naglowki);
/// Wynik `lista` i `szukaj`: (wpisy, statystyki).
pub type WynikListy = (Vec<Value>, Value);
/// Wynik `z_pliku`: (wpisy, data pliku jako ISO).
pub type WynikPliku = (Vec<Value>, String);

/// Błąd modułu CEIDG z rodzajem wyjątku Pythona.
#[derive(Debug)]
pub enum BladCeidg {
    /// Błąd wspólnego rdzenia (OSError, UnicodeDecodeError, JSONDecodeError, AttributeError…).
    Rdzen(Blad),
    /// `BladTokenu`: brak tokenu albo API go odrzuciło (401, 403).
    Token(String),
    /// `BladZapytania`: API odrzuciło zapytanie (kod HTTP, kod błędu API, komunikat).
    Zapytanie {
        kod: i64,
        kod_api: Option<Value>,
        komunikat: String,
    },
    /// `lowca_lib.Blokada`: limit zapytań (429) po ponowieniach.
    Blokada(String),
    /// `ConnectionError`: błąd transportu, 5xx po próbach albo zła odpowiedź JSON.
    Polaczenie(String),
    /// `ValueError`: zły argument, plik albo dane.
    Wartosc(String),
}

impl From<Blad> for BladCeidg {
    fn from(blad: Blad) -> Self {
        BladCeidg::Rdzen(blad)
    }
}

/// Komunikat `BladZapytania` znak w znak jak w Pythonie.
pub fn komunikat_zapytania(kod: i64, kod_api: Option<&Value>, komunikat: &str) -> String {
    let dodatek = match kod_api {
        Some(v) if prawdziwa(v) => format!(" {}", tekst_pythona(v)),
        _ => String::new(),
    };
    format!("CEIDG {kod}{dodatek}: {komunikat}")
}

impl fmt::Display for BladCeidg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladCeidg::Rdzen(b) => write!(f, "{b}"),
            BladCeidg::Token(t) | BladCeidg::Blokada(t) | BladCeidg::Polaczenie(t) | BladCeidg::Wartosc(t) => {
                f.write_str(t)
            }
            BladCeidg::Zapytanie {
                kod,
                kod_api,
                komunikat,
            } => f.write_str(&komunikat_zapytania(*kod, kod_api.as_ref(), komunikat)),
        }
    }
}

impl std::error::Error for BladCeidg {}

/// Pole licznika `lowca_lib.LICZNIK`, które moduł zwiększa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoleLicznika {
    Zapytania,
    Bledy,
}

/// Zależności z `lowca_lib` (umowa: nie kopiujemy ich logiki).
pub trait Lowca {
    fn ua(&self) -> Result<String, BladCeidg>;
    fn licznik(&self, pole: PoleLicznika) -> Result<(), BladCeidg>;
    fn woj(&self, kod: &str) -> Result<Option<String>, BladCeidg>;
    fn ma_woj_kod(&self, nazwa: &str) -> Result<bool, BladCeidg>;
    fn email_znajdz(&self, tekst: &str) -> Result<Option<(String, String)>, BladCeidg>;
    fn typ_emaila(&self, email: &str) -> Result<String, BladCeidg>;
    fn telefony(&self, tekst: &str) -> Result<Vec<String>, BladCeidg>;
    fn nip(&self, tekst: &str) -> Result<Option<String>, BladCeidg>;
    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), BladCeidg>;
    fn podsumowanie(&self) -> Result<String, BladCeidg>;
}

/// Środowisko wykonania: `lowca_lib`, HTTP, zegar, sen, dzisiejsza data i wyjście.
pub trait Kontekst: Lowca {
    fn http(
        &self,
        url: &str,
        tok: &str,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<WynikHttp, BladCeidg>;
    fn sen(&self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladCeidg>;
    fn zegar(&self) -> Result<f64, BladCeidg>;
    fn dzis(&self) -> Result<Data, BladCeidg>;
    fn wypisz(&self, blad: bool, tekst: &str) -> Result<(), BladCeidg>;
}

/// Data bez strefy czasowej (rok, miesiąc, dzień).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dni(&self) -> i64 {
        dni_z_cywilu(self.rok, self.miesiac, self.dzien)
    }

    /// Data z tekstu ISO `RRRR-MM-DD` (albo `RRRRMMDD`), z zakresem jak `datetime.date`.
    pub fn z_iso(tekst: &str) -> Result<Data, BladCeidg> {
        let b = tekst.as_bytes();
        let (rok, miesiac, dzien) = if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
            if !b
                .iter()
                .enumerate()
                .all(|(i, z)| matches!(i, 4 | 7) || z.is_ascii_digit())
            {
                return Err(blad_isoformat(tekst));
            }
            (
                tekst[0..4].parse::<i32>().unwrap_or(0),
                tekst[5..7].parse::<u32>().unwrap_or(0),
                tekst[8..10].parse::<u32>().unwrap_or(0),
            )
        } else if b.len() == 8 && b.iter().all(|z| z.is_ascii_digit()) {
            (
                tekst[0..4].parse::<i32>().unwrap_or(0),
                tekst[4..6].parse::<u32>().unwrap_or(0),
                tekst[6..8].parse::<u32>().unwrap_or(0),
            )
        } else {
            return Err(blad_isoformat(tekst));
        };
        Data::z_czesci(i64::from(rok), i64::from(miesiac), i64::from(dzien))
    }

    /// Data z roku, miesiąca i dnia z zakresem jak `datetime.date`.
    pub fn z_czesci(rok: i64, miesiac: i64, dzien: i64) -> Result<Data, BladCeidg> {
        if !(1..=9999).contains(&rok) {
            return Err(BladCeidg::Wartosc(format!("year {rok} is out of range")));
        }
        if !(1..=12).contains(&miesiac) {
            return Err(BladCeidg::Wartosc("month must be in 1..12".to_owned()));
        }
        if dzien < 1 || dzien > i64::from(dni_w_miesiacu(rok as i32, miesiac as u32)) {
            return Err(BladCeidg::Wartosc("day is out of range for month".to_owned()));
        }
        Ok(Data {
            rok: rok as i32,
            miesiac: miesiac as u32,
            dzien: dzien as u32,
        })
    }
}

fn blad_isoformat(tekst: &str) -> BladCeidg {
    BladCeidg::Wartosc(format!("Invalid isoformat string: {}", system::repr_napisu(tekst)))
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

fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = (if y >= 0 { y } else { y - 399 }).div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(miesiac);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }).div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y as i32, m as u32, d as u32)
}

pub fn dzis_lokalny() -> Data {
    #[cfg(unix)]
    {
        // SAFETY: time(null) zwraca bieżący czas, a localtime_r wypełnia lokalną strukturę tm.
        unsafe {
            let teraz = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&teraz, &mut tm).is_null() {
                return Data {
                    rok: 1970,
                    miesiac: 1,
                    dzien: 1,
                };
            }
            Data {
                rok: tm.tm_year + 1900,
                miesiac: (tm.tm_mon + 1) as u32,
                dzien: tm.tm_mday as u32,
            }
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem przez GetLocalTime.
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: GetLocalTime wypełnia podaną lokalną strukturę SYSTEMTIME.
        unsafe { GetLocalTime(&mut st) };
        Data {
            rok: i32::from(st.wYear),
            miesiac: u32::from(st.wMonth),
            dzien: u32::from(st.wDay),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let sek = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (rok, miesiac, dzien) = cywil_z_dni(sek.div_euclid(86_400));
        Data { rok, miesiac, dzien }
    }
}

#[cfg(windows)]
fn czas_z_systemtime(st: &windows_sys::Win32::Foundation::SYSTEMTIME) -> i64 {
    let rok = i32::from(st.wYear);
    let miesiac = u32::from(st.wMonth);
    let dzien = u32::from(st.wDay);
    let dni = dni_z_cywilu(rok, miesiac, dzien);
    dni * 86_400 + i64::from(st.wHour) * 3600 + i64::from(st.wMinute) * 60 + i64::from(st.wSecond)
}

#[cfg(windows)]
fn czas_lokalny_windows() -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut lokalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: GetLocalTime wypełnia podaną lokalną strukturę SYSTEMTIME.
    unsafe { GetLocalTime(&mut lokalny) };
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: GetSystemTime wypełnia podaną strukturę UTC.
    unsafe { GetSystemTime(&mut utc) };
    czas_z_systemtime(&lokalny) - czas_z_systemtime(&utc)
}

fn data_z_epoch_lokalny(sek: i64) -> Data {
    #[cfg(unix)]
    {
        // SAFETY: wskaźnik na lokalny time_t i lokalną strukturę tm.
        unsafe {
            let t = sek as libc::time_t;
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                let (rok, miesiac, dzien) = cywil_z_dni(sek.div_euclid(86_400));
                return Data { rok, miesiac, dzien };
            }
            Data {
                rok: tm.tm_year + 1900,
                miesiac: (tm.tm_mon + 1) as u32,
                dzien: tm.tm_mday as u32,
            }
        }
    }
    #[cfg(windows)]
    {
        let roznica = czas_lokalny_windows();
        let zaokraglona = ((roznica as f64 / 60.0).round() as i64) * 60;
        let (rok, miesiac, dzien) = cywil_z_dni((sek + zaokraglona).div_euclid(86_400));
        Data { rok, miesiac, dzien }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let (rok, miesiac, dzien) = cywil_z_dni(sek.div_euclid(86_400));
        Data { rok, miesiac, dzien }
    }
}

fn data_z_epoch_utc(sek: i64) -> Option<Data> {
    let (rok, miesiac, dzien) = cywil_z_dni(sek.div_euclid(86_400));
    (1..=9999).contains(&rok).then_some(Data { rok, miesiac, dzien })
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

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

/// `CEIDG_TOKEN` ze środowiska bez „Bearer ”, cudzysłowów i spacji; brak = `BladTokenu`.
pub fn token(env: &impl Otoczenie) -> Result<String, BladCeidg> {
    let surowa = env.surowa("CEIDG_TOKEN").unwrap_or_default();
    let tekst = surowa.to_string_lossy();
    let bez_cytatow = system::py_strip(system::py_strip(&tekst).trim_matches(|c| c == '"' || c == '\''));
    let mut t = system::py_strip(bez_cytatow).to_owned();
    let pierwsze: String = t.chars().take(7).collect::<String>().to_lowercase();
    if pierwsze == "bearer " {
        let reszta: String = t.chars().skip(7).collect();
        t = system::py_strip(&reszta).to_owned();
    }
    if t.is_empty() {
        return Err(BladCeidg::Token(format!(
            "brak CEIDG_TOKEN. Gdzie go wpisać: {GDZIE_TOKEN}"
        )));
    }
    Ok(t)
}

fn wartosc_base64(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn base64_urlsafe_decode(tekst: &str) -> Option<Vec<u8>> {
    let mut sextety = Vec::new();
    for b in tekst.bytes() {
        if b == b'=' {
            continue;
        }
        if let Some(v) = wartosc_base64(b) {
            sextety.push(v);
        }
    }
    if sextety.len() % 4 == 1 {
        return None;
    }
    let mut wynik = Vec::with_capacity(sextety.len() / 4 * 3 + 2);
    let mut i = 0;
    while i + 4 <= sextety.len() {
        let a = sextety[i];
        let b = sextety[i + 1];
        let c = sextety[i + 2];
        let d = sextety[i + 3];
        wynik.push((a << 2) | (b >> 4));
        wynik.push((b << 4) | (c >> 2));
        wynik.push((c << 6) | d);
        i += 4;
    }
    match sextety.len() - i {
        0 => {}
        2 => {
            let a = sextety[i];
            let b = sextety[i + 1];
            wynik.push((a << 2) | (b >> 4));
        }
        3 => {
            let a = sextety[i];
            let b = sextety[i + 1];
            let c = sextety[i + 2];
            wynik.push((a << 2) | (b >> 4));
            wynik.push((b << 4) | (c >> 2));
        }
        _ => return None,
    }
    Some(wynik)
}

fn int_z_json(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                if !f.is_finite() || f < i64::MIN as f64 || f >= 9_223_372_036_854_775_808.0 {
                    None
                } else {
                    Some(f.trunc() as i64)
                }
            }
        }
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

/// Data z pola `exp` tokenu JWT (bez sprawdzania podpisu: tylko podpowiedź w komunikacie).
pub fn wygasa(t: &str) -> Option<Data> {
    let czesc = t.split('.').nth(1)?;
    let bajty = base64_urlsafe_decode(czesc)?;
    let tekst = String::from_utf8(bajty).ok()?;
    let dane: Value = jarvo_fundament::json::loads(&tekst).ok()?;
    let mapa = dane.as_object()?;
    let exp = mapa.get("exp")?;
    data_z_epoch_utc(int_z_json(exp)?)
}

/// Ostatnia zapora: token nigdy nie trafia do komunikatu.
pub fn bez_tokenu(tekst: &str, t: Option<&str>) -> String {
    match t {
        Some(t) if !t.is_empty() && t.chars().count() >= 8 => tekst.replace(t, "***"),
        _ => tekst.to_owned(),
    }
}

#[derive(Debug, Default)]
struct UrlSplit {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
}

fn poprawny_schemat(s: &str) -> bool {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn urlsplit(url: &str) -> UrlSplit {
    let bez: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let url = bez.trim_matches(|c: char| (c as u32) <= 0x20);
    let mut wynik = UrlSplit::default();
    let mut reszta = url;
    if let Some(i) = reszta.find(':')
        && i > 0
        && poprawny_schemat(&reszta[..i])
    {
        wynik.scheme = reszta[..i].to_ascii_lowercase();
        reszta = &reszta[i + 1..];
    }
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        wynik.netloc = po[..koniec].to_owned();
        reszta = &po[koniec..];
    }
    let (przed_fragmentem, fragment) = match reszta.split_once('#') {
        Some((a, b)) => (a, b),
        None => (reszta, ""),
    };
    wynik.fragment = fragment.to_owned();
    let (path, query) = match przed_fragmentem.split_once('?') {
        Some((a, b)) => (a, b),
        None => (przed_fragmentem, ""),
    };
    wynik.path = path.to_owned();
    wynik.query = query.to_owned();
    wynik
}

fn netloc_z_url(url: &str) -> String {
    urlsplit(url).netloc
}

fn hostname_z_url(url: &str) -> String {
    let netloc = netloc_z_url(url);
    let hostport = netloc.rsplit_once('@').map_or(netloc.as_str(), |(_, h)| h);
    let host = if let Some(reszta) = hostport.strip_prefix('[') {
        reszta.split_once(']').map_or(reszta, |(h, _)| h)
    } else {
        hostport.split(':').next().unwrap_or("")
    };
    host.to_lowercase()
}

fn quote_plus(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    for &b in tekst.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            wynik.push(char::from(b));
        } else if b == b' ' {
            wynik.push('+');
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    wynik
}

fn urlencode(parametry: &[(String, String)]) -> String {
    parametry
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn usun_biale_znaki(tekst: &str) -> String {
    tekst.chars().filter(|c| !system::py_isspace(*c)).collect()
}

fn retry_after(nagl: &Naglowki) -> f64 {
    match nagl.get("retry-after") {
        Some(v) => parsuj::<f64>(v).unwrap_or(0.0),
        None => 0.0,
    }
}

static WSZYSTKIE_BIALE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static LICZBA_UJEMNA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-(?:\d+|\d*\.\d+)$").unwrap());

fn blad_api(tresc: &str) -> (Option<Value>, String) {
    if let Ok(v) = jarvo_fundament::json::loads(tresc)
        && let Value::Object(mapa) = &v
    {
        let kod = mapa.get("code").filter(|x| !x.is_null()).cloned();
        let wybrane = match mapa.get("message") {
            Some(m) if prawdziwa(m) => m,
            _ => &v,
        };
        let komunikat: String = tekst_pythona(wybrane).chars().take(300).collect();
        return (kod, komunikat);
    }
    let oczyszczone = WSZYSTKIE_BIALE.replace_all(tresc, " ").into_owned();
    let komunikat: String = oczyszczone.chars().take(300).collect();
    (
        None,
        if komunikat.is_empty() {
            "pusta odpowiedź".to_owned()
        } else {
            komunikat
        },
    )
}

fn proxy_dla_url(url: &str) -> Option<ureq::Proxy> {
    let host = hostname_z_url(url);
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return None;
    }
    let no = std::env::var("no_proxy")
        .ok()
        .or_else(|| std::env::var("NO_PROXY").ok());
    if let Some(no) = no {
        for wpis in no.split(',') {
            let wpis = system::py_strip(wpis).trim_start_matches('.').to_lowercase();
            if wpis.is_empty() {
                continue;
            }
            if wpis == "*" || host == wpis || host.ends_with(&format!(".{wpis}")) {
                return None;
            }
        }
    }
    let scheme = url.split_once(':').map_or("", |(s, _)| s).to_ascii_lowercase();
    let zmienna = |nazwa: &str| std::env::var(nazwa).ok().filter(|w| !w.is_empty());
    let proxy = match scheme.as_str() {
        "https" => zmienna("https_proxy").or_else(|| zmienna("HTTPS_PROXY")),
        "http" => zmienna("http_proxy").or_else(|| {
            if std::env::var_os("REQUEST_METHOD").is_none() {
                zmienna("HTTP_PROXY")
            } else {
                None
            }
        }),
        _ => None,
    }
    .or_else(|| zmienna("all_proxy"))
    .or_else(|| zmienna("ALL_PROXY"));
    proxy.and_then(|p| ureq::Proxy::new(&p).ok())
}

struct ZadanieHttp {
    url: String,
    tok: String,
    ua: String,
    timeout: i64,
}

enum WynikHttpGet {
    Odpowiedz {
        kod: u16,
        surowe: Vec<u8>,
        naglowki: Naglowki,
    },
    HttpBlad {
        kod: u16,
        surowe: Vec<u8>,
        naglowki: Naglowki,
    },
    ZaDuza,
    BladSieci(String),
}

fn naglowki_odpowiedzi(odp: &ureq::Response) -> Naglowki {
    let mut naglowki = Naglowki::new();
    if let Some(v) = odp.header("retry-after") {
        naglowki.insert("retry-after".to_owned(), v.to_owned());
    }
    naglowki
}

fn wyslij_http(zadanie: ZadanieHttp) -> WynikHttpGet {
    let mut budowniczy = ureq::AgentBuilder::new().redirects(0);
    let czas = fundament::limit_czasu(zadanie.timeout as f64);
    if !czas.is_zero() {
        budowniczy = budowniczy.timeout_connect(czas).timeout_read(czas).timeout_write(czas);
    }
    if let Some(proxy) = proxy_dla_url(&zadanie.url) {
        budowniczy = budowniczy.proxy(proxy);
    }
    let agent = budowniczy.build();
    let req = agent
        .get(&zadanie.url)
        .set("User-Agent", &zadanie.ua)
        .set("Accept", "application/json")
        .set("Authorization", &format!("Bearer {}", zadanie.tok));
    match req.call() {
        Ok(odp) => {
            let kod = odp.status();
            let naglowki = naglowki_odpowiedzi(&odp);
            if (200..300).contains(&kod) {
                let limit = MAX_MB * 1_000_000;
                let mut surowe = Vec::new();
                let mut czytnik = odp.into_reader().take(limit as u64 + 1);
                match czytnik.read_to_end(&mut surowe) {
                    Ok(_) if surowe.len() > limit => WynikHttpGet::ZaDuza,
                    Ok(_) => WynikHttpGet::Odpowiedz { kod, surowe, naglowki },
                    Err(e) => WynikHttpGet::BladSieci(e.to_string()),
                }
            } else {
                let mut surowe = Vec::new();
                let mut czytnik = odp.into_reader().take(200_000);
                match czytnik.read_to_end(&mut surowe) {
                    Ok(_) => WynikHttpGet::HttpBlad { kod, surowe, naglowki },
                    Err(e) => WynikHttpGet::BladSieci(e.to_string()),
                }
            }
        }
        Err(ureq::Error::Status(kod, odp)) => {
            let naglowki = naglowki_odpowiedzi(&odp);
            let mut surowe = Vec::new();
            let mut czytnik = odp.into_reader().take(200_000);
            match czytnik.read_to_end(&mut surowe) {
                Ok(_) => WynikHttpGet::HttpBlad { kod, surowe, naglowki },
                Err(e) => WynikHttpGet::BladSieci(e.to_string()),
            }
        }
        Err(ureq::Error::Transport(t)) => WynikHttpGet::BladSieci(t.to_string()),
    }
}

fn czekaj_na_wynik<T>(rx: &mpsc::Receiver<T>, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<T, BladCeidg> {
    loop {
        fundament::sprawdz_przerwanie(przerwanie)?;
        match rx.recv_timeout(fundament::KROK_PRZERWANIA) {
            Ok(wynik) => return Ok(wynik),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(BladCeidg::Polaczenie("połączenie przerwane".to_owned()));
            }
        }
    }
}

fn adres_loopback(url: &str) -> bool {
    let u = urlsplit(url);
    if !matches!(u.scheme.as_str(), "http" | "https") || u.netloc.is_empty() || u.netloc.contains('@') {
        return false;
    }
    let (host, port) = match u.netloc.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (u.netloc.as_str(), None),
    };
    if host != "127.0.0.1" {
        return false;
    }
    port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|n| n > 0))
}

/// Jeden GET do API: token tylko w nagłówku `Authorization: Bearer`, bez przekierowań, limit 20 MB.
pub fn http_get(
    url: &str,
    tok: &str,
    ua: &str,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikHttp, BladCeidg> {
    http_get_z_adresem(url, None, tok, ua, timeout, przerwanie)
}

/// Jeden GET do API z opcjonalnym adresem transportu (tylko pętla lokalna 127.0.0.1); błędy podają host z `url`.
pub fn http_get_z_adresem(
    url: &str,
    adres: Option<&str>,
    tok: &str,
    ua: &str,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikHttp, BladCeidg> {
    let netloc = netloc_z_url(url);
    let cel = match adres {
        Some(a) => {
            if !adres_loopback(a) {
                return Err(BladCeidg::Wartosc(format!(
                    "kontekst.adres(url) musi wskazywać pętlę lokalną 127.0.0.1: {a}"
                )));
            }
            a.to_owned()
        }
        None => url.to_owned(),
    };
    let (tx, rx) = mpsc::channel();
    let zadanie = ZadanieHttp {
        url: cel,
        tok: tok.to_owned(),
        ua: ua.to_owned(),
        timeout,
    };
    thread::spawn(move || {
        let _ = tx.send(wyslij_http(zadanie));
    });
    let wynik = match czekaj_na_wynik(&rx, przerwanie) {
        Ok(w) => w,
        Err(BladCeidg::Polaczenie(e)) => {
            return Err(BladCeidg::Polaczenie(format!("{netloc}: {e}")));
        }
        Err(e) => return Err(e),
    };
    match wynik {
        WynikHttpGet::ZaDuza => Err(BladCeidg::Polaczenie(format!(
            "CEIDG: odpowiedź większa niż {MAX_MB} MB (zawęź zapytanie)"
        ))),
        WynikHttpGet::BladSieci(komunikat) => Err(BladCeidg::Polaczenie(format!("{netloc}: {komunikat}"))),
        WynikHttpGet::Odpowiedz { kod, surowe, naglowki } | WynikHttpGet::HttpBlad { kod, surowe, naglowki } => {
            Ok((i64::from(kod), String::from_utf8_lossy(&surowe).into_owned(), naglowki))
        }
    }
}

/// Klient API CEIDG v3: token w nagłówku, przerwa między zapytaniami, ponowienia, jeden host.
#[derive(Debug)]
pub struct Klient {
    tok: String,
    baza: String,
    netloc: String,
    sciezka_api: String,
    ostatnie: Option<f64>,
}

impl Klient {
    pub fn nowy(tok: &str, srodowisko: &str) -> Result<Self, BladCeidg> {
        let baza = API
            .iter()
            .find(|(nazwa, _)| *nazwa == srodowisko)
            .map(|(_, adres)| *adres)
            .ok_or_else(|| BladCeidg::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, srodowisko.to_owned())))?;
        let u = urlsplit(baza);
        Ok(Self {
            tok: tok.to_owned(),
            baza: baza.to_owned(),
            netloc: u.netloc,
            sciezka_api: u.path,
            ostatnie: None,
        })
    }

    pub fn baza(&self) -> &str {
        &self.baza
    }

    pub fn url(&self, sciezka: &str, parametry: Option<&[(String, String)]>) -> String {
        let mut wynik = format!("{}{sciezka}", self.baza);
        if let Some(p) = parametry
            && !p.is_empty()
        {
            wynik.push('?');
            wynik.push_str(&urlencode(p));
        }
        wynik
    }

    /// Adres z `links.*` przepisany na host i ścieżkę API: token nie wychodzi poza dane.biznes.gov.pl.
    pub fn z_linku(&self, link: Option<&str>) -> Option<String> {
        let link = link.filter(|l| !l.is_empty())?;
        let czysty = usun_biale_znaki(link);
        let u = urlsplit(&czysty);
        if !u.path.starts_with(&format!("{}/", self.sciezka_api)) {
            return None;
        }
        let mut wynik = format!("https://{}{}", self.netloc, u.path);
        if !u.query.is_empty() {
            wynik.push('?');
            wynik.push_str(&u.query);
        }
        Some(wynik)
    }

    fn odstep(
        &mut self,
        kontekst: &dyn Kontekst,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladCeidg> {
        if let Some(ostatnie) = self.ostatnie {
            let zostalo = ostatnie + ODSTEP_S - kontekst.zegar()?;
            if zostalo > 0.0 {
                kontekst.sen(zostalo, przerwanie)?;
            }
        }
        self.ostatnie = Some(kontekst.zegar()?);
        Ok(())
    }

    /// JSON odpowiedzi; None przy 204 i 404 (brak danych dla kryteriów).
    pub fn get(
        &mut self,
        kontekst: &dyn Kontekst,
        url: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<Value>, BladCeidg> {
        let mut p429 = 0;
        let mut p5xx = 0usize;
        let mut p401 = 0;
        loop {
            self.odstep(kontekst, przerwanie)?;
            kontekst.licznik(PoleLicznika::Zapytania)?;
            let (kod, tresc, nagl) = match kontekst.http(url, &self.tok, 60, przerwanie) {
                Ok(w) => w,
                Err(BladCeidg::Polaczenie(e)) => {
                    kontekst.licznik(PoleLicznika::Bledy)?;
                    if p5xx < PAUZY_5XX.len() {
                        kontekst.sen(PAUZY_5XX[p5xx] as f64, przerwanie)?;
                        p5xx += 1;
                        continue;
                    }
                    let tekst = bez_tokenu(&format!("{e} (po {} próbach)", p5xx + 1), Some(&self.tok));
                    return Err(BladCeidg::Polaczenie(tekst));
                }
                Err(e) => return Err(e),
            };
            if kod == 200 {
                if system::py_strip(&tresc).is_empty() {
                    return Ok(None);
                }
                return match parsuj_json(&tresc) {
                    Ok(v) => Ok(Some(v)),
                    Err(e) => Err(BladCeidg::Polaczenie(format!("CEIDG: niepoprawny JSON ({e})"))),
                };
            }
            if kod == 204 || kod == 404 {
                return Ok(None);
            }
            kontekst.licznik(PoleLicznika::Bledy)?;
            if kod == 429 {
                let pauza = (PAUZA_429_S as f64).max(retry_after(&nagl));
                if p429 < PROBY_429 && pauza <= MAX_PAUZA_429_S as f64 {
                    kontekst.wypisz(
                        true,
                        &format!("! CEIDG: limit zapytań (429), czekam {pauza:.0} s i ponawiam\n"),
                    )?;
                    kontekst.sen(pauza, przerwanie)?;
                    p429 += 1;
                    continue;
                }
                return Err(BladCeidg::Blokada(format!(
                    "CEIDG: limit zapytań (429) po {p429} ponowieniach (1000 na godzinę); zawęź filtry i spróbuj za godzinę, nie obchodzimy limitu"
                )));
            }
            if kod == 401 {
                if p401 < 1 {
                    p401 += 1;
                    continue;
                }
                let dzis = kontekst.dzis()?;
                let wyg = wygasa(&self.tok);
                let kiedy = match wyg {
                    Some(d) if d < dzis => format!(" (wygasł {})", d.iso()),
                    _ => String::new(),
                };
                return Err(BladCeidg::Token(format!(
                    "CEIDG odrzucił token (401): zły albo wygasły{kiedy}. Wygeneruj nowy na dane.biznes.gov.pl i wpisz go ponownie. {GDZIE_TOKEN}"
                )));
            }
            if kod == 403 {
                return Err(BladCeidg::Token(format!(
                    "CEIDG: brak uprawnień do zasobu (403): token bez dostępu do API v3 albo wniosek o dostęp jeszcze niezatwierdzony; sprawdź na dane.biznes.gov.pl. {GDZIE_TOKEN}"
                )));
            }
            if kod >= 500 {
                if p5xx < PAUZY_5XX.len() {
                    kontekst.sen(PAUZY_5XX[p5xx] as f64, przerwanie)?;
                    p5xx += 1;
                    continue;
                }
                return Err(BladCeidg::Polaczenie(format!(
                    "CEIDG {kod}: błąd serwera po {} próbach; spróbuj później",
                    p5xx + 1
                )));
            }
            let (kod_api, komunikat) = blad_api(&tresc);
            return Err(BladCeidg::Zapytanie {
                kod,
                kod_api,
                komunikat: bez_tokenu(&komunikat, Some(&self.tok)),
            });
        }
    }
}

/// Filtry wyszukiwania (po normalizacji argumentów CLI).
#[derive(Debug, Clone, Default)]
pub struct Filtry {
    pub pkd: Vec<String>,
    pub miasto: Vec<String>,
    pub woj: Vec<String>,
    pub powiat: Vec<String>,
    pub gmina: Vec<String>,
    pub status: Vec<String>,
    pub od: Option<String>,
    pub do_: Option<String>,
}

impl Filtry {
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("pkd".to_owned(), lista_wartosci(&self.pkd));
        m.insert("miasto".to_owned(), lista_wartosci(&self.miasto));
        m.insert("woj".to_owned(), lista_wartosci(&self.woj));
        m.insert("powiat".to_owned(), lista_wartosci(&self.powiat));
        m.insert("gmina".to_owned(), lista_wartosci(&self.gmina));
        m.insert("status".to_owned(), lista_wartosci(&self.status));
        m.insert("od".to_owned(), self.od.clone().map_or(Value::Null, Value::String));
        m.insert("do".to_owned(), self.do_.clone().map_or(Value::Null, Value::String));
        Value::Object(m)
    }

    pub fn z_value(v: &Value) -> Result<Filtry, BladCeidg> {
        let mapa = v
            .as_object()
            .ok_or_else(|| BladCeidg::Rdzen(Blad::komunikat(Rodzaj::ZlyTyp, "filtry muszą być słownikiem")))?;
        let lista = |klucz: &str| -> Result<Vec<String>, BladCeidg> {
            let wartosc = mapa
                .get(klucz)
                .ok_or_else(|| BladCeidg::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())))?;
            match wartosc {
                Value::Array(a) => Ok(a.iter().map(tekst_pythona).collect()),
                Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
                _ => Err(BladCeidg::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("{klucz} musi być listą"),
                ))),
            }
        };
        let opcjonalny = |klucz: &str| -> Result<Option<String>, BladCeidg> {
            let wartosc = mapa
                .get(klucz)
                .ok_or_else(|| BladCeidg::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())))?;
            Ok(if prawdziwa(wartosc) {
                Some(tekst_pythona(wartosc))
            } else {
                None
            })
        };
        Ok(Filtry {
            pkd: lista("pkd")?,
            miasto: lista("miasto")?,
            woj: lista("woj")?,
            powiat: lista("powiat")?,
            gmina: lista("gmina")?,
            status: lista("status")?,
            od: opcjonalny("od")?,
            do_: opcjonalny("do")?,
        })
    }
}

fn lista_wartosci(lista: &[String]) -> Value {
    Value::Array(lista.iter().cloned().map(Value::String).collect())
}

/// Argumenty filtrów z `argparse.Namespace` albo parsera CLI.
#[derive(Debug, Clone, Default)]
pub struct FiltryArg {
    pub pkd: Option<String>,
    pub miasto: Option<String>,
    pub woj: Option<String>,
    pub powiat: Option<String>,
    pub gmina: Option<String>,
    pub status: Option<String>,
    pub od_daty: Option<String>,
    pub do_daty: Option<String>,
    pub z_pliku: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArgumentySzukaj {
    pub filtry: FiltryArg,
    pub limit: i64,
    pub srodowisko: String,
    pub bez_szczegolow: bool,
    pub o: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArgumentyFirma {
    pub z_pliku: Option<String>,
    pub nip: Option<String>,
    pub regon: Option<String>,
    pub id: Option<String>,
    pub srodowisko: String,
    pub json: bool,
    pub o: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArgumentySprawdz {
    pub srodowisko: String,
}

/// `parametry`: pary zapytania `/firmy` w kolejności pól.
pub fn parametry(filtry: &Filtry, na_strone: i64) -> Vec<(String, String)> {
    let mut p = Vec::new();
    for k in &filtry.pkd {
        p.push(("pkd".to_owned(), k.clone()));
    }
    for m in &filtry.miasto {
        p.push(("miasto".to_owned(), m.clone()));
    }
    for w in &filtry.woj {
        p.push(("wojewodztwo".to_owned(), w.to_lowercase()));
    }
    for x in &filtry.powiat {
        p.push(("powiat".to_owned(), x.clone()));
    }
    for x in &filtry.gmina {
        p.push(("gmina".to_owned(), x.clone()));
    }
    for s in &filtry.status {
        p.push(("status".to_owned(), s.clone()));
    }
    if let Some(od) = filtry.od.as_deref().filter(|s| !s.is_empty()) {
        p.push(("dataod".to_owned(), od.to_owned()));
    }
    if let Some(do_) = filtry.do_.as_deref().filter(|s| !s.is_empty()) {
        p.push(("datado".to_owned(), do_.to_owned()));
    }
    p.push(("limit".to_owned(), na_strone.to_string()));
    p
}

fn jako_obiekt(v: &Value) -> Result<&Map<String, Value>, BladCeidg> {
    v.as_object().ok_or_else(|| {
        BladCeidg::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", fundament::json::typ_pythona(v)),
        ))
    })
}

fn obiekt_lub_pusty(v: Option<&Value>) -> Result<Option<&Map<String, Value>>, BladCeidg> {
    match v {
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(inne) if prawdziwa(inne) => Err(BladCeidg::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", fundament::json::typ_pythona(inne)),
        ))),
        _ => Ok(None),
    }
}

fn tekst_wartosci(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn liczba_z_value(v: &Value) -> i64 {
    int_z_json(v).unwrap_or(0)
}

fn wycinek_do<T: Clone>(lista: &[T], limit: i64) -> Vec<T> {
    let len = lista.len() as i64;
    let koniec = if limit >= 0 {
        limit.min(len)
    } else {
        (len + limit).max(0)
    } as usize;
    lista[..koniec].to_vec()
}

/// Wpisy z `/firmy` (bez szczegółów) do `limit`, strona po stronie za `links.next`.
pub fn lista(
    kl: &mut Klient,
    filtry: &Filtry,
    limit: i64,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikListy, BladCeidg> {
    let na_strone = STRONA.min(limit.max(1));
    let mut url = Some(kl.url("/firmy", Some(&parametry(filtry, na_strone))));
    let mut wpisy: Vec<(String, Value)> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    let mut odwiedzone: HashSet<String> = HashSet::new();
    let mut w_rejestrze: i64 = 0;
    let mut strony: i64 = 0;
    let mut wiecej = false;
    while let Some(obecny) = url.clone() {
        if obecny.is_empty() || odwiedzone.contains(&obecny) {
            break;
        }
        if wpisy.len() as i64 >= limit {
            wiecej = true;
            break;
        }
        odwiedzone.insert(obecny.clone());
        let d = kl.get(kontekst, &obecny, przerwanie)?;
        strony += 1;
        let Some(d) = d else { break };
        if !prawdziwa(&d) {
            break;
        }
        let mapa = jako_obiekt(&d)?;
        let count_val = mapa.get("count").cloned().unwrap_or(Value::Null);
        let count = if prawdziwa(&count_val) {
            int_z_json(&count_val).ok_or_else(|| {
                BladCeidg::Wartosc(format!(
                    "invalid literal for int() with base 10: {}",
                    system::repr_napisu(&tekst_pythona(&count_val))
                ))
            })?
        } else {
            0
        };
        w_rejestrze = w_rejestrze.max(count);
        let partia_val = mapa.get("firmy").cloned().unwrap_or(Value::Null);
        let partia = if prawdziwa(&partia_val) {
            partia_val.as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        for f in &partia {
            let fm = jako_obiekt(f)?;
            let id_val = fm.get("id").cloned().unwrap_or(Value::Null);
            let klucz = if prawdziwa(&id_val) {
                tekst_pythona(&id_val)
            } else {
                wpisy.len().to_string()
            }
            .to_lowercase();
            if widziane.insert(klucz.clone()) {
                wpisy.push((klucz, f.clone()));
            }
        }
        let linki_val = mapa.get("links").cloned().unwrap_or(Value::Null);
        let linki = if prawdziwa(&linki_val) {
            linki_val.as_object()
        } else {
            None
        };
        let self_link = linki
            .and_then(|m| m.get("self"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona);
        let zself = kl.z_linku(self_link.as_deref());
        odwiedzone.insert(zself.unwrap_or_default());
        url = if !partia.is_empty() {
            let next_link = linki
                .and_then(|m| m.get("next"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona);
            kl.z_linku(next_link.as_deref())
        } else {
            None
        };
    }
    let dlugosc = wpisy.len() as i64;
    wiecej = wiecej || dlugosc > limit || w_rejestrze > dlugosc.min(limit);
    let mut mapa = Map::new();
    mapa.insert("w_rejestrze".to_owned(), Value::Number(w_rejestrze.into()));
    mapa.insert("strony".to_owned(), Value::Number(strony.into()));
    mapa.insert("wiecej".to_owned(), Value::Bool(wiecej));
    let wartosci: Vec<Value> = wpisy.into_iter().map(|(_, v)| v).collect();
    Ok((wycinek_do(&wartosci, limit), Value::Object(mapa)))
}

/// Pełne wpisy z `/firma?ids=…` partiami; za dużą partię dzielimy na pół.
pub fn szczegoly(
    kl: &mut Klient,
    ids: &[String],
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Map<String, Value>, BladCeidg> {
    let mut out = Map::new();
    let mut i = 0usize;
    let mut partia = PARTIA_IDS;
    while i < ids.len() {
        let koniec = (i + partia).min(ids.len());
        let kawalek = &ids[i..koniec];
        let parametry: Vec<(String, String)> = kawalek.iter().map(|x| ("ids".to_owned(), x.clone())).collect();
        let url = kl.url("/firma", Some(&parametry));
        match kl.get(kontekst, &url, przerwanie) {
            Err(BladCeidg::Zapytanie { kod_api, .. })
                if matches!(kod_api.as_ref(), Some(Value::String(s)) if s == "NIEPOPRAWNA_ILOSC_IDENTYFIKATOROW")
                    && kawalek.len() > 1 =>
            {
                partia = (kawalek.len() / 2).max(1);
                continue;
            }
            Err(e) => return Err(e),
            Ok(d) => {
                let firma_val = match d {
                    Some(Value::Object(mapa)) => mapa.get("firma").cloned().unwrap_or(Value::Null),
                    Some(inne) if prawdziwa(&inne) => {
                        return Err(BladCeidg::Rdzen(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!(
                                "'{}' object has no attribute 'get'",
                                fundament::json::typ_pythona(&inne)
                            ),
                        )));
                    }
                    _ => Value::Null,
                };
                let firmy = if prawdziwa(&firma_val) {
                    firma_val.as_array().cloned().unwrap_or_default()
                } else {
                    Vec::new()
                };
                for f in firmy {
                    if let Value::Object(fm) = &f
                        && let Some(id) = fm.get("id")
                        && prawdziwa(id)
                    {
                        out.insert(tekst_pythona(id).to_lowercase(), f.clone());
                    }
                }
            }
        }
        i += kawalek.len();
    }
    Ok(out)
}

/// Surowe wpisy (lista, a gdy `pelne`, podmienione na szczegóły) i statystyki.
pub fn szukaj(
    kl: &mut Klient,
    filtry: &Filtry,
    limit: i64,
    pelne: bool,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikListy, BladCeidg> {
    let (wpisy, mut staty) = lista(kl, filtry, limit, kontekst, przerwanie)?;
    if pelne && !wpisy.is_empty() {
        let ids: Vec<String> = wpisy
            .iter()
            .filter_map(|f| {
                f.as_object()
                    .and_then(|m| m.get("id"))
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
            })
            .collect();
        let dane = szczegoly(kl, &ids, kontekst, przerwanie)?;
        let nowe: Vec<Value> = wpisy
            .iter()
            .map(|f| {
                let id = f
                    .as_object()
                    .and_then(|m| m.get("id"))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned())
                    .to_lowercase();
                dane.get(&id).cloned().unwrap_or_else(|| f.clone())
            })
            .collect();
        if let Value::Object(mapa) = &mut staty {
            mapa.insert("szczegoly".to_owned(), Value::Number(dane.len().into()));
        }
        return Ok((nowe, staty));
    }
    Ok((wpisy, staty))
}

/// Wpis po NIP, REGON albo identyfikatorze.
pub fn firma(
    kl: &mut Klient,
    nip: Option<&str>,
    regon: Option<&str>,
    id_: Option<&str>,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, BladCeidg> {
    let url = if let Some(id) = id_.filter(|s| !s.is_empty()) {
        kl.url(&format!("/firma/{id}"), None)
    } else if let Some(nip) = nip.filter(|s| !s.is_empty()) {
        kl.url("/firma", Some(&[("nip".to_owned(), nip.to_owned())]))
    } else {
        kl.url("/firma", Some(&[("regon".to_owned(), regon.unwrap_or("").to_owned())]))
    };
    let d = kl.get(kontekst, &url, przerwanie)?;
    let firma_val = match d {
        Some(Value::Object(mapa)) => mapa.get("firma").cloned().unwrap_or(Value::Null),
        Some(inne) if prawdziwa(&inne) => {
            return Err(BladCeidg::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!(
                    "'{}' object has no attribute 'get'",
                    fundament::json::typ_pythona(&inne)
                ),
            )));
        }
        _ => Value::Null,
    };
    if !prawdziwa(&firma_val) {
        return Ok(Vec::new());
    }
    match firma_val {
        Value::Array(a) => Ok(a),
        _ => Err(BladCeidg::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "pole firma musi być listą",
        ))),
    }
}

/// Zapisana odpowiedź `/firmy` albo `/firma` (offline, bez tokenu); stan na dzień = data pliku.
pub fn z_pliku(plik: &str) -> Result<WynikPliku, BladCeidg> {
    let p = system::pathlib(OsStr::new(plik));
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) => {
            let opis = zrodlo
                .raw_os_error()
                .map(system::opis_bledu)
                .unwrap_or_else(|| zrodlo.to_string());
            return Err(BladCeidg::Wartosc(format!("--z-pliku {plik}: {opis}")));
        }
        Err(e @ (Blad::Utf8 { .. } | Blad::Json { .. })) => {
            return Err(BladCeidg::Wartosc(format!("--z-pliku {plik}: niepoprawny JSON ({e})")));
        }
        Err(e) => return Err(BladCeidg::Rdzen(e)),
    };
    let d = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Err(BladCeidg::Wartosc(format!("--z-pliku {plik}: niepoprawny JSON ({e})")));
        }
    };
    let wpisy = match d {
        Value::Array(a) => a,
        Value::Object(mapa) => {
            let wybrane = match mapa.get("firma") {
                Some(v) if prawdziwa(v) => Some(v),
                _ => match mapa.get("firmy") {
                    Some(v) if prawdziwa(v) => Some(v),
                    _ => None,
                },
            };
            match wybrane {
                Some(Value::Array(a)) => a.clone(),
                Some(inne) => {
                    return Err(BladCeidg::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("oczekiwano listy wpisów, jest {}", fundament::json::typ_pythona(inne)),
                    )));
                }
                None => Vec::new(),
            }
        }
        inne => {
            return Err(BladCeidg::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!(
                    "'{}' object has no attribute 'get'",
                    fundament::json::typ_pythona(&inne)
                ),
            )));
        }
    };
    let meta = fs::metadata(&p).map_err(|e| BladCeidg::Rdzen(Blad::systemu(e, &p)))?;
    let zmodyfikowany = meta.modified().map_err(|e| BladCeidg::Rdzen(Blad::systemu(e, &p)))?;
    let sek = match zmodyfikowany.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let stan = data_z_epoch_lokalny(sek).iso();
    Ok((wpisy, stan))
}

fn pkd(kod: Option<&Value>) -> Option<String> {
    let tekst = tekst_wartosci(kod);
    let k: String = tekst
        .chars()
        .filter(|c| !system::py_isspace(*c) && *c != '.')
        .collect::<String>()
        .to_uppercase();
    if pasuje_pkd_re(&k) {
        let znaki: Vec<char> = k.chars().collect();
        Some(format!(
            "{}.{}.{}",
            znaki[0..2].iter().collect::<String>(),
            znaki[2..4].iter().collect::<String>(),
            znaki[4..].iter().collect::<String>()
        ))
    } else if k.is_empty() {
        None
    } else {
        Some(k)
    }
}

fn pasuje_pkd_re(k: &str) -> bool {
    let bez_konca = k.strip_suffix('\n').unwrap_or(k);
    let znaki: Vec<char> = bez_konca.chars().collect();
    znaki.len() == 5 && znaki[..4].iter().all(|c| wartosc_cyfry(*c).is_some()) && znaki[4].is_ascii_uppercase()
}

fn pasuje_guid(id: &str) -> bool {
    let bez_konca = id.strip_suffix('\n').unwrap_or(id);
    let b = bez_konca.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &z) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if z != b'-' {
                return false;
            }
        } else if !z.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn data_pole(v: Option<&Value>) -> Value {
    match v {
        Some(v) if prawdziwa(v) => Value::String(tekst_pythona(v).chars().take(10).collect()),
        _ => Value::Null,
    }
}

fn usun_nie_cyfry(tekst: &str) -> String {
    tekst.chars().filter(|c| wartosc_cyfry(*c).is_some()).collect()
}

/// Biała lista pól wpisu CEIDG: tylko to, co potrzebne do leada.
pub fn normalizuj(f: &Value, stan_na: &str, lowca: &dyn Lowca) -> Result<Value, BladCeidg> {
    let fm = jako_obiekt(f)?;
    let adr = obiekt_lub_pusty(fm.get("adresDzialalnosci"))?;
    let wl = obiekt_lub_pusty(fm.get("wlasciciel"))?;
    let gl = obiekt_lub_pusty(fm.get("pkdGlowny"))?;
    let mut kody: Vec<String> = Vec::new();
    if let Some(Value::Array(lista)) = fm.get("pkd") {
        for p in lista {
            let pm = jako_obiekt(p)?;
            if let Some(kod) = pm.get("kod")
                && prawdziwa(kod)
                && let Some(k) = pkd(Some(kod))
                && !kody.contains(&k)
            {
                kody.push(k);
            }
        }
    }
    let glowny = pkd(gl.and_then(|m| m.get("kod"))).or_else(|| kody.first().cloned());
    let email_tekst = tekst_wartosci(fm.get("email"));
    let email = lowca
        .email_znajdz(&email_tekst)?
        .map(|(lokal, domena)| format!("{lokal}@{domena}").to_lowercase());
    let telefon_tekst = tekst_wartosci(fm.get("telefon"));
    let telefon = lowca.telefony(&telefon_tekst)?.into_iter().next();
    let www_surowy = tekst_wartosci(fm.get("www"));
    let www = system::py_strip(&www_surowy).to_lowercase();
    let www = if www.contains('.') && !www.contains(' ') {
        Some(www)
    } else {
        None
    };
    let id_ = fm.get("id").filter(|v| prawdziwa(v)).map(tekst_pythona);
    let nazwa_surowa = tekst_wartosci(fm.get("nazwa"));
    let nazwa_slowa: Vec<&str> = system::py_split(&nazwa_surowa).collect();
    let nazwa = if nazwa_slowa.is_empty() {
        None
    } else {
        Some(nazwa_slowa.join(" "))
    };
    let nip_tekst = tekst_wartosci(wl.and_then(|m| m.get("nip")));
    let nip = lowca.nip(&nip_tekst)?;
    let regon_tekst = tekst_wartosci(wl.and_then(|m| m.get("regon")));
    let regon_cyfry = usun_nie_cyfry(&regon_tekst);
    let regon = if regon_cyfry.is_empty() {
        None
    } else {
        Some(regon_cyfry)
    };
    let woj_tekst = tekst_wartosci(adr.and_then(|m| m.get("wojewodztwo")));
    let woj = woj_tekst.to_uppercase();
    let woj = if woj.is_empty() {
        Value::Null
    } else {
        Value::String(woj)
    };
    let email_typ = match &email {
        Some(e) => Some(lowca.typ_emaila(e)?),
        None => None,
    };
    let pelne = ["pkd", "pkdGlowny", "telefon", "email", "www", "rokPkd"]
        .iter()
        .any(|k| fm.contains_key(*k));
    let zrodlo = match &id_ {
        Some(id) if pasuje_guid(id) => WPIS.replacen("{}", id, 1),
        _ => WYSZUKIWARKA.to_owned(),
    };
    let pkd_inne: Vec<Value> = kody
        .iter()
        .filter(|k| glowny.as_deref() != Some(k.as_str()))
        .cloned()
        .map(Value::String)
        .collect();
    let mut m = Map::new();
    m.insert("id".to_owned(), id_.map_or(Value::Null, Value::String));
    m.insert("nazwa".to_owned(), nazwa.map_or(Value::Null, Value::String));
    m.insert("nip".to_owned(), nip.map_or(Value::Null, Value::String));
    m.insert("regon".to_owned(), regon.map_or(Value::Null, Value::String));
    m.insert("status".to_owned(), fm.get("status").cloned().unwrap_or(Value::Null));
    m.insert("data_rozpoczecia".to_owned(), data_pole(fm.get("dataRozpoczecia")));
    m.insert("data_zawieszenia".to_owned(), data_pole(fm.get("dataZawieszenia")));
    m.insert("data_wznowienia".to_owned(), data_pole(fm.get("dataWznowienia")));
    m.insert(
        "miejscowosc".to_owned(),
        adr.and_then(|m| m.get("miasto")).cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "gmina".to_owned(),
        adr.and_then(|m| m.get("gmina")).cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "powiat".to_owned(),
        adr.and_then(|m| m.get("powiat")).cloned().unwrap_or(Value::Null),
    );
    m.insert("woj".to_owned(), woj);
    m.insert("pkd".to_owned(), glowny.map_or(Value::Null, Value::String));
    m.insert(
        "pkd_opis".to_owned(),
        gl.and_then(|m| m.get("nazwa")).cloned().unwrap_or(Value::Null),
    );
    m.insert("pkd_inne".to_owned(), Value::Array(pkd_inne));
    m.insert("rok_pkd".to_owned(), fm.get("rokPkd").cloned().unwrap_or(Value::Null));
    m.insert("email".to_owned(), email.map_or(Value::Null, Value::String));
    m.insert("email_typ".to_owned(), email_typ.map_or(Value::Null, Value::String));
    m.insert("telefon".to_owned(), telefon.map_or(Value::Null, Value::String));
    m.insert("www".to_owned(), www.map_or(Value::Null, Value::String));
    m.insert("pelne".to_owned(), Value::Bool(pelne));
    m.insert("zrodlo".to_owned(), Value::String(zrodlo));
    m.insert("stan_na".to_owned(), Value::String(stan_na.to_owned()));
    Ok(Value::Object(m))
}

fn casefold(s: &str) -> String {
    s.to_lowercase()
}

/// Filtry sprawdzone też lokalnie (offline i na wypadek luźniejszego dopasowania w API).
pub fn pasuje(f: &Value, filtry: &Filtry) -> bool {
    let Some(fm) = f.as_object() else {
        return false;
    };
    if !filtry.status.is_empty()
        && let Some(status) = fm.get("status")
        && prawdziwa(status)
    {
        let pasuje = matches!(status, Value::String(s) if filtry.status.iter().any(|x| x == s));
        if !pasuje {
            return false;
        }
    }
    if !filtry.pkd.is_empty() && fm.get("pelne").map(prawdziwa).unwrap_or(false) {
        let mut kody: HashSet<String> = HashSet::new();
        let mut dodaj = |k: &Value| {
            if prawdziwa(k) {
                kody.insert(tekst_pythona(k).replace('.', ""));
            }
        };
        if let Some(k) = fm.get("pkd") {
            dodaj(k);
        }
        if let Some(Value::Array(inne)) = fm.get("pkd_inne") {
            for k in inne {
                dodaj(k);
            }
        }
        if !kody.iter().any(|k| filtry.pkd.iter().any(|x| x == k)) {
            return false;
        }
    }
    let pola = [("miasto", "miejscowosc"), ("powiat", "powiat"), ("gmina", "gmina")];
    for (pole, klucz) in pola {
        let lista = match pole {
            "miasto" => &filtry.miasto,
            "powiat" => &filtry.powiat,
            _ => &filtry.gmina,
        };
        if !lista.is_empty()
            && let Some(wartosc) = fm.get(klucz)
            && prawdziwa(wartosc)
        {
            let wartosc = casefold(&tekst_pythona(wartosc));
            if !lista.iter().any(|x| casefold(x) == wartosc) {
                return false;
            }
        }
    }
    if !filtry.woj.is_empty()
        && let Some(woj) = fm.get("woj")
        && prawdziwa(woj)
    {
        let woj = tekst_pythona(woj);
        if !filtry.woj.iter().any(|w| w == &woj) {
            return false;
        }
    }
    if let Some(d) = fm.get("data_rozpoczecia")
        && prawdziwa(d)
    {
        let d = tekst_pythona(d);
        if let Some(od) = filtry.od.as_deref().filter(|s| !s.is_empty())
            && d.as_str() < od
        {
            return false;
        }
        if let Some(do_) = filtry.do_.as_deref().filter(|s| !s.is_empty())
            && d.as_str() > do_
        {
            return false;
        }
    }
    true
}

/// Rozpoczęcie najwyżej `NOWA_DNI` przed stanem na dzień albo w przyszłości.
pub fn nowa(f: &Value) -> bool {
    let Some(fm) = f.as_object() else {
        return false;
    };
    let (Some(stan), Some(start)) = (fm.get("stan_na"), fm.get("data_rozpoczecia")) else {
        return false;
    };
    let (Value::String(stan), Value::String(start)) = (stan, start) else {
        return false;
    };
    let (Ok(stan), Ok(start)) = (Data::z_iso(stan), Data::z_iso(start)) else {
        return false;
    };
    (stan.dni() - start.dni()) <= NOWA_DNI
}

fn pole_obowiazkowe<'a>(m: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, BladCeidg> {
    m.get(klucz)
        .ok_or_else(|| BladCeidg::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())))
}

/// Wiersz `sygnaly.jsonl` w formacie Łowcy.
pub fn sygnal(f: &Value) -> Result<Value, BladCeidg> {
    let fm = jako_obiekt(f)?;
    let jest_nowa = nowa(f);
    let pkd_opis = fm.get("pkd_opis");
    let czesc1 = if pkd_opis.map(prawdziwa).unwrap_or(false) {
        format!(": {}", tekst_pythona(pkd_opis.unwrap()).to_lowercase())
    } else {
        String::new()
    };
    let pkd = fm.get("pkd");
    let czesc2 = if pkd.map(prawdziwa).unwrap_or(false) {
        format!(" (PKD {})", tekst_pythona(pkd.unwrap()))
    } else {
        String::new()
    };
    let branza = format!("{czesc1}{czesc2}");
    let opis = if jest_nowa {
        let data_rozp = tekst_pythona(pole_obowiazkowe(fm, "data_rozpoczecia")?);
        let stan_na = tekst_pythona(pole_obowiazkowe(fm, "stan_na")?);
        let kiedy = if data_rozp > stan_na {
            "rozpocznie"
        } else {
            "rozpoczęła"
        };
        format!("{kiedy} działalność {data_rozp} (CEIDG, jednoosobowa){branza}")
    } else {
        let data_rozp = fm
            .get("data_rozpoczecia")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "?".to_owned());
        let status = fm
            .get("status")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "?".to_owned())
            .to_lowercase();
        format!("w CEIDG od {data_rozp} ({status}){branza}")
    };
    let zrodlo = pole_obowiazkowe(fm, "zrodlo")?.clone();
    let mut kontakty = Vec::new();
    if fm.get("email").map(prawdziwa).unwrap_or(false) {
        let mut k = Map::new();
        k.insert("typ".to_owned(), Value::String("email".to_owned()));
        k.insert("wartosc".to_owned(), pole_obowiazkowe(fm, "email")?.clone());
        k.insert("rodzaj".to_owned(), pole_obowiazkowe(fm, "email_typ")?.clone());
        k.insert("zrodlo".to_owned(), zrodlo.clone());
        kontakty.push(Value::Object(k));
    }
    if fm.get("telefon").map(prawdziwa).unwrap_or(false) {
        let mut k = Map::new();
        k.insert("typ".to_owned(), Value::String("telefon".to_owned()));
        k.insert("wartosc".to_owned(), pole_obowiazkowe(fm, "telefon")?.clone());
        k.insert("zrodlo".to_owned(), zrodlo.clone());
        kontakty.push(Value::Object(k));
    }
    let forma = if matches!(fm.get("status"), Some(Value::String(s)) if s == "WYLACZNIE_W_FORMIE_SPOLKI") {
        "SPÓŁKA CYWILNA (WSPÓLNIK)"
    } else {
        "JEDNOOSOBOWA DZIAŁALNOŚĆ GOSPODARCZA"
    };
    let mut firma = Map::new();
    for k in ["nazwa", "nip", "regon", "woj", "miejscowosc", "pkd", "pkd_inne", "www"] {
        firma.insert(k.to_owned(), fm.get(k).cloned().unwrap_or(Value::Null));
    }
    let mut szczegoly = Map::new();
    szczegoly.insert("rejestr".to_owned(), Value::String("CEIDG".to_owned()));
    szczegoly.insert("id".to_owned(), fm.get("id").cloned().unwrap_or(Value::Null));
    szczegoly.insert("forma".to_owned(), Value::String(forma.to_owned()));
    szczegoly.insert("status".to_owned(), fm.get("status").cloned().unwrap_or(Value::Null));
    szczegoly.insert(
        "data_rozpoczecia".to_owned(),
        fm.get("data_rozpoczecia").cloned().unwrap_or(Value::Null),
    );
    szczegoly.insert(
        "pkd_opis".to_owned(),
        fm.get("pkd_opis").cloned().unwrap_or(Value::Null),
    );
    szczegoly.insert("rok_pkd".to_owned(), fm.get("rok_pkd").cloned().unwrap_or(Value::Null));
    szczegoly.insert("powiat".to_owned(), fm.get("powiat").cloned().unwrap_or(Value::Null));
    szczegoly.insert("gmina".to_owned(), fm.get("gmina").cloned().unwrap_or(Value::Null));
    let data = match fm.get("data_rozpoczecia").filter(|v| prawdziwa(v)) {
        Some(v) => v.clone(),
        None => pole_obowiazkowe(fm, "stan_na")?.clone(),
    };
    let mut wynik = Map::new();
    wynik.insert(
        "typ".to_owned(),
        Value::String(if jest_nowa { "ceidg-nowa-firma" } else { "ceidg-firma" }.to_owned()),
    );
    wynik.insert("data".to_owned(), data);
    wynik.insert("zrodlo".to_owned(), zrodlo);
    wynik.insert("stan_na".to_owned(), pole_obowiazkowe(fm, "stan_na")?.clone());
    wynik.insert("opis".to_owned(), Value::String(opis));
    wynik.insert("firma".to_owned(), Value::Object(firma));
    wynik.insert("kontakty".to_owned(), Value::Array(kontakty));
    wynik.insert("szczegoly".to_owned(), Value::Object(szczegoly));
    Ok(Value::Object(wynik))
}

fn tekst_lub(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => domyslny.to_owned(),
    }
}

/// Jedna linia opisu wpisu do wypisania w `firma`.
pub fn linia(f: &Value) -> Result<String, BladCeidg> {
    let fm = jako_obiekt(f)?;
    let mut czesci = Vec::new();
    if fm.get("email").map(prawdziwa).unwrap_or(false) {
        czesci.push(format!(
            "e-mail {} ({})",
            tekst_pythona(pole_obowiazkowe(fm, "email")?),
            tekst_pythona(pole_obowiazkowe(fm, "email_typ")?)
        ));
    }
    if fm.get("telefon").map(prawdziwa).unwrap_or(false) {
        czesci.push(format!("tel. {}", tekst_pythona(pole_obowiazkowe(fm, "telefon")?)));
    }
    if fm.get("www").map(prawdziwa).unwrap_or(false) {
        czesci.push(format!("www {}", tekst_pythona(pole_obowiazkowe(fm, "www")?)));
    }
    let kontakt = if czesci.is_empty() {
        "brak opublikowanego kontaktu".to_owned()
    } else {
        czesci.join(" · ")
    };
    Ok(format!(
        "{} · NIP {} · {} od {} · {}, {} · PKD {} {} · {kontakt} · stan na {} · {}",
        tekst_pythona(pole_obowiazkowe(fm, "nazwa")?),
        tekst_lub(fm.get("nip"), "–"),
        tekst_lub(fm.get("status"), "?"),
        tekst_lub(fm.get("data_rozpoczecia"), "?"),
        tekst_lub(fm.get("miejscowosc"), "?"),
        tekst_lub(fm.get("woj"), "?"),
        tekst_lub(fm.get("pkd"), "–"),
        tekst_lub(fm.get("pkd_opis"), ""),
        tekst_pythona(pole_obowiazkowe(fm, "stan_na")?),
        tekst_pythona(pole_obowiazkowe(fm, "zrodlo")?),
    ))
}

fn lista_arg(arg: Option<&str>) -> Vec<String> {
    arg.unwrap_or("")
        .split(',')
        .map(|x| system::py_strip(x).to_owned())
        .filter(|x| !x.is_empty())
        .collect()
}

fn prawdziwy_tekst(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| !s.is_empty())
}

/// Filtry z argumentów; zły argument = `ValueError` z komunikatem dla agenta.
pub fn filtry_z(arg: &FiltryArg, lowca: &dyn Lowca) -> Result<Filtry, BladCeidg> {
    let mut pkd = Vec::new();
    for k in lista_arg(arg.pkd.as_deref()) {
        let n: String = k
            .chars()
            .filter(|c| !system::py_isspace(*c) && *c != '.')
            .collect::<String>()
            .to_uppercase();
        if !pasuje_pkd_re(&n) {
            return Err(BladCeidg::Wartosc(format!(
                "--pkd {k}: podaj pełne kody podklas (np. 43.31.Z), jak filtr PKD w dokumentacji API (pkd=4331Z); dział albo grupę rozpisz na podklasy (remonty i wykończenia: 43.31.Z,43.32.Z,43.33.Z,43.34.Z,43.39.Z)"
            )));
        }
        pkd.push(n);
    }
    let status: Vec<String> = lista_arg(arg.status.as_deref())
        .into_iter()
        .map(|s| s.to_uppercase())
        .collect();
    let bad: Vec<&String> = status.iter().filter(|s| !STATUSY.contains(&s.as_str())).collect();
    if !bad.is_empty() {
        let tekst: Vec<&str> = bad.iter().map(|s| s.as_str()).collect();
        return Err(BladCeidg::Wartosc(format!(
            "--status {}: dozwolone {}",
            tekst.join(","),
            STATUSY.join(", ")
        )));
    }
    let mut woj = Vec::new();
    for w in lista_arg(arg.woj.as_deref()) {
        let gora = w.to_uppercase();
        let mapowane = lowca.woj(&gora)?.unwrap_or_else(|| gora.clone());
        woj.push(mapowane);
    }
    let mut bad_woj = Vec::new();
    for w in &woj {
        if !lowca.ma_woj_kod(w)? {
            bad_woj.push(w.clone());
        }
    }
    if !bad_woj.is_empty() {
        return Err(BladCeidg::Wartosc(format!(
            "--woj {}: podaj nazwę (ŚLĄSKIE) albo kod (PL24)",
            bad_woj.join(",")
        )));
    }
    for (nazwa, d) in [("--od-daty", &arg.od_daty), ("--do-daty", &arg.do_daty)] {
        if let Some(d) = d.as_deref().filter(|s| !s.is_empty())
            && Data::z_iso(d).is_err()
        {
            return Err(BladCeidg::Wartosc(format!("{nazwa} {d}: data w formacie RRRR-MM-DD")));
        }
    }
    let filtry = Filtry {
        pkd,
        miasto: lista_arg(arg.miasto.as_deref()),
        woj,
        powiat: lista_arg(arg.powiat.as_deref()),
        gmina: lista_arg(arg.gmina.as_deref()),
        status,
        od: arg.od_daty.clone(),
        do_: arg.do_daty.clone(),
    };
    if filtry.pkd.is_empty()
        && filtry.miasto.is_empty()
        && filtry.woj.is_empty()
        && filtry.powiat.is_empty()
        && filtry.gmina.is_empty()
        && !prawdziwy_tekst(&arg.od_daty)
        && !prawdziwy_tekst(&arg.do_daty)
        && !prawdziwy_tekst(&arg.z_pliku)
    {
        return Err(BladCeidg::Wartosc(
            "podaj co najmniej jeden filtr (--pkd, --miasto, --woj, --powiat, --gmina, --od-daty): sam status to cały rejestr".to_owned(),
        ));
    }
    Ok(filtry)
}

fn zapisz(wiersze: &[Value], plik: Option<&str>, lowca: &dyn Lowca) -> Result<(), BladCeidg> {
    let sygnaly: Vec<Value> = wiersze.iter().map(sygnal).collect::<Result<Vec<_>, _>>()?;
    lowca.zapisz_jsonl(&sygnaly, plik)
}

fn wartosc_statystyki(staty: &Value, klucz: &str) -> i64 {
    staty
        .as_object()
        .and_then(|m| m.get(klucz))
        .map(liczba_z_value)
        .unwrap_or(0)
}

fn flaga_statystyki(staty: &Value, klucz: &str) -> bool {
    staty.as_object().and_then(|m| m.get(klucz)).is_some_and(prawdziwa)
}

fn ma_kontakt(f: &Value) -> bool {
    f.as_object()
        .is_some_and(|m| m.get("email").is_some_and(prawdziwa) || m.get("telefon").is_some_and(prawdziwa))
}

fn ostrzez_o_zgodzie(wynik: &[Value], kontekst: &dyn Kontekst) -> Result<(), BladCeidg> {
    if wynik.iter().any(ma_kontakt) {
        kontekst.wypisz(true, &format!("! {ZGODA}\n"))?;
    }
    Ok(())
}

/// `szukaj`: wyszukiwanie firm i zapis sygnałów.
pub fn cmd_szukaj(
    args: &ArgumentySzukaj,
    env: &impl Otoczenie,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladCeidg> {
    if args.limit < 1 {
        return Err(BladCeidg::Wartosc("--limit musi być dodatni".to_owned()));
    }
    let filtry = filtry_z(&args.filtry, kontekst)?;
    let (surowe, staty, stan) = if prawdziwy_tekst(&args.filtry.z_pliku) {
        let plik = args.filtry.z_pliku.as_deref().unwrap();
        let (surowe, stan) = z_pliku(plik)?;
        let mut mapa = Map::new();
        mapa.insert("w_rejestrze".to_owned(), Value::Number((surowe.len() as i64).into()));
        mapa.insert("wiecej".to_owned(), Value::Bool((surowe.len() as i64) > args.limit));
        let surowe = wycinek_do(&surowe, args.limit);
        (surowe, Value::Object(mapa), stan)
    } else {
        let tok = token(env)?;
        let mut kl = Klient::nowy(&tok, &args.srodowisko)?;
        let stan = kontekst.dzis()?.iso();
        let (surowe, staty) = szukaj(&mut kl, &filtry, args.limit, !args.bez_szczegolow, kontekst, przerwanie)?;
        (surowe, staty, stan)
    };
    let firmy: Vec<Value> = surowe
        .iter()
        .map(|f| normalizuj(f, &stan, kontekst))
        .collect::<Result<Vec<_>, _>>()?;
    let wynik: Vec<Value> = firmy.iter().filter(|f| pasuje(f, &filtry)).cloned().collect();
    zapisz(&wynik, args.o.as_deref(), kontekst)?;
    let nowe = wynik.iter().filter(|f| nowa(f)).count();
    let z_emailem = wynik
        .iter()
        .filter(|f| f.as_object().and_then(|m| m.get("email")).is_some_and(prawdziwa))
        .count();
    let z_telefonem = wynik
        .iter()
        .filter(|f| f.as_object().and_then(|m| m.get("telefon")).is_some_and(prawdziwa))
        .count();
    let podsumowanie = kontekst.podsumowanie()?;
    kontekst.wypisz(
        true,
        &format!(
            "✓ CEIDG szukaj (stan na {stan}): w rejestrze {}, pobrane {}, po filtrach {} → sygnałów {} (nowe firmy {nowe}), z e-mailem {z_emailem}, z telefonem {z_telefonem} ({podsumowanie})\n",
            wartosc_statystyki(&staty, "w_rejestrze"),
            firmy.len(),
            wynik.len(),
            wynik.len()
        ),
    )?;
    if flaga_statystyki(&staty, "wiecej") {
        kontekst.wypisz(
            true,
            &format!(
                "! w rejestrze więcej niż --limit {}: zawęź filtry (PKD, gmina, --od-daty) albo zwiększ --limit (50 firm ≈ 3 zapytania po {:.0} s)\n",
                args.limit, ODSTEP_S
            ),
        )?;
    }
    if args.bez_szczegolow && !prawdziwy_tekst(&args.filtry.z_pliku) {
        kontekst.wypisz(
            true,
            "! --bez-szczegolow: bez PKD z wpisu i bez kontaktu (tylko lista z /firmy)\n",
        )?;
    }
    ostrzez_o_zgodzie(&wynik, kontekst)?;
    Ok(0)
}

fn bez_pelne(f: &Value) -> Value {
    let Some(mapa) = f.as_object() else {
        return f.clone();
    };
    let mut wynik = Map::new();
    for (k, v) in mapa {
        if k != "pelne" {
            wynik.insert(k.clone(), v.clone());
        }
    }
    Value::Object(wynik)
}

/// `firma`: wpis po NIP, REGON albo identyfikatorze.
pub fn cmd_firma(
    args: &ArgumentyFirma,
    env: &impl Otoczenie,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladCeidg> {
    let (surowe, stan) = if prawdziwy_tekst(&args.z_pliku) {
        z_pliku(args.z_pliku.as_deref().unwrap())?
    } else {
        if !prawdziwy_tekst(&args.nip) && !prawdziwy_tekst(&args.regon) && !prawdziwy_tekst(&args.id) {
            return Err(BladCeidg::Wartosc(
                "podaj --nip, --regon albo --id (albo --z-pliku)".to_owned(),
            ));
        }
        let nip = if prawdziwy_tekst(&args.nip) {
            kontekst.nip(args.nip.as_deref().unwrap())?
        } else {
            None
        };
        if prawdziwy_tekst(&args.nip) && nip.is_none() {
            return Err(BladCeidg::Wartosc(format!(
                "--nip {}: niepoprawny NIP (suma kontrolna)",
                args.nip.as_deref().unwrap()
            )));
        }
        let regon = usun_nie_cyfry(args.regon.as_deref().unwrap_or(""));
        if prawdziwy_tekst(&args.regon) && !matches!(regon.chars().count(), 9 | 14) {
            return Err(BladCeidg::Wartosc(format!(
                "--regon {}: REGON ma 9 albo 14 cyfr",
                args.regon.as_deref().unwrap()
            )));
        }
        if prawdziwy_tekst(&args.id) && !pasuje_guid(args.id.as_deref().unwrap()) {
            return Err(BladCeidg::Wartosc(format!(
                "--id {}: identyfikator wpisu CEIDG to GUID (np. 9D2531B1-6DED-4538-95EA-22FF2C7D2E20)",
                args.id.as_deref().unwrap()
            )));
        }
        let tok = token(env)?;
        let mut kl = Klient::nowy(&tok, &args.srodowisko)?;
        let stan = kontekst.dzis()?.iso();
        let regon_param = if regon.is_empty() { None } else { Some(regon.as_str()) };
        let surowe = firma(
            &mut kl,
            nip.as_deref(),
            regon_param,
            args.id.as_deref(),
            kontekst,
            przerwanie,
        )?;
        (surowe, stan)
    };
    let firmy: Vec<Value> = surowe
        .iter()
        .map(|f| normalizuj(f, &stan, kontekst))
        .collect::<Result<Vec<_>, _>>()?;
    if firmy.is_empty() {
        kontekst.wypisz(true, "✗ brak wpisu w CEIDG (jeśli to spółka, sprawdź KRS: krs.py)\n")?;
        return Ok(1);
    }
    for f in &firmy {
        if args.json {
            let linia = dumps(&bez_pelne(f), false, false, None);
            kontekst.wypisz(false, &format!("{linia}\n"))?;
        } else {
            let linia = linia(f)?;
            kontekst.wypisz(false, &format!("{linia}\n"))?;
        }
    }
    if prawdziwy_tekst(&args.o) {
        zapisz(&firmy, args.o.as_deref(), kontekst)?;
        kontekst.wypisz(
            true,
            &format!("✓ {} wpisów → {}\n", firmy.len(), args.o.as_deref().unwrap()),
        )?;
    }
    ostrzez_o_zgodzie(&firmy, kontekst)?;
    Ok(0)
}

/// `sprawdz`: jedno zapytanie, czy token działa.
pub fn cmd_sprawdz(
    args: &ArgumentySprawdz,
    env: &impl Otoczenie,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladCeidg> {
    let tok = token(env)?;
    let mut kl = Klient::nowy(&tok, &args.srodowisko)?;
    let url = kl.url("/firmy", Some(&[("nip".to_owned(), TEST_NIP.to_owned())]));
    kl.get(kontekst, &url, przerwanie)?;
    let wyg = wygasa(&tok);
    let dopisek = match wyg {
        Some(d) => format!(" (ważny do {})", d.iso()),
        None => String::new(),
    };
    kontekst.wypisz(
        false,
        &format!("✓ CEIDG odpowiada, token działa{dopisek} ({})\n", kl.baza()),
    )?;
    Ok(0)
}

/// Wynik `main_cli` dla wiązania.
#[derive(Debug)]
pub enum WynikMain {
    Kod(i32),
    Pomoc(String),
    BladArgumentow(String),
}

fn podstaw_prog(szablon: &str, prog: &str) -> String {
    szablon.replace("{prog}", prog)
}

fn usage(szablon: &str, prog: &str) -> String {
    let pelny = podstaw_prog(szablon, prog);
    pelny.split_once("\n\n").map_or(pelny.clone(), |(u, _)| u.to_owned())
}

fn blad_argumentu(szablon: &str, prog: &str, komenda: Option<&str>, tekst: &str) -> String {
    let uzycie = usage(szablon, prog);
    let przedrostek = match komenda {
        Some(k) => format!("{prog} {k}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}\n{przedrostek}: error: {tekst}\n")
}

fn brak_wartosci(prog: &str, szablon: &str, komenda: Option<&str>, opcja: &str) -> String {
    blad_argumentu(
        szablon,
        prog,
        komenda,
        &format!("argument {opcja}: expected one argument"),
    )
}

#[derive(Debug)]
enum Polecenie {
    Szukaj(ArgumentySzukaj),
    Firma(ArgumentyFirma),
    Sprawdz(ArgumentySprawdz),
}

fn wyglada_na_opcje(tekst: &str) -> bool {
    tekst.len() > 1 && tekst.starts_with('-') && !LICZBA_UJEMNA.is_match(tekst)
}

fn pobierz_opcje(
    iterator: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    wbudowana: Option<String>,
    blad: impl FnOnce() -> String,
) -> Result<String, String> {
    if let Some(w) = wbudowana {
        return Ok(w);
    }
    if let Some(nastepny) = iterator.peek()
        && !wyglada_na_opcje(nastepny.as_str())
    {
        return Ok(iterator.next().cloned().unwrap_or_default());
    }
    Err(blad())
}

fn sprawdz_srodowisko(prog: &str, szablon: &str, komenda: &str, wartosc: &str) -> Result<String, String> {
    if API.iter().any(|(n, _)| *n == wartosc) {
        Ok(wartosc.to_owned())
    } else {
        Err(blad_argumentu(
            szablon,
            prog,
            Some(komenda),
            &format!(
                "argument --srodowisko: invalid choice: {} (choose from 'produkcja', 'test')",
                system::repr_napisu(wartosc)
            ),
        ))
    }
}

fn parsuj_szukaj(prog: &str, reszta: &[String]) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_SZUKAJ;
    let mut filtry = FiltryArg {
        status: Some("AKTYWNY".to_owned()),
        ..FiltryArg::default()
    };
    let mut limit: i64 = 100;
    let mut srodowisko = "produkcja".to_owned();
    let mut bez_szczegolow = false;
    let mut o: Option<String> = None;
    let mut iterator = reszta.iter().peekable();
    let mut extras: Vec<String> = Vec::new();
    while let Some(arg) = iterator.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Err(podstaw_prog(POMOC_SZUKAJ, prog)));
        }
        if let Some(w) = arg.strip_prefix("-o")
            && !w.is_empty()
        {
            o = Some(w.strip_prefix('=').unwrap_or(w).to_owned());
            continue;
        }
        let (nazwa, wbudowana) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        let mut pobierz = |nazwa: &str, wbudowana: Option<String>| {
            pobierz_opcje(&mut iterator, wbudowana, || {
                brak_wartosci(prog, szablon, Some("szukaj"), nazwa)
            })
        };
        match nazwa {
            "--srodowisko" => {
                let w = pobierz(nazwa, wbudowana)?;
                srodowisko = sprawdz_srodowisko(prog, szablon, "szukaj", &w)?;
            }
            "--z-pliku" => {
                filtry.z_pliku = Some(pobierz(nazwa, wbudowana)?);
            }
            "-o" => {
                o = Some(pobierz(nazwa, wbudowana)?);
            }
            "--pkd" => {
                filtry.pkd = Some(pobierz(nazwa, wbudowana)?);
            }
            "--miasto" => {
                filtry.miasto = Some(pobierz(nazwa, wbudowana)?);
            }
            "--woj" => {
                filtry.woj = Some(pobierz(nazwa, wbudowana)?);
            }
            "--powiat" => {
                filtry.powiat = Some(pobierz(nazwa, wbudowana)?);
            }
            "--gmina" => {
                filtry.gmina = Some(pobierz(nazwa, wbudowana)?);
            }
            "--status" => {
                filtry.status = Some(pobierz(nazwa, wbudowana)?);
            }
            "--od-daty" => {
                filtry.od_daty = Some(pobierz(nazwa, wbudowana)?);
            }
            "--do-daty" => {
                filtry.do_daty = Some(pobierz(nazwa, wbudowana)?);
            }
            "--limit" => {
                let w = pobierz(nazwa, wbudowana)?;
                limit = parsuj::<i64>(&w).ok_or_else(|| {
                    blad_argumentu(
                        szablon,
                        prog,
                        Some("szukaj"),
                        &format!("argument --limit: invalid int value: {}", system::repr_napisu(&w)),
                    )
                })?;
            }
            "--bez-szczegolow" => {
                bez_szczegolow = true;
            }
            _ => extras.push(arg.clone()),
        }
    }
    if !extras.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Szukaj(ArgumentySzukaj {
        filtry,
        limit,
        srodowisko,
        bez_szczegolow,
        o,
    })))
}

fn parsuj_firma(prog: &str, reszta: &[String]) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_FIRMA;
    let mut z_pliku = None;
    let mut nip = None;
    let mut regon = None;
    let mut id = None;
    let mut srodowisko = "produkcja".to_owned();
    let mut json = false;
    let mut o = None;
    let mut iterator = reszta.iter().peekable();
    let mut extras: Vec<String> = Vec::new();
    while let Some(arg) = iterator.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Err(podstaw_prog(POMOC_FIRMA, prog)));
        }
        if let Some(w) = arg.strip_prefix("-o")
            && !w.is_empty()
        {
            o = Some(w.strip_prefix('=').unwrap_or(w).to_owned());
            continue;
        }
        let (nazwa, wbudowana) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        let mut pobierz = |nazwa: &str, wbudowana: Option<String>| {
            pobierz_opcje(&mut iterator, wbudowana, || {
                brak_wartosci(prog, szablon, Some("firma"), nazwa)
            })
        };
        match nazwa {
            "--srodowisko" => {
                let w = pobierz(nazwa, wbudowana)?;
                srodowisko = sprawdz_srodowisko(prog, szablon, "firma", &w)?;
            }
            "--z-pliku" => {
                z_pliku = Some(pobierz(nazwa, wbudowana)?);
            }
            "-o" => {
                o = Some(pobierz(nazwa, wbudowana)?);
            }
            "--nip" => {
                nip = Some(pobierz(nazwa, wbudowana)?);
            }
            "--regon" => {
                regon = Some(pobierz(nazwa, wbudowana)?);
            }
            "--id" => {
                id = Some(pobierz(nazwa, wbudowana)?);
            }
            "--json" => {
                json = true;
            }
            _ => extras.push(arg.clone()),
        }
    }
    if !extras.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Firma(ArgumentyFirma {
        z_pliku,
        nip,
        regon,
        id,
        srodowisko,
        json,
        o,
    })))
}

fn parsuj_sprawdz(prog: &str, reszta: &[String]) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_SPRAWDZ;
    let mut srodowisko = "produkcja".to_owned();
    let mut iterator = reszta.iter().peekable();
    let mut extras: Vec<String> = Vec::new();
    while let Some(arg) = iterator.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Err(podstaw_prog(POMOC_SPRAWDZ, prog)));
        }
        let (nazwa, wbudowana) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        match nazwa {
            "--srodowisko" => {
                let w = pobierz_opcje(&mut iterator, wbudowana, || {
                    brak_wartosci(prog, szablon, Some("sprawdz"), nazwa)
                })?;
                srodowisko = sprawdz_srodowisko(prog, szablon, "sprawdz", &w)?;
            }
            _ => extras.push(arg.clone()),
        }
    }
    if !extras.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Sprawdz(ArgumentySprawdz { srodowisko })))
}

fn parsuj_argv(argv: &[String], prog: &str) -> Result<Result<Polecenie, String>, String> {
    let Some(pierwszy) = argv.first() else {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            "the following arguments are required: cmd",
        ));
    };
    if pierwszy == "-h" || pierwszy == "--help" {
        return Ok(Err(podstaw_prog(POMOC_TOP, prog)));
    }
    let reszta = &argv[1..];
    match pierwszy.as_str() {
        "szukaj" => parsuj_szukaj(prog, reszta),
        "firma" => parsuj_firma(prog, reszta),
        "sprawdz" => parsuj_sprawdz(prog, reszta),
        _ => Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'szukaj', 'firma', 'sprawdz')",
                system::repr_napisu(pierwszy)
            ),
        )),
    }
}

/// Polecenie CLI: parser, komenda i kody wyjścia jak w Pythonie.
pub fn main_cli(
    argv: &[String],
    prog: &str,
    env: &impl Otoczenie,
    kontekst: &dyn Kontekst,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladCeidg> {
    let polecenie = match parsuj_argv(argv, prog) {
        Ok(Ok(p)) => p,
        Ok(Err(tekst)) => return Ok(WynikMain::Pomoc(tekst)),
        Err(tekst) => return Ok(WynikMain::BladArgumentow(tekst)),
    };
    let wynik = match polecenie {
        Polecenie::Szukaj(args) => cmd_szukaj(&args, env, kontekst, przerwanie),
        Polecenie::Firma(args) => cmd_firma(&args, env, kontekst, przerwanie),
        Polecenie::Sprawdz(args) => cmd_sprawdz(&args, env, kontekst, przerwanie),
    };
    match wynik {
        Ok(kod) => Ok(WynikMain::Kod(kod)),
        Err(BladCeidg::Token(e) | BladCeidg::Wartosc(e)) => {
            kontekst.wypisz(true, &format!("✗ {e}\n"))?;
            Ok(WynikMain::Kod(2))
        }
        Err(BladCeidg::Blokada(e)) => {
            kontekst.wypisz(true, &format!("✗ blokada: {e}\n"))?;
            Ok(WynikMain::Kod(3))
        }
        Err(e @ (BladCeidg::Zapytanie { .. } | BladCeidg::Polaczenie(_))) => {
            kontekst.wypisz(true, &format!("✗ {e}\n"))?;
            Ok(WynikMain::Kod(1))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::ffi::OsStr;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

    struct MockKontekst {
        odpowiedzi: RefCell<VecDeque<Result<WynikHttp, BladCeidg>>>,
        pauzy: RefCell<Vec<f64>>,
        zegar: Cell<f64>,
        dzis: Data,
        licznik: RefCell<(i64, i64)>,
        wyjscie: RefCell<(String, String)>,
    }

    impl MockKontekst {
        fn nowy(dzis: Data) -> Self {
            Self {
                odpowiedzi: RefCell::new(VecDeque::new()),
                pauzy: RefCell::new(Vec::new()),
                zegar: Cell::new(0.0),
                dzis,
                licznik: RefCell::new((0, 0)),
                wyjscie: RefCell::new((String::new(), String::new())),
            }
        }

        fn dodaj(&self, kod: i64, tresc: &str, naglowki: &[(&str, &str)]) {
            let mut nag = Naglowki::new();
            for (k, v) in naglowki {
                nag.insert((*k).to_owned(), (*v).to_owned());
            }
            self.odpowiedzi.borrow_mut().push_back(Ok((kod, tresc.to_owned(), nag)));
        }
    }

    impl Lowca for MockKontekst {
        fn ua(&self) -> Result<String, BladCeidg> {
            Ok("test-ua".to_owned())
        }

        fn licznik(&self, pole: PoleLicznika) -> Result<(), BladCeidg> {
            let mut l = self.licznik.borrow_mut();
            match pole {
                PoleLicznika::Zapytania => l.0 += 1,
                PoleLicznika::Bledy => l.1 += 1,
            }
            Ok(())
        }

        fn woj(&self, _kod: &str) -> Result<Option<String>, BladCeidg> {
            Ok(None)
        }

        fn ma_woj_kod(&self, _nazwa: &str) -> Result<bool, BladCeidg> {
            Ok(false)
        }

        fn email_znajdz(&self, _tekst: &str) -> Result<Option<(String, String)>, BladCeidg> {
            Ok(None)
        }

        fn typ_emaila(&self, _email: &str) -> Result<String, BladCeidg> {
            Ok("osobowy".to_owned())
        }

        fn telefony(&self, _tekst: &str) -> Result<Vec<String>, BladCeidg> {
            Ok(Vec::new())
        }

        fn nip(&self, _tekst: &str) -> Result<Option<String>, BladCeidg> {
            Ok(None)
        }

        fn zapisz_jsonl(&self, _wiersze: &[Value], _plik: Option<&str>) -> Result<(), BladCeidg> {
            Ok(())
        }

        fn podsumowanie(&self) -> Result<String, BladCeidg> {
            Ok("zapytań 0, z pamięci 0, błędów 0".to_owned())
        }
    }

    impl Kontekst for MockKontekst {
        fn http(
            &self,
            _url: &str,
            _tok: &str,
            _timeout: i64,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<WynikHttp, BladCeidg> {
            przerwanie().map_err(|e| BladCeidg::Rdzen(Blad::bez_sciezki(e)))?;
            self.odpowiedzi
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Err(BladCeidg::Polaczenie("brak odpowiedzi testowej".to_owned())))
        }

        fn sen(&self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladCeidg> {
            self.pauzy.borrow_mut().push(sekundy);
            self.zegar.set(self.zegar.get() + sekundy);
            przerwanie().map_err(|e| BladCeidg::Rdzen(Blad::bez_sciezki(e)))
        }

        fn zegar(&self) -> Result<f64, BladCeidg> {
            Ok(self.zegar.get())
        }

        fn dzis(&self) -> Result<Data, BladCeidg> {
            Ok(self.dzis)
        }

        fn wypisz(&self, blad: bool, tekst: &str) -> Result<(), BladCeidg> {
            let mut w = self.wyjscie.borrow_mut();
            if blad {
                w.1.push_str(tekst);
            } else {
                w.0.push_str(tekst);
            }
            Ok(())
        }
    }

    const TOKEN: &str = "token-abcdefgh";
    const JWT_STARY: &str = "eyJhbGciOiAibm9uZSJ9.eyJleHAiOjE3MDAwMDAwMDAsInN1YiI6InRlc3QifQ.podpis";
    const DZIS: Data = Data {
        rok: 2026,
        miesiac: 10,
        dzien: 5,
    };

    fn kli_token() -> Klient {
        Klient::nowy(TOKEN, "produkcja").unwrap()
    }

    #[test]
    fn token_bez_tokenu_i_wygasa_granice() {
        let brak = slownik([("CEIDG_TOKEN", OsStr::new("   "))]);
        let blad = token(&brak).unwrap_err();
        assert!(matches!(blad, BladCeidg::Token(_)));
        assert!(blad.to_string().contains("brak CEIDG_TOKEN"));
        assert!(blad.to_string().contains(GDZIE_TOKEN));

        let z_bearerem = slownik([("CEIDG_TOKEN", OsStr::new(" \"Bearer TOKEN12345\" \n"))]);
        assert_eq!(token(&z_bearerem).unwrap(), "TOKEN12345");
        let bez_cudzyslowow = slownik([("CEIDG_TOKEN", OsStr::new("x"))]);
        assert_eq!(token(&bez_cudzyslowow).unwrap(), "x");
        let goly = slownik([("CEIDG_TOKEN", OsStr::new("\"'"))]);
        assert!(token(&goly).is_err());

        assert_eq!(
            bez_tokenu("a TOKEN12345 b TOKEN12345", Some("TOKEN12345")),
            "a *** b ***"
        );
        assert_eq!(bez_tokenu("abc", Some("abc")), "abc");
        assert_eq!(bez_tokenu("abc", None), "abc");

        assert_eq!(
            wygasa(JWT_STARY),
            Some(Data {
                rok: 2023,
                miesiac: 11,
                dzien: 14
            })
        );
        assert_eq!(wygasa("bez-kropki"), None);
        assert_eq!(wygasa("a.!!!.c"), None);
        assert_eq!(wygasa("a.e30.c"), None);

        assert_eq!(Data::z_iso("2024-02-29").unwrap().iso(), "2024-02-29");
        assert!(Data::z_iso("2023-02-29").is_err());
        assert!(Data::z_iso("2026-13-01").is_err());
        assert!(Data::z_iso("2026-10-05x").is_err());
        assert_eq!(Data::z_czesci(2026, 10, 5).unwrap().iso(), "2026-10-05");
        assert!(Data::z_czesci(0, 1, 1).is_err());
        assert!(Data::z_czesci(2026, 13, 1).is_err());
        assert!(Data::z_czesci(2026, 2, 30).is_err());
    }

    #[test]
    fn http_odpowiedzi_granice_i_przerwanie() {
        assert!(adres_loopback("http://127.0.0.1:8080/api/ceidg/v3/firmy"));
        assert!(adres_loopback("https://127.0.0.1/api"));
        assert!(!adres_loopback("http://localhost:8080/api"));
        assert!(!adres_loopback("http://127.0.0.2:8080/api"));
        assert!(!adres_loopback("http://127.0.0.1@example.com/api"));
        assert!(!adres_loopback("http://127.0.0.1.evil/api"));
        assert!(!adres_loopback("http://127.0.0.1:0/api"));
        assert!(!adres_loopback("http://127.0.0.1:abc/api"));
        assert!(!adres_loopback("file://127.0.0.1/api"));
        let blad = http_get_z_adresem(
            "https://dane.biznes.gov.pl/api/ceidg/v3/firmy",
            Some("http://example.com/api"),
            TOKEN,
            "test-ua",
            1,
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(matches!(blad, BladCeidg::Wartosc(_)));

        let mut kl = kli_token();
        assert_eq!(
            kl.url(
                "/firmy",
                Some(&[
                    ("wojewodztwo".to_owned(), "śląskie".to_owned()),
                    ("limit".to_owned(), "10".to_owned())
                ])
            ),
            "https://dane.biznes.gov.pl/api/ceidg/v3/firmy?wojewodztwo=%C5%9Bl%C4%85skie&limit=10"
        );
        assert_eq!(
            kl.z_linku(Some(" https://zly.example.com/api/ceidg/v3/firmy?page=2 ")),
            Some("https://dane.biznes.gov.pl/api/ceidg/v3/firmy?page=2".to_owned())
        );
        assert_eq!(kl.z_linku(Some("https://dane.biznes.gov.pl/inne?page=2")), None);
        assert_eq!(kl.z_linku(None), None);

        let mock = MockKontekst::nowy(DZIS);
        mock.dodaj(204, "", &[]);
        mock.dodaj(404, "", &[]);
        mock.dodaj(200, "   ", &[]);
        for _ in 0..3 {
            assert_eq!(
                kl.get(&mock, "https://dane.biznes.gov.pl/api/ceidg/v3/firma", &mut || Ok(()))
                    .unwrap(),
                None
            );
        }

        let mut kl = kli_token();
        let mock = MockKontekst::nowy(DZIS);
        mock.dodaj(200, "{", &[]);
        let blad = kl
            .get(&mock, "https://dane.biznes.gov.pl/api/ceidg/v3/firma", &mut || Ok(()))
            .unwrap_err();
        assert!(matches!(blad, BladCeidg::Polaczenie(_)));
        assert!(blad.to_string().contains("niepoprawny JSON"));

        let mut kl = kli_token();
        let mock = MockKontekst::nowy(DZIS);
        mock.dodaj(429, "", &[("retry-after", "3600")]);
        let blad = kl
            .get(&mock, "https://dane.biznes.gov.pl/api/ceidg/v3/firma", &mut || Ok(()))
            .unwrap_err();
        assert!(matches!(blad, BladCeidg::Blokada(_)));
        assert!(mock.pauzy.borrow().is_empty());

        let mut kl = kli_token();
        let mock = MockKontekst::nowy(DZIS);
        mock.dodaj(429, "", &[("retry-after", "5")]);
        mock.dodaj(200, r#"{"ok":true}"#, &[]);
        let w = kl
            .get(&mock, "https://dane.biznes.gov.pl/api/ceidg/v3/firma", &mut || Ok(()))
            .unwrap();
        assert_eq!(w, Some(json!({"ok": true})));
        assert_eq!(*mock.pauzy.borrow(), vec![180.0]);

        let mut kl = kli_token();
        let mock = MockKontekst::nowy(DZIS);
        mock.dodaj(429, "", &[]);
        let wywolania = Cell::new(0);
        let mut przerwanie = || {
            wywolania.set(wywolania.get() + 1);
            if wywolania.get() > 1 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let blad = kl
            .get(&mock, "https://dane.biznes.gov.pl/api/ceidg/v3/firma", &mut przerwanie)
            .unwrap_err();
        match blad {
            BladCeidg::Rdzen(b) => {
                assert_eq!(
                    b.zrodlo_systemu().map(io::Error::kind),
                    Some(io::ErrorKind::Interrupted)
                );
            }
            inne => panic!("{inne:?}"),
        }
        assert_eq!(*mock.pauzy.borrow(), vec![180.0]);

        let (_tx, rx) = mpsc::channel::<u8>();
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl-c"));
        let blad = czekaj_na_wynik(&rx, &mut przerwanie).unwrap_err();
        match blad {
            BladCeidg::Rdzen(b) => {
                assert_eq!(
                    b.zrodlo_systemu().map(io::Error::kind),
                    Some(io::ErrorKind::Interrupted)
                );
            }
            inne => panic!("{inne:?}"),
        }
    }

    #[test]
    fn cli_blad_argumentow_i_parser_granice() {
        let mock = MockKontekst::nowy(DZIS);
        let puste_env = std::collections::HashMap::<String, std::ffi::OsString>::new();
        let pomoc = main_cli(&["--help".to_owned()], "ceidg.py", &puste_env, &mock, &mut || Ok(())).unwrap();
        match pomoc {
            WynikMain::Pomoc(tekst) => assert_eq!(tekst, podstaw_prog(POMOC_TOP, "ceidg.py")),
            inne => panic!("{inne:?}"),
        }
        let brak = main_cli(&[], "ceidg.py", &puste_env, &mock, &mut || Ok(())).unwrap();
        match brak {
            WynikMain::BladArgumentow(t) => assert!(t.contains("the following arguments are required: cmd")),
            inne => panic!("{inne:?}"),
        }
        let zle = main_cli(
            &["szukaj".to_owned(), "--srodowisko".to_owned(), "zle".to_owned()],
            "ceidg.py",
            &puste_env,
            &mock,
            &mut || Ok(()),
        )
        .unwrap();
        match zle {
            WynikMain::BladArgumentow(t) => {
                assert!(t.contains("invalid choice: 'zle' (choose from 'produkcja', 'test')"));
            }
            inne => panic!("{inne:?}"),
        }
        let brak_wartosci = main_cli(
            &["firma".to_owned(), "--nip".to_owned(), "--json".to_owned()],
            "ceidg.py",
            &puste_env,
            &mock,
            &mut || Ok(()),
        )
        .unwrap();
        match brak_wartosci {
            WynikMain::BladArgumentow(t) => assert!(t.contains("argument --nip: expected one argument")),
            inne => panic!("{inne:?}"),
        }
        let extras = main_cli(
            &["szukaj".to_owned(), "--".to_owned(), "--zly".to_owned()],
            "ceidg.py",
            &puste_env,
            &mock,
            &mut || Ok(()),
        )
        .unwrap();
        match extras {
            WynikMain::BladArgumentow(t) => assert!(t.contains("unrecognized arguments: -- --zly")),
            inne => panic!("{inne:?}"),
        }

        let polecenie = parsuj_szukaj(
            "ceidg.py",
            &[
                "--miasto".to_owned(),
                "Gliwice".to_owned(),
                "-o=plik".to_owned(),
                "--limit".to_owned(),
                "-5".to_owned(),
            ],
        )
        .unwrap()
        .unwrap();
        match polecenie {
            Polecenie::Szukaj(args) => {
                assert_eq!(args.o.as_deref(), Some("plik"));
                assert_eq!(args.limit, -5);
            }
            inne => panic!("{inne:?}"),
        }
        assert!(
            parsuj_firma("ceidg.py", &["--nip".to_owned(), "--json".to_owned()])
                .unwrap_err()
                .contains("argument --nip: expected one argument")
        );
    }

    #[test]
    fn z_pliku_bledy_plikow() {
        let katalog = Katalog::nowy();
        let zly = katalog.sciezka().join("zly.json");
        fs::write(&zly, "{").unwrap();
        let blad = z_pliku(&fundament::sciezka::tekst_sciezki(&zly)).unwrap_err();
        assert!(blad.to_string().starts_with("--z-pliku "));
        assert!(blad.to_string().contains("niepoprawny JSON"));
        let brak = z_pliku(&fundament::sciezka::tekst_sciezki(&katalog.sciezka().join("brak.json"))).unwrap_err();
        assert!(brak.to_string().starts_with("--z-pliku "));
    }
}
