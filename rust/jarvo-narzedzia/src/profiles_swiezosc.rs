//! Rutyna „Świeżość wiedzy” bez modelu: skille floty z `metadata.jarvo.reviewed` starszym niż 120 dni oraz notatki
//! skarbca po terminie `wazne_do` albo ze `status: do-sprawdzenia` (docs/WIEDZA.md).
//!
//! Logika bez Pythona. Domyślne katalogi pochodzą z sąsiada `_sciezki` przez trait `Sciezki`: wiązanie PyO3
//! przekazuje wywołanie do rzeczywistego modułu Pythona leniwie, tylko gdy argument ścieżki jest pusty.

use std::cmp::Reverse;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, wzgledna, zlacz};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Próg przestarzałości skilla w dniach (ten sam co `fleetlib.SWIEZOSC_DNI`).
pub const SWIEZOSC_DNI: i64 = 120;

/// Opis modułu z `profiles/jarvo/scripts/swiezosc.py` (treść pomocy CLI).
pub const OPIS_CLI: &str = r#"Rutyna „Świeżość wiedzy” bez modelu: skille floty z `metadata.jarvo.reviewed` starszym niż 120 dni oraz notatki
skarbca po terminie `wazne_do` albo ze `status: do-sprawdzenia` (docs/WIEDZA.md).

    python3 swiezosc.py [--build <build floty>] [--skarbiec <dane>/jarvo/knowledge] [--dzis RRRR-MM-DD]

Cron uruchamia go jako zadanie bez agenta (no_agent): wyjście trafia do właściciela tak, jak jest, a puste
wyjście to cisza. Ten sam próg co ostrzeżenie walidatora (fleetlib.SWIEZOSC_DNI). Domyślne katalogi z HERMES_HOME
i JARVO_*_DIR (_sciezki.py)."#;

/// Wzory z oryginalnego modułu (publiczne stałe `*_RE` w Pythonie).
pub const WZOR_FRONT: &str = r"\A---\n(.*?)\n---";
pub const WZOR_REVIEWED: &str = r#"^\s+reviewed:\s*[\"']?(\d{4}-\d{2}-\d{2})"#;
pub const WZOR_WAZNE: &str = r#"^wazne_do:\s*[\"']?(\d{4}-\d{2}-\d{2})"#;
pub const WZOR_STATUS: &str = r#"^status:\s*[\"']?do-sprawdzenia"#;

static FRONT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?s){WZOR_FRONT}")).unwrap());
static REVIEWED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){WZOR_REVIEWED}")).unwrap());
static WAZNE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){WZOR_WAZNE}")).unwrap());
static STATUS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){WZOR_STATUS}")).unwrap());

/// Data (rok, miesiąc, dzień) bez strefy czasowej.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    /// Dzisiejsza data lokalna (jak `datetime.date.today()`).
    fn now() -> Data {
        dzis_lokalny()
    }

    /// Data w formacie ISO `RRRR-MM-DD`.
    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dni(&self) -> i64 {
        dni_z_cywilu(self.rok, self.miesiac, self.dzien)
    }

    /// Data z tekstu `RRRR-MM-DD`; zły format albo zakres to `ValueError`.
    fn z_iso(tekst: &str) -> Result<Data, Blad> {
        let b = tekst.as_bytes();
        let ksztalt = b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b.iter()
                .enumerate()
                .all(|(i, z)| matches!(i, 4 | 7) || z.is_ascii_digit());
        if !ksztalt {
            return Err(blad_isoformat(tekst));
        }
        let rok: i32 = tekst[0..4].parse().unwrap_or(0);
        let miesiac: u32 = tekst[5..7].parse().unwrap_or(0);
        let dzien: u32 = tekst[8..10].parse().unwrap_or(0);
        if !(1..=9999).contains(&rok) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("year {rok} is out of range"),
            ));
        }
        if !(1..=12).contains(&miesiac) {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "month must be in 1..12".to_owned()));
        }
        if dzien < 1 || dzien > dni_w_miesiacu(rok, miesiac) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "day is out of range for month".to_owned(),
            ));
        }
        Ok(Data { rok, miesiac, dzien })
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

fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(miesiac);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn dzis_lokalny() -> Data {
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
        Data {
            rok: 1970,
            miesiac: 1,
            dzien: 1,
        }
    }
}

/// Cały plik jako tekst jak `Path.read_text(encoding="utf-8", errors="replace")`: dekodowanie zastępcze i
/// uniwersalne końce linii.
fn czytaj_zastepczo(p: &Path) -> Result<String, Blad> {
    let dane = przenosne::czytaj(p, 10)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

/// Zawartość frontmattera między `---` na początku pliku.
fn frontmatter(tekst: &str) -> Option<&str> {
    FRONT_RE.captures(tekst).and_then(|m| m.get(1)).map(|m| m.as_str())
}

/// Klucz porządkowania ścieżek jak `sorted(Path)` w Pythonie (na Windows bez wielkości liter).
fn klucz_sortowania(p: &Path) -> Vec<OsString> {
    p.components().map(|c| system::normcase(c.as_os_str())).collect()
}

/// `Path.as_posix()` dla ścieżki względnej.
fn jako_posix(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Wszystkie wpisy pod `katalog` pasujące `wzor`, jak `rglob`/`glob` z `**` (bez wchodzenia w dowiązania
/// katalogowe); katalogi pasujące do wzoru też trafiają do wyniku.
fn zbierz_pliki(
    katalog: &Path,
    wzor: impl Fn(&OsStr) -> bool,
    wynik: &mut Vec<PathBuf>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let mut stos = vec![system::pathlib(katalog.as_os_str())];
    while let Some(kat) = stos.pop() {
        sprawdz_przerwanie(przerwanie)?;
        let wpisy = match fs::read_dir(&kat) {
            Ok(wpisy) => wpisy,
            Err(_) => continue,
        };
        for wpis in wpisy {
            sprawdz_przerwanie(przerwanie)?;
            let wpis = match wpis {
                Ok(wpis) => wpis,
                Err(_) => continue,
            };
            let typ = match wpis.file_type() {
                Ok(typ) => typ,
                Err(_) => continue,
            };
            let nazwa = wpis.file_name();
            let sciezka = system::pathlib(wpis.path().as_os_str());
            if wzor(&nazwa) {
                wynik.push(sciezka.clone());
            }
            if typ.is_dir() {
                stos.push(sciezka);
            }
        }
    }
    Ok(())
}

/// (agent/skill, data, dni) dla własnych skilli floty (z metadata.jarvo), najstarsze pierwsze.
pub fn stare(
    build: &Path,
    dzis: Data,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, String, i64)>, Blad> {
    let build = system::pathlib(build.as_os_str());
    let profiles = zlacz(&build, "profiles");
    let mut pliki = Vec::new();
    let wpisy = match fs::read_dir(&profiles) {
        Ok(wpisy) => wpisy,
        Err(_) => return Ok(Vec::new()),
    };
    for wpis in wpisy {
        sprawdz_przerwanie(przerwanie)?;
        let wpis = match wpis {
            Ok(wpis) => wpis,
            Err(_) => continue,
        };
        let agent = system::pathlib(wpis.path().as_os_str());
        if !agent.is_dir() {
            continue;
        }
        let skills = zlacz(&agent, "skills");
        if !skills.is_dir() {
            continue;
        }
        zbierz_pliki(
            &skills,
            |nazwa| system::normcase(nazwa) == system::normcase(OsStr::new("SKILL.md")),
            &mut pliki,
            przerwanie,
        )?;
    }
    pliki.sort_by_cached_key(|p| klucz_sortowania(p));
    let mut out = Vec::new();
    for p in pliki {
        sprawdz_przerwanie(przerwanie)?;
        let tresc = czytaj_zastepczo(&p)?;
        let Some(grupa) = frontmatter(&tresc) else {
            continue;
        };
        if !grupa.contains("\n  jarvo:") {
            continue;
        }
        let Some(data_str) = REVIEWED_RE
            .captures(grupa)
            .and_then(|m| m.get(1))
            .map(|m| m.as_str().to_owned())
        else {
            continue;
        };
        let data = Data::z_iso(&data_str)?;
        let wiek = dzis.dni() - data.dni();
        if wiek > SWIEZOSC_DNI {
            let rel = wzgledna(&p, &profiles)?;
            let agent = rel
                .components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .unwrap_or_default();
            let skill = nazwa_path(&rodzic_pathlib(&p));
            out.push((format!("{agent}/{skill}"), data_str, wiek));
        }
    }
    out.sort_by_key(|x| Reverse(x.2));
    Ok(out)
}

/// Notatki skarbca do przejrzenia: po terminie ważności albo oznaczone do sprawdzenia.
pub fn notatki(
    skarbiec: &Path,
    dzis: Data,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, Blad> {
    let skarbiec = system::pathlib(skarbiec.as_os_str());
    let mut pliki = Vec::new();
    zbierz_pliki(
        &skarbiec,
        |nazwa| system::normcase(nazwa).to_string_lossy().ends_with(".md"),
        &mut pliki,
        przerwanie,
    )?;
    pliki.sort_by_cached_key(|p| klucz_sortowania(p));
    let dzis_iso = dzis.iso();
    let mut out = Vec::new();
    for p in pliki {
        sprawdz_przerwanie(przerwanie)?;
        let rel = wzgledna(&p, &skarbiec)?;
        if rel
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        {
            continue;
        }
        let tresc = czytaj_zastepczo(&p)?;
        let Some(grupa) = frontmatter(&tresc) else {
            continue;
        };
        let wazne = WAZNE_RE
            .captures(grupa)
            .and_then(|m| m.get(1))
            .map(|m| m.as_str().to_owned());
        let posix = jako_posix(&rel);
        let baza = posix.get(..posix.len().saturating_sub(3)).unwrap_or("");
        if let Some(w) = wazne
            && w < dzis_iso
        {
            out.push(format!("{baza} (ważna do {w})"));
            continue;
        }
        if STATUS_RE.is_match(grupa) {
            out.push(format!("{baza} (do sprawdzenia)"));
        }
    }
    Ok(out)
}

/// Domyślne katalogi z sąsiada `_sciezki.py`.
pub trait Sciezki {
    fn build(&self) -> Result<PathBuf, Blad>;
    fn skarbiec(&self) -> Result<PathBuf, Blad>;
}

/// Wynik CLI: normalne zakończenie, pomoc (`SystemExit(0)`) albo błąd argparse (`SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

const UZYCIE: &str = "[-h] [--build BUILD] [--skarbiec SKARBIEC] [--dzis DZIS]";

struct Opcje {
    build: Option<PathBuf>,
    skarbiec: Option<PathBuf>,
    dzis: Option<String>,
}

enum WynikParsowania {
    Uruchom(Opcje),
    Pomoc,
    Blad(String),
}

fn nazwa_programu(argv0: &str) -> String {
    let separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    match argv0.rfind(separator) {
        Some(i) => argv0[i + 1..].to_owned(),
        None => argv0.to_owned(),
    }
}

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} {UZYCIE}\n\n{OPIS_CLI}\n\noptions:\n  \
         -h, --help           show this help message and exit\n  \
         --build BUILD        build floty (domyślnie JARVO_BUILD_DIR albo z\n                       HERMES_HOME)\n  \
         --skarbiec SKARBIEC  skarbiec (domyślnie JARVO_KNOWLEDGE_DIR albo z\n                       HERMES_HOME)\n  \
         --dzis DZIS\n"
    )
}

fn blad_cli(prog: &str, komunikat: String) -> WynikCli {
    WynikCli::Blad {
        tekst: format!("usage: {prog} {UZYCIE}\n{prog}: error: {komunikat}\n"),
    }
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let mut czesci = reszta.split('.');
    match (czesci.next(), czesci.next(), czesci.next()) {
        (Some(a), Some(b), None) => {
            !b.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String]) -> WynikParsowania {
    let mut build = None;
    let mut skarbiec = None;
    let mut dzis = None;
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            nieznane.push(arg.clone());
            nieznane.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 4] = ["help", "build", "skarbiec", "dzis"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return WynikParsowania::Blad(format!("ambiguous option: {arg} could match {mozliwe}"));
            } else {
                None
            };
            match opcja {
                None => nieznane.push(arg.clone()),
                Some("help") => {
                    if let Some(v) = wartosc {
                        return WynikParsowania::Blad(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    return WynikParsowania::Pomoc;
                }
                Some(nazwa_opt) => {
                    let wartosc = match wartosc {
                        Some(v) => v.to_owned(),
                        None => match argv.get(i + 1) {
                            Some(n) if !wyglada_na_opcje(n) => {
                                i += 1;
                                n.clone()
                            }
                            _ => {
                                return WynikParsowania::Blad(format!("argument --{nazwa_opt}: expected one argument"));
                            }
                        },
                    };
                    match nazwa_opt {
                        "build" => build = Some(system::pathlib(OsStr::new(&wartosc))),
                        "skarbiec" => skarbiec = Some(system::pathlib(OsStr::new(&wartosc))),
                        "dzis" => dzis = Some(wartosc),
                        _ => unreachable!(),
                    }
                }
            }
        } else if arg.starts_with("-h") && !arg.starts_with("-h=") {
            return WynikParsowania::Pomoc;
        } else if let Some(v) = arg.strip_prefix("-h=") {
            return WynikParsowania::Blad(format!(
                "argument -h/--help: ignored explicit argument {}",
                system::repr_napisu(v)
            ));
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return WynikParsowania::Blad(format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    WynikParsowania::Uruchom(Opcje { build, skarbiec, dzis })
}

fn tekst_wyniku(lista: &[(String, String, i64)], notatki: &[String]) -> String {
    let mut out = String::new();
    if !lista.is_empty() || !notatki.is_empty() {
        out.push_str(&format!(
            "SEDNO: do przejrzenia {} skilli i {} notatek skarbca.\n",
            lista.len(),
            notatki.len()
        ));
        out.push_str(&format!("• skille: {}", lista.len()));
        if let Some((nazwa, _, wiek)) = lista.first() {
            out.push_str(&format!(", najstarszy {nazwa} ({wiek} dni)"));
        }
        out.push('\n');
        out.push_str(&format!("• notatki skarbca: {}\n\n", notatki.len()));
    }
    if !lista.is_empty() {
        out.push_str(&format!(
            "🗓 Świeżość wiedzy: {} skilli do przejrzenia (sprawdzone ponad {SWIEZOSC_DNI} dni temu)\n",
            lista.len()
        ));
        for (nazwa, data, wiek) in lista.iter().take(15) {
            out.push_str(&format!("- {nazwa}: {data} ({wiek} dni)\n"));
        }
        if lista.len() > 15 {
            out.push_str(&format!("- … i {} więcej\n", lista.len() - 15));
        }
        out.push_str(
            "Propozycja: sprawdź źródła tych skilli (wersje narzędzi, ceny, zasady platform) i zaktualizuj `reviewed`.\n",
        );
    }
    if !notatki.is_empty() {
        out.push_str(&format!(
            "📚 Skarbiec: {} notatek do przejrzenia (Mózg w panelu)\n",
            notatki.len()
        ));
        for n in notatki.iter().take(10) {
            out.push_str(&format!("- {n}\n"));
        }
        if notatki.len() > 10 {
            out.push_str(&format!("- … i {} więcej\n", notatki.len() - 10));
        }
    }
    out
}

/// Logika `main` modułu: argparse, przegląd skilli i notatek skarbca, wyjście dla crona.
pub fn main_cli(
    argv: &[String],
    argv0: &str,
    sciezki: &impl Sciezki,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, Blad> {
    let prog = nazwa_programu(argv0);
    let opcje = match parsuj_argumenty(argv) {
        WynikParsowania::Pomoc => {
            return Ok(WynikCli::Pomoc {
                tekst: tekst_pomocy(&prog),
            });
        }
        WynikParsowania::Blad(k) => return Ok(blad_cli(&prog, k)),
        WynikParsowania::Uruchom(a) => a,
    };
    sprawdz_przerwanie(przerwanie)?;
    let build = match opcje.build {
        Some(p) => p,
        None => sciezki.build()?,
    };
    let skarbiec = match opcje.skarbiec {
        Some(p) => p,
        None => sciezki.skarbiec()?,
    };
    let dzis = match opcje.dzis.as_deref() {
        Some(s) if !s.is_empty() => Data::z_iso(s)?,
        _ => Data::now(),
    };
    let lista = stare(&build, dzis, &mut *przerwanie)?;
    let stare_notatki = if skarbiec.is_dir() {
        notatki(&skarbiec, dzis, &mut *przerwanie)?
    } else {
        Vec::new()
    };
    sprawdz_przerwanie(przerwanie)?;
    let wyjscie = tekst_wyniku(&lista, &stare_notatki);
    Ok(WynikCli::Zakonczony { kod: 0, wyjscie })
}

#[cfg(test)]
mod testy {
    use std::cell::Cell;
    use std::fs;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn zapisz(p: &Path, tresc: &str) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    fn data(iso: &str) -> Data {
        Data::z_iso(iso).unwrap()
    }

    fn przerwanie_brak() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn stare_prog_120_dni_jarvo_i_kolejnosc() {
        let t = Katalog::nowy();
        let b = t.sciezka();
        let skill = |agent: &str, katalog: &str, reviewed: &str, jarvo: bool| {
            let meta = if jarvo {
                format!("  jarvo:\n    agent: {agent}\n    reviewed: \"{reviewed}\"\n")
            } else {
                format!("  hermes:\n    reviewed: \"{reviewed}\"\n")
            };
            zapisz(
                &b.join("profiles")
                    .join(agent)
                    .join("skills")
                    .join(katalog)
                    .join("SKILL.md"),
                &format!("---\nname: x\nmetadata:\n{meta}---\n# x\n"),
            );
        };
        skill("jarvo-web", "granica", "2026-01-01", true);
        skill("jarvo-web", "stary", "2025-12-31", true);
        skill("jarvo-web", "obcy", "2024-01-01", false);
        skill("jarvo-web", "nowy", "2026-06-01", true);
        skill("jarvo-web", "kat/gleboki", "2025-12-29", true);
        zapisz(
            &b.join("profiles/jarvo-web/skills/bez/SKILL.md"),
            "---\nname: x\nmetadata:\n  jarvo:\n    agent: x\n---\n",
        );
        let crlf = b.join("profiles/jarvo-wideo/skills/crlf/SKILL.md");
        fs::create_dir_all(crlf.parent().unwrap()).unwrap();
        fs::write(
            &crlf,
            b"---\r\nname: x\r\nmetadata:\r\n  jarvo:\r\n    reviewed: 2025-12-30\r\n---\r\n",
        )
        .unwrap();
        let mut p = przerwanie_brak();
        let wynik = stare(b, data("2026-05-01"), &mut p).unwrap();
        assert_eq!(
            wynik,
            vec![
                ("jarvo-web/gleboki".to_owned(), "2025-12-29".to_owned(), 123),
                ("jarvo-wideo/crlf".to_owned(), "2025-12-30".to_owned(), 122),
                ("jarvo-web/stary".to_owned(), "2025-12-31".to_owned(), 121),
            ]
        );
    }

    #[test]
    fn notatki_ukryte_terminy_i_status() {
        let t = Katalog::nowy();
        let sk = t.sciezka().join("sk");
        let nota = |rel: &str, tresc: &str| zapisz(&sk.join(rel), tresc);
        nota(".ukryty/nota.md", "---\nwazne_do: 2020-01-01\n---\n# x\n");
        nota("pojecia/.ukryta.md", "---\nwazne_do: 2020-01-01\n---\n# x\n");
        nota(
            "pojecia/cena żółtego.md",
            "---\ntyp: fakt\nwazne_do: 2026-10-01\n---\n# x\n",
        );
        nota("pojecia/do_sprawdzenia.md", "---\nstatus: do-sprawdzenia\n---\n# x\n");
        nota(
            "pojecia/przeterminowana.md",
            "---\nwazne_do: 2026-10-01\nstatus: do-sprawdzenia\n---\n# x\n",
        );
        nota("pojecia/przyszla.md", "---\nwazne_do: 2026-10-02\n---\n# x\n");
        nota(
            "pojecia/przyszla_status.md",
            "---\nwazne_do: 2027-01-01\nstatus: do-sprawdzenia\n---\n# x\n",
        );
        nota("inne/bez.md", "# Bez frontmattera\n");
        nota("inne/tekst.txt", "---\nstatus: do-sprawdzenia\n---\n");
        let mut p = przerwanie_brak();
        let wynik = notatki(&sk, data("2026-10-02"), &mut p).unwrap();
        assert_eq!(
            wynik,
            vec![
                "pojecia/cena żółtego (ważna do 2026-10-01)".to_owned(),
                "pojecia/do_sprawdzenia (do sprawdzenia)".to_owned(),
                "pojecia/przeterminowana (ważna do 2026-10-01)".to_owned(),
                "pojecia/przyszla_status (do sprawdzenia)".to_owned(),
            ]
        );
        let mut p = przerwanie_brak();
        assert!(
            notatki(&t.sciezka().join("brak"), data("2026-10-02"), &mut p)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn bledy_daty_odczytu_i_brak_katalogow() {
        assert_eq!(
            data("2024-02-29"),
            Data {
                rok: 2024,
                miesiac: 2,
                dzien: 29
            }
        );
        for zle in ["2023-02-29", "2026-13-01", "2026-1-1", "0000-01-01", "abc"] {
            let blad = Data::z_iso(zle).unwrap_err();
            assert!(matches!(
                blad,
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlaWartosc,
                    ..
                }
            ));
        }
        let t = Katalog::nowy();
        let b = t.sciezka();
        zapisz(
            &b.join("profiles/ag/skills/kat/SKILL.md"),
            "---\nname: x\nmetadata:\n  jarvo:\n    reviewed: 2026-02-30\n---\n",
        );
        let mut p = przerwanie_brak();
        assert!(matches!(
            stare(b, data("2026-05-01"), &mut p),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            })
        ));
        let mut p = przerwanie_brak();
        assert!(
            stare(&t.sciezka().join("brak"), data("2026-05-01"), &mut p)
                .unwrap()
                .is_empty()
        );
        let t2 = Katalog::nowy();
        let zly = t2.sciezka().join("profiles/ag/skills/zly/SKILL.md");
        fs::create_dir_all(zly.parent().unwrap()).unwrap();
        fs::write(
            &zly,
            b"---\nname: x\nmetadata:\n  jarvo:\n    reviewed: 2025-01-01\n---\n# \xff\n",
        )
        .unwrap();
        let mut p = przerwanie_brak();
        assert_eq!(stare(t2.sciezka(), data("2026-05-01"), &mut p).unwrap().len(), 1);
    }

    #[test]
    fn przerwanie_w_strumieniu_plikow() {
        let t = Katalog::nowy();
        let b = t.sciezka();
        zapisz(
            &b.join("profiles/ag/skills/kat/SKILL.md"),
            "---\nname: x\nmetadata:\n  jarvo:\n    reviewed: 2025-01-01\n---\n",
        );
        let sk = b.join("sk");
        zapisz(&sk.join("nota.md"), "---\nstatus: do-sprawdzenia\n---\n");
        let mut pierwsze = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "stop")) };
        let blad = stare(b, data("2026-05-01"), &mut pierwsze).unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
        let mut pierwsze = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "stop")) };
        let blad = notatki(&sk, data("2026-05-01"), &mut pierwsze).unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
        let sciezki = SciezkiStale {
            build: b.to_path_buf(),
            skarbiec: sk.clone(),
            wywolania: Cell::new(0),
        };
        let mut pierwsze = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "stop")) };
        let argv = vec![
            "--build".to_owned(),
            b.to_string_lossy().into_owned(),
            "--skarbiec".to_owned(),
            sk.to_string_lossy().into_owned(),
            "--dzis".to_owned(),
            "2026-05-01".to_owned(),
        ];
        let blad = main_cli(&argv, "swiezosc.py", &sciezki, &mut pierwsze).unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
    }

    struct SciezkiStale {
        build: PathBuf,
        skarbiec: PathBuf,
        wywolania: Cell<usize>,
    }

    impl Sciezki for SciezkiStale {
        fn build(&self) -> Result<PathBuf, Blad> {
            self.wywolania.set(self.wywolania.get() + 1);
            Ok(self.build.clone())
        }

        fn skarbiec(&self) -> Result<PathBuf, Blad> {
            self.wywolania.set(self.wywolania.get() + 1);
            Ok(self.skarbiec.clone())
        }
    }

    #[test]
    fn cli_pomoc_bledy_i_sciezki_leniwe() {
        let sciezki = SciezkiStale {
            build: PathBuf::from("/nie"),
            skarbiec: PathBuf::from("/nie"),
            wywolania: Cell::new(0),
        };
        let mut p = przerwanie_brak();
        let pomoc = main_cli(&["--help".to_owned()], "/x/swiezosc.py", &sciezki, &mut p).unwrap();
        let oczekiwana = format!(
            "usage: swiezosc.py {UZYCIE}\n\n{OPIS_CLI}\n\noptions:\n  \
             -h, --help           show this help message and exit\n  \
             --build BUILD        build floty (domyślnie JARVO_BUILD_DIR albo z\n                       HERMES_HOME)\n  \
             --skarbiec SKARBIEC  skarbiec (domyślnie JARVO_KNOWLEDGE_DIR albo z\n                       HERMES_HOME)\n  \
             --dzis DZIS\n"
        );
        assert_eq!(pomoc, WynikCli::Pomoc { tekst: oczekiwana });
        assert_eq!(sciezki.wywolania.get(), 0);
        let blad = main_cli(&["--zly".to_owned()], "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: format!("usage: swiezosc.py {UZYCIE}\nswiezosc.py: error: unrecognized arguments: --zly\n"),
            }
        );
        let blad = main_cli(&["--bu".to_owned()], "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: format!(
                    "usage: swiezosc.py {UZYCIE}\nswiezosc.py: error: argument --build: expected one argument\n"
                ),
            }
        );
        let blad = main_cli(&["--=x".to_owned()], "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: format!(
                    "usage: swiezosc.py {UZYCIE}\nswiezosc.py: error: ambiguous option: --=x could match \
                     --help, --build, --skarbiec, --dzis\n"
                ),
            }
        );
        let blad = main_cli(&["--help=1".to_owned()], "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: format!(
                    "usage: swiezosc.py {UZYCIE}\nswiezosc.py: error: argument -h/--help: ignored explicit \
                     argument '1'\n"
                ),
            }
        );
        let blad = main_cli(&["--".to_owned()], "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: format!("usage: swiezosc.py {UZYCIE}\nswiezosc.py: error: unrecognized arguments: --\n"),
            }
        );
        let t = Katalog::nowy();
        let argv = vec![
            "--build".to_owned(),
            t.sciezka().join("build").to_string_lossy().into_owned(),
            "--skarbiec".to_owned(),
            t.sciezka().join("sk").to_string_lossy().into_owned(),
            "--dzis".to_owned(),
            "2026-05-01".to_owned(),
        ];
        let wynik = main_cli(&argv, "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            wynik,
            WynikCli::Zakonczony {
                kod: 0,
                wyjscie: String::new()
            }
        );
        assert_eq!(sciezki.wywolania.get(), 0);
        let argv = vec!["--dzis".to_owned(), "zle".to_owned()];
        let blad = main_cli(&argv, "swiezosc.py", &sciezki, &mut p).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        assert_eq!(sciezki.wywolania.get(), 2);
        let argv = vec!["--dzis".to_owned(), "2026-05-01".to_owned()];
        let wynik = main_cli(&argv, "swiezosc.py", &sciezki, &mut p).unwrap();
        assert_eq!(
            wynik,
            WynikCli::Zakonczony {
                kod: 0,
                wyjscie: String::new()
            }
        );
        assert_eq!(sciezki.wywolania.get(), 4);
    }

    #[test]
    fn cli_wynik_obciecie_i_cisza() {
        let t = Katalog::nowy();
        let b = t.sciezka().join("build");
        let sk = t.sciezka().join("sk");
        for i in 0..16 {
            zapisz(
                &b.join(format!("profiles/ag/skills/s{i:02}/SKILL.md")),
                "---\nname: x\nmetadata:\n  jarvo:\n    reviewed: 2025-01-01\n---\n",
            );
        }
        for i in 0..11 {
            zapisz(&sk.join(format!("n{i:02}.md")), "---\nstatus: do-sprawdzenia\n---\n");
        }
        let sciezki = SciezkiStale {
            build: b.clone(),
            skarbiec: sk.clone(),
            wywolania: Cell::new(0),
        };
        let argv = vec![
            "--build".to_owned(),
            b.to_string_lossy().into_owned(),
            "--skarbiec".to_owned(),
            sk.to_string_lossy().into_owned(),
            "--dzis".to_owned(),
            "2026-05-01".to_owned(),
        ];
        let mut p = przerwanie_brak();
        let WynikCli::Zakonczony { kod: 0, wyjscie } = main_cli(&argv, "swiezosc.py", &sciezki, &mut p).unwrap() else {
            panic!("oczekiwano normalnego zakończenia");
        };
        assert!(wyjscie.starts_with(
            "SEDNO: do przejrzenia 16 skilli i 11 notatek skarbca.\n\
             • skille: 16, najstarszy ag/s00 (485 dni)\n\
             • notatki skarbca: 11\n\n"
        ));
        assert!(wyjscie.contains("🗓 Świeżość wiedzy: 16 skilli do przejrzenia (sprawdzone ponad 120 dni temu)\n"));
        assert!(wyjscie.contains("- ag/s14: 2025-01-01 (485 dni)\n"));
        assert!(!wyjscie.contains("- ag/s15:"));
        assert!(wyjscie.contains("📚 Skarbiec: 11 notatek do przejrzenia (Mózg w panelu)\n"));
        assert!(wyjscie.contains("- n09 (do sprawdzenia)\n"));
        assert!(!wyjscie.contains("- n10 "));
        assert_eq!(wyjscie.matches("- … i 1 więcej\n").count(), 2);
        let puste = SciezkiStale {
            build: t.sciezka().join("brak-build"),
            skarbiec: t.sciezka().join("brak-sk"),
            wywolania: Cell::new(0),
        };
        let wynik = main_cli(
            &["--dzis".to_owned(), "2026-05-01".to_owned()],
            "swiezosc.py",
            &puste,
            &mut p,
        )
        .unwrap();
        assert_eq!(
            wynik,
            WynikCli::Zakonczony {
                kod: 0,
                wyjscie: String::new()
            }
        );
    }
}
