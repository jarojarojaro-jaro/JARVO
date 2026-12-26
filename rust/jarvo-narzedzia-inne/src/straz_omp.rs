//! Straż sesji omp: jeden proces na sesję i koniec pliku sesji tam, gdzie skończył ostatni prawdziwy proces.
//!
//! omp wznawia sesję od ostatniej linii pliku (omp://session.md: „loading rebuilds the leaf from the last physical
//! entry”). Zapomniany drugi proces omp na tej samej sesji przy zamknięciu (SIGHUP przy reboocie) dopisuje na końcu
//! swój `session_exit` z rodzicem ze swojego starego punktu, więc następne wznowienie pokazuje rozmowę sprzed dni.
//! 28.11: omp 18.22 wisiał 9 dni na sesji operatora, reboot, wznowienie wróciło do 18.11 i streściło tamten stan.
//!
//! - `procesy()`: procesy omp tego użytkownika `{pid, start, stary, sesja, id, katalog}`; sesja = id albo plik z
//!   `--resume`, a dla omp w terminalu plik z `~/.omp/agent/terminal-sessions/pts-N` (aktualny po `/resume`);
//!   katalog = `--session-dir` albo katalog pliku sesji (None: nie wiadomo); stary = program podmieniony po starcie
//!   procesu (aktualizacja omp), czyli wersja sprzed niej.
//! - `procesy_sesji(sesja, wszystkie, katalog)`: procesy z tą sesją; z `katalog` tylko te, których katalog sesji to
//!   ten katalog albo nieznany. 1.12: testy z atrapą sesji „01a13b13-14db” (przedrostek id Kernela) zamykały
//!   prawdziwy omp Kernela z `~/kernel/sesje`, bo samo id pasowało; omp z innym `--session-dir` to inna sesja.
//! - `koniec(plik)`: `{ok, powod, lisc, najnowsza, cel, czas}`; ostatnia linia to „wyjście z przeszłości”, gdy jest
//!   `session_exit`, którego gałąź nie ma ostatniej wiadomości zapisanej przed nim, a do tego jest po sygnale albo ze
//!   starszej wersji omp (zwykłe wyjście tej samej wersji = świadome /tree, ok); `cel` = ostatni wpis przed ciągiem
//!   takich wyjść (punkt ostatniego prawdziwego procesu).
//! - `napraw(plik)`: dopisuje wpis `custom` `jarvo-straz-konca` z rodzicem `cel`; reszta pliku nietknięta.
//! - `zamknij(pidy, wyslij)`: SIGTERM, do 20 s, potem SIGKILL; `wyslij(pid, sygnał)` zamiast os.kill; zwraca pidy,
//!   które się skończyły.
//! - `apt_pracuje()`: polecenia apt, dpkg i unattended-upgrade w toku (restart w trakcie psuje pakiety).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::nowe_linie;
use jarvo_fundament::sciezka::{nazwa_path, tekst as tekst_sciezki};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

/// Typ wpisu naprawy dopisywanego do pliku sesji.
pub(crate) const TYP_NAPRAWY: &str = "jarvo-straz-konca";
/// Domyślny czas między SIGTERM a SIGKILL w `zamknij`.
pub const ZAMKNIJ_S: f64 = 20.0;
/// Wzór znacznika czasu wpisu (`_CZAS` w Pythonie).
pub(crate) const WZOR_CZAS: &[u8] = b"\"timestamp\":\"([0-9T:.Z-]+)\"";
/// Wzór wersji omp w wpisie (`_WERSJA` w Pythonie).
pub(crate) const WZOR_WERSJA: &[u8] = b"\"runtime\":\\{\"version\":\"([0-9.]+)\"";
/// Wzór id i rodzica wpisu (`_WPIS` w Pythonie).
pub(crate) const WZOR_WPIS: &[u8] = b"\"id\":\"([0-9a-f]{8})\",\"parentId\":(?:null|\"([0-9a-f]{8})\")";
/// Wzór typu wpisu na początku linii (`_TYP` w Pythonie).
pub(crate) const WZOR_TYP: &[u8] = b"^\\{\"type\":\"([a-z_]+)\"";
/// Wzór id sesji w nazwie pliku (`_ID_SESJI` w Pythonie).
pub(crate) const WZOR_ID_SESJI: &str = r"([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})";
/// Nazwy procesów apt/dpkg, które blokują restart pakietów (`_APT` w Pythonie).
pub(crate) const APT: [&str; 5] = ["apt", "apt-get", "aptitude", "dpkg", "unattended-upgr"];
/// Porcja pliku czytana naraz z przerwaniem (`koniec`, `napraw`).
const PORCJA_ODCZYTU: usize = 64 * 1024;

/// Katalog plików terminal-sessions omp (`~/.omp/agent/terminal-sessions`).
pub(crate) fn terminale() -> Result<PathBuf, Blad> {
    let sciezka = system::dom()?.join(".omp").join("agent").join("terminal-sessions");
    Ok(system::pathlib(sciezka.as_os_str()))
}

fn opis_bledu(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

// ---------------------------------------------------------------- procesy

/// `_czytaj`: cały plik jako tekst UTF-8 z zamianą złych bajtów i uniwersalnymi końcami linii; błąd odczytu to "".
pub(crate) fn czytaj(sciezka: &Path) -> String {
    match fs::read(sciezka) {
        Ok(dane) => {
            let tekst = String::from_utf8_lossy(&dane);
            nowe_linie(&tekst).into_owned()
        }
        Err(_) => String::new(),
    }
}

/// Argumenty procesu z `/proc/<pid>/cmdline` (bez pustych elementów).
pub(crate) fn argumenty(pid: i64) -> Vec<String> {
    czytaj(Path::new(&format!("/proc/{pid}/cmdline")))
        .split('\0')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Czas startu systemu z `/proc/stat` (`btime`), 0.0 gdy brak.
pub(crate) fn start_systemu() -> f64 {
    let tekst = czytaj(Path::new("/proc/stat"));
    for linia in tekst.split('\n') {
        if let Some(reszta) = linia.strip_prefix("btime ") {
            let koniec = reszta.find(|c: char| !c.is_ascii_digit()).unwrap_or(reszta.len());
            let cyfry = &reszta[..koniec];
            if !cyfry.is_empty() {
                return cyfry.parse::<f64>().unwrap_or(0.0);
            }
        }
    }
    0.0
}

/// Pola `/proc/<pid>/stat` po nazwie procesu (nazwa może mieć spacje i nawiasy): [0] = stan, [4] = tty_nr.
pub fn stat(pid: i64) -> Vec<String> {
    let s = czytaj(Path::new(&format!("/proc/{pid}/stat")));
    if let Some((pozycja, _)) = s.char_indices().rev().find(|(_, z)| *z == ')') {
        let mut reszta = s[pozycja + 1..].chars();
        reszta.next();
        return system::py_split(reszta.as_str()).map(str::to_owned).collect();
    }
    Vec::new()
}

/// Numer `/dev/pts/N` z tty_nr jądra (główne 136..143 = pts).
pub(crate) fn pts(tty_nr: i64) -> Option<i64> {
    let glowny = (tty_nr >> 8) & 0xFFF;
    let poboczny = (tty_nr & 0xFF) | ((tty_nr >> 12) & 0xFFF00);
    (136..=143).contains(&glowny).then_some((glowny - 136) * 256 + poboczny)
}

/// Sesja z argumentów omp: `--resume`, `--restore` albo `-r` (osobno albo `=wartość`).
pub(crate) fn sesja_z_argumentow(argv: &[String]) -> Option<String> {
    for (i, a) in argv.iter().enumerate() {
        for (flaga, z_rownaniem) in [("--resume", "--resume="), ("--restore", "--restore="), ("-r", "-r=")] {
            if a == flaga && i + 1 < argv.len() {
                return Some(argv[i + 1].clone());
            }
            if let Some(reszta) = a.strip_prefix(z_rownaniem) {
                return Some(reszta.to_owned());
            }
        }
    }
    None
}

fn znajdz_id_sesji(tekst: &str) -> Option<String> {
    let b = tekst.as_bytes();
    let mut start = 0;
    while start + 36 <= b.len() {
        let mut i = start;
        let mut ok = true;
        for (numer, dlugosc) in [8usize, 4, 4, 4, 12].into_iter().enumerate() {
            if numer > 0 {
                if b.get(i) != Some(&b'-') {
                    ok = false;
                    break;
                }
                i += 1;
            }
            for _ in 0..dlugosc {
                match b.get(i) {
                    Some(z) if z.is_ascii_digit() || (b'a'..=b'f').contains(z) => i += 1,
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
        }
        if ok {
            return Some(tekst[start..i].to_owned());
        }
        start += 1;
    }
    None
}

/// Id sesji z id (także przedrostka) albo ze ścieżki pliku `<czas>_<id>.jsonl`.
pub(crate) fn id_sesji(sesja: Option<&str>) -> Option<String> {
    let sesja = sesja.filter(|s| !s.is_empty())?;
    let nazwa = nazwa_path(Path::new(sesja));
    if let Some(id) = znajdz_id_sesji(&nazwa) {
        return Some(id);
    }
    if !sesja.contains('/') {
        return Some(nazwa);
    }
    None
}

/// Katalog sesji procesu: `--session-dir` (względny od katalogu roboczego procesu), inaczej katalog pliku sesji
/// (omp w terminalu, `--resume <plik>`); None = omp z domyślnym katalogiem, którego stąd nie wiadomo.
pub(crate) fn katalog_sesji(pid: i64, argv: &[String], sesja: Option<&str>) -> Result<Option<String>, Blad> {
    for (i, a) in argv.iter().enumerate() {
        let k = if a == "--session-dir" && i + 1 < argv.len() {
            Some(argv[i + 1].as_str())
        } else {
            a.strip_prefix("--session-dir=")
        };
        let Some(k) = k.filter(|k| !k.is_empty()) else {
            continue;
        };
        let k_sciezka = if system::isabs(OsStr::new(k)) {
            PathBuf::from(k)
        } else {
            let cwd = match fs::read_link(Path::new(&format!("/proc/{pid}/cwd"))) {
                Ok(c) => c,
                Err(_) => return Ok(None),
            };
            system::join(cwd.as_os_str(), OsStr::new(k))
        };
        let real = system::realpath(k_sciezka.as_os_str()).map_err(Blad::bez_sciezki)?;
        return Ok(Some(tekst_sciezki(&real)));
    }
    let Some(sesja) = sesja.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !sesja.contains('/') {
        return Ok(None);
    }
    let katalog = system::dirname(OsStr::new(sesja));
    let real = system::realpath(katalog.as_os_str()).map_err(Blad::bez_sciezki)?;
    Ok(Some(tekst_sciezki(&real)))
}

/// Sesja omp w terminalu z pliku `~/.omp/agent/terminal-sessions/pts-N` (drugi wiersz z ścieżką `.jsonl`).
pub(crate) fn sesja_terminala(terminale: &Path, _pid: i64, start: f64, pola: &[String]) -> Option<String> {
    let n = pts(pola.get(4)?.parse::<i64>().ok()?)?;
    let plik = terminale.join(format!("pts-{n}"));
    let meta = fs::metadata(&plik).ok()?;
    let mtime = meta.modified().ok()?;
    let mtime = match mtime.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    if mtime < start - 1.0 {
        return None;
    }
    let tekst = czytaj(&plik);
    let linie = linie(&tekst);
    let druga = system::py_strip(linie.get(1)?);
    if druga.ends_with(".jsonl") {
        Some(druga.to_owned())
    } else {
        None
    }
}

/// Proces omp: `pid`, `start` (zaokrąglony czas startu), `stary` (program podmieniony po starcie), `sesja`, `id`,
/// `katalog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proces {
    pub pid: i64,
    pub start: i64,
    pub stary: bool,
    pub sesja: Option<String>,
    pub id: Option<String>,
    pub katalog: Option<String>,
}

#[cfg(unix)]
fn tik_systemu() -> f64 {
    // SAFETY: sysconf czyta stałą systemową i nie dotyka pamięci procesu.
    let wartosc = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if wartosc > 0 { wartosc as f64 } else { 100.0 }
}

#[cfg(not(unix))]
fn tik_systemu() -> f64 {
    100.0
}

/// Procesy omp tego użytkownika (bez procesów pomocniczych `__omp_worker...`). Poza Linuksem: [].
pub fn procesy(terminale: &Path) -> Result<Vec<Proces>, Blad> {
    procesy_z_przerwaniem(terminale, &mut || Ok(()))
}

/// Jak `procesy`, z przerwaniem sprawdzanym przy każdym wpisie `/proc`.
pub(crate) fn procesy_z_przerwaniem(
    terminale: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Proces>, Blad> {
    przerwanie().map_err(Blad::bez_sciezki)?;
    if !Path::new("/proc").is_dir() {
        return Ok(Vec::new());
    }
    let btime = start_systemu();
    let tik = tik_systemu();
    let mut wynik = Vec::new();
    let wpisy = fs::read_dir("/proc").map_err(|e| Blad::systemu(e, Path::new("/proc")))?;
    for wpis in wpisy {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let Ok(wpis) = wpis else { continue };
        let nazwa = wpis.file_name();
        let nazwa_b = system::bajty(&nazwa);
        if nazwa_b.is_empty() || !nazwa_b.iter().all(|z| z.is_ascii_digit()) {
            continue;
        }
        let Some(pid) = std::str::from_utf8(nazwa_b).ok().and_then(|s| s.parse::<i64>().ok()) else {
            continue;
        };
        let exe = match fs::read_link(Path::new(&format!("/proc/{pid}/exe"))) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let exe_b = system::bajty(exe.as_os_str());
        let stary = exe_b.ends_with(b" (deleted)");
        let exe_bez_b = if stary {
            exe_b[..exe_b.len() - 10].to_vec()
        } else {
            exe_b.to_vec()
        };
        let exe_bez = system::z_bajtow(exe_bez_b);
        let argv = argumenty(pid);
        let exe_ok = nazwa_programu(&exe_bez);
        let argv_ok = argv.first().is_some_and(|a| nazwa_programu(OsStr::new(a)));
        if !exe_ok && !argv_ok {
            continue;
        }
        if argv.get(1).is_some_and(|a| a.starts_with("__omp_")) {
            continue;
        }
        let pola = stat(pid);
        let start = match pola.get(19).and_then(|s| s.parse::<i64>().ok()) {
            Some(wart) => btime + wart as f64 / tik,
            None => 0.0,
        };
        let sesja = sesja_terminala(terminale, pid, start, &pola).or_else(|| sesja_z_argumentow(&argv));
        let id = id_sesji(sesja.as_deref());
        let katalog = katalog_sesji(pid, &argv, sesja.as_deref())?;
        wynik.push(Proces {
            pid,
            start: start.round_ties_even() as i64,
            stary,
            sesja,
            id,
            katalog,
        });
    }
    wynik.sort_by_key(|p| p.start);
    Ok(wynik)
}

fn nazwa_programu(p: &OsStr) -> bool {
    let nazwa = system::basename(p);
    system::bajty(nazwa.as_os_str()) == b"omp"
}

/// Czy id procesu pasuje do sesji: id albo jego przedrostek w którąkolwiek stronę.
pub(crate) fn pasuje_id(id: &str, sesja: &str) -> bool {
    !id.is_empty() && (id.starts_with(sesja) || sesja.starts_with(id))
}

/// Procesy omp z sesją `sesja`; z `katalog` bez procesów z innym katalogiem sesji (to inna sesja, choćby id było
/// to samo).
pub fn procesy_sesji(sesja: &str, wszystkie: &[Proces], katalog: Option<&Path>) -> Result<Vec<Proces>, Blad> {
    let k = match katalog {
        Some(k) => Some(tekst_sciezki(
            &system::realpath(k.as_os_str()).map_err(Blad::bez_sciezki)?,
        )),
        None => None,
    };
    Ok(wszystkie
        .iter()
        .filter(|p| {
            let id_ok = p.id.as_deref().is_some_and(|id| pasuje_id(id, sesja));
            let katalog_ok = k.is_none() || p.katalog.is_none() || p.katalog == k;
            id_ok && katalog_ok
        })
        .cloned()
        .collect())
}

/// Czy proces żyje (jest wpis w `/proc/<pid>/stat` i nie jest zombie).
pub(crate) fn zyje(pid: i64) -> bool {
    let pola = stat(pid);
    !pola.is_empty() && pola[0] != "Z"
}

/// Sygnał wysyłany procesowi przez `zamknij`: najpierw SIGTERM, po czasie SIGKILL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sygnal {
    Term,
    Kill,
}

#[cfg(unix)]
fn sen<E>(czas: Duration, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    przerwanie()?;
    let mut pozostalo = czas;
    while pozostalo > Duration::ZERO {
        let zadanie = libc::timespec {
            tv_sec: pozostalo.as_secs() as libc::time_t,
            tv_nsec: pozostalo.subsec_nanos() as libc::c_long,
        };
        let mut reszta = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: oba wskaźniki wskazują poprawne, żywe struktury timespec.
        let wynik = unsafe { libc::nanosleep(&zadanie, &mut reszta) };
        if wynik == 0 {
            break;
        }
        let blad = io::Error::last_os_error();
        if blad.kind() == io::ErrorKind::Interrupted {
            przerwanie()?;
            pozostalo = Duration::new(reszta.tv_sec.max(0) as u64, reszta.tv_nsec.max(0) as u32);
            continue;
        }
        break;
    }
    Ok(())
}

#[cfg(not(unix))]
fn sen<E>(czas: Duration, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    let poczatek = Instant::now();
    loop {
        przerwanie()?;
        let pozostalo = czas.saturating_sub(poczatek.elapsed());
        if pozostalo.is_zero() {
            break;
        }
        std::thread::sleep(pozostalo.min(Duration::from_millis(50)));
    }
    Ok(())
}

/// SIGTERM, do `czas` s SIGKILL; sygnał przez `wyslij(pid, sygnał)`; zwraca pidy, które już nie żyją.
pub fn zamknij<E>(
    pidy: &[i64],
    czas: f64,
    wyslij: &mut dyn FnMut(i64, Sygnal) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Vec<i64>, E> {
    for &pid in pidy {
        wyslij(pid, Sygnal::Term)?;
    }
    let poczatek = Instant::now();
    while poczatek.elapsed().as_secs_f64() < czas && pidy.iter().any(|&pid| zyje(pid)) {
        przerwanie()?;
        sen(Duration::from_millis(250), przerwanie)?;
    }
    for &pid in pidy {
        if zyje(pid) {
            wyslij(pid, Sygnal::Kill)?;
        }
    }
    sen(Duration::from_millis(200), przerwanie)?;
    Ok(pidy.iter().copied().filter(|&pid| !zyje(pid)).collect())
}

/// Polecenia apt/dpkg w toku (bez stałego strażnika `unattended-upgrade-shutdown`, który czeka na sygnał).
pub fn apt_pracuje() -> Vec<String> {
    apt_pracuje_z_przerwaniem(&mut || Ok(())).unwrap_or_default()
}

/// Jak `apt_pracuje`, z przerwaniem sprawdzanym przy każdym wpisie `/proc`.
pub(crate) fn apt_pracuje_z_przerwaniem(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<String>, Blad> {
    przerwanie().map_err(Blad::bez_sciezki)?;
    if !Path::new("/proc").is_dir() {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    let wpisy = match fs::read_dir("/proc") {
        Ok(wpisy) => wpisy,
        Err(_) => return Ok(wynik),
    };
    for wpis in wpisy.flatten() {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let nazwa = wpis.file_name();
        let b = system::bajty(&nazwa);
        if b.is_empty() || !b.iter().all(|z| z.is_ascii_digit()) {
            continue;
        }
        let Some(pid) = std::str::from_utf8(b).ok().and_then(|s| s.parse::<i64>().ok()) else {
            continue;
        };
        let comm = czytaj(Path::new(&format!("/proc/{pid}/comm")));
        if !APT.contains(&system::py_strip(&comm)) {
            continue;
        }
        let argv = argumenty(pid).join(" ");
        if !argv.contains("unattended-upgrade-shutdown") {
            wynik.push(argv.chars().take(120).collect());
        }
    }
    Ok(wynik)
}

// ---------------------------------------------------------------- koniec pliku sesji

/// Wersja omp z tekstu: do trzech pierwszych ciągów cyfr jako liczby.
pub(crate) fn wersja(tekst: &str) -> Vec<u64> {
    let mut wynik = Vec::new();
    let b = tekst.as_bytes();
    let mut i = 0;
    while i < b.len() && wynik.len() < 3 {
        if b[i].is_ascii_digit() {
            let poczatek = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let liczba = std::str::from_utf8(&b[poczatek..i])
                .unwrap_or("")
                .parse::<u64>()
                .unwrap_or(u64::MAX);
            wynik.push(liczba);
        } else {
            i += 1;
        }
    }
    wynik
}

fn wersja_z_json(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(wartosc) if prawdziwa(wartosc) => wersja(&tekst_pythona(wartosc)),
        _ => Vec::new(),
    }
}

/// Ścieżka w grafie rodziców od wpisu `od` do korzenia (bez cykli).
pub(crate) fn sciezka(rodzic: &HashMap<String, Option<String>>, od: &str) -> HashSet<String> {
    let mut widziane = HashSet::new();
    let mut i = od.to_owned();
    while !i.is_empty() && !widziane.contains(&i) {
        widziane.insert(i.clone());
        i = rodzic.get(&i).cloned().flatten().unwrap_or_default();
    }
    widziane
}

fn znajdz_od(dane: &[u8], wzor: &[u8], od: usize) -> Option<usize> {
    if od > dane.len() || wzor.is_empty() {
        return None;
    }
    dane[od..].windows(wzor.len()).position(|w| w == wzor).map(|i| i + od)
}

fn znajdz_czas(linia: &[u8]) -> Option<String> {
    const PREFIKS: &[u8] = b"\"timestamp\":\"";
    let mut od = 0;
    while let Some(i) = znajdz_od(linia, PREFIKS, od) {
        let poczatek = i + PREFIKS.len();
        let mut koniec = poczatek;
        while koniec < linia.len()
            && (linia[koniec].is_ascii_digit() || matches!(linia[koniec], b'T' | b':' | b'.' | b'Z' | b'-'))
        {
            koniec += 1;
        }
        if koniec > poczatek && linia.get(koniec) == Some(&b'"') {
            return Some(String::from_utf8_lossy(&linia[poczatek..koniec]).into_owned());
        }
        od = i + 1;
    }
    None
}

fn znajdz_wersje(linia: &[u8]) -> Option<String> {
    const PREFIKS: &[u8] = b"\"runtime\":{\"version\":\"";
    let mut od = 0;
    while let Some(i) = znajdz_od(linia, PREFIKS, od) {
        let poczatek = i + PREFIKS.len();
        let mut koniec = poczatek;
        while koniec < linia.len() && (linia[koniec].is_ascii_digit() || linia[koniec] == b'.') {
            koniec += 1;
        }
        if koniec > poczatek && linia.get(koniec) == Some(&b'"') {
            return Some(String::from_utf8_lossy(&linia[poczatek..koniec]).into_owned());
        }
        od = i + 1;
    }
    None
}

fn typ_linii(linia: &[u8]) -> Option<&[u8]> {
    const PREFIKS: &[u8] = b"{\"type\":\"";
    let reszta = linia.strip_prefix(PREFIKS)?;
    let mut koniec = 0;
    while koniec < reszta.len() && (reszta[koniec].is_ascii_lowercase() || reszta[koniec] == b'_') {
        koniec += 1;
    }
    if koniec > 0 && reszta.get(koniec) == Some(&b'"') {
        Some(&reszta[..koniec])
    } else {
        None
    }
}

const WPIS_PREFIKS: &[u8] = b"\"id\":\"";
const WPIS_SRODEK: &[u8] = b"\",\"parentId\":";

fn hex8(b: &[u8]) -> bool {
    b.len() == 8 && b.iter().all(|z| z.is_ascii_digit() || (b'a'..=b'f').contains(z))
}

struct DopasowanieWpisu<'a> {
    koniec: usize,
    id: &'a [u8],
    rodzic: Option<&'a [u8]>,
}

fn dopasuj_wpis(linia: &[u8], start: usize) -> Option<DopasowanieWpisu<'_>> {
    let reszta = linia.get(start..)?;
    if !reszta.starts_with(WPIS_PREFIKS) {
        return None;
    }
    let p = start + WPIS_PREFIKS.len();
    let id = linia.get(p..p + 8)?;
    if !hex8(id) {
        return None;
    }
    let q = p + 8;
    if !linia.get(q..)?.starts_with(WPIS_SRODEK) {
        return None;
    }
    let r = q + WPIS_SRODEK.len();
    if linia.get(r..)?.starts_with(b"null") {
        return Some(DopasowanieWpisu {
            koniec: r + 4,
            id,
            rodzic: None,
        });
    }
    if linia.get(r) == Some(&b'"') {
        let s = r + 1;
        let par = linia.get(s..s + 8)?;
        if hex8(par) && linia.get(s + 8) == Some(&b'"') {
            return Some(DopasowanieWpisu {
                koniec: s + 9,
                id,
                rodzic: Some(par),
            });
        }
    }
    None
}

fn znajdz_wpis(linia: &[u8]) -> Option<(String, Option<String>)> {
    let mut od = 0;
    while let Some(i) = znajdz_od(linia, WPIS_PREFIKS, od) {
        if let Some(dop) = dopasuj_wpis(linia, i) {
            return Some((
                String::from_utf8_lossy(dop.id).into_owned(),
                dop.rodzic.map(|p| String::from_utf8_lossy(p).into_owned()),
            ));
        }
        od = i + 1;
    }
    None
}

fn wpisy_wszystkie(dane: &[u8]) -> Vec<(String, Option<String>)> {
    let mut wynik = Vec::new();
    let mut od = 0;
    while let Some(i) = znajdz_od(dane, WPIS_PREFIKS, od) {
        if let Some(dop) = dopasuj_wpis(dane, i) {
            wynik.push((
                String::from_utf8_lossy(dop.id).into_owned(),
                dop.rodzic.map(|p| String::from_utf8_lossy(p).into_owned()),
            ));
            od = dop.koniec;
        } else {
            od = i + 1;
        }
    }
    wynik
}

fn mapa_konca() -> Map<String, Value> {
    let mut mapa = Map::new();
    mapa.insert("ok".into(), Value::Bool(true));
    mapa.insert("powod".into(), Value::String(String::new()));
    mapa.insert("lisc".into(), Value::Null);
    mapa.insert("najnowsza".into(), Value::Null);
    mapa.insert("cel".into(), Value::Null);
    mapa.insert("czas".into(), Value::Null);
    mapa
}

fn opcjonalny(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

fn powod_wyjscia(dane: &Map<String, Value>) -> String {
    let opis = |klucz: &str| dane.get(klucz).filter(|v| prawdziwa(v)).map(tekst_pythona);
    opis("reason")
        .or_else(|| opis("kind"))
        .unwrap_or_else(|| "?".to_owned())
}

fn wersja_tekst(wersja: &[u64]) -> String {
    if wersja.is_empty() {
        "?".to_owned()
    } else {
        wersja.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(".")
    }
}

struct Wyjscie {
    dane: Map<String, Value>,
    wersja: Vec<u64>,
    przed: Option<String>,
    wersja_przed: Vec<u64>,
}

struct StanKonca {
    rodzic: HashMap<String, Option<String>>,
    czas: HashMap<String, String>,
    kolejnosc: Vec<String>,
    wyjscia: HashMap<String, Wyjscie>,
    wiadomosc: Option<String>,
    wersja_wiadomosci: Vec<u64>,
}

impl StanKonca {
    fn nowy() -> Self {
        StanKonca {
            rodzic: HashMap::new(),
            czas: HashMap::new(),
            kolejnosc: Vec::new(),
            wyjscia: HashMap::new(),
            wiadomosc: None,
            wersja_wiadomosci: Vec::new(),
        }
    }

    fn linia(&mut self, linia: &[u8]) -> Result<(), Blad> {
        let Some((i, par)) = znajdz_wpis(linia) else {
            return Ok(());
        };
        self.rodzic.insert(i.clone(), par);
        self.kolejnosc.push(i.clone());
        if let Some(c) = znajdz_czas(linia) {
            self.czas.insert(i.clone(), c);
        }
        if matches!(typ_linii(linia), Some(t) if t == b"message") {
            let wersja_tekst = znajdz_wersje(linia).unwrap_or_default();
            self.wiadomosc = Some(i);
            self.wersja_wiadomosci = wersja(&wersja_tekst);
        } else {
            let przod = &linia[..linia.len().min(300)];
            const ZNACZNIK: &[u8] = b"\"customType\":\"session_exit\"";
            if przod.windows(ZNACZNIK.len()).any(|w| w == ZNACZNIK) {
                let Ok(d) = jarvo_fundament::json::z_bajtow(linia) else {
                    return Ok(());
                };
                let mapa = match &d {
                    Value::Object(m) => m,
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                        ));
                    }
                };
                let dane = match mapa.get("data") {
                    Some(Value::Object(m)) => m.clone(),
                    _ => Map::new(),
                };
                let runtime = match mapa.get("runtime") {
                    Some(v) if prawdziwa(v) => match v {
                        Value::Object(m) => Some(m),
                        inne => {
                            return Err(Blad::komunikat(
                                Rodzaj::BrakAtrybutu,
                                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                            ));
                        }
                    },
                    _ => None,
                };
                let wersja_tekst = runtime.and_then(|m| m.get("version"));
                let przed = self.wiadomosc.clone();
                let wersja_przed = self.wersja_wiadomosci.clone();
                self.wyjscia.insert(
                    i,
                    Wyjscie {
                        dane,
                        wersja: wersja_z_json(wersja_tekst),
                        przed,
                        wersja_przed,
                    },
                );
            }
        }
        Ok(())
    }
}

/// Czy ostatnia linia pliku sesji to wyjście z przeszłości (patrz opis modułu); wtedy `cel` do naprawy.
pub fn koniec(plik: &Path) -> Result<Value, Blad> {
    koniec_z_przerwaniem(plik, &mut || Ok(()))
}

/// Ile końca pliku wystarcza w zwykłej sesji (plik sesji ma setki MB, a sprawdzenie idzie co kilka minut).
const OGON: u64 = 4 << 20;

/// `koniec` z samej końcówki pliku, gdy ona rozstrzyga: ostatnia linia to nie wyjście albo to wyjście z bieżącej
/// gałęzi rozmowy. `None`: trzeba przeczytać cały plik.
fn koniec_z_ogona(czytnik: &mut fs::File) -> Option<Value> {
    let rozmiar = czytnik.metadata().ok()?.len();
    let start = rozmiar.checked_sub(OGON).filter(|s| *s > 0)?;
    czytnik.seek(SeekFrom::Start(start)).ok()?;
    let mut dane = Vec::with_capacity(OGON as usize);
    Read::take(&mut *czytnik, OGON).read_to_end(&mut dane).ok()?;
    let pierwsza = dane.iter().position(|b| *b == b'\n')? + 1;
    let mut stan = StanKonca::nowy();
    for linia in dane[pierwsza..].split_inclusive(|b| *b == b'\n') {
        stan.linia(linia).ok()?;
    }
    let lisc = stan.kolejnosc.last()?;
    let najnowsza = match stan.wyjscia.get(lisc) {
        Some(w) => w
            .przed
            .clone()
            .filter(|przed| sciezka(&stan.rodzic, lisc).contains(przed))?,
        None => stan.wiadomosc.clone()?,
    };
    let mut wynik = mapa_konca();
    wynik.insert("lisc".into(), Value::String(lisc.clone()));
    wynik.insert("najnowsza".into(), Value::String(najnowsza));
    Some(Value::Object(wynik))
}

/// Jak `koniec`, z przerwaniem sprawdzanym co porcję odczytu pliku sesji; błąd przerwania nie jest wynikiem
/// „brak pliku sesji”.
pub(crate) fn koniec_z_przerwaniem(plik: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    if system::bajty(plik.as_os_str()).contains(&0) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"));
    }
    let mut wynik = mapa_konca();
    let mut stan = StanKonca::nowy();
    let mut czytnik = match fs::File::open(plik) {
        Ok(f) => f,
        Err(e) => {
            let powod = format!("brak pliku sesji: {}", opis_bledu(&e));
            wynik.insert("ok".into(), Value::Bool(false));
            wynik.insert("powod".into(), Value::String(powod));
            return Ok(Value::Object(wynik));
        }
    };
    if let Some(gotowe) = koniec_z_ogona(&mut czytnik) {
        return Ok(gotowe);
    }
    if let Err(e) = czytnik.rewind() {
        wynik.insert("ok".into(), Value::Bool(false));
        wynik.insert(
            "powod".into(),
            Value::String(format!("brak pliku sesji: {}", opis_bledu(&e))),
        );
        return Ok(Value::Object(wynik));
    }
    let mut bufor = vec![0u8; PORCJA_ODCZYTU];
    let mut reszta = Vec::new();
    loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let n = match czytnik.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie().map_err(Blad::bez_sciezki)?;
                continue;
            }
            Err(e) => {
                let powod = format!("brak pliku sesji: {}", opis_bledu(&e));
                wynik.insert("ok".into(), Value::Bool(false));
                wynik.insert("powod".into(), Value::String(powod));
                return Ok(Value::Object(wynik));
            }
        };
        let mut od = 0;
        for (i, &b) in bufor[..n].iter().enumerate() {
            if b == b'\n' {
                reszta.extend_from_slice(&bufor[od..=i]);
                stan.linia(&reszta)?;
                reszta.clear();
                od = i + 1;
            }
        }
        if od < n {
            reszta.extend_from_slice(&bufor[od..n]);
        }
    }
    if !reszta.is_empty() {
        stan.linia(&reszta)?;
    }
    let StanKonca {
        rodzic,
        czas,
        kolejnosc,
        wyjscia,
        wiadomosc,
        ..
    } = stan;
    if kolejnosc.is_empty() {
        return Ok(Value::Object(wynik));
    }
    let z_przeszlosci = |i: &str| -> bool {
        let Some(w) = wyjscia.get(i) else {
            return false;
        };
        let Some(przed) = &w.przed else {
            return false;
        };
        if sciezka(&rodzic, i).contains(przed) {
            return false;
        }
        let normalne = matches!(w.dane.get("kind"), Some(Value::String(s)) if s == "normal");
        !normalne || w.wersja < w.wersja_przed
    };
    let lisc = kolejnosc.last().cloned().unwrap_or_default();
    let najnowsza = match wyjscia.get(&lisc) {
        Some(w) => w.przed.clone(),
        None => wiadomosc.clone(),
    };
    wynik.insert("lisc".into(), Value::String(lisc.clone()));
    wynik.insert("najnowsza".into(), opcjonalny(najnowsza));
    if !z_przeszlosci(&lisc) {
        return Ok(Value::Object(wynik));
    }
    let mut cel: Option<String> = None;
    for i in kolejnosc[..kolejnosc.len() - 1].iter().rev() {
        if !z_przeszlosci(i) {
            cel = Some(i.clone());
            break;
        }
    }
    let Some(wyjscie) = wyjscia.get(&lisc) else {
        return Ok(Value::Object(wynik));
    };
    let powod = format!(
        "ostatnia linia to wyjście ({}, omp {}) innego procesu ze starszego punktu rozmowy",
        powod_wyjscia(&wyjscie.dane),
        wersja_tekst(&wyjscie.wersja)
    );
    let czas_wyjscia = czas.get(cel.as_deref().unwrap_or("")).cloned();
    wynik.insert("ok".into(), Value::Bool(false));
    wynik.insert("powod".into(), Value::String(powod));
    wynik.insert("cel".into(), opcjonalny(cel));
    wynik.insert("czas".into(), opcjonalny(czas_wyjscia));
    Ok(Value::Object(wynik))
}

#[cfg(unix)]
fn czytaj_losowe(bajty: &mut [u8]) -> bool {
    std::fs::File::open("/dev/urandom")
        .and_then(|mut plik| plik.read_exact(bajty))
        .is_ok()
}

#[cfg(not(unix))]
fn czytaj_losowe(_bajty: &mut [u8]) -> bool {
    false
}

fn losowy_hex8() -> String {
    let mut bajty = [0u8; 4];
    if !czytaj_losowe(&mut bajty) {
        static LICZNIK: AtomicU64 = AtomicU64::new(0);
        let mut skrot = std::collections::hash_map::RandomState::new().build_hasher();
        skrot.write_u64(LICZNIK.fetch_add(1, Ordering::Relaxed));
        let czas = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        skrot.write_u64(czas);
        skrot.write_u32(std::process::id());
        bajty = (skrot.finish() as u32).to_le_bytes();
    }
    use std::fmt::Write as _;
    let mut wynik = String::with_capacity(8);
    for b in bajty {
        let _ = write!(&mut wynik, "{b:02x}");
    }
    wynik
}

fn data_z_dni(dni: i64) -> (i64, u32, u32) {
    let z = dni + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let rok = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let miesiac = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let rok = if miesiac <= 2 { rok + 1 } else { rok };
    (rok, miesiac, dzien)
}

fn teraz_iso() -> String {
    let teraz = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let sekundy = teraz.as_secs() as i64;
    let milisekundy = teraz.subsec_millis();
    let dni = sekundy.div_euclid(86_400);
    let reszta = sekundy.rem_euclid(86_400);
    let (rok, miesiac, dzien) = data_z_dni(dni);
    let godzina = reszta / 3600;
    let minuta = (reszta % 3600) / 60;
    let sekunda = reszta % 60;
    format!("{rok:04}-{miesiac:02}-{dzien:02}T{godzina:02}:{minuta:02}:{sekunda:02}.{milisekundy:03}Z")
}

fn czytaj_calosc_z_przerwaniem(plik: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<u8>, Blad> {
    let mut plik_we = fs::File::open(plik).map_err(|e| Blad::systemu(e, plik))?;
    let mut bufor = vec![0u8; PORCJA_ODCZYTU];
    let mut dane = Vec::new();
    loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        match plik_we.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => dane.extend_from_slice(&bufor[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie().map_err(Blad::bez_sciezki)?;
            }
            Err(e) => return Err(Blad::systemu(e, plik)),
        }
    }
    Ok(dane)
}

/// Koniec nie prowadzi do najnowszej wiadomości: dopisuje wpis z rodzicem `cel` (omp wznowi od niego).
pub fn napraw(plik: &Path) -> Result<Value, Blad> {
    napraw_z_przerwaniem(plik, &mut || Ok(()))
}

/// Jak `napraw`, z przerwaniem sprawdzanym przy odczycie i przed dopisaniem wpisu.
pub(crate) fn napraw_z_przerwaniem(plik: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    let k = koniec_z_przerwaniem(plik, &mut *przerwanie)?;
    let mut wynik = match k {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let ok = wynik.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let cel = wynik.get("cel").and_then(Value::as_str).map(str::to_owned);
    if ok || cel.as_deref().is_none_or(|s| s.is_empty()) {
        wynik.insert("naprawiono".into(), Value::Bool(false));
        return Ok(Value::Object(wynik));
    }
    let tresc = czytaj_calosc_z_przerwaniem(plik, &mut *przerwanie)?;
    let zajete: HashSet<String> = wpisy_wszystkie(&tresc).into_iter().map(|(id, _)| id).collect();
    let mut nowe = losowy_hex8();
    while zajete.contains(&nowe) {
        nowe = losowy_hex8();
    }
    let teraz = teraz_iso();
    let lisc = wynik.get("lisc").cloned().unwrap_or(Value::Null);
    let powod = wynik
        .get("powod")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let cel_txt = cel.unwrap_or_default();
    let mut dane = Map::new();
    dane.insert("z".into(), lisc);
    dane.insert("na".into(), Value::String(cel_txt.clone()));
    dane.insert("powod".into(), powod);
    let mut wpis = Map::new();
    wpis.insert("type".into(), Value::String("custom".into()));
    wpis.insert("customType".into(), Value::String(TYP_NAPRAWY.into()));
    wpis.insert("data".into(), Value::Object(dane));
    wpis.insert("id".into(), Value::String(nowe.clone()));
    wpis.insert("parentId".into(), Value::String(cel_txt));
    wpis.insert("timestamp".into(), Value::String(teraz));
    let json =
        serde_json::to_string(&Value::Object(wpis)).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
    let mut dane_linii = Vec::with_capacity(json.len() + 2);
    if !tresc.ends_with(b"\n") {
        dane_linii.push(b'\n');
    }
    dane_linii.extend_from_slice(json.as_bytes());
    dane_linii.push(b'\n');
    przerwanie().map_err(Blad::bez_sciezki)?;
    let mut plik_do = OpenOptions::new()
        .append(true)
        .open(plik)
        .map_err(|e| Blad::systemu(e, plik))?;
    plik_do.write_all(&dane_linii).map_err(Blad::bez_sciezki)?;
    wynik.insert("naprawiono".into(), Value::Bool(true));
    wynik.insert("wpis".into(), Value::String(nowe));
    Ok(Value::Object(wynik))
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn wpis(i: &str, rodzic: Option<&str>, typ: &str, wersja: &str) -> Value {
        json!({
            "type": typ,
            "id": i,
            "parentId": rodzic,
            "timestamp": format!("2026-11-{}T10:00:00.000Z", 10 + i.len() % 9),
            "runtime": {"version": wersja},
        })
    }

    fn wyjscie(i: &str, rodzic: &str, kind: &str, wersja: &str) -> Value {
        json!({
            "type": "custom",
            "customType": "session_exit",
            "data": {"reason": "sighup", "kind": kind},
            "id": i,
            "parentId": rodzic,
            "timestamp": "2026-11-28T13:58:05.622Z",
            "runtime": {"version": wersja},
        })
    }

    fn plik_w(katalog: &Path, wpisy: &[Value]) -> PathBuf {
        let p = katalog.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b-76c1-99d5-f4865d11da9b.jsonl");
        let linie = [
            json!({"type": "title", "title": "x"}),
            json!({"type": "session", "version": 3, "id": "01a1df72-2c8b-76c1-99d5-f4865d11da9b"}),
        ];
        let mut tekst = String::new();
        for x in linie.iter().chain(wpisy.iter()) {
            tekst.push_str(&serde_json::to_string(x).unwrap());
            tekst.push('\n');
        }
        fs::write(&p, tekst).unwrap();
        p
    }

    fn rozmowa() -> Vec<Value> {
        vec![
            wpis("aaaaaaa1", None, "message", "19.2.1"),
            wpis("aaaaaaa2", Some("aaaaaaa1"), "message", "19.2.1"),
            wpis("aaaaaaa3", Some("aaaaaaa2"), "message", "19.2.1"),
            wpis("aaaaaaa4", Some("aaaaaaa3"), "model_usage", "19.2.1"),
            wyjscie("aaaaaaa5", "aaaaaaa4", "signal", "19.2.1"),
        ]
    }

    fn proces(pid: i64, id: Option<&str>, katalog: Option<&str>) -> Proces {
        Proces {
            pid,
            start: pid,
            stary: false,
            sesja: id.map(str::to_owned),
            id: id.map(str::to_owned),
            katalog: katalog.map(str::to_owned),
        }
    }

    #[test]
    fn czytaj_i_argumenty() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("t.txt");
        fs::write(&p, b"a\r\nb\rc").unwrap();
        assert_eq!(czytaj(&p), "a\nb\nc");
        assert_eq!(czytaj(&t.sciezka().join("nie-ma")), "");
        #[cfg(target_os = "linux")]
        {
            assert!(!argumenty(std::process::id() as i64).is_empty());
            assert!(argumenty(999_999_999).is_empty());
            assert!(start_systemu() > 0.0);
            let pola = stat(std::process::id() as i64);
            assert!(pola.len() > 4);
            assert!(stat(999_999_999).is_empty());
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert!(argumenty(std::process::id() as i64).is_empty());
            assert_eq!(start_systemu(), 0.0);
            assert!(stat(std::process::id() as i64).is_empty());
        }
    }

    #[test]
    fn terminal_i_argumenty_procesu() {
        assert_eq!(pts(34816), Some(0));
        assert_eq!(pts(34817), Some(1));
        assert_eq!(pts(1025), None);
        let plik = "/x/2026-11-15T13-42-44-107Z_01a1df72-2c8b-76c1-99d5-f4865d11da9b.jsonl";
        assert_eq!(
            sesja_z_argumentow(&[
                "omp".into(),
                "--session-dir".into(),
                "/s".into(),
                "--resume".into(),
                plik.into(),
            ]),
            Some(plik.to_owned())
        );
        assert_eq!(
            id_sesji(Some(plik)),
            Some("01a1df72-2c8b-76c1-99d5-f4865d11da9b".to_owned())
        );
        assert_eq!(
            id_sesji(sesja_z_argumentow(&["omp".into(), "--resume=01a1df72".into()]).as_deref()),
            Some("01a1df72".to_owned())
        );
        assert_eq!(
            sesja_z_argumentow(&["omp".into(), "--restore".into(), "x".into()]),
            Some("x".to_owned())
        );
        assert_eq!(
            sesja_z_argumentow(&["omp".into(), "-r=abc".into()]),
            Some("abc".to_owned())
        );
        assert_eq!(id_sesji(None), None);
        assert_eq!(id_sesji(Some("")), None);
        assert_eq!(id_sesji(Some("/x/y.jsonl")), None);
        let wszystkie = [
            proces(1, Some("01a1df72-2c8b-76c1-99d5-f4865d11da9b"), None),
            proces(2, None, None),
            proces(3, Some("01a2227b"), None),
        ];
        let wynik = procesy_sesji("01a1df72", &wszystkie, None).unwrap();
        assert_eq!(
            wynik,
            vec![proces(1, Some("01a1df72-2c8b-76c1-99d5-f4865d11da9b"), None)]
        );
    }

    #[test]
    fn inny_katalog_sesji_to_inna_sesja() {
        let t = Katalog::nowy();
        let kernel = t.sciezka().join("kernel").join("sesje");
        let test = t.sciezka().join("test").join("sesje");
        fs::create_dir_all(&kernel).unwrap();
        fs::create_dir_all(&test).unwrap();
        let oczekiwany = |p: &Path| system::realpath(p.as_os_str()).unwrap().to_string_lossy().into_owned();
        let (kernel_s, test_s) = (
            kernel.to_string_lossy().into_owned(),
            test.to_string_lossy().into_owned(),
        );
        let procesy = [
            proces(1, Some("01a13b13-14db-71be-beb0-1fa2146a74f8"), Some(&kernel_s)),
            proces(2, Some("01a13b13-14db-71be-beb0-1fa2146a74f8"), Some(&test_s)),
            proces(3, Some("01a13b13-14db"), None),
        ];
        let wynik = procesy_sesji("01a13b13-14db", &procesy, Some(&test)).unwrap();
        assert_eq!(wynik.iter().map(|p| p.pid).collect::<Vec<_>>(), [2, 3]);
        let wynik = procesy_sesji("01a13b13-14db", &procesy, None).unwrap();
        assert_eq!(wynik.iter().map(|p| p.pid).collect::<Vec<_>>(), [1, 2, 3]);
        let argv = vec![
            "omp".into(),
            "--session-dir".into(),
            kernel_s.clone(),
            "--resume".into(),
            "01a13b13".into(),
        ];
        assert_eq!(
            katalog_sesji(1, &argv, Some("01a13b13")).unwrap(),
            Some(oczekiwany(&kernel))
        );
        let argv = vec!["omp".into(), format!("--session-dir={test_s}")];
        assert_eq!(katalog_sesji(1, &argv, None).unwrap(), Some(oczekiwany(&test)));
        let sesja = format!("{kernel_s}/2026_01a13b13.jsonl");
        let argv = vec!["omp".into(), "--resume".into(), "x".into()];
        assert_eq!(
            katalog_sesji(1, &argv, Some(&sesja)).unwrap(),
            Some(oczekiwany(&kernel))
        );
        let argv = vec!["omp".into(), "--resume".into(), "01a13b13".into()];
        assert_eq!(katalog_sesji(1, &argv, Some("01a13b13")).unwrap(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn katalog_sesji_wzgledny_wobec_cwd() {
        let cwd = std::env::current_dir().unwrap();
        let argv = vec!["omp".into(), "--session-dir".into(), ".".into()];
        assert_eq!(
            katalog_sesji(std::process::id() as i64, &argv, None).unwrap(),
            Some(
                system::realpath(cwd.as_os_str())
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            )
        );
    }

    #[test]
    fn sesja_terminala_czyta_plik_pts() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("pts-0");
        fs::write(&p, "123\n/x/ses.jsonl\n").unwrap();
        let mtime = fs::metadata(&p)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let pola: Vec<String> = ["S", "1", "1", "1", "34816"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            sesja_terminala(t.sciezka(), 1, mtime, &pola),
            Some("/x/ses.jsonl".to_owned())
        );
        assert_eq!(sesja_terminala(t.sciezka(), 1, mtime + 2.0, &pola), None);
        let zly: Vec<String> = ["S", "1", "1", "1", "1025"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(sesja_terminala(t.sciezka(), 1, mtime, &zly), None);
        assert_eq!(sesja_terminala(t.sciezka(), 1, mtime, &pola[..4]), None);
    }

    #[test]
    fn duzy_plik_daje_ten_sam_koniec_co_maly() {
        let zwykla = rozmowa();
        let mut biezace = rozmowa();
        biezace.push(wyjscie("bbbbbbb1", "aaaaaaa5", "normal", "19.8.4"));
        let mut z_przeszlosci = rozmowa();
        z_przeszlosci.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        for wpisy in [zwykla, biezace, z_przeszlosci] {
            let t = Katalog::nowy();
            let p = plik_w(t.sciezka(), &wpisy);
            let maly = koniec(&p).unwrap();
            let mut dane = format!("{{\"type\":\"title\",\"title\":\"{}\"}}\n", "x".repeat(OGON as usize)).into_bytes();
            dane.extend(fs::read(&p).unwrap());
            fs::write(&p, dane).unwrap();
            assert_eq!(koniec(&p).unwrap(), maly);
        }
    }

    #[test]
    fn stary_proces_przestawil_koniec_i_naprawa_wraca_do_najnowszej() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        let p = plik_w(t.sciezka(), &wpisy);
        let przed = fs::read(&p).unwrap();
        let k = koniec(&p).unwrap();
        assert_eq!(k["ok"], json!(false));
        assert_eq!(k["lisc"], json!("bbbbbbb1"));
        assert_eq!(k["najnowsza"], json!("aaaaaaa3"));
        assert_eq!(k["cel"], json!("aaaaaaa5"));
        let r = napraw(&p).unwrap();
        assert_eq!(r["naprawiono"], json!(true));
        let po = fs::read(&p).unwrap();
        assert!(po.starts_with(&przed));
        let tekst = String::from_utf8(po).unwrap();
        let ostatni: Value = jarvo_fundament::json::loads(tekst.lines().last().unwrap()).unwrap();
        assert_eq!(ostatni["parentId"], json!("aaaaaaa5"));
        assert_eq!(ostatni["type"], json!("custom"));
        assert_eq!(ostatni["customType"], json!(TYP_NAPRAWY));
        assert_eq!(koniec(&p).unwrap()["ok"], json!(true));
        assert_eq!(napraw(&p).unwrap()["naprawiono"], json!(false));
    }

    #[test]
    fn zwykle_wyjscie_starszej_wersji_tez_naprawia() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa2", "normal", "18.22.0"));
        let p = plik_w(t.sciezka(), &wpisy);
        assert_eq!(koniec(&p).unwrap()["cel"], json!("aaaaaaa5"));
    }

    #[test]
    fn swiadome_tree_i_zwykle_wyjscie_zostaje() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "normal", "19.2.1"));
        let p = plik_w(t.sciezka(), &wpisy);
        let przed = fs::read(&p).unwrap();
        assert_eq!(koniec(&p).unwrap()["ok"], json!(true));
        assert_eq!(napraw(&p).unwrap()["naprawiono"], json!(false));
        assert_eq!(fs::read(&p).unwrap(), przed);
    }

    #[test]
    fn poprawny_koniec_i_nowa_wiadomosc_na_innej_galezi() {
        let t = Katalog::nowy();
        let p = plik_w(t.sciezka(), &rozmowa());
        assert_eq!(koniec(&p).unwrap()["ok"], json!(true));
        let mut galaz = rozmowa();
        galaz.push(wpis("ccccccc1", Some("aaaaaaa1"), "message", "19.2.1"));
        galaz.push(wyjscie("ccccccc2", "ccccccc1", "signal", "19.2.1"));
        let katalog_b = t.sciezka().join("b");
        fs::create_dir(&katalog_b).unwrap();
        let p = plik_w(&katalog_b, &galaz);
        assert_eq!(koniec(&p).unwrap()["ok"], json!(true));
    }

    #[test]
    fn powrot_do_punktu_ostatniego_procesu_a_nie_do_ostatniej_wiadomosci() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wpis("ddddddd1", Some("aaaaaaa1"), "message", "19.2.1"));
        wpisy.push(wyjscie("ddddddd2", "aaaaaaa5", "normal", "19.2.1"));
        wpisy.push(wyjscie("ddddddd3", "aaaaaaa1", "signal", "19.2.1"));
        let p = plik_w(t.sciezka(), &wpisy);
        assert_eq!(koniec(&p).unwrap()["cel"], json!("ddddddd2"));
    }

    #[test]
    fn przy_restarcie_prawdziwy_proces_wyszedl_po_starym() {
        let t = Katalog::nowy();
        let mut wpisy: Vec<Value> = rozmowa().into_iter().take(4).collect();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        wpisy.push(wyjscie("aaaaaaa5", "aaaaaaa4", "signal", "19.2.1"));
        let p = plik_w(t.sciezka(), &wpisy);
        assert_eq!(koniec(&p).unwrap()["ok"], json!(true));
    }

    #[test]
    fn wersja_i_sciezka() {
        assert_eq!(wersja("19.2.1"), vec![19, 2, 1]);
        assert_eq!(wersja("19.2.1.4"), vec![19, 2, 1]);
        assert_eq!(wersja(""), Vec::<u64>::new());
        assert!(wersja("19.2") < wersja("19.2.1"));
        let mut rodzic = HashMap::new();
        rodzic.insert("a".to_owned(), Some("b".to_owned()));
        rodzic.insert("b".to_owned(), Some("c".to_owned()));
        rodzic.insert("c".to_owned(), None);
        let wynik = sciezka(&rodzic, "a");
        assert_eq!(wynik.len(), 3);
        assert!(wynik.contains("a") && wynik.contains("b") && wynik.contains("c"));
        assert!(sciezka(&rodzic, "").is_empty());
        let mut cykl = HashMap::new();
        cykl.insert("x".to_owned(), Some("y".to_owned()));
        cykl.insert("y".to_owned(), Some("x".to_owned()));
        assert_eq!(sciezka(&cykl, "x").len(), 2);
        assert!(pasuje_id("01a1df72", "01a1df72-2c8b"));
        assert!(pasuje_id("01a1df72-2c8b", "01a1df72"));
        assert!(!pasuje_id("", "x"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn procesy_znajduja_omp_i_pomijaja_pracownikow() {
        use std::os::unix::process::CommandExt;
        let t = Katalog::nowy();
        let sesje = t.sciezka().join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let id = "01a1df72-2c8b-76c1-99d5-f4865d11da9b";
        let sesje_s = sesje.to_string_lossy().into_owned();
        let mut dziecko = std::process::Command::new("sh")
            .arg0("omp")
            .args([
                "-c",
                "sleep 5; :",
                "--",
                "--session-dir",
                sesje_s.as_str(),
                "--resume",
                id,
            ])
            .process_group(0)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = dziecko.id() as i64;
        let mut znaleziony = None;
        for _ in 0..100 {
            if let Some(p) = procesy(t.sciezka()).unwrap().into_iter().find(|p| p.pid == pid) {
                znaleziony = Some(p);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let p = znaleziony.expect("proces omp widoczny w /proc");
        // SAFETY: pid jest liderem nowej grupy procesów dziecka (process_group(0)), więc zabijamy całą grupę.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
        let _ = dziecko.wait();
        let oczekiwany = system::realpath(sesje.as_os_str())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(p.sesja, Some(id.to_owned()));
        assert_eq!(p.id, Some(id.to_owned()));
        assert_eq!(p.katalog, Some(oczekiwany));
        assert!(!p.stary);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zyje_i_zamknij() {
        let ja = std::process::id() as i64;
        assert!(zyje(ja));
        assert!(!zyje(999_999_999));
        let mut sygnaly = Vec::new();
        let wynik: Result<Vec<i64>, ()> = zamknij(
            &[999_999_999],
            0.0,
            &mut |pid, sygnal| {
                sygnaly.push((pid, sygnal));
                Ok(())
            },
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), vec![999_999_999]);
        assert_eq!(sygnaly, vec![(999_999_999, Sygnal::Term)]);
        let przerwane: Result<Vec<i64>, &str> = zamknij(&[], 0.0, &mut |_, _| Ok(()), &mut || Err("przerwano"));
        assert_eq!(przerwane, Err("przerwano"));
        let mut dziecko = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let pid = dziecko.id() as i64;
        let wynik: Result<Vec<i64>, ()> = zamknij(
            &[pid],
            5.0,
            &mut |_, sygnal| -> Result<(), ()> {
                if sygnal == Sygnal::Term {
                    dziecko.kill().map_err(|_| ())?;
                }
                Ok(())
            },
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), vec![pid]);
        let _ = dziecko.wait();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn apt_pracuje_bez_straznika() {
        let wynik = apt_pracuje();
        assert!(wynik.iter().all(|x| x.chars().count() <= 120));
        assert!(wynik.iter().all(|x| !x.contains("unattended-upgrade-shutdown")));
    }

    #[test]
    fn brak_pliku_i_pusty_plik_sesji() {
        let t = Katalog::nowy();
        let k = koniec(&t.sciezka().join("nie-ma.jsonl")).unwrap();
        assert_eq!(k["ok"], json!(false));
        assert!(k["powod"].as_str().unwrap().starts_with("brak pliku sesji: "));
        assert_eq!(k["lisc"], Value::Null);
        let p = t.sciezka().join("pusty.jsonl");
        fs::write(&p, b"").unwrap();
        let k = koniec(&p).unwrap();
        assert_eq!(k["ok"], json!(true));
        assert_eq!(k["lisc"], Value::Null);
    }

    #[test]
    fn zly_json_wyjscia_jest_pomijany() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("zly.jsonl");
        let tekst = "{\"type\":\"message\",\"id\":\"aaaaaaa1\",\"parentId\":null,\"timestamp\":\"2026-11-11T10:00:00.000Z\",\"runtime\":{\"version\":\"19.2.1\"}}\n{\"type\":\"custom\",\"customType\":\"session_exit\",\"id\":\"bbbbbbb1\",\"parentId\":\"aaaaaaa1\"\n";
        fs::write(&p, tekst).unwrap();
        let k = koniec(&p).unwrap();
        assert_eq!(k["ok"], json!(true));
        assert_eq!(k["lisc"], json!("bbbbbbb1"));
        assert_eq!(k["najnowsza"], json!("aaaaaaa1"));
    }

    #[test]
    fn napraw_doklada_nowa_linie_i_unikalne_id() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        let p = plik_w(t.sciezka(), &wpisy);
        let tekst = fs::read_to_string(&p).unwrap();
        fs::write(&p, tekst.trim_end_matches('\n')).unwrap();
        let r = napraw(&p).unwrap();
        assert_eq!(r["naprawiono"], json!(true));
        let po = fs::read_to_string(&p).unwrap();
        assert!(po.contains("\n{\"type\":\"custom\""));
        let id = r["wpis"].as_str().unwrap();
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    fn przerwanie_io() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::Interrupted, "przerwano")
    }

    #[test]
    fn przerwany_odczyt_sesji_nie_zmienia_pliku() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        let p = plik_w(t.sciezka(), &wpisy);
        let tekst = fs::read_to_string(&p).unwrap();
        let wypelnienie = format!("{{\"type\":\"title\",\"title\":\"{}\"}}\n", "x".repeat(PORCJA_ODCZYTU));
        fs::write(&p, format!("{wypelnienie}{tekst}")).unwrap();
        let przed = fs::read(&p).unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || -> std::io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 { Err(przerwanie_io()) } else { Ok(()) }
        };
        let k = koniec_z_przerwaniem(&p, &mut przerwanie);
        assert!(k.is_err(), "przerwanie nie może wrócić jako brak pliku: {k:?}");
        assert!(wywolania >= 2);
        assert_eq!(fs::read(&p).unwrap(), przed);
        let mut wywolania = 0;
        let mut przerwanie = || -> std::io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 { Err(przerwanie_io()) } else { Ok(()) }
        };
        let r = napraw_z_przerwaniem(&p, &mut przerwanie);
        assert!(r.is_err());
        assert_eq!(fs::read(&p).unwrap(), przed);
    }

    #[test]
    fn przerwanie_przed_dopisaniem_naprawy_nie_zmienia_pliku() {
        let t = Katalog::nowy();
        let mut wpisy = rozmowa();
        wpisy.push(wyjscie("bbbbbbb1", "aaaaaaa1", "signal", "18.22.0"));
        let p = plik_w(t.sciezka(), &wpisy);
        let przed = fs::read(&p).unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || -> std::io::Result<()> {
            wywolania += 1;
            if wywolania >= 5 { Err(przerwanie_io()) } else { Ok(()) }
        };
        let r = napraw_z_przerwaniem(&p, &mut przerwanie);
        assert!(r.is_err());
        assert_eq!(wywolania, 5);
        assert_eq!(fs::read(&p).unwrap(), przed);
    }

    #[test]
    fn przerwany_skan_proc_i_apt_zwraca_blad() {
        let mut przerwanie = || -> std::io::Result<()> { Err(przerwanie_io()) };
        assert!(procesy_z_przerwaniem(Path::new("/tmp"), &mut przerwanie).is_err());
        let mut przerwanie = || -> std::io::Result<()> { Err(przerwanie_io()) };
        assert!(apt_pracuje_z_przerwaniem(&mut przerwanie).is_err());

        let mut wywolania = 0;
        let mut przerwanie = || -> std::io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 { Err(przerwanie_io()) } else { Ok(()) }
        };
        let wynik = procesy_z_przerwaniem(Path::new("/tmp"), &mut przerwanie);
        #[cfg(target_os = "linux")]
        {
            assert!(wynik.is_err());
            assert!(wywolania >= 2);
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert!(wynik.is_ok());
            let _ = wywolania;
        }

        let mut wywolania = 0;
        let mut przerwanie = || -> std::io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 { Err(przerwanie_io()) } else { Ok(()) }
        };
        let wynik = apt_pracuje_z_przerwaniem(&mut przerwanie);
        #[cfg(target_os = "linux")]
        {
            assert!(wynik.is_err());
            assert!(wywolania >= 2);
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert!(wynik.is_ok());
            let _ = wywolania;
        }
    }
}
