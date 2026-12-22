//! Archiwum briefów w skarbcu (profiles/jarvo/scripts/briefy.py): numery B-/T-, notatka z tabelą decyzji,
//! odpowiedzi właściciela i filtrowanie spraw już ustalonych.
//!
//! Logika bez Pythona. Domyślne katalogi pochodzą z sąsiada `_sciezki` przez trait `Sciezki`: wiązanie PyO3
//! przekazuje wywołanie do rzeczywistego modułu Pythona leniwie, tylko gdy argument ścieżki jest pusty.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, wartosc_cyfry};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, zlacz, zlacz_wiele};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

pub const FOLDER: &str = "briefy";
pub const RUTYNY: [(&str, (&str, &str)); 2] = [
    ("jarvo-daily-brief", ("B", "Poranny brief")),
    ("jarvo-weekly-review", ("T", "Przegląd tygodnia")),
];
pub const DNI_OTWARTYCH: i64 = 14;
pub const DNI_USTALONYCH: i64 = 30;
pub const PROG_PODOBNE: f64 = 0.4;
pub const NIE_SLOWA: [&str; 13] = [
    "rekom", "tego", "jest", "przed", "przez", "albo", "żeby", "czy", "nadal", "aktua", "wisi", "powie", "dzięk",
];

pub const WZOR_NUMER_BRIEFU: &str = r"\b([BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2}))(?:/(\d{1,2}))?\b";
pub const WZOR_SEGMENT: &str = r"(?:^|(?<=[\n,;])|(?<=\.\s))[ \t]*(\d{1,2})(?:[ \t]*[-–.):]+[ \t]*|[ \t]+)(?=\S)";
pub const WZOR_CYTAT: &str = r#"^\s*(?:(?:>[^\n]*\n)+|\[Replying to.*?\"\]\s*\n)\s*"#;
pub const WZOR_NAGLOWEK_DECYZJI: &str = r"(czeka na ciebie|potrzebuj\w* \d+ decyzj|do decyzji|decyzje)";
pub const WZOR_POZYCJA: &str = r"^\s*(\d{1,2})[.)]\s+(.+)$";
pub const WZOR_BLOK_RAPORTU: &str = r"^(?:SEDNO\s*:|•)";
pub const WZOR_POWTORKA: &str = r"\(z ((?:B|T)-\d{4}-(?:\d{2}-\d{2}|W\d{2})/\d+)\)";
pub const WZOR_WIERSZ: &str = r"^\| ((?:B|T)-[\dW-]+/\d+) \| (.*) \| (.*) \| (.*) \| (.*) \|$";
pub const WZOR_NAZWA_WYJSCIA: &str = r"(\d{4}-\d{2}-\d{2})_(\d{2})-(\d{2})-(\d{2})\.md$";

/// Opis modułu z `profiles/jarvo/scripts/briefy.py` (treść pomocy CLI).
pub const OPIS_CLI: &str = r#"Archiwum briefów w skarbcu (folder `briefy/`, decyzja właściciela 12.11): każdy poranny brief i przegląd tygodnia
dostaje numer i notatkę z treścią i tabelą decyzji, do której Jarvo dopisuje odpowiedzi właściciela.

Numer = data: poranny brief `B-RRRR-MM-DD` (jeden na dzień roboczy), przegląd tygodnia `T-RRRR-Wtt` (tydzień ISO);
decyzja = `B-2026-11-12/3`. Notatkę pisze ten skrypt bez modelu z wyjścia rutyny Hermesa
(`<profil jarvo>/cron/output/<zadanie>/<data>.md`, sekcja `## Response`), wołany przez nadzorcę co minutę
i przez `fleet_report.py` przed każdym briefem (droga bez nadzorcy). Decyzja powtórzona w nowym briefie z dopiskiem
„(z B-…/n)” zamyka starą pozycję („→ nowy numer”), więc lista otwartych nie rośnie od powtórek.

Odpowiedź właściciela zapisuje kod, nie model (23.11 właściciel: „odpowiadam na coś, a on mnie pyta o to samo”; Jarvo
trzy dni nie wpisywał odpowiedzi z 20.11 do tabeli): hak wtyczki jarvo-wiedza woła `zapisz_odpowiedz` przy każdej
odpowiedzi na brief, a `filtruj_brief` wycina z nowego briefu pytania o sprawy już ustalone (ten sam numer w „(z …)”
albo ta sama decyzja innymi słowami, `podobne`).

    briefy.py synchronizuj                      # zapisz brakujące notatki; JSON z nowymi numerami
    briefy.py otwarte                           # decyzje bez odpowiedzi (14 dni), bez spraw już ustalonych
    briefy.py odpowiedz B-…/n "słowa"           # odpowiedź właściciela do wiersza (gdy kod jej nie przypisał)
    briefy.py zrobione B-…/n "co zrobione"      # kolumna „Co zrobione”
"#;

/// Domyślne katalogi z sąsiada `_sciezki.py`.
pub trait Sciezki {
    fn skarbiec(&self) -> Result<PathBuf, Blad>;
    fn dane(&self) -> Result<PathBuf, Blad>;
}

/// Data (rok, miesiąc, dzień) bez strefy czasowej.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

/// Czas lokalny (data i godzina).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Czas {
    pub data: Data,
    pub godzina: u32,
    pub minuta: u32,
    pub sekunda: u32,
}

/// Wynik `main`: kod wyjścia, tekst na stdout i tekst na stderr (z końcami linii jak `print`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikMain {
    pub kod: i32,
    pub wyjscie: String,
    pub bledy: String,
}

static NUMER_BRIEFU_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NUMER_BRIEFU).unwrap());
static CYTAT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?s){WZOR_CYTAT}")).unwrap());
static NAGLOWEK_DECYZJI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("(?i){WZOR_NAGLOWEK_DECYZJI}")).unwrap());
static POZYCJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POZYCJA).unwrap());
static BLOK_RAPORTU_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_BLOK_RAPORTU}")).unwrap());
static POWTORKA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POWTORKA).unwrap());
static WIERSZ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_WIERSZ).unwrap());
static NAZWA_WYJSCIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAZWA_WYJSCIA).unwrap());
static ODPOWIEDZ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^## Response\s*$").unwrap());
static BRIEF_PRZEGLAD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)brief|przegląd").unwrap());
static PORANNY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)Poranny brief|Przegląd tygodnia").unwrap());
static NUMER_NA_POCZATKU_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[BT]-[\dW-]+/\d").unwrap());
static DOPISEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(z ([^)]*)\)").unwrap());
static SLASH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/(\d{1,2})\b").unwrap());
static SLOWA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-ząćęłńóśźż0-9]{4,}").unwrap());
static TEMAT_POCZATEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\wąćęłńóśźż]+").unwrap());
static PLURAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+\s+decyzj\w*").unwrap());
static ODPOWIEDZ_NP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\**\s*Odpowiedz np\.").unwrap());

impl Data {
    pub fn now() -> Data {
        teraz_lokalny().data
    }

    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    pub fn dodaj_dni(&self, dni: i64) -> Data {
        let (rok, miesiac, dzien) = cywil_z_dni(dni_z_cywilu(self.rok, self.miesiac, self.dzien) + dni);
        Data { rok, miesiac, dzien }
    }

    pub fn roznica_dni(&self, inna: &Data) -> i64 {
        dni_z_cywilu(self.rok, self.miesiac, self.dzien) - dni_z_cywilu(inna.rok, inna.miesiac, inna.dzien)
    }

    pub fn z_iso(tekst: &str) -> Result<Data, Blad> {
        let znaki: Vec<char> = tekst.chars().collect();
        let ksztalt = znaki.len() == 10
            && znaki[4] == '-'
            && znaki[7] == '-'
            && znaki
                .iter()
                .enumerate()
                .all(|(i, z)| matches!(i, 4 | 7) || z.is_ascii_digit());
        if !ksztalt {
            return Err(blad_isoformat(tekst));
        }
        let data = Data {
            rok: tekst[0..4].parse().unwrap_or(0),
            miesiac: tekst[5..7].parse().unwrap_or(0),
            dzien: tekst[8..10].parse().unwrap_or(0),
        };
        if !poprawna_data(&data) {
            return Err(blad_isoformat(tekst));
        }
        Ok(data)
    }
}

impl Czas {
    pub fn now() -> Czas {
        teraz_lokalny()
    }

    pub fn format_data_czas(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.data.rok, self.data.miesiac, self.data.dzien, self.godzina, self.minuta
        )
    }

    pub fn format_dzien_miesiac(&self) -> String {
        format!(
            "{:02}.{:02} {:02}:{:02}",
            self.data.dzien, self.data.miesiac, self.godzina, self.minuta
        )
    }
}

fn blad_isoformat(tekst: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("Invalid isoformat string: {}", system::repr_napisu(tekst)),
    )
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

fn poprawna_data(data: &Data) -> bool {
    (1..=9999).contains(&data.rok)
        && (1..=12).contains(&data.miesiac)
        && data.dzien >= 1
        && data.dzien <= dni_w_miesiacu(data.rok, data.miesiac)
}

fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(miesiac);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = y + i64::from(miesiac <= 2);
    (rok as i32, miesiac as u32, dzien as u32)
}

fn teraz_lokalny() -> Czas {
    #[cfg(unix)]
    {
        // SAFETY: wskaźniki na lokalne struktury, time(null) i localtime_r są bezpieczne dla lokalnego bufora.
        unsafe {
            let teraz = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&teraz, &mut tm).is_null() {
                return czas_z_epoch(0);
            }
            Czas {
                data: Data {
                    rok: tm.tm_year + 1900,
                    miesiac: (tm.tm_mon + 1) as u32,
                    dzien: tm.tm_mday as u32,
                },
                godzina: tm.tm_hour as u32,
                minuta: tm.tm_min as u32,
                sekunda: tm.tm_sec as u32,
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
        Czas {
            data: Data {
                rok: i32::from(st.wYear),
                miesiac: u32::from(st.wMonth),
                dzien: u32::from(st.wDay),
            },
            godzina: u32::from(st.wHour),
            minuta: u32::from(st.wMinute),
            sekunda: u32::from(st.wSecond),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let sek = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        czas_z_epoch(sek)
    }
}

#[cfg(not(windows))]
fn czas_z_epoch(sek: i64) -> Czas {
    let dni = sek.div_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let reszta = sek.rem_euclid(86_400);
    Czas {
        data: Data { rok, miesiac, dzien },
        godzina: (reszta / 3600) as u32,
        minuta: ((reszta % 3600) / 60) as u32,
        sekunda: (reszta % 60) as u32,
    }
}

fn rutynowy(zadanie: &str) -> Option<(&'static str, &'static str)> {
    RUTYNY
        .iter()
        .find(|(nazwa, _)| *nazwa == zadanie)
        .map(|(_, dane)| *dane)
}

fn iso_tydzien(data: &Data) -> (i32, u32) {
    let dni = dni_z_cywilu(data.rok, data.miesiac, data.dzien);
    let dzien_tygodnia = (dni + 3).rem_euclid(7) + 1;
    let czwartek = dni + (4 - dzien_tygodnia);
    let (rok, _, _) = cywil_z_dni(czwartek);
    let pierwszy_stycznia = dni_z_cywilu(rok, 1, 1);
    let dzien_stycznia = (pierwszy_stycznia + 3).rem_euclid(7) + 1;
    let czwartek_tyg1 = pierwszy_stycznia + (4 - dzien_stycznia + 7) % 7;
    let tydzien = ((czwartek - czwartek_tyg1) / 7 + 1) as u32;
    (rok, tydzien)
}

fn grupa<'h>(m: &Captures<'h>, i: usize) -> &'h str {
    m.get(i).map_or("", |g| g.as_str())
}

fn parsuj_cyfry(tekst: &str) -> Result<i64, Blad> {
    parsuj::<i64>(tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(tekst)),
        )
    })
}

fn liczba_z_cyfr(tekst: &str) -> i64 {
    tekst
        .chars()
        .fold(0i64, |wynik, z| wynik * 10 + i64::from(wartosc_cyfry(z).unwrap_or(0)))
}

fn sprawdz(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz_przerwanie(przerwanie)
}

fn czytaj_scisly(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    sprawdz(przerwanie)?;
    let p = system::pathlib(p.as_os_str());
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
    sprawdz(przerwanie)?;
    Ok(tekst)
}

fn czytaj_zastepczo(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    sprawdz(przerwanie)?;
    let p = system::pathlib(p.as_os_str());
    let dane = przenosne::czytaj(&p, 10)?;
    sprawdz(przerwanie)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn zapisz_plik(plik: &Path, tekst: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz(przerwanie)?;
    let plik = system::pathlib(plik.as_os_str());
    let wynik = przenosne::zapisz_tekst(&plik, tekst, None);
    sprawdz(przerwanie)?;
    wynik
}

fn pasuje_glob(wzor: &str, nazwa: &str) -> bool {
    let czesci: Vec<&str> = wzor.split('*').collect();
    if czesci.len() == 1 {
        return wzor == nazwa;
    }
    let mut reszta = nazwa;
    let pierwsza = czesci[0];
    if !pierwsza.is_empty() {
        let Some(bez) = reszta.strip_prefix(pierwsza) else {
            return false;
        };
        reszta = bez;
    }
    let ostatnia = czesci[czesci.len() - 1];
    for czesc in &czesci[1..czesci.len() - 1] {
        let Some(i) = reszta.find(czesc) else {
            return false;
        };
        reszta = &reszta[i + czesc.len()..];
    }
    ostatnia.is_empty() || reszta.ends_with(ostatnia)
}

fn glob(katalog: &Path, wzor: &str) -> Vec<PathBuf> {
    let katalog = system::pathlib(katalog.as_os_str());
    let Ok(wpisy) = fs::read_dir(&katalog) else {
        return Vec::new();
    };
    let mut wynik: Vec<PathBuf> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if pasuje_glob(wzor, &nazwa) {
            wynik.push(system::pathlib(wpis.path().as_os_str()));
        }
    }
    wynik.sort_by_key(|p| system::normcase(p.as_os_str()).to_string_lossy().into_owned());
    wynik
}

fn stem_path(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    match nazwa.rfind('.') {
        Some(i) if i > 0 && i < nazwa.len() - 1 => nazwa[..i].to_owned(),
        _ => nazwa,
    }
}

fn czysta_linia(linia: &str) -> String {
    let krok = system::py_strip(linia);
    system::py_strip(krok.trim_matches('*')).to_owned()
}

fn komorka(tekst: &str) -> String {
    let zamienione = tekst.replace('|', "/");
    system::py_split(&zamienione).collect::<Vec<_>>().join(" ")
}

fn rutynowy_blad(zadanie: &str) -> Blad {
    Blad::komunikat(Rodzaj::BrakKlucza, zadanie.to_owned())
}

/// Numer briefu albo przeglądu tygodnia (`B-RRRR-MM-DD`, `T-RRRR-Wtt`).
pub fn identyfikator(zadanie: &str, czas: &Data) -> Result<String, Blad> {
    let (litera, _) = rutynowy(zadanie).ok_or_else(|| rutynowy_blad(zadanie))?;
    if litera == "T" {
        let (rok, tydzien) = iso_tydzien(czas);
        Ok(format!("T-{rok}-W{tydzien:02}"))
    } else {
        Ok(format!("B-{}", czas.iso()))
    }
}

/// Treść wysłana właścicielowi: sekcja `## Response` pliku wyjścia rutyny; `[SILENT]` i brak = pusto.
pub fn odpowiedz(tekst: &str) -> String {
    let tresc = match ODPOWIEDZ_RE.find(tekst) {
        Some(m) => system::py_strip(&tekst[m.end()..]),
        None => "",
    };
    if tresc.is_empty() || tresc.to_uppercase().starts_with("[SILENT]") {
        String::new()
    } else {
        tresc.to_owned()
    }
}

/// Numerowane pozycje pod nagłówkiem decyzji.
pub fn decyzje(tresc: &str) -> Vec<(i64, String)> {
    let mut wynik: Vec<(i64, String)> = Vec::new();
    let mut w_sekcji = false;
    for linia in linie(tresc) {
        let czysta = czysta_linia(linia);
        if !w_sekcji {
            w_sekcji = NAGLOWEK_DECYZJI_RE.is_match(&czysta)
                && !POZYCJA_RE.is_match(linia)
                && !BLOK_RAPORTU_RE.is_match(&czysta);
            continue;
        }
        if let Some(m) = POZYCJA_RE.captures(linia) {
            wynik.push((liczba_z_cyfr(grupa(&m, 1)), system::py_strip(grupa(&m, 2)).to_owned()));
        } else if czysta.is_empty() {
            if !wynik.is_empty() {
                break;
            }
        } else if !wynik.is_empty() && linia.chars().next().is_some_and(system::py_isspace) {
            let ostatni = wynik.last_mut().unwrap();
            ostatni.1.push(' ');
            ostatni.1.push_str(&czysta);
        } else if !wynik.is_empty() {
            break;
        }
    }
    wynik
}

/// Treść notatki Markdown briefu z tabelą decyzji.
pub fn notatka(
    numer: &str,
    zadanie: &str,
    czas: &Czas,
    tresc: &str,
    zrodlo: &str,
    poprzedni: Option<&str>,
) -> Result<String, Blad> {
    let (_, rodzaj) = rutynowy(zadanie).ok_or_else(|| rutynowy_blad(zadanie))?;
    let poz = decyzje(tresc);
    let wiersze: Vec<String> = poz
        .iter()
        .map(|(n, t)| format!("| {numer}/{n} | {} |  |  |  |", komorka(t)))
        .collect();
    let streszczenie = if poz.is_empty() {
        format!("{rodzaj} z {}, bez decyzji do podjęcia.", czas.format_data_czas())
    } else {
        format!(
            "{rodzaj} z {}: {} decyzji czeka na odpowiedź właściciela.",
            czas.format_data_czas(),
            poz.len()
        )
    };
    let data = czas.data.iso();
    let mut czesci: Vec<String> = vec![
        "---".to_owned(),
        "typ: brief".to_owned(),
        format!("tagi: [brief, {zadanie}]"),
        format!("utworzono: {data}"),
        format!("zmieniono: {data}"),
        "status: aktualna".to_owned(),
        format!("zrodlo: \"{zrodlo}\""),
        format!("numer: {numer}"),
        "---".to_owned(),
        format!("# {rodzaj} {numer}"),
        String::new(),
        format!("**{streszczenie}**"),
        String::new(),
    ];
    if !poz.is_empty() {
        czesci.push("## Decyzje".to_owned());
        czesci
            .push("Odpowiedź właściciela i to, co z nią zrobiono, dopisuje Jarvo (skill `decision-queue`).".to_owned());
        czesci.push(String::new());
        czesci.push("| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |".to_owned());
        czesci.push("|---|---|---|---|---|".to_owned());
        czesci.extend(wiersze);
        czesci.push(String::new());
    }
    czesci.push("## Treść".to_owned());
    czesci.push(String::new());
    czesci.push(system::py_strip(tresc).to_owned());
    czesci.push(String::new());
    czesci.push("## Powiązane".to_owned());
    czesci.push(format!("- hub: [[{FOLDER}/_hub-briefy|Briefy]]"));
    if let Some(poprzedni) = poprzedni
        && !poprzedni.is_empty()
    {
        czesci.push(format!("- poprzedni: [[{FOLDER}/{poprzedni}]]"));
    }
    Ok(czesci.join("\n") + "\n")
}

fn hub(skarbiec: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    let hub = zlacz(&zlacz(skarbiec, FOLDER), "_hub-briefy.md");
    if hub.exists() {
        return Ok(());
    }
    let dzis = Data::now().iso();
    let tekst = [
        "---".to_owned(),
        "typ: hub".to_owned(),
        "tagi: [hub, brief]".to_owned(),
        format!("utworzono: {dzis}"),
        format!("zmieniono: {dzis}"),
        "status: aktualna".to_owned(),
        "---".to_owned(),
        "# Briefy".to_owned(),
        String::new(),
        "**Każdy poranny brief (`B-RRRR-MM-DD`) i przegląd tygodnia (`T-RRRR-Wtt`) z numerem, treścią i tabelą decyzji z odpowiedziami właściciela.**".to_owned(),
        String::new(),
        "Notatki pisze skrypt `briefy.py` po wysłaniu rutyny; odpowiedzi i to, co z nich zrobiono, dopisuje Jarvo. Trwałe ustalenia z decyzji idą do skarbca jako notatki `decyzja` ze źródłem „brief B-…/n”.".to_owned(),
        String::new(),
        "## Powiązane".to_owned(),
        "- hub: [[_hub-skarbiec|Skarbiec wiedzy]]".to_owned(),
        "- [[orzeczenia/_hub-orzeczenia|Orzeczenia]]".to_owned(),
        String::new(),
    ]
    .join("\n");
    zapisz_plik(&hub, &tekst, przerwanie)
}

fn zamknij_powtorki(
    skarbiec: &Path,
    numer: &str,
    tresc: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    for (n, t) in decyzje(tresc) {
        for m in POWTORKA_RE.captures_iter(&t) {
            let stary = grupa(&m, 1).to_owned();
            let pierwsza = stary.split('/').next().unwrap_or(&stary);
            let plik = zlacz(&zlacz(skarbiec, FOLDER), &format!("{pierwsza}.md"));
            if !plik.exists() {
                continue;
            }
            let zawartosc = czytaj_scisly(&plik, przerwanie)?;
            let mut linie_pliku: Vec<String> = linie(&zawartosc).into_iter().map(str::to_owned).collect();
            for l in &mut linie_pliku {
                let nowa = {
                    let Some(w) = WIERSZ_RE.captures(l) else {
                        continue;
                    };
                    if grupa(&w, 1) != stary || !system::py_strip(grupa(&w, 3)).is_empty() {
                        continue;
                    }
                    format!(
                        "| {} | {} | {} | {} | → {numer}/{n} |",
                        grupa(&w, 1),
                        grupa(&w, 2),
                        grupa(&w, 3),
                        grupa(&w, 4)
                    )
                };
                *l = nowa;
            }
            zapisz_plik(&plik, &(linie_pliku.join("\n") + "\n"), przerwanie)?;
        }
    }
    Ok(())
}

fn slowa(tekst: &str) -> HashSet<String> {
    let male = tekst.to_lowercase();
    let bez = POWTORKA_RE.replace_all(&male, "");
    let mut wynik = HashSet::new();
    for m in SLOWA_RE.find_iter(&bez) {
        let rdzen: String = m.as_str().chars().take(5).collect();
        if !NIE_SLOWA.contains(&rdzen.as_str()) {
            wynik.insert(rdzen);
        }
    }
    wynik
}

/// Ta sama decyzja innymi słowami (Jaccard rdzeni słów ≥ PROG_PODOBNE).
pub fn podobne(a: &str, b: &str) -> bool {
    let sa = slowa(a);
    let sb = slowa(b);
    if sa.is_empty() || sb.is_empty() {
        return false;
    }
    let wspolne = sa.intersection(&sb).count();
    let suma = sa.union(&sb).count();
    wspolne as f64 / suma as f64 >= PROG_PODOBNE
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Wiersz {
    numer: String,
    decyzja: String,
    odpowiedz: String,
    kiedy: String,
    zrobione: String,
    brief: String,
}

impl Wiersz {
    fn do_json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("numer".to_owned(), Value::String(self.numer.clone()));
        mapa.insert("decyzja".to_owned(), Value::String(self.decyzja.clone()));
        mapa.insert("odpowiedz".to_owned(), Value::String(self.odpowiedz.clone()));
        mapa.insert("kiedy".to_owned(), Value::String(self.kiedy.clone()));
        mapa.insert("zrobione".to_owned(), Value::String(self.zrobione.clone()));
        mapa.insert("brief".to_owned(), Value::String(self.brief.clone()));
        Value::Object(mapa)
    }
}

fn wiersze(skarbiec: &Path, od: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<Wiersz>, Blad> {
    let mut wynik = Vec::new();
    for plik in glob(&zlacz(skarbiec, FOLDER), "B-*.md") {
        sprawdz(przerwanie)?;
        let st = stem_path(&plik);
        let czesc: String = st.chars().skip(2).collect();
        if czesc.as_str() < od {
            continue;
        }
        let tekst = czytaj_zastepczo(&plik, przerwanie)?;
        for l in linie(&tekst) {
            if let Some(m) = WIERSZ_RE.captures(l) {
                wynik.push(Wiersz {
                    numer: grupa(&m, 1).to_owned(),
                    decyzja: system::py_strip(grupa(&m, 2)).to_owned(),
                    odpowiedz: system::py_strip(grupa(&m, 3)).to_owned(),
                    kiedy: system::py_strip(grupa(&m, 4)).to_owned(),
                    zrobione: system::py_strip(grupa(&m, 5)).to_owned(),
                    brief: st.clone(),
                });
            }
        }
    }
    Ok(wynik)
}

fn odpowiedz_wlasciciela(w: &Wiersz) -> bool {
    !w.odpowiedz
        .trim_matches(|z| matches!(z, ' ' | '—' | '–' | '-'))
        .is_empty()
}

fn odwolania(tekst: &str) -> HashSet<String> {
    let mut wynik = HashSet::new();
    for m in DOPISEK_RE.captures_iter(tekst) {
        let dopisek = grupa(&m, 1);
        if let Some(n) = NUMER_BRIEFU_RE.captures(dopisek) {
            let brief = grupa(&n, 1);
            let start = n.get(1).unwrap().start();
            for s in SLASH_RE.captures_iter(&dopisek[start..]) {
                wynik.insert(format!("{brief}/{}", grupa(&s, 1)));
            }
        }
    }
    wynik
}

fn znajdz_ustalona<'a, I>(decyzja: &str, numer: &str, lista: I) -> Option<usize>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let znane = odwolania(decyzja);
    for (i, (u_numer, u_decyzja)) in lista.into_iter().enumerate() {
        if znane.contains(u_numer)
            || (!numer.is_empty() && odwolania(u_decyzja).contains(numer))
            || podobne(decyzja, u_decyzja)
        {
            return Some(i);
        }
    }
    None
}

fn ustalone_wiersze<S: Sciezki>(
    sciezki: &S,
    skarbiec: Option<&Path>,
    dzis: Option<&Data>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Wiersz>, Blad> {
    let skarbiec = match skarbiec {
        Some(p) => system::pathlib(p.as_os_str()),
        None => system::pathlib(sciezki.skarbiec()?.as_os_str()),
    };
    let dzis = dzis.copied().unwrap_or_else(Data::now);
    let od = dzis.dodaj_dni(-DNI_USTALONYCH).iso();
    let wszystkie = wiersze(&skarbiec, &od, przerwanie)?;
    Ok(wszystkie.into_iter().filter(odpowiedz_wlasciciela).collect())
}

/// Decyzje z odpowiedzią właściciela z ostatnich 30 dni.
pub fn ustalone<S: Sciezki>(
    sciezki: &S,
    skarbiec: Option<&Path>,
    dzis: Option<&Data>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let lista = ustalone_wiersze(sciezki, skarbiec, dzis, przerwanie)?;
    Ok(Value::Array(lista.iter().map(Wiersz::do_json).collect()))
}

fn pole_tekst<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match mapa.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument musi być napisem w polu {klucz}"),
        )),
        None => Err(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
    }
}

/// Ustalona sprawa, o którą pyta `decyzja`: odwołanie `(z …)` w jedną albo drugą stronę albo ta sama decyzja
/// innymi słowami.
pub fn juz_ustalona(decyzja: &str, lista: &[Value], numer: &str) -> Result<Option<Value>, Blad> {
    let mut pary: Vec<(String, String)> = Vec::with_capacity(lista.len());
    for u in lista {
        let mapa = u
            .as_object()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "element listy decyzji musi być słownikiem"))?;
        pary.push((
            pole_tekst(mapa, "numer")?.to_owned(),
            pole_tekst(mapa, "decyzja")?.to_owned(),
        ));
    }
    let indeks = znajdz_ustalona(decyzja, numer, pary.iter().map(|(n, d)| (n.as_str(), d.as_str())));
    Ok(indeks.map(|i| lista[i].clone()))
}

/// Brief bez pytań o sprawy już ustalone: pozycje wycięte, reszta przenumerowana, liczba w nagłówku poprawiona.
pub fn filtruj_brief<S: Sciezki>(
    tresc: &str,
    skarbiec: Option<&Path>,
    dzis: Option<&Data>,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, Value), Blad> {
    let lista = ustalone_wiersze(sciezki, skarbiec, dzis, przerwanie)?;
    let mut linie_tekstu: Vec<String> = linie(tresc).into_iter().map(str::to_owned).collect();
    let mut naglowek: Option<usize> = None;
    let mut pozycje: Vec<(i64, usize, usize)> = Vec::new();
    let mut w_sekcji = false;
    for (i, linia) in linie_tekstu.iter().enumerate() {
        let czysta = czysta_linia(linia);
        if !w_sekcji {
            if NAGLOWEK_DECYZJI_RE.is_match(&czysta)
                && !POZYCJA_RE.is_match(linia)
                && !BLOK_RAPORTU_RE.is_match(&czysta)
            {
                naglowek = Some(i);
                w_sekcji = true;
            }
            continue;
        }
        if let Some(m) = POZYCJA_RE.captures(linia) {
            pozycje.push((liczba_z_cyfr(grupa(&m, 1)), i, i));
        } else if !pozycje.is_empty() && !czysta.is_empty() && linia.chars().next().is_some_and(system::py_isspace) {
            pozycje.last_mut().unwrap().2 = i;
        } else if !pozycje.is_empty() {
            break;
        }
    }
    let mut usuniete: Vec<Value> = Vec::new();
    let mut zostaje: Vec<(usize, usize)> = Vec::new();
    for (n, a, b) in &pozycje {
        let tekst_pozycji = linie_tekstu[*a..=*b]
            .iter()
            .map(|x| system::py_strip(x))
            .collect::<Vec<_>>()
            .join(" ");
        let u = if lista.is_empty() {
            None
        } else {
            znajdz_ustalona(
                &tekst_pozycji,
                "",
                lista.iter().map(|w| (w.numer.as_str(), w.decyzja.as_str())),
            )
        };
        if let Some(indeks) = u {
            let mut mapa = Map::new();
            mapa.insert("pozycja".to_owned(), Value::Number((*n).into()));
            mapa.insert("ustalona".to_owned(), lista[indeks].do_json());
            usuniete.push(Value::Object(mapa));
        } else {
            zostaje.push((*a, *b));
        }
    }
    if usuniete.is_empty() {
        return Ok((tresc.to_owned(), Value::Array(Vec::new())));
    }
    let mut wyciete: HashSet<usize> = HashSet::new();
    for (_, a, b) in &pozycje {
        if !zostaje.contains(&(*a, *b)) {
            wyciete.extend(*a..=*b);
        }
    }
    for (nowy, (a, _)) in zostaje.iter().enumerate() {
        let nowy_tekst = (nowy + 1).to_string();
        if let Some(m) = POZYCJA_RE.captures(&linie_tekstu[*a]) {
            let nowa = {
                let g1 = m.get(1).unwrap();
                let mut nowa = String::with_capacity(linie_tekstu[*a].len());
                nowa.push_str(&linie_tekstu[*a][..g1.start()]);
                nowa.push_str(&nowy_tekst);
                nowa.push_str(&linie_tekstu[*a][g1.end()..]);
                nowa
            };
            linie_tekstu[*a] = nowa;
        }
    }
    let ile = zostaje.len();
    let slowo = if ile == 1 {
        "decyzja"
    } else if matches!(ile % 10, 2..=4) && !matches!(ile % 100, 12..=14) {
        "decyzje"
    } else {
        "decyzji"
    };
    let naglowek = naglowek.unwrap();
    let zamiana = format!("{ile} {slowo}");
    for linia in linie_tekstu.iter_mut().take(naglowek) {
        let czysta = czysta_linia(linia);
        if BLOK_RAPORTU_RE.is_match(&czysta) {
            let nowa = PLURAL_RE.replace_all(linia, zamiana.as_str()).into_owned();
            *linia = nowa;
        }
    }
    if !zostaje.is_empty() {
        let nowa = PLURAL_RE
            .replacen(&linie_tekstu[naglowek], 1, zamiana.as_str())
            .into_owned();
        linie_tekstu[naglowek] = nowa;
    } else {
        wyciete.insert(naglowek);
        for (i, linia) in linie_tekstu.iter().enumerate() {
            if i > naglowek && ODPOWIEDZ_NP_RE.is_match(linia) {
                wyciete.insert(i);
            }
        }
    }
    let mut wynik = String::new();
    let mut pierwsza = true;
    for (i, linia) in linie_tekstu.iter().enumerate() {
        if wyciete.contains(&i) {
            continue;
        }
        if !pierwsza {
            wynik.push('\n');
        }
        wynik.push_str(linia);
        pierwsza = false;
    }
    if tresc.ends_with('\n') {
        wynik.push('\n');
    }
    Ok((wynik, Value::Array(usuniete)))
}

fn temat(decyzja: &str) -> String {
    let male = decyzja.to_lowercase();
    let t = TEMAT_POCZATEK_RE.replace(&male, "");
    let glowa = if t.chars().take(40).any(|z| z == ':') {
        t.split(':').next().unwrap_or("")
    } else {
        ""
    };
    let slowa: Vec<&str> = SLOWA_RE.find_iter(glowa).map(|m| m.as_str()).collect();
    if slowa.len() == 1 {
        slowa[0].chars().take(5).collect()
    } else {
        String::new()
    }
}

fn segmenty(tekst: &str) -> Vec<(usize, usize, String, i64)> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = Vec::new();
    let mut idx = 0usize;
    while idx < znaki.len() {
        let uprawniony = if idx == 0 {
            true
        } else {
            let poprzedni = znaki[idx - 1].1;
            if matches!(poprzedni, '\n' | ',' | ';') {
                true
            } else {
                idx >= 2 && znaki[idx - 2].1 == '.' && system::py_isspace(poprzedni)
            }
        };
        if !uprawniony {
            idx += 1;
            continue;
        }
        let mut j = idx;
        while j < znaki.len() && matches!(znaki[j].1, ' ' | '\t') {
            j += 1;
        }
        let cyfry_start = j;
        while j < znaki.len() && j - cyfry_start < 2 && wartosc_cyfry(znaki[j].1).is_some() {
            j += 1;
        }
        let ile_cyfr = j - cyfry_start;
        if ile_cyfr == 0 {
            idx += 1;
            continue;
        }
        let mut dopasowanie = None;
        for brane in (1..=ile_cyfr).rev() {
            let koniec_cyfr = cyfry_start + brane;
            if let Some(koniec) = dopasuj_separator(&znaki, koniec_cyfr) {
                let numer_tekst: String = znaki[cyfry_start..koniec_cyfr].iter().map(|(_, z)| *z).collect();
                let numer = liczba_z_cyfr(&numer_tekst);
                let start = znaki[idx].0;
                let end = if koniec < znaki.len() {
                    znaki[koniec].0
                } else {
                    tekst.len()
                };
                dopasowanie = Some((start, end, numer_tekst, numer, koniec));
                break;
            }
        }
        if let Some((start, end, numer_tekst, numer, koniec_idx)) = dopasowanie {
            wynik.push((start, end, numer_tekst, numer));
            idx = koniec_idx;
        } else {
            idx += 1;
        }
    }
    wynik
}

fn dopasuj_separator(znaki: &[(usize, char)], p: usize) -> Option<usize> {
    let mut i = p;
    while i < znaki.len() && matches!(znaki[i].1, ' ' | '\t') {
        i += 1;
    }
    let sep_start = i;
    while i < znaki.len() && matches!(znaki[i].1, '-' | '–' | '.' | ')' | ':') {
        i += 1;
    }
    let sep_end = i;
    if sep_end > sep_start {
        let mut k = sep_end;
        while k < znaki.len() && matches!(znaki[k].1, ' ' | '\t') {
            k += 1;
        }
        if nastepny_niewymiar(znaki, k) {
            return Some(k);
        }
        if sep_end - sep_start >= 2 {
            return Some(sep_end - 1);
        }
    }
    let mut i = p;
    while i < znaki.len() && matches!(znaki[i].1, ' ' | '\t') {
        i += 1;
    }
    if i > p && nastepny_niewymiar(znaki, i) {
        Some(i)
    } else {
        None
    }
}

fn nastepny_niewymiar(znaki: &[(usize, char)], i: usize) -> bool {
    i < znaki.len() && !system::py_isspace(znaki[i].1)
}

fn segment_na_poczatku(tekst: &str) -> bool {
    segmenty(tekst).first().is_some_and(|(start, ..)| *start == 0)
}

fn strip_znaki<'a>(tekst: &'a str, znaki: &str) -> &'a str {
    tekst.trim_matches(|z| znaki.contains(z))
}

fn podziel_reszte(tekst: &str) -> Vec<String> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = Vec::new();
    let mut poczatek = 0usize;
    let mut i = 0usize;
    while i < znaki.len() {
        let (pos, z) = znaki[i];
        let koniec = if z == '\n' {
            let mut j = i;
            while j < znaki.len() && znaki[j].1 == '\n' {
                j += 1;
            }
            Some(j)
        } else if z == ';' {
            Some(i + 1)
        } else if z == '.'
            && i > 0
            && !system::py_isspace(znaki[i - 1].1)
            && i + 1 < znaki.len()
            && system::py_isspace(znaki[i + 1].1)
        {
            let mut j = i + 1;
            while j < znaki.len() && system::py_isspace(znaki[j].1) {
                j += 1;
            }
            Some(j)
        } else if system::py_isspace(z) {
            let mut j = i;
            while j < znaki.len() && system::py_isspace(znaki[j].1) {
                j += 1;
            }
            if j + 4 <= znaki.len() && tekst[znaki[j].0..].starts_with("oraz") {
                let po = j + 4;
                if po < znaki.len() && system::py_isspace(znaki[po].1) {
                    let mut k = po;
                    while k < znaki.len() && system::py_isspace(znaki[k].1) {
                        k += 1;
                    }
                    Some(k)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(k) = koniec {
            wynik.push(tekst[poczatek..pos].to_owned());
            poczatek = if k < znaki.len() { znaki[k].0 } else { tekst.len() };
            i = k;
        } else {
            i += 1;
        }
    }
    wynik.push(tekst[poczatek..].to_owned());
    wynik
}

fn numer_pozycji(numer: &str) -> Result<i64, Blad> {
    let Some((_, po)) = numer.rsplit_once('/') else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range"));
    };
    parsuj_cyfry(po)
}

/// Odpowiedź właściciela → {numer wiersza: jego słowa}.
pub fn przypisz(tekst: &str, wiersze: &[Value]) -> Result<Value, Blad> {
    let mut po_nr: HashMap<i64, String> = HashMap::new();
    let mut dane: Vec<(String, String)> = Vec::with_capacity(wiersze.len());
    for w in wiersze {
        let mapa = w
            .as_object()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "element listy decyzji musi być słownikiem"))?;
        let numer = pole_tekst(mapa, "numer")?.to_owned();
        let decyzja = pole_tekst(mapa, "decyzja")?.to_owned();
        po_nr.insert(numer_pozycji(&numer)?, numer.clone());
        dane.push((numer, decyzja));
    }
    let trafienia: Vec<(usize, usize, String, i64)> = segmenty(tekst)
        .into_iter()
        .filter(|(_, _, _, numer)| po_nr.contains_key(numer))
        .collect();
    let mut mapa = Map::new();
    let mut reszta = String::new();
    let mut pozycja = 0usize;
    for (k, (start, end, numer_tekst, numer)) in trafienia.iter().enumerate() {
        let nastepny = trafienia.get(k + 1).map_or(tekst.len(), |(start, ..)| *start);
        let linia = tekst[*end..].find('\n').map(|i| *end + i);
        let koniec = nastepny.min(linia.unwrap_or(tekst.len()));
        let slowa = strip_znaki(&tekst[*end..koniec], " \t\n,;.");
        if !slowa.is_empty() {
            let klucz = po_nr.get(numer).unwrap();
            if !mapa.contains_key(klucz) {
                mapa.insert(klucz.clone(), Value::String(format!("{numer_tekst} {slowa}")));
            }
        }
        if *start >= pozycja {
            reszta.push_str(&tekst[pozycja..*start]);
            let ile = tekst[*start..koniec].chars().count();
            reszta.push_str(&" ".repeat(ile));
            pozycja = koniec;
        }
    }
    reszta.push_str(&tekst[pozycja..]);
    for fragment in podziel_reszte(&reszta) {
        let f = system::py_strip(&fragment);
        if f.chars().count() < 3 {
            continue;
        }
        let sf = slowa(f);
        let pasuje: Vec<&(String, String)> = dane
            .iter()
            .filter(|w| {
                let (numer, decyzja) = &**w;
                if mapa.contains_key(numer) {
                    return false;
                }
                let motyw = temat(decyzja);
                (!motyw.is_empty() && sf.contains(&motyw)) || sf.intersection(&slowa(decyzja)).count() >= 2
            })
            .collect();
        if pasuje.len() == 1 {
            mapa.insert(pasuje[0].0.clone(), Value::String(f.to_owned()));
        }
    }
    Ok(Value::Object(mapa))
}

fn plik_briefu(skarbiec: &Path, numer: &str) -> PathBuf {
    zlacz(&zlacz(skarbiec, FOLDER), &format!("{numer}.md"))
}

fn ustaw_wiersz(
    linie_tekstu: &mut [String],
    numer: &str,
    odpowiedz: Option<&str>,
    kiedy: Option<&str>,
    zrobione: Option<&str>,
    nadpisz: bool,
) -> bool {
    for l in linie_tekstu.iter_mut() {
        let nowa = {
            let Some(m) = WIERSZ_RE.captures(l) else {
                continue;
            };
            if grupa(&m, 1) != numer {
                continue;
            }
            if odpowiedz.is_some() && !system::py_strip(grupa(&m, 3)).is_empty() && !nadpisz {
                return false;
            }
            let o = match odpowiedz {
                Some(o) => komorka(o),
                None => system::py_strip(grupa(&m, 3)).to_owned(),
            };
            let z = match zrobione {
                Some(z) => komorka(z),
                None => system::py_strip(grupa(&m, 5)).to_owned(),
            };
            let kiedy_wartosc = match kiedy {
                Some(k) if !k.is_empty() => k.to_owned(),
                _ => system::py_strip(grupa(&m, 4)).to_owned(),
            };
            format!("| {} | {} | {o} | {kiedy_wartosc} | {z} |", grupa(&m, 1), grupa(&m, 2))
        };
        *l = nowa;
        return true;
    }
    false
}

/// Wiadomość właściciela w odpowiedzi na brief `numer`.
pub fn zapisz_odpowiedz(
    skarbiec: &Path,
    numer: &str,
    tekst: &str,
    kiedy: Option<&Czas>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let skarbiec = system::pathlib(skarbiec.as_os_str());
    let plik = plik_briefu(&skarbiec, numer);
    if !plik.exists() || system::py_strip(tekst).is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let czas = kiedy.copied().unwrap_or_else(Czas::now);
    let zawartosc = czytaj_scisly(&plik, przerwanie)?;
    let mut linie_pliku: Vec<String> = linie(&zawartosc).into_iter().map(str::to_owned).collect();
    let mut wiersze_listy: Vec<Value> = Vec::new();
    for l in &linie_pliku {
        if let Some(m) = WIERSZ_RE.captures(l)
            && system::py_strip(grupa(&m, 3)).is_empty()
            && !system::py_strip(grupa(&m, 5)).starts_with('→')
        {
            let mut mapa = Map::new();
            mapa.insert("numer".to_owned(), Value::String(grupa(&m, 1).to_owned()));
            mapa.insert("decyzja".to_owned(), Value::String(grupa(&m, 2).to_owned()));
            wiersze_listy.push(Value::Object(mapa));
        }
    }
    let przypisane = przypisz(tekst, &wiersze_listy)?;
    if let Value::Object(mapa) = &przypisane {
        for (nr, slowa) in mapa {
            let slowa = slowa.as_str().unwrap_or("");
            let odpowiedz_tekst = format!("„{slowa}” ({})", czas.format_dzien_miesiac());
            let data = czas.data.iso();
            ustaw_wiersz(&mut linie_pliku, nr, Some(&odpowiedz_tekst), Some(&data), None, false);
        }
    }
    let wpis = format!("- {}: „{}”", czas.format_data_czas(), komorka(tekst));
    if !linie_pliku.iter().any(|l| l == &wpis) {
        if !linie_pliku.iter().any(|l| l == "## Odpowiedzi właściciela") {
            let gdzie = linie_pliku
                .iter()
                .position(|l| l == "## Treść")
                .unwrap_or(linie_pliku.len());
            let nowe = [
                "## Odpowiedzi właściciela",
                "Wiadomości właściciela na ten brief, zapisane przez kod.",
                "",
            ];
            for (offset, w) in nowe.iter().enumerate() {
                linie_pliku.insert(gdzie + offset, (*w).to_owned());
            }
        }
        let mut gdzie = linie_pliku
            .iter()
            .position(|l| l == "## Odpowiedzi właściciela")
            .unwrap()
            + 2;
        while gdzie < linie_pliku.len() && linie_pliku[gdzie].starts_with("- ") {
            gdzie += 1;
        }
        linie_pliku.insert(gdzie, wpis);
    }
    zapisz_plik(&plik, &(linie_pliku.join("\n") + "\n"), przerwanie)?;
    Ok(przypisane)
}

/// Czy wiadomość odpowiada na brief i co z niej zapisano: (numer briefu, {wiersz: słowa}, wiersze bez odpowiedzi).
pub fn odpowiedz_z_wiadomosci<S: Sciezki>(
    wiadomosc: &str,
    poprzednia: &str,
    skarbiec: Option<&Path>,
    kiedy: Option<&Czas>,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<(String, Value, Vec<String>)>, Blad> {
    let skarbiec = match skarbiec {
        Some(p) => system::pathlib(p.as_os_str()),
        None => system::pathlib(sciezki.skarbiec()?.as_os_str()),
    };
    let tekst = wiadomosc.to_owned();
    let cytat_koniec = CYTAT_RE.find(&tekst).map(|m| m.end());
    let (glowa, mut tresc) = match cytat_koniec {
        Some(koniec) => (tekst[..koniec].to_owned(), tekst[koniec..].to_owned()),
        None => (String::new(), tekst.clone()),
    };
    let mut numer: Option<String> = None;
    if let Some(m) = NUMER_BRIEFU_RE.captures(&glowa)
        && BRIEF_PRZEGLAD_RE.is_match(&glowa)
    {
        numer = Some(grupa(&m, 1).to_owned());
    }
    if numer.is_none() {
        if cytat_koniec.is_some() && PORANNY_RE.is_match(&glowa) {
            let mut briefy: Vec<String> = glob(&zlacz(&skarbiec, FOLDER), "B-*.md")
                .iter()
                .map(|p| stem_path(p))
                .collect();
            briefy.sort();
            numer = briefy.pop();
        } else if segment_na_poczatku(tresc.trim_start_matches(system::py_isspace)) {
            let skrot: String = poprzednia.chars().take(400).collect();
            if let Some(m) = NUMER_BRIEFU_RE.captures(&skrot) {
                numer = Some(grupa(&m, 1).to_owned());
            }
        }
    }
    if numer.is_none() {
        if !NUMER_NA_POCZATKU_RE.is_match(&tresc) {
            return Ok(None);
        }
        let wskazane: Vec<(String, String, usize)> = NUMER_BRIEFU_RE
            .captures_iter(&tresc)
            .filter_map(|m| {
                let n = m.get(2)?;
                Some((grupa(&m, 1).to_owned(), n.as_str().to_owned(), m.get(0)?.end()))
            })
            .collect();
        let Some((pierwszy, _, _)) = wskazane.first() else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range"));
        };
        let numer_tekst = pierwszy.clone();
        let mut nowe_linie = Vec::new();
        for (b, n, koniec) in &wskazane {
            if b == &numer_tekst {
                let po = &tresc[*koniec..];
                let czesc = po.split_once("B-").map_or(po, |(przed, _)| przed);
                let czesc = strip_znaki(czesc, " ,;:");
                nowe_linie.push(format!("{n} {czesc}"));
            }
        }
        tresc = nowe_linie.join("\n");
        numer = Some(numer_tekst);
    }
    let numer = numer.unwrap();
    let plik = plik_briefu(&skarbiec, &numer);
    if !plik.exists() {
        return Ok(None);
    }
    let przypisane = zapisz_odpowiedz(&skarbiec, &numer, system::py_strip(&tresc), kiedy, przerwanie)?;
    let zawartosc = czytaj_scisly(&plik, przerwanie)?;
    let puste: Vec<String> = linie(&zawartosc)
        .into_iter()
        .filter_map(|l| {
            let m = WIERSZ_RE.captures(l)?;
            if system::py_strip(grupa(&m, 3)).is_empty() && !system::py_strip(grupa(&m, 5)).starts_with('→') {
                Some(grupa(&m, 1).to_owned())
            } else {
                None
            }
        })
        .collect();
    Ok(Some((numer, przypisane, puste)))
}

/// Domyślne wyjścia rutyn: `<dane>/profiles/jarvo/cron/output`.
pub fn wyjscia_domyslne<S: Sciezki>(sciezki: &S) -> Result<PathBuf, Blad> {
    let dane = sciezki.dane()?;
    Ok(zlacz_wiele(&dane, &["profiles", "jarvo", "cron", "output"]))
}

/// Notatki dla wysłanych briefów i przeglądów, których jeszcze nie ma; zwraca nowe numery (najstarsze najpierw).
pub fn synchronizuj<S: Sciezki>(
    sciezki: &S,
    skarbiec: Option<&Path>,
    wyjscia: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, Blad> {
    let skarbiec = match skarbiec {
        Some(p) => system::pathlib(p.as_os_str()),
        None => system::pathlib(sciezki.skarbiec()?.as_os_str()),
    };
    let wyjscia = match wyjscia {
        Some(p) => system::pathlib(p.as_os_str()),
        None => wyjscia_domyslne(sciezki)?,
    };
    if !skarbiec.is_dir() {
        return Ok(Vec::new());
    }
    let mut nowe = Vec::new();
    for (zadanie, (litera, _)) in RUTYNY {
        sprawdz(przerwanie)?;
        let katalog = zlacz(&wyjscia, zadanie);
        for plik in glob(&katalog, "*.md") {
            sprawdz(przerwanie)?;
            let nazwa = nazwa_path(&plik);
            let Some(m) = NAZWA_WYJSCIA_RE.captures(&nazwa) else {
                continue;
            };
            let data_tekst = grupa(&m, 1);
            let mut czesci_daty = data_tekst.split('-');
            let rok = parsuj_cyfry(czesci_daty.next().unwrap_or(""))?;
            let miesiac = parsuj_cyfry(czesci_daty.next().unwrap_or(""))?;
            let dzien = parsuj_cyfry(czesci_daty.next().unwrap_or(""))?;
            let godzina = parsuj_cyfry(grupa(&m, 2))?;
            let minuta = parsuj_cyfry(grupa(&m, 3))?;
            let data = Data {
                rok: i32::try_from(rok).unwrap_or(0),
                miesiac: u32::try_from(miesiac).unwrap_or(0),
                dzien: u32::try_from(dzien).unwrap_or(0),
            };
            let czas = Czas {
                data,
                godzina: u32::try_from(godzina).unwrap_or(0),
                minuta: u32::try_from(minuta).unwrap_or(0),
                sekunda: 0,
            };
            if !poprawna_data(&data) || czas.godzina > 23 || czas.minuta > 59 {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "time data {} does not match format '%Y-%m-%d %H:%M'",
                        system::repr_napisu(&format!("{} {}:{}", grupa(&m, 1), grupa(&m, 2), grupa(&m, 3)))
                    ),
                ));
            }
            let numer = identyfikator(zadanie, &data)?;
            let cel = plik_briefu(&skarbiec, &numer);
            if cel.exists() {
                continue;
            }
            let tresc = match czytaj_zastepczo(&plik, przerwanie) {
                Ok(t) => t,
                Err(e) => {
                    if let Blad::System { zrodlo, .. } = &e
                        && zrodlo.kind() != io::ErrorKind::Interrupted
                    {
                        continue;
                    }
                    return Err(e);
                }
            };
            let tresc = odpowiedz(&tresc);
            if tresc.is_empty() {
                continue;
            }
            hub(&skarbiec, przerwanie)?;
            let wzor = format!("{litera}-*.md");
            let mut istniejace: Vec<String> = glob(&zlacz(&skarbiec, FOLDER), &wzor)
                .iter()
                .map(|p| stem_path(p))
                .filter(|s| s.as_str() < numer.as_str())
                .collect();
            istniejace.sort();
            let zrodlo = format!(
                "rutyna {zadanie} {} (cron/output/{zadanie}/{nazwa})",
                czas.format_data_czas()
            );
            let notatka_tekst = notatka(
                &numer,
                zadanie,
                &czas,
                &tresc,
                &zrodlo,
                istniejace.last().map(String::as_str),
            )?;
            zapisz_plik(&cel, &notatka_tekst, przerwanie)?;
            zamknij_powtorki(&skarbiec, &numer, &tresc, przerwanie)?;
            nowe.push(numer);
        }
    }
    Ok(nowe)
}

/// Decyzje z briefów z ostatnich 14 dni bez odpowiedzi i bez przeniesienia, bez spraw już ustalonych.
pub fn otwarte<S: Sciezki>(
    sciezki: &S,
    skarbiec: Option<&Path>,
    dzis: Option<&Data>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let skarbiec = match skarbiec {
        Some(p) => system::pathlib(p.as_os_str()),
        None => system::pathlib(sciezki.skarbiec()?.as_os_str()),
    };
    let dzis = dzis.copied().unwrap_or_else(Data::now);
    let lista = ustalone_wiersze(sciezki, Some(&skarbiec), Some(&dzis), przerwanie)?;
    let od = dzis.dodaj_dni(-DNI_OTWARTYCH).iso();
    let wszystkie = wiersze(&skarbiec, &od, przerwanie)?;
    let mut wynik: Vec<Value> = Vec::new();
    for w in wszystkie {
        if !w.odpowiedz.is_empty()
            || w.zrobione.starts_with('→')
            || znajdz_ustalona(
                &w.decyzja,
                &w.numer,
                lista.iter().map(|u| (u.numer.as_str(), u.decyzja.as_str())),
            )
            .is_some()
        {
            continue;
        }
        let data_briefu = Data::z_iso(&w.brief.chars().skip(2).collect::<String>())?;
        let dni = dzis.roznica_dni(&data_briefu);
        let mut mapa = Map::new();
        mapa.insert("numer".to_owned(), Value::String(w.numer));
        mapa.insert("decyzja".to_owned(), Value::String(w.decyzja));
        mapa.insert("dni".to_owned(), Value::Number(dni.into()));
        wynik.push(Value::Object(mapa));
    }
    Ok(Value::Array(wynik))
}

/// Briefy z ostatnich 7 dni do przeglądu tygodnia: numer, ile decyzji, ile z odpowiedzią, ile przeniesionych.
pub fn tydzien<S: Sciezki>(
    sciezki: &S,
    dzis: Option<&Data>,
    skarbiec: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let skarbiec = match skarbiec {
        Some(p) => system::pathlib(p.as_os_str()),
        None => system::pathlib(sciezki.skarbiec()?.as_os_str()),
    };
    let dzis = dzis.copied().unwrap_or_else(Data::now);
    let od = dzis.dodaj_dni(-7).iso();
    let mut wynik: Vec<Value> = Vec::new();
    for plik in glob(&zlacz(&skarbiec, FOLDER), "B-*.md") {
        sprawdz(przerwanie)?;
        let st = stem_path(&plik);
        let czesc: String = st.chars().skip(2).collect();
        if czesc.as_str() < od.as_str() {
            continue;
        }
        let tekst = czytaj_zastepczo(&plik, przerwanie)?;
        let mut decyzje_ile = 0i64;
        let mut z_odpowiedzia = 0i64;
        let mut przeniesione = 0i64;
        for l in linie(&tekst) {
            if let Some(m) = WIERSZ_RE.captures(l) {
                decyzje_ile += 1;
                if !system::py_strip(grupa(&m, 3)).is_empty() {
                    z_odpowiedzia += 1;
                }
                if system::py_strip(grupa(&m, 5)).starts_with('→') {
                    przeniesione += 1;
                }
            }
        }
        let mut mapa = Map::new();
        mapa.insert("numer".to_owned(), Value::String(st));
        mapa.insert("decyzje".to_owned(), Value::Number(decyzje_ile.into()));
        mapa.insert("z_odpowiedzia".to_owned(), Value::Number(z_odpowiedzia.into()));
        mapa.insert("przeniesione".to_owned(), Value::Number(przeniesione.into()));
        wynik.push(Value::Object(mapa));
    }
    Ok(Value::Array(wynik))
}

fn pelny_numer_briefu(tekst: &str) -> Option<(String, String)> {
    let m = NUMER_BRIEFU_RE.captures(tekst)?;
    let caly = m.get(0)?;
    if caly.start() != 0 || caly.end() != tekst.len() {
        return None;
    }
    let pozycja = m.get(2)?.as_str();
    if pozycja.is_empty() {
        return None;
    }
    Some((grupa(&m, 1).to_owned(), pozycja.to_owned()))
}

/// Polecenie CLI modułu `briefy.py`: synchronizuj, otwarte, odpowiedz, zrobione.
pub fn main<S: Sciezki>(
    argv: &[String],
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, Blad> {
    let Some(polecenie) = argv.first() else {
        return Ok(WynikMain {
            kod: 2,
            wyjscie: format!("{OPIS_CLI}\n"),
            bledy: String::new(),
        });
    };
    let polecenie = polecenie.as_str();
    if polecenie == "synchronizuj" {
        let nowe = synchronizuj(sciezki, None, None, przerwanie)?;
        let mut mapa = Map::new();
        mapa.insert(
            "nowe".to_owned(),
            Value::Array(nowe.into_iter().map(Value::String).collect()),
        );
        let tekst = dumps(&Value::Object(mapa), false, false, None);
        return Ok(WynikMain {
            kod: 0,
            wyjscie: format!("{tekst}\n"),
            bledy: String::new(),
        });
    }
    if polecenie == "otwarte" {
        let lista = otwarte(sciezki, None, None, przerwanie)?;
        let tekst = dumps(&lista, false, false, Some(1));
        return Ok(WynikMain {
            kod: 0,
            wyjscie: format!("{tekst}\n"),
            bledy: String::new(),
        });
    }
    if matches!(polecenie, "odpowiedz" | "zrobione")
        && argv.len() >= 3
        && let Some((numer_briefu, _)) = pelny_numer_briefu(&argv[1])
    {
        let skarbiec = system::pathlib(sciezki.skarbiec()?.as_os_str());
        let plik = plik_briefu(&skarbiec, &numer_briefu);
        if !plik.exists() {
            return Ok(WynikMain {
                kod: 1,
                wyjscie: String::new(),
                bledy: format!("brak notatki {numer_briefu}\n"),
            });
        }
        let zawartosc = czytaj_scisly(&plik, przerwanie)?;
        let mut linie_pliku: Vec<String> = linie(&zawartosc).into_iter().map(str::to_owned).collect();
        let teraz = Czas::now();
        let slowa = argv[2..].join(" ");
        let ok = if polecenie == "odpowiedz" {
            let odpowiedz_tekst = format!("„{slowa}”");
            let data = teraz.data.iso();
            ustaw_wiersz(
                &mut linie_pliku,
                &argv[1],
                Some(&odpowiedz_tekst),
                Some(&data),
                None,
                true,
            )
        } else {
            ustaw_wiersz(&mut linie_pliku, &argv[1], None, None, Some(&slowa), false)
        };
        if !ok {
            return Ok(WynikMain {
                kod: 1,
                wyjscie: String::new(),
                bledy: format!("brak wiersza {}\n", argv[1]),
            });
        }
        zapisz_plik(&plik, &(linie_pliku.join("\n") + "\n"), przerwanie)?;
        return Ok(WynikMain {
            kod: 0,
            wyjscie: format!("{}: zapisane\n", argv[1]),
            bledy: String::new(),
        });
    }
    Ok(WynikMain {
        kod: 2,
        wyjscie: format!("{OPIS_CLI}\n"),
        bledy: String::new(),
    })
}

#[cfg(test)]
mod testy {
    use std::io;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    struct SciezkiTest {
        skarbiec: PathBuf,
        dane: PathBuf,
    }

    impl Sciezki for SciezkiTest {
        fn skarbiec(&self) -> Result<PathBuf, Blad> {
            Ok(self.skarbiec.clone())
        }

        fn dane(&self) -> Result<PathBuf, Blad> {
            Ok(self.dane.clone())
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn numery_i_tygodnie_iso_przy_granicach_roku() {
        let data = Data {
            rok: 2027,
            miesiac: 1,
            dzien: 3,
        };
        assert_eq!(identyfikator("jarvo-weekly-review", &data).unwrap(), "T-2026-W53");
        assert_eq!(
            identyfikator(
                "jarvo-daily-brief",
                &Data {
                    rok: 2024,
                    miesiac: 2,
                    dzien: 29
                }
            )
            .unwrap(),
            "B-2024-02-29"
        );
        let blad = identyfikator("nieznana-rutyna", &data).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
        assert!(Data::z_iso("2025-02-29").is_err());
        assert!(Data::z_iso("2024-02-29").is_ok());
    }

    #[test]
    fn naglowek_decyzji_poza_sedno_i_wielolinijkowe_pozycje() {
        let tekst = "SEDNO: 2 decyzje czekają.\n\nCzeka na Ciebie (2 decyzji):\n1. Pierwsza\n   dalszy ciąg\n2. Druga\n\nOdpowiedz np. „1 ok”.";
        assert_eq!(
            decyzje(tekst),
            vec![(1, "Pierwsza dalszy ciąg".to_owned()), (2, "Druga".to_owned())]
        );
        assert_eq!(odpowiedz("# x\n\n## Response\n\n  [SILENT] coś\n"), "");
        assert_eq!(odpowiedz("# x\n\n## Response\n\nTreść\n"), "Treść");
    }

    #[test]
    fn przypisz_segmenty_i_fragmenty_oraz_filtrowanie_wszystkich() {
        let wiersze = vec![
            serde_json::json!({"numer": "B-2026-11-20/1", "decyzja": "Monid: konta?"}),
            serde_json::json!({"numer": "B-2026-11-20/2", "decyzja": "Jarodev: telefon?"}),
        ];
        let wynik = przypisz("1 ok, przed 1.01.2027\nJarodev jeszcze nie", &wiersze).unwrap();
        assert_eq!(wynik["B-2026-11-20/1"], serde_json::json!("1 ok, przed 1.01.2027"));
        assert_eq!(wynik["B-2026-11-20/2"], serde_json::json!("Jarodev jeszcze nie"));
        let k = Katalog::nowy();
        let skarbiec = k.sciezka().join("knowledge");
        fs::create_dir_all(skarbiec.join(FOLDER)).unwrap();
        fs::write(
            skarbiec.join(FOLDER).join("B-2026-11-20.md"),
            "| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |\n|---|---|---|---|---|\n\
| B-2026-11-20/1 | Monid: konta? | tak | 2026-11-20 |  |\n",
        )
        .unwrap();
        let brief = "Czeka na Ciebie (1 decyzji):\n1. Monid: konta? (z B-2026-11-20/1)\nOdpowiedz np. „1 ok”.";
        let sciezki = SciezkiTest {
            skarbiec: skarbiec.clone(),
            dane: k.sciezka().join("dane"),
        };
        let (wynik, usuniete) = filtruj_brief(
            brief,
            Some(&skarbiec),
            Some(&Data {
                rok: 2026,
                miesiac: 11,
                dzien: 23,
            }),
            &sciezki,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert_eq!(usuniete.as_array().unwrap().len(), 1);
        assert!(!wynik.contains("Czeka na Ciebie"));
        assert!(!wynik.contains("Odpowiedz np."));
    }

    #[test]
    fn brak_katalogu_i_przerwanie_nie_tworza_notatek() {
        let k = Katalog::nowy();
        let skarbiec = k.sciezka().join("brak");
        let dane = k.sciezka().join("dane");
        let sciezki = SciezkiTest {
            skarbiec: skarbiec.clone(),
            dane: dane.clone(),
        };
        assert!(
            synchronizuj(&sciezki, Some(&skarbiec), Some(&dane), &mut bez_przerwania())
                .unwrap()
                .is_empty()
        );
        let skarbiec2 = k.sciezka().join("knowledge");
        fs::create_dir_all(&skarbiec2).unwrap();
        let mut wolania = 0;
        let mut przerwanie = || {
            wolania += 1;
            if wolania >= 1 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        let wynik = synchronizuj(&sciezki, Some(&skarbiec2), Some(&dane), &mut przerwanie);
        assert!(matches!(wynik, Err(Blad::System { .. })));
        assert!(!skarbiec2.join(FOLDER).exists());
    }

    #[test]
    fn pomoc_i_bledy_glownego_polecenia() {
        let k = Katalog::nowy();
        let sciezki = SciezkiTest {
            skarbiec: k.sciezka().join("knowledge"),
            dane: k.sciezka().join("dane"),
        };
        let wynik = main(&["nieznane".to_owned()], &sciezki, &mut bez_przerwania()).unwrap();
        assert_eq!(wynik.kod, 2);
        assert!(wynik.wyjscie.starts_with("Archiwum briefów"));
        assert_eq!(OPIS_CLI.chars().count(), 1528);
        let wynik = main(
            &["odpowiedz".to_owned(), "B-2026-11-20/1".to_owned(), "tak".to_owned()],
            &sciezki,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert_eq!(wynik.kod, 1);
        assert!(wynik.bledy.contains("brak notatki B-2026-11-20"));
    }
}
