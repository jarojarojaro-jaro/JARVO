//! Prace sesji omp puszczone poza listą podagentów (docs/HQ.md „Prace w tle”): osobny `omp -p` w jednostce systemd,
//! pomocnik innym narzędziem, budowa, pomiar, wgranie. Zgłasza je rejestr `<skrzynka>/w-tle/<pid>.json`
//! (`w-tle`, nakładka `systemd-run`), a resztę czyta się tutaj z drzewa procesów: transkrypt i model agenta, log
//! programu, kod wyjścia. Panel pokazuje je na liście podagentów w tym samym kształcie.

use std::collections::HashSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::hq_konce_prac::{KoniecPracy, ostatnia_odpowiedz};
use crate::hq_omp_sesje::zyje;
use crate::hq_podagenci_omp::{Podagent, Syg, liczba, odswiez, stat_mtime_ns, stat_plik};

const CO_ILE_S: f64 = 2.0;
/// Świeża praca dopiero uruchamia swoje programy: przez pierwsze sekundy drzewo procesów czyta się co obieg.
const MLODA_S: f64 = 30.0;
const SZUKAJ_CO_S: f64 = 10.0;
/// Wynik skończonej pracy zostaje na liście, żeby dało się go zobaczyć i otworzyć.
const PO_KONCU_S: f64 = 600.0;
const SKONCZONYCH: usize = 10;
/// Kod wyjścia jest znany dopiero, gdy rodzic odbierze proces; z obiegiem co 2 s koniec widać najdalej po 4 s.
const NA_KOD_S: f64 = 1.5;
/// Program z powłoki decyduje o wyniku, gdy skończył się tuż przed nią (potem szedł już tylko meldunek).
const ROBOCZY_S: f64 = 10.0;
const ZIARNO_S: f64 = 2.0;
const DRZEWO_MAKS: usize = 64;
const OGON_LOGU: u64 = 4096;
const OPIS_PRZY_NAZWIE: usize = 40;
/// Dłuższe zlecenie pomocnika jest ucięte.
const ZLECENIE_MAKS: usize = 20_000;
const POCZATEK_SESJI: u64 = 256 * 1024;
const POWLOKI: [&str; 5] = ["bash", "sh", "dash", "zsh", "timeout"];
const AGENCI: [&str; 7] = ["omp", "claude", "codex", "agy", "agyr", "grok", "jarvo-model"];

/// Ukrywanie sekretów w tekstach z obcych plików.
pub trait Ochrona {
    fn utajnij(&mut self, tekst: &str) -> String;
    fn poufny(&mut self, tekst: &str) -> bool;
}

/// Skąd panel czyta podgląd pracy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zrodlo {
    /// Transkrypt sesji omp.
    Sesja(PathBuf),
    Program(Program),
}

/// Praca bez transkryptu: pomocnik innym narzędziem, kolejka, budowa.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// Zlecenie z polecenia agenta.
    pub zlecenie: String,
    /// Co zostało uruchomione, gdy nie jest to agent.
    pub polecenie: String,
    pub od: i64,
    /// Plik, do którego pisze program.
    pub log: Option<PathBuf>,
    /// Jednostka systemd użytkownika bez własnego pliku logu.
    pub jednostka: Option<String>,
    /// Odpowiedź pomocnika; w kolejce ostatniego, który skończył.
    pub odpowiedz: Option<Odpowiedz>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Odpowiedz {
    /// Praca z kolejki, której to odpowiedź.
    pub nazwa: String,
    /// Brak, dopóki pomocnik nie ruszył.
    pub plik: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
struct Wpis {
    /// Proces, którego koniec jest końcem pracy.
    glowny: i64,
    opis: String,
    od: i64,
    /// Jednostka czeka na zegar, praca jeszcze nie ruszyła.
    zegar: bool,
    /// Wpis trzyma czujka jednostki, a nie sama praca.
    czujka: bool,
    /// Czujka starsza niż pole `praca`: jej kod wyjścia nic nie mówi o pracy.
    bez_kodu: bool,
    jednostka: Option<String>,
    log: Option<PathBuf>,
    model: String,
    poziom: String,
    narzedzie: String,
    pomocnik: bool,
    /// Zgłoszenie bez opisu: drobne polecenie, którego koniec nie trafia do rozmowy.
    bez_nazwy: bool,
}

fn tekst(d: &Map<String, Value>, klucz: &str, maks: usize) -> String {
    d.get(klucz)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(maks)
        .collect()
}

impl Wpis {
    /// Wpis pracy, która jeszcze trwa.
    fn z_pliku(plik: &Path, proc: Option<&Path>, ot: &mut dyn Ochrona) -> Option<Self> {
        let Ok(Value::Object(d)) = serde_json::from_slice(&fs::read(plik).ok()?) else {
            return None;
        };
        let pid = d.get("pid")?.as_i64()?;
        let praca = d.get("praca").and_then(Value::as_i64);
        if !zyje(&Value::from(pid)) || praca.is_some_and(|p| !zyje(&Value::from(p))) {
            return None;
        }
        let zegar = d.get("zegar").and_then(Value::as_bool).unwrap_or(false);
        let puste = Map::new();
        let pomocnik = d.get("pomocnik").and_then(Value::as_object);
        let pom = pomocnik.unwrap_or(&puste);
        let nazwa = tekst(pom, "nazwa", 200);
        let opis = if nazwa.is_empty() {
            tekst(&d, "opis", 200)
        } else {
            nazwa
        };
        let log = tekst(&d, "log", 4096);
        let jednostka = tekst(&d, "jednostka", 200);
        Some(Wpis {
            glowny: praca.unwrap_or(pid),
            bez_nazwy: opis.is_empty(),
            opis: ot.utajnij(if opis.is_empty() { "praca w tle" } else { &opis }),
            od: d.get("od").and_then(Value::as_f64).unwrap_or(0.0) as i64,
            zegar,
            czujka: praca.is_some() || zegar,
            bez_kodu: praca.is_none()
                && proc.is_some_and(|p| polecenie(p, pid).iter().any(|x| x.ends_with("w-tle-jednostka"))),
            jednostka: (!jednostka.is_empty()).then_some(jednostka),
            log: (!log.is_empty()).then(|| PathBuf::from(log)),
            model: tekst(pom, "model", 80),
            poziom: tekst(pom, "poziom", 20),
            narzedzie: tekst(pom, "narzedzie", 40),
            pomocnik: pomocnik.is_some(),
        })
    }
}

/// Uchwyt procesu, który nie jest naszym dzieckiem: koniec i kod wyjścia bez pomyłki przy ponownie użytym numerze.
#[derive(Debug)]
struct Uchwyt {
    pid: i64,
    fd: Option<pidfd::Pidfd>,
    koniec: Option<f64>,
    kod: Option<i32>,
}

impl Uchwyt {
    fn otworz(pid: i64) -> Self {
        Uchwyt {
            pid,
            fd: pidfd::Pidfd::otworz(pid),
            koniec: None,
            kod: None,
        }
    }

    fn pracuje(&mut self, teraz: f64) -> bool {
        if self.koniec.is_some() {
            return false;
        }
        let jest = match &self.fd {
            Some(fd) => !fd.skonczony(),
            None => zyje(&Value::from(self.pid)),
        };
        if !jest {
            self.koniec = Some(teraz);
        }
        jest
    }

    fn kod(&mut self) -> Option<i32> {
        if self.kod.is_none() && self.koniec.is_some() {
            self.kod = self.fd.as_ref().and_then(pidfd::Pidfd::kod);
        }
        self.kod
    }
}

#[cfg(target_os = "linux")]
mod pidfd {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// `struct pidfd_info` jądra w pierwszej wersji (64 bajty).
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        maska: u64,
        cgroup: u64,
        pola: [u32; 11],
        kod: i32,
    }

    const INFO_EXIT: u64 = 1 << 3;
    /// `_IOWR(0xFF, 11, struct pidfd_info)`.
    const GET_INFO: u32 = (3 << 30) | ((std::mem::size_of::<Info>() as u32) << 16) | (0xFF << 8) | 11;

    #[derive(Debug)]
    pub(super) struct Pidfd(OwnedFd);

    impl Pidfd {
        pub(super) fn otworz(pid: i64) -> Option<Self> {
            let pid = libc::pid_t::try_from(pid).ok().filter(|p| *p > 0)?;
            // SAFETY: wywołanie systemowe bez wskaźników.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
            let fd = i32::try_from(fd).ok().filter(|fd| *fd >= 0)?;
            // SAFETY: świeży deskryptor, którego nikt inny nie zamyka.
            Some(Pidfd(unsafe { OwnedFd::from_raw_fd(fd) }))
        }

        pub(super) fn skonczony(&self) -> bool {
            let mut p = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: jeden poprawny wpis pollfd, bez czekania.
            unsafe { libc::poll(&mut p, 1, 0) > 0 }
        }

        /// Kod jak w powłoce (128 + sygnał); jądro podaje go od 6.15, po odebraniu procesu przez rodzica.
        pub(super) fn kod(&self) -> Option<i32> {
            let mut info = Info {
                maska: INFO_EXIT,
                ..Info::default()
            };
            // SAFETY: jądro pisze najwyżej tyle bajtów, ile podaje numer polecenia, czyli rozmiar `info`.
            let wynik = unsafe { libc::ioctl(self.0.as_raw_fd(), GET_INFO as _, &mut info) };
            if wynik < 0 || info.maska & INFO_EXIT == 0 {
                return None;
            }
            let sygnal = info.kod & 0x7f;
            Some(if sygnal == 0 {
                (info.kod >> 8) & 0xff
            } else {
                128 + sygnal
            })
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod pidfd {
    #[derive(Debug)]
    pub(super) struct Pidfd;

    impl Pidfd {
        pub(super) fn otworz(_pid: i64) -> Option<Self> {
            None
        }

        pub(super) fn skonczony(&self) -> bool {
            false
        }

        pub(super) fn kod(&self) -> Option<i32> {
            None
        }
    }
}

fn nazwa_procesu(proc: &Path, pid: i64) -> String {
    fs::read_to_string(proc.join(pid.to_string()).join("comm"))
        .map(|s| s.trim_end().to_owned())
        .unwrap_or_default()
}

fn polecenie(proc: &Path, pid: i64) -> Vec<String> {
    let dane = fs::read(proc.join(pid.to_string()).join("cmdline")).unwrap_or_default();
    dane.split(|b| *b == 0)
        .map(|x| String::from_utf8_lossy(x).into_owned())
        .collect()
}

fn dzieci(proc: &Path, pid: i64) -> Vec<i64> {
    let Ok(watki) = fs::read_dir(proc.join(pid.to_string()).join("task")) else {
        return Vec::new();
    };
    watki
        .flatten()
        .filter_map(|w| fs::read_to_string(w.path().join("children")).ok())
        .flat_map(|t| {
            t.split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect::<Vec<i64>>()
        })
        .collect()
}

/// Praca z potomkami, od góry; pod agentem omp nie ma już nic, co mówiłoby o samej pracy.
fn drzewo(proc: &Path, pid: i64) -> Vec<i64> {
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() && out.len() < DRZEWO_MAKS {
        if nazwa_procesu(proc, out[i]) != "omp" {
            out.extend(dzieci(proc, out[i]));
        }
        i += 1;
    }
    out.truncate(DRZEWO_MAKS);
    out
}

/// Program, który powłoka właśnie wykonuje; brak, gdy praca nie jest powłoką albo robi kilka rzeczy naraz.
fn roboczy_powloki(proc: &Path, glowny: i64) -> Option<i64> {
    let mut pid = glowny;
    while POWLOKI.contains(&nazwa_procesu(proc, pid).as_str()) {
        let [dziecko] = dzieci(proc, pid)[..] else {
            break;
        };
        pid = dziecko;
    }
    (pid != glowny).then_some(pid)
}

/// Otwarty plik sesji procesu omp; najkrótsza ścieżka, bo transkrypty jego podagentów leżą w katalogu tej sesji.
fn sesja_omp(proc: &Path, pid: i64) -> Option<PathBuf> {
    fs::read_dir(proc.join(pid.to_string()).join("fd"))
        .ok()?
        .flatten()
        .filter_map(|fd| fs::read_link(fd.path()).ok())
        .filter(|cel| cel.extension().is_some_and(|r| r == "jsonl"))
        .filter(|cel| {
            let mut poczatek = Vec::new();
            fs::File::open(cel).is_ok_and(|f| f.take(4096).read_to_end(&mut poczatek).is_ok())
                && memchr::memmem::find(&poczatek, b"{\"type\":\"session\"").is_some()
        })
        .min_by_key(|cel| cel.as_os_str().len())
}

fn plik_wyjscia(proc: &Path, pid: i64, nr: &str) -> Option<PathBuf> {
    let cel = fs::read_link(proc.join(pid.to_string()).join("fd").join(nr)).ok()?;
    (cel.is_absolute() && !cel.starts_with("/dev") && cel.is_file()).then_some(cel)
}

/// Plik, do którego proces pisze wyjście (albo błędy); `poza`: plik odpowiedzi pomocnika, który logiem nie jest.
fn log_procesu(proc: &Path, pid: i64, poza: Option<&Path>) -> Option<PathBuf> {
    let pliki = ["1", "2"].iter().filter_map(|nr| plik_wyjscia(proc, pid, nr));
    { pliki }.find(|p| Some(p.as_path()) != poza)
}

/// Trwały błąd odczytu transkryptu nie trzyma skończonej pracy w stanie „pracuje”.
const NA_TRANSKRYPT_S: f64 = 30.0;

/// Zlecenie z polecenia agenta: wartość `-p`, a bez niej ostatni argument, gdy jest zdaniem (`codex exec … "…"`).
fn zlecenie_z_polecenia(argi: &[String]) -> String {
    let po = argi
        .windows(2)
        .find(|p| matches!(p[0].as_str(), "-p" | "--print" | "--prompt"))
        .map(|p| &p[1]);
    let ostatni = argi.iter().rfind(|a| !a.is_empty()).filter(|a| a.contains(' '));
    po.or(ostatni)
        .map(|z| z.trim().chars().take(ZLECENIE_MAKS).collect())
        .unwrap_or_default()
}

/// Model, poziom i narzędzie z polecenia agenta bez transkryptu (`--model`, `--thinking`, `--effort`).
fn agent_z_polecenia(argi: &[String]) -> Option<(String, String, String)> {
    let narzedzie = argi.iter().take(2).find_map(|a| {
        let nazwa = Path::new(a).file_name()?.to_str()?;
        AGENCI.contains(&nazwa).then(|| nazwa.to_owned())
    })?;
    let po = |flagi: &[&str]| -> String {
        argi.windows(2)
            .find(|p| flagi.contains(&p[0].as_str()))
            .map(|p| p[1].chars().take(80).collect())
            .unwrap_or_default()
    };
    Some((po(&["--model", "-m"]), po(&["--thinking", "--effort"]), narzedzie))
}

/// Pierwszy nagłówek zlecenia agenta, a bez nagłówka jego pierwszy wiersz.
fn zlecenie(plik: &Path) -> Option<String> {
    let mut dane = Vec::new();
    fs::File::open(plik)
        .ok()?
        .take(POCZATEK_SESJI)
        .read_to_end(&mut dane)
        .ok()?;
    let wpis = dane
        .split(|b| *b == b'\n')
        .filter(|ln| memchr::memmem::find(&ln[..ln.len().min(1024)], b"\"role\":\"user\"").is_some())
        .find_map(|ln| serde_json::from_slice::<Value>(ln).ok())?;
    let tresc = &wpis["message"]["content"];
    let tekst = tresc
        .as_str()
        .or_else(|| tresc.as_array()?.iter().find_map(|b| b["text"].as_str()))?;
    let mut wiersze = tekst.lines().map(str::trim).filter(|w| !w.is_empty()).peekable();
    let pierwszy = wiersze.peek().copied()?;
    let naglowek = wiersze.take(20).find(|w| w.starts_with('#')).unwrap_or(pierwszy);
    Some(naglowek.trim_start_matches('#').trim().chars().take(160).collect())
}

/// Ostatnie wiersze logu bez kodów terminala; z paska postępu (`\r`) zostaje jego ostatni stan.
pub fn ogon_logu(plik: &Path, bajtow: u64) -> Vec<String> {
    let mut dane = Vec::new();
    let mut od = 0;
    let odczyt = fs::File::open(plik).and_then(|mut f| {
        od = f.metadata()?.len().saturating_sub(bajtow);
        f.seek(SeekFrom::Start(od))?;
        f.take(bajtow).read_to_end(&mut dane)
    });
    if odczyt.is_err() {
        return Vec::new();
    }
    let mut out = wiersze_logu(&String::from_utf8_lossy(&dane));
    if od > 0 && out.len() > 1 {
        out.remove(0);
    }
    out
}

pub fn wiersze_logu(tekst: &str) -> Vec<String> {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|.)").expect("wzór ANSI")
    });
    ANSI.replace_all(tekst, "")
        .lines()
        .map(|w| {
            let stan = w.rsplit('\r').find(|x| !x.trim().is_empty()).unwrap_or("");
            stan.trim_end().to_owned()
        })
        .collect()
}

#[derive(Debug)]
struct Agent {
    pid: i64,
    podagent: Podagent,
    zlecenie: String,
}

#[derive(Debug)]
struct Log {
    plik: PathBuf,
    syg: Option<Syg>,
    teraz: String,
}

impl Log {
    fn nowy(plik: PathBuf) -> Self {
        Log {
            plik,
            syg: None,
            teraz: String::new(),
        }
    }

    /// Postęp z ostatnich wierszy („krok 3 z 7”, „45%”). Inny wiersz logu to wyjście polecenia, a nie opis pracy
    /// (24.12: „UpdateHostKeys no” przy tunelu); cały log jest pod wierszem.
    fn odswiez(&mut self, ot: &mut dyn Ochrona) {
        let Ok(info) = stat_plik(&self.plik.to_string_lossy()) else {
            return;
        };
        if self.syg == Some(info.syg) {
            return;
        }
        self.syg = Some(info.syg);
        static POSTEP: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\d\s?%|\d\s*/\s*\d|\d (?:z|of) \d").expect("wzór postępu"));
        let ostatni = ogon_logu(&self.plik, OGON_LOGU)
            .into_iter()
            .rev()
            .map(|w| w.trim().to_owned())
            .filter(|w| w.chars().any(char::is_alphanumeric) && !w.starts_with(['{', '[', '"']))
            .take(3)
            .find(|w| POSTEP.is_match(w));
        self.teraz = ostatni.map_or_else(String::new, |w| ot.utajnij(&w).chars().take(100).collect());
    }
}

#[derive(Debug)]
struct Praca {
    /// Numer z nazwy pliku wpisu; z `od` wskazuje pracę także po końcu.
    nr: String,
    wpis: Wpis,
    glowny: Uchwyt,
    roboczy: Option<Uchwyt>,
    kandydat: Option<Uchwyt>,
    agent: Option<Agent>,
    log: Option<Log>,
    zlecenie: String,
    polecenie: String,
    odpowiedz: Option<Odpowiedz>,
    /// Kolejka, z której ruszył ten pomocnik (numer i `od`): jest jej krokiem, a nie osobną pracą.
    kolejka: Option<(String, i64)>,
    /// Pomocnik, który pracuje teraz w tej kolejce.
    biezacy: String,
    szukaj_t: f64,
    /// Wpisu nie ma już w rejestrze.
    zniknal: bool,
    /// Ta sama praca zgłosiła się sama: jej wpis jest dokładniejszy.
    powtorka: bool,
    koniec: Option<Koniec>,
}

#[derive(Debug, Clone, Copy)]
struct Koniec {
    kiedy: f64,
    stan: &'static str,
    kod: Option<i32>,
}

impl Praca {
    fn nowa(nr: String, wpis: Wpis) -> Self {
        Praca {
            nr,
            glowny: Uchwyt::otworz(wpis.glowny),
            log: wpis.log.clone().map(Log::nowy),
            wpis,
            roboczy: None,
            kandydat: None,
            agent: None,
            zlecenie: String::new(),
            polecenie: String::new(),
            odpowiedz: None,
            kolejka: None,
            biezacy: String::new(),
            szukaj_t: 0.0,
            zniknal: false,
            powtorka: false,
            koniec: None,
        }
    }

    fn id(&self) -> String {
        format!("w.{}.{}", self.nr, self.wpis.od)
    }

    fn krok(&mut self, proc: Option<&Path>, teraz: f64, ot: &mut dyn Ochrona) {
        if self.koniec.is_some() || self.powtorka || self.wpis.zegar {
            return;
        }
        if self.glowny.pracuje(teraz) {
            if let Some(proc) = proc {
                self.sledz(proc, teraz, ot);
            }
            self.odswiez(ot);
            return;
        }
        let kiedy = self.glowny.koniec.unwrap_or(teraz);
        if self.glowny.kod().is_none() && self.glowny.fd.is_some() && teraz - kiedy < NA_KOD_S {
            return;
        }
        if self.odswiez(ot) || teraz - kiedy >= NA_TRANSKRYPT_S {
            self.koniec = Some(self.wynik(kiedy, teraz));
        }
    }

    /// Zgłoszenie zapisane ponownie: to, co praca sama odczytała z procesu, zostaje, gdy zgłoszenie tego nie podaje.
    fn nowy_wpis(&mut self, mut wpis: Wpis) {
        let stary = &mut self.wpis;
        for (nowe, stare) in [
            (&mut wpis.model, &mut stary.model),
            (&mut wpis.poziom, &mut stary.poziom),
            (&mut wpis.narzedzie, &mut stary.narzedzie),
        ] {
            if nowe.is_empty() {
                std::mem::swap(nowe, stare);
            }
        }
        if wpis.log != stary.log
            && let Some(log) = &wpis.log
        {
            self.log = Some(Log::nowy(log.clone()));
        }
        self.wpis = wpis;
    }

    fn odswiez(&mut self, ot: &mut dyn Ochrona) -> bool {
        if let Some(a) = &mut self.agent {
            if let Err(e) = odswiez(&mut a.podagent)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return false;
            }
            if a.zlecenie.is_empty()
                && let Some(z) = zlecenie(Path::new(&a.podagent.sciezka))
            {
                a.zlecenie = ot.utajnij(&z);
            }
        } else if let Some(l) = &mut self.log {
            l.odswiez(ot);
        }
        true
    }

    fn sledz(&mut self, proc: &Path, teraz: f64, ot: &mut dyn Ochrona) {
        for u in [&mut self.roboczy, &mut self.kandydat].into_iter().flatten() {
            u.pracuje(teraz);
        }
        if let Some(pid) = roboczy_powloki(proc, self.wpis.glowny)
            && self.roboczy.as_ref().is_none_or(|r| r.pid != pid)
        {
            // dopiero program widziany drugi raz robi pracę; krótkie polecenia między nimi nie mówią o wyniku
            match self.kandydat.take() {
                Some(k) if k.pid == pid => self.roboczy = Some(k),
                _ => self.kandydat = Some(Uchwyt::otworz(pid)),
            }
        }
        let agent_pracuje = self
            .agent
            .as_ref()
            .is_some_and(|a| proc.join(a.pid.to_string()).exists());
        if agent_pracuje || teraz < self.szukaj_t {
            return;
        }
        let mloda = teraz - (self.wpis.od as f64) < MLODA_S;
        self.szukaj_t = if mloda { teraz } else { teraz + SZUKAJ_CO_S };
        let pidy = drzewo(proc, self.wpis.glowny);
        let znaleziony = pidy
            .iter()
            .filter(|pid| nazwa_procesu(proc, **pid) == "omp")
            .find_map(|pid| Some((*pid, sesja_omp(proc, *pid)?)));
        if let Some((pid, plik)) = znaleziony {
            let sciezka = plik.to_string_lossy().into_owned();
            if self.agent.as_ref().is_none_or(|a| a.podagent.sciezka != sciezka) {
                self.agent = Some(Agent {
                    pid,
                    podagent: Podagent::nowy(String::new(), sciezka),
                    zlecenie: String::new(),
                });
            }
            return;
        }
        let agent = pidy.iter().find_map(|pid| {
            let argi = polecenie(proc, *pid);
            agent_z_polecenia(&argi).map(|_| (*pid, argi))
        });
        if self.wpis.pomocnik {
            if let Some((pid, argi)) = agent.filter(|_| self.zlecenie.is_empty()) {
                self.zlecenie = zlecenie_z_polecenia(&argi);
                self.odpowiedz = Some(Odpowiedz {
                    nazwa: String::new(),
                    plik: plik_wyjscia(proc, pid, "1").filter(|p| !ot.poufny(&p.to_string_lossy())),
                });
                // powłoka nad agentem ruszyła wcześniej z tym samym wyjściem: to odpowiedź, nie log
                let odpowiedz = self.odpowiedz.as_ref().and_then(|o| o.plik.as_ref());
                if self.log.as_ref().is_some_and(|l| Some(&l.plik) == odpowiedz) {
                    self.log = None;
                }
            }
        } else if self.polecenie.is_empty() {
            // `w-tle` tylko pilnuje polecenia, które dostał
            let pilnuje = |a: &String| {
                Path::new(a)
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("w-tle"))
            };
            let praca = pidy.iter().map(|pid| polecenie(proc, *pid));
            if let Some(argi) = { praca }.find(|argi| !argi.iter().take(2).any(pilnuje)) {
                self.polecenie = argi.join(" ").trim().chars().take(ZLECENIE_MAKS).collect();
            }
        }
        if self.wpis.model.is_empty()
            && let Some((model, poziom, narzedzie)) =
                pidy.iter().find_map(|pid| agent_z_polecenia(&polecenie(proc, *pid)))
        {
            self.wpis.model = model;
            self.wpis.poziom = poziom;
            self.wpis.narzedzie = narzedzie;
        }
        if self.wpis.log.is_none()
            // pomocnik oddaje odpowiedź do pliku swojego agenta, a to nie jest log
            && let Some(plik) = pidy
                .iter()
                .take(if self.wpis.pomocnik { 1 } else { DRZEWO_MAKS })
                // pomocnik bez programu nad agentem: wyjście głównego procesu to odpowiedź, logiem są jego błędy
                .find_map(|pid| log_procesu(proc, *pid, self.odpowiedz.as_ref().and_then(|o| o.plik.as_deref())))
            && self.log.as_ref().is_none_or(|l| l.plik != plik)
            && !ot.poufny(&plik.to_string_lossy())
        {
            self.log = Some(Log::nowy(plik));
        }
    }

    fn wynik(&mut self, kiedy: f64, teraz: f64) -> Koniec {
        let glowny = if self.wpis.bez_kodu { None } else { self.glowny.kod() };
        // „python3 pomiar.py; melduj”: kod pracy to kod meldunku, więc liczy się też program tuż przed nim
        let roboczy = self.roboczy.as_mut().and_then(|r| {
            r.pracuje(teraz);
            let tuz_przed = r.koniec.is_some_and(|k| kiedy - k <= ROBOCZY_S);
            if tuz_przed { r.kod() } else { None }
        });
        let kod = match glowny {
            None | Some(0) => roboczy.or(glowny),
            inny => inny,
        };
        let z_transkryptu = match self.agent.as_ref().and_then(|a| a.podagent.stan.as_deref()) {
            Some("gotowe") => Some("gotowe"),
            Some("blad") => Some("blad"),
            Some("przerwany") => Some("przerwany"),
            _ => None,
        };
        let stan = match kod {
            Some(130 | 137 | 143) => "przerwany",
            Some(k) if k != 0 => "blad",
            Some(_) => z_transkryptu.unwrap_or("gotowe"),
            // agent, który zniknął w pół tury, nie skończył; o programie wiadomo tylko, że się skończył
            None if self.agent.is_some() => z_transkryptu.unwrap_or("przerwany"),
            None => "koniec",
        };
        Koniec { kiedy, stan, kod }
    }

    /// Transkrypt agenta, którego koniec trafi do rozmowy. Program (budowa, tunel, podgląd) i praca bez nazwy go nie mają.
    fn sesja_do_rozmowy(&self) -> Option<&str> {
        let a = self.agent.as_ref()?;
        (!self.wpis.bez_nazwy && !self.powtorka).then_some(a.podagent.sciezka.as_str())
    }

    fn zrodlo(&self) -> Option<Zrodlo> {
        if let Some(a) = &self.agent {
            return Some(Zrodlo::Sesja(PathBuf::from(&a.podagent.sciezka)));
        }
        let program = Program {
            zlecenie: self.zlecenie.clone(),
            polecenie: self.polecenie.clone(),
            od: self.wpis.od,
            log: self.log.as_ref().map(|l| l.plik.clone()),
            jednostka: self.wpis.jednostka.clone(),
            odpowiedz: self.odpowiedz.clone(),
        };
        // jednostka, która czeka na zegar, nie ma jeszcze czego pokazać
        let ma_co = program.log.is_some() || program.jednostka.is_some() || program.odpowiedz.is_some();
        (ma_co && !self.wpis.zegar).then_some(Zrodlo::Program(program))
    }

    /// Czujka dopisuje do opisu pracy z zegarem jej start: „Kopia danych; ruszy o 02:00”.
    fn kiedy_ruszy(&self) -> Option<(&str, &str)> {
        self.wpis.opis.rsplit_once("; ").filter(|_| self.wpis.zegar)
    }

    /// „Astra: przegląd panelu” to nazwa i opis; bez dwukropka opisem agenta jest nagłówek jego zlecenia.
    fn podpis(&self) -> (&str, &str) {
        let calosc = self.kiedy_ruszy().map_or(self.wpis.opis.as_str(), |(opis, _)| opis);
        let (nazwa, opis) = match calosc.split_once(": ") {
            Some((n, o)) if n.chars().count() <= 40 && !o.trim().is_empty() => (n, o.trim()),
            _ => (calosc, ""),
        };
        match &self.agent {
            Some(a) if !a.zlecenie.is_empty() && !opis.contains(' ') => (nazwa, &a.zlecenie),
            _ => (nazwa, opis),
        }
    }

    fn widok(&self) -> Value {
        let mut m = Map::new();
        let napis = |t: &str| Value::String(t.to_owned());
        let (nazwa, opis) = self.podpis();
        m.insert("nazwa".to_owned(), napis(nazwa));
        let agent = self.agent.is_some() || self.wpis.pomocnik || !self.wpis.narzedzie.is_empty();
        let stan = match self.koniec {
            Some(k) => k.stan,
            None if self.wpis.zegar => "czeka",
            None => "pracuje",
        };
        m.insert("stan".to_owned(), napis(stan));
        m.insert(
            "faza".to_owned(),
            napis(if self.wpis.pomocnik { "narzedzie" } else { "" }),
        );
        m.insert("narzedzie".to_owned(), napis(&self.wpis.narzedzie));
        if !self.wpis.model.is_empty() {
            m.insert("model".to_owned(), napis(&self.wpis.model));
            if !self.wpis.poziom.is_empty() {
                m.insert("poziom".to_owned(), napis(&self.wpis.poziom));
            }
        }
        if let Some(a) = &self.agent
            && let Value::Object(z_transkryptu) = a.podagent.widok().json()
        {
            // omp po odpowiedzi czeka jeszcze na własne prace w tle: praca trwa, choć tura się skończyła
            let po_turze = a.podagent.stan.as_deref() != Some("pracuje");
            for (klucz, wartosc) in z_transkryptu {
                if !matches!(klucz.as_str(), "nazwa" | "stan" | "od" | "koniec") {
                    m.insert(klucz, wartosc);
                }
            }
            if po_turze {
                m.insert("faza".to_owned(), napis("czeka"));
            }
        }
        m.insert(
            "od".to_owned(),
            if self.wpis.od > 0 && !self.wpis.zegar {
                liczba(self.wpis.od as f64)
            } else {
                Value::Null
            },
        );
        m.insert(
            "koniec".to_owned(),
            self.koniec.map_or(Value::Null, |k| liczba(k.kiedy)),
        );
        m.insert("id".to_owned(), Value::String(self.id()));
        m.insert("rodzaj".to_owned(), napis(if agent { "agent" } else { "program" }));
        if !opis.is_empty() {
            m.insert("opis".to_owned(), napis(opis));
        }
        let teraz = match &self.log {
            _ if self.agent.is_some() => "",
            _ if !self.biezacy.is_empty() => &self.biezacy,
            Some(l) => &l.teraz,
            None => self.kiedy_ruszy().map_or("", |(_, kiedy)| kiedy),
        };
        if !teraz.is_empty() {
            m.insert("teraz".to_owned(), napis(teraz));
        }
        if let Some(kod) = self.koniec.and_then(|k| k.kod).filter(|k| *k != 0) {
            m.insert("kod".to_owned(), Value::from(kod));
        }
        m.insert("podglad".to_owned(), Value::Bool(self.zrodlo().is_some()));
        Value::Object(m)
    }
}

fn koniec_agenta(nr: &str, od: i64, (nazwa, opis): (&str, &str), k: Koniec, sesja: &str) -> KoniecPracy {
    // krótki opis mówi, która to z podobnych prac, więc stoi przy nazwie („Astra: przegląd panelu”)
    let (nazwa, opis) = match opis.chars().count() {
        1..=OPIS_PRZY_NAZWIE => (format!("{nazwa}: {opis}"), ""),
        _ => (nazwa.to_owned(), opis),
    };
    KoniecPracy {
        klucz: format!("koniec:w:{nr}:{od}"),
        nazwa,
        opis: opis.to_owned(),
        stan: k.stan.to_owned(),
        od: (od > 0).then_some(od as f64),
        kiedy: k.kiedy,
        kod: k.kod,
        wynik: ostatnia_odpowiedz(Path::new(sesja)),
    }
}

/// Prace w tle jednej sesji omp.
#[derive(Debug)]
pub struct Prace {
    katalog: PathBuf,
    proc: Option<PathBuf>,
    mtime: Option<i64>,
    przeglad_t: f64,
    nastepny: f64,
    prace: Vec<Praca>,
    lista: Vec<Value>,
    /// Agenci z poprzedniego startu, dopóki pierwszy przegląd nie powie, czy pracują.
    znane: Vec<Value>,
    konce: Vec<KoniecPracy>,
    /// Zbiór agentów do zapisu między startami zmienił się.
    zmiana_zapisu: bool,
}

impl Prace {
    /// `znane` to `zapis` z poprzedniego startu.
    pub(crate) fn nowe(katalog: PathBuf, proc: Option<PathBuf>, znane: Vec<Value>) -> Self {
        Prace {
            katalog,
            proc,
            mtime: None,
            przeglad_t: 0.0,
            nastepny: 0.0,
            prace: Vec::new(),
            lista: Vec::new(),
            znane,
            konce: Vec::new(),
            zmiana_zapisu: false,
        }
    }

    /// Nowe końce agentów do rozmowy.
    pub(crate) fn wez_konce(&mut self) -> Vec<KoniecPracy> {
        std::mem::take(&mut self.konce)
    }

    /// Pracujący agenci do zapisu między startami, gdy ich zbiór się zmienił.
    pub(crate) fn zapis(&mut self) -> Option<Vec<Value>> {
        if !std::mem::take(&mut self.zmiana_zapisu) {
            return None;
        }
        let agenci = self.prace.iter().filter(|p| p.koniec.is_none()).filter_map(|p| {
            let sesja = p.sesja_do_rozmowy()?;
            let (nazwa, opis) = p.podpis();
            Some(json!({"nr": p.nr, "od": p.wpis.od, "nazwa": nazwa, "opis": opis, "sesja": sesja}))
        });
        Some(self.znane.iter().cloned().chain(agenci).collect())
    }

    pub(crate) fn katalog(&self) -> &Path {
        &self.katalog
    }

    pub(crate) fn lista(&self) -> &[Value] {
        &self.lista
    }

    pub(crate) fn zrodlo(&self, id: &str) -> Option<Zrodlo> {
        self.prace.iter().find(|p| p.id() == id)?.zrodlo()
    }

    /// Jeden obieg, najwyżej co `CO_ILE_S`; bez żywych prac to sam `stat` katalogu. Zwraca, czy zmieniła się lista.
    pub(crate) fn tik(&mut self, teraz: f64, ot: &mut dyn Ochrona) -> bool {
        if teraz < self.nastepny {
            return false;
        }
        self.nastepny = teraz + CO_ILE_S;
        let mtime = stat_mtime_ns(&self.katalog.to_string_lossy()).ok();
        // plik zapisany w tej samej chwili co poprzedni przegląd nie musi zmienić mtime katalogu
        let swiezy = mtime.is_some_and(|m| self.przeglad_t - m as f64 / 1e9 < ZIARNO_S);
        if mtime != self.mtime || swiezy || !self.znane.is_empty() {
            self.mtime = mtime;
            self.przeglad_t = teraz;
            self.przeglad(teraz, ot);
        }
        if self.prace.is_empty() && self.lista.is_empty() {
            return false;
        }
        let proc = self.proc.as_deref();
        for p in &mut self.prace {
            let (trwala, agent) = (p.koniec.is_none(), p.agent.is_some());
            p.krok(proc, teraz, ot);
            self.zmiana_zapisu |= agent != p.agent.is_some();
            if let (true, Some(k), Some(sesja)) = (trwala, p.koniec, p.sesja_do_rozmowy()) {
                self.zmiana_zapisu = true;
                self.konce.push(koniec_agenta(&p.nr, p.wpis.od, p.podpis(), k, sesja));
            }
        }
        self.kroki_kolejek();
        self.sprzataj(teraz);
        let osobne = self.prace.iter().filter(|p| !p.powtorka && p.kolejka.is_none());
        let lista: Vec<Value> = osobne.map(Praca::widok).collect();
        if lista == self.lista {
            return false;
        }
        self.lista = lista;
        true
    }

    fn przeglad(&mut self, teraz: f64, ot: &mut dyn Ochrona) {
        let mut obecne = HashSet::new();
        let Ok(pliki) = fs::read_dir(&self.katalog) else {
            return;
        };
        for plik in pliki.flatten() {
            let plik = plik.path();
            if plik.extension().is_none_or(|r| r != "json") {
                continue;
            }
            let (Some(nr), Some(wpis)) = (
                plik.file_stem().map(|n| n.to_string_lossy().into_owned()),
                Wpis::z_pliku(&plik, self.proc.as_deref(), ot),
            ) else {
                continue;
            };
            obecne.insert((nr.clone(), wpis.od));
            match self.prace.iter_mut().find(|p| p.nr == nr && p.wpis.od == wpis.od) {
                // pomocnik dopisuje model chwilę po zgłoszeniu
                Some(p) if p.koniec.is_none() && (wpis.pomocnik || wpis.opis != p.wpis.opis) => p.nowy_wpis(wpis),
                Some(_) => {}
                None => {
                    self.zmiana_zapisu = true;
                    self.prace.push(Praca::nowa(nr, wpis));
                }
            }
        }
        self.poza_panelem(teraz, &obecne);
        for p in &mut self.prace {
            p.zniknal = !obecne.contains(&(p.nr.clone(), p.wpis.od));
        }
        self.prace.retain(|p| !(p.zniknal && (p.powtorka || p.wpis.zegar)));
        self.powtorki();
        self.kolejki();
        self.prace
            .sort_by(|a, b| a.wpis.od.cmp(&b.wpis.od).then_with(|| a.nr.cmp(&b.nr)));
    }

    /// Agenci, którzy skończyli, gdy panel nie działał. Kodu wyjścia już nie ma, więc stan i czas mówi transkrypt.
    fn poza_panelem(&mut self, teraz: f64, obecne: &HashSet<(String, i64)>) {
        let znane = std::mem::take(&mut self.znane);
        let ile = znane.len();
        for z in znane {
            let napis = |klucz: &str| z[klucz].as_str().unwrap_or("");
            let (nr, od, sesja) = (napis("nr"), z["od"].as_i64().unwrap_or(0), napis("sesja"));
            if obecne.contains(&(nr.to_owned(), od)) {
                continue;
            }
            let mut a = Podagent::nowy(String::new(), sesja.to_owned());
            if let Err(e) = odswiez(&mut a) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    self.znane.push(z);
                }
                continue;
            }
            let stan = match a.stan.as_deref() {
                Some("gotowe") => "gotowe",
                Some("blad") => "blad",
                _ => "przerwany",
            };
            let kiedy = a.ruch.min(teraz);
            let koniec = Koniec { kiedy, stan, kod: None };
            self.konce
                .push(koniec_agenta(nr, od, (napis("nazwa"), napis("opis")), koniec, sesja));
        }
        // wpis, którego transkryptu dalej nie da się odczytać, zostaje bez zmiany, więc nie ma czego zapisywać
        self.zmiana_zapisu |= self.znane.len() != ile;
    }

    /// Czujka jednostki i praca, która w tej jednostce zgłosiła się sama, to jedna praca.
    fn powtorki(&mut self) {
        let Some(proc) = &self.proc else {
            return;
        };
        let zgloszone: Vec<i64> = self
            .prace
            .iter()
            .filter(|p| !p.wpis.czujka && p.koniec.is_none())
            .map(|p| p.wpis.glowny)
            .collect();
        if zgloszone.is_empty() {
            return;
        }
        for p in &mut self.prace {
            if p.wpis.czujka && !p.wpis.zegar && p.koniec.is_none() && !p.powtorka {
                p.powtorka = drzewo(proc, p.wpis.glowny).iter().any(|pid| zgloszone.contains(pid));
            }
        }
    }

    /// Pomocnik uruchomiony przez kolejkę z tej samej listy (jej proces potomny) to krok tej kolejki (27.12: dwa Neony
    /// w dwóch kolejkach stały jako czterech pracujących).
    fn kolejki(&mut self) {
        let Some(proc) = &self.proc else {
            return;
        };
        let nowe = |p: &Praca| p.wpis.pomocnik && p.kolejka.is_none() && p.koniec.is_none();
        if !self.prace.iter().any(nowe) {
            return;
        }
        let kolejki: Vec<(String, i64, Vec<i64>)> = self
            .prace
            .iter()
            .filter(|p| !p.wpis.pomocnik && !p.wpis.zegar && !p.powtorka && p.koniec.is_none())
            .map(|p| (p.nr.clone(), p.wpis.od, drzewo(proc, p.wpis.glowny)))
            .collect();
        for p in self.prace.iter_mut().filter(|p| nowe(p)) {
            let kolejka = kolejki.iter().find(|(_, _, pidy)| pidy.contains(&p.wpis.glowny));
            p.kolejka = kolejka.map(|(nr, od, _)| (nr.clone(), *od));
        }
    }

    /// Wiersz kolejki mówi, który pomocnik pracuje w niej teraz, i trzyma odpowiedź ostatniego, który skończył.
    fn kroki_kolejek(&mut self) {
        let mut kroki = Vec::new();
        for p in &self.prace {
            if let Some(kolejka) = &p.kolejka {
                let plik = p.odpowiedz.as_ref().and_then(|o| o.plik.clone());
                kroki.push((kolejka.clone(), p.wpis.opis.clone(), p.koniec.is_none(), plik));
            }
        }
        for k in &mut self.prace {
            k.biezacy.clear();
            for ((nr, od), nazwa, pracuje, plik) in &kroki {
                if (nr, od) != (&k.nr, &k.wpis.od) {
                    continue;
                }
                if *pracuje {
                    k.biezacy.clone_from(nazwa);
                } else if plik.as_ref().is_some_and(|p| p.metadata().is_ok_and(|m| m.len() > 0)) {
                    k.odpowiedz = Some(Odpowiedz {
                        nazwa: nazwa.clone(),
                        plik: plik.clone(),
                    });
                }
            }
        }
    }

    fn sprzataj(&mut self, teraz: f64) {
        self.prace
            .retain(|p| p.koniec.is_none_or(|k| teraz - k.kiedy < PO_KONCU_S));
        let mut skonczone: Vec<f64> = self.prace.iter().filter_map(|p| Some(p.koniec?.kiedy)).collect();
        if skonczone.len() > SKONCZONYCH {
            skonczone.sort_by(|a, b| b.total_cmp(a));
            let granica = skonczone[SKONCZONYCH - 1];
            self.prace.retain(|p| p.koniec.is_none_or(|k| k.kiedy >= granica));
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod testy {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct Atrapa;

    impl Ochrona for Atrapa {
        fn utajnij(&mut self, tekst: &str) -> String {
            tekst.replace("sekret", "[ukryte]")
        }

        fn poufny(&mut self, tekst: &str) -> bool {
            tekst.ends_with(".env")
        }
    }

    struct Skrzynka(PathBuf);

    impl Skrzynka {
        fn nowa() -> Self {
            let nr = LICZNIK.fetch_add(1, Ordering::SeqCst);
            let p = std::env::temp_dir().join(format!("jarvo-prace-{}-{nr}", std::process::id()));
            fs::create_dir_all(p.join("w-tle")).unwrap();
            Skrzynka(p)
        }

        fn prace(&self) -> Prace {
            self.prace_po_starcie(Vec::new())
        }

        fn prace_po_starcie(&self, znane: Vec<Value>) -> Prace {
            Prace::nowe(self.0.join("w-tle"), Some(PathBuf::from("/proc")), znane)
        }

        /// Program o nazwie „omp” z otwartym transkryptem, który czeka na wejście.
        fn agent(&self, nazwa: &str) -> (Child, PathBuf) {
            let katalog = self.0.join(nazwa);
            fs::create_dir(&katalog).unwrap();
            let sesja = katalog.join("sesja.jsonl");
            fs::write(
                &sesja,
                concat!(
                    r#"{"type":"session","id":"1","timestamp":"2026-12-22T23:11:20.430Z"}"#,
                    "\n",
                    r#"{"type":"model_change","model":"anthropic/claude-sonnet-5-6"}"#,
                    "\n",
                    r#"{"type":"thinking_level_change","thinkingLevel":"high"}"#,
                    "\n",
                    r##"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Litera a\n\n# Zlecenie: mniejszy moduł"}]}}"##,
                    "\n",
                    r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"}}"#,
                    "\n"
                ),
            )
            .unwrap();
            let omp = katalog.join("omp");
            fs::write(
                &omp,
                format!("#!/bin/bash\nexec 7>>{}\nread -r _\nexit 0\n", sesja.display()),
            )
            .unwrap();
            fs::set_permissions(&omp, fs::Permissions::from_mode(0o755)).unwrap();
            (powloka(&format!("{}; exit 0", omp.display())), sesja)
        }

        fn wpis(&self, nr: u32, wpis: Value) {
            let tmp = self.0.join("wpis.tmp");
            fs::write(&tmp, wpis.to_string()).unwrap();
            fs::rename(tmp, self.0.join(format!("w-tle/{nr}.json"))).unwrap();
        }
    }

    impl Drop for Skrzynka {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn teraz() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
    }

    fn dopisz(sesja: &Path, wpis: Value) {
        let mut f = fs::OpenOptions::new().append(true).open(sesja).unwrap();
        std::io::Write::write_all(&mut f, format!("{wpis}\n").as_bytes()).unwrap();
    }

    fn zakoncz(praca: &mut Child) {
        drop(praca.stdin.take());
        praca.wait().unwrap();
    }

    fn powloka(skrypt: &str) -> Child {
        Command::new("bash")
            .args(["-c", skrypt])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Obiegi co 2 s zegara listy, dopóki warunek nie zajdzie (praca potrzebuje chwili na start).
    fn az(prace: &mut Prace, t: &mut f64, warunek: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        for _ in 0..200 {
            *t += CO_ILE_S;
            prace.tik(*t, &mut Atrapa);
            if warunek(prace.lista()) {
                return prace.lista().to_vec();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("lista bez zmiany: {:?}", prace.lista());
    }

    /// 27.12: dwie kolejki po jednym Neonie stały jako czterech pracujących.
    #[test]
    fn pomocnik_z_kolejki_jest_jej_krokiem_a_jego_odpowiedz_jest_w_jej_podgladzie() {
        let s = Skrzynka::nowa();
        let p = |n: &str| s.0.join(n);
        // agyr dostaje zlecenie i pisze odpowiedź do pliku, pomocnik zgłasza się numerem swojego procesu
        fs::write(p("agyr"), "#!/bin/bash\necho '**Gotowe**'\nread -r _ <&3\n").unwrap();
        let pomocnik = format!(
            "echo $$ >{0}/pid; {0}/agyr --model gemini-4-neon-high -p 'Sprawdź kawałek R01' >{0}/odp.md; true",
            s.0.display()
        );
        fs::write(p("pomocnik"), format!("#!/bin/bash\n{pomocnik}\n")).unwrap();
        for n in ["agyr", "pomocnik"] {
            fs::set_permissions(p(n), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut kolejka = powloka(&format!("exec 3<&0; {0}/pomocnik >{0}/log; read -r _", s.0.display()));
        let od = teraz() as i64;
        s.wpis(
            1,
            json!({"pid": kolejka.id(), "opis": "Neon sprawdza 55 raportów", "od": od}),
        );
        let pid = loop {
            if let Some(pid) = fs::read_to_string(p("pid"))
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
            {
                break pid;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let pom = json!({"nazwa": "Neon, kawałek R01", "model": "gemini-4-neon", "poziom": "high", "narzedzie": "agy"});
        s.wpis(2, json!({"pid": pid, "opis": "x", "od": od, "pomocnik": pom}));
        let (mut prace, mut t) = (s.prace(), teraz());
        let lista = az(&mut prace, &mut t, |l| {
            l.iter().any(|p| p["teraz"].is_string() && p["model"].is_string())
        });
        assert_eq!(lista.len(), 1, "{lista:?}");
        assert_eq!(
            (&lista[0]["nazwa"], &lista[0]["teraz"]),
            (&json!("Neon sprawdza 55 raportów"), &json!("Neon, kawałek R01"))
        );
        assert_eq!(
            (&lista[0]["rodzaj"], &lista[0]["model"]),
            (&json!("agent"), &json!("gemini-4-neon-high"))
        );
        let krok = prace.prace.iter().find(|p| p.wpis.pomocnik).unwrap();
        assert_eq!(krok.zlecenie, "Sprawdź kawałek R01");
        // pomocnik skończył, kolejka czeka przed następnym
        std::io::Write::write_all(kolejka.stdin.as_mut().unwrap(), b"\n").unwrap();
        let lista = az(&mut prace, &mut t, |l| l[0]["teraz"].is_null());
        assert_eq!((lista.len(), &lista[0]["stan"]), (1, &json!("pracuje")));
        let Some(Zrodlo::Program(podglad)) = prace.zrodlo(lista[0]["id"].as_str().unwrap()) else {
            panic!("kolejka bez podglądu");
        };
        let odpowiedz = Odpowiedz {
            nazwa: "Neon, kawałek R01".to_owned(),
            plik: Some(p("odp.md")),
        };
        assert_eq!(podglad.odpowiedz, Some(odpowiedz));
        zakoncz(&mut kolejka);
    }

    #[test]
    fn zlecenie_pomocnika_z_jego_polecenia() {
        let z = |argi: &[&str]| zlecenie_z_polecenia(&argi.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            z(&["agyr", "--model", "m", "-p", "Sprawdź raport\n", ""]),
            "Sprawdź raport"
        );
        assert_eq!(
            z(&["codex", "exec", "-m", "gpt-6.3-astra", "Popraw oś floty", ""]),
            "Popraw oś floty"
        );
        assert_eq!(z(&["agy", "--model", "m"]), "");
    }

    #[test]
    fn trzy_rodzaje_pracy_na_jednej_liscie() {
        let s = Skrzynka::nowa();
        let log = s.0.join("budowa.log");
        let (mut agent, sesja) = s.agent("a");
        let mut pomocnik = powloka("read -r _; exit 0");
        let mut program = powloka(&format!(
            "(printf 'krok 1 z 7\\r\\033[32mkrok 2 z 7 sekret\\033[0m\\n{{\"json\":1}}\\n'; read -r _; exit 4) >{}; true",
            log.display()
        ));
        let od = teraz() as i64;
        s.wpis(
            1,
            serde_json::json!({"pid": std::process::id(), "praca": agent.id(), "opis": "zawodnik-a: start-a.sh", "od": od}),
        );
        s.wpis(
            2,
            serde_json::json!({"pid": pomocnik.id(), "opis": "x", "od": od + 1,
                "pomocnik": {"nazwa": "Neon: przegląd panelu", "model": "gemini-4-neon", "poziom": "high", "narzedzie": "agy"}}),
        );
        s.wpis(
            3,
            serde_json::json!({"pid": program.id(), "opis": "budowa wersji 301", "od": od + 2}),
        );
        s.wpis(4, serde_json::json!({"pid": 0, "opis": "martwa", "od": od}));
        let mut prace = s.prace();
        let mut t = teraz();
        let lista = az(&mut prace, &mut t, |l| {
            l.len() == 3 && l[0]["model"].is_string() && l[2]["teraz"].is_string()
        });
        let agent_w = &lista[0];
        assert_eq!(agent_w["nazwa"], "zawodnik-a");
        assert_eq!(agent_w["opis"], "Zlecenie: mniejszy moduł");
        assert_eq!(agent_w["rodzaj"], "agent");
        assert_eq!(agent_w["stan"], "pracuje");
        assert_eq!(agent_w["narzedzie"], "bash");
        assert_eq!(agent_w["model"], "anthropic/claude-sonnet-5-6");
        assert_eq!(agent_w["poziom"], "high");
        assert_eq!(
            prace.zrodlo(agent_w["id"].as_str().unwrap()),
            Some(Zrodlo::Sesja(sesja.clone()))
        );
        assert_eq!(lista[1]["nazwa"], "Neon");
        assert_eq!(lista[1]["opis"], "przegląd panelu");
        assert_eq!(lista[1]["model"], "gemini-4-neon");
        assert_eq!(lista[1]["rodzaj"], "agent");
        assert_eq!(lista[2]["nazwa"], "budowa wersji 301");
        assert_eq!(lista[2]["rodzaj"], "program");
        assert_eq!(lista[2]["teraz"], "krok 2 z 7 [ukryte]");
        let Some(Zrodlo::Program(budowa)) = prace.zrodlo(lista[2]["id"].as_str().unwrap()) else {
            panic!("budowa bez podglądu");
        };
        assert_eq!((budowa.log, budowa.odpowiedz), (Some(log.clone()), None));
        assert!(budowa.polecenie.starts_with("bash -c"), "{}", budowa.polecenie);
        // bez zmian w plikach i procesach nie ma zdarzenia
        t += CO_ILE_S;
        prace.tik(t, &mut Atrapa);
        t += CO_ILE_S;
        assert!(!prace.tik(t, &mut Atrapa));
        assert!(!prace.tik(t + 0.5, &mut Atrapa));

        for p in [&mut agent, &mut pomocnik, &mut program] {
            zakoncz(p);
        }
        dopisz(
            &sesja,
            json!({"type": "message", "message": {"role": "assistant", "stopReason": "aborted"}}),
        );
        let lista = az(&mut prace, &mut t, |l| l.iter().all(|p| !p["koniec"].is_null()));
        assert_eq!(lista[0]["stan"], "przerwany");
        // do rozmowy trafia koniec agenta, a nie programu
        let konce: Vec<_> = prace.wez_konce().into_iter().map(|k| (k.nazwa, k.stan)).collect();
        assert_eq!(
            konce,
            [(
                "zawodnik-a: Zlecenie: mniejszy moduł".to_owned(),
                "przerwany".to_owned()
            )]
        );
        // jądro starsze niż 6.15 nie podaje kodu obcego procesu
        if lista[2]["kod"].is_i64() {
            assert_eq!(lista[1]["stan"], "gotowe");
            assert_eq!(lista[2]["stan"], "blad");
            assert_eq!(lista[2]["kod"], 4);
        }
        t += PO_KONCU_S;
        assert!(prace.tik(t, &mut Atrapa));
        assert!(prace.lista().is_empty());
        assert!(!prace.tik(t + CO_ILE_S, &mut Atrapa));
    }

    #[test]
    fn praca_zgloszona_sama_nie_ma_drugiego_wiersza_od_czujki() {
        let s = Skrzynka::nowa();
        let mut praca = powloka("read -r _; exit 0");
        let od = teraz() as i64;
        let pid = std::process::id();
        s.wpis(
            1,
            serde_json::json!({"pid": pid, "opis": "Kopia: skarbiec; ruszy o 12:40", "od": od, "zegar": true, "jednostka": "x.service"}),
        );
        let mut prace = s.prace();
        let mut t = teraz();
        let lista = az(&mut prace, &mut t, |l| l.len() == 1);
        assert_eq!(lista[0]["stan"], "czeka");
        assert_eq!(lista[0]["nazwa"], "Kopia");
        assert_eq!(lista[0]["opis"], "skarbiec");
        assert_eq!(lista[0]["teraz"], "ruszy o 12:40");
        assert_eq!(lista[0]["podglad"], false);
        assert!(lista[0]["od"].is_null());
        s.wpis(
            1,
            serde_json::json!({"pid": pid, "praca": praca.id(), "opis": "jednostka", "od": od + 5, "jednostka": "x.service"}),
        );
        let lista = az(&mut prace, &mut t, |l| l.len() == 1 && l[0]["stan"] == "pracuje");
        assert_eq!(lista[0]["podglad"], true);
        s.wpis(
            2,
            serde_json::json!({"pid": praca.id(), "opis": "wgranie 301", "od": od + 6}),
        );
        let lista = az(&mut prace, &mut t, |l| l.iter().any(|p| p["nazwa"] == "wgranie 301"));
        assert_eq!(lista.len(), 1);
        zakoncz(&mut praca);
        let lista = az(&mut prace, &mut t, |l| l.iter().any(|p| !p["koniec"].is_null()));
        assert_eq!(lista.len(), 1);
    }

    #[test]
    fn koniec_agenta_raz_na_zywo_i_po_przerwie_panelu_a_program_bez_sladu() {
        let s = Skrzynka::nowa();
        let (mut na_zywo, sesja_na_zywo) = s.agent("a");
        let (mut bez_nazwy, _) = s.agent("b");
        let (mut w_przerwie, sesja_w_przerwie) = s.agent("c");
        let mut program = powloka("read -r _; exit 1");
        let mut t = teraz();
        let od = t as i64;
        s.wpis(
            1,
            json!({"pid": na_zywo.id(), "opis": "Astra: przegląd panelu", "od": od}),
        );
        s.wpis(2, json!({"pid": bez_nazwy.id(), "opis": "", "od": od}));
        s.wpis(
            3,
            json!({"pid": w_przerwie.id(), "opis": "Neon: przegląd osi", "od": od}),
        );
        s.wpis(
            4,
            json!({"pid": program.id(), "opis": "Pośrednik modelu, egzamin Pi", "od": od, "jednostka": "x.service"}),
        );
        s.wpis(5, json!({"pid": 0, "opis": "dawna", "od": od - 900}));
        let odpowiedz = |tekst: &str| {
            json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop",
                "content": [{"type": "text", "text": tekst}]}})
        };
        let mut prace = s.prace();
        az(&mut prace, &mut t, |l| {
            l.iter().filter(|p| p["model"].is_string()).count() == 3
        });
        dopisz(&sesja_na_zywo, odpowiedz("Panel przejrzany."));
        zakoncz(&mut na_zywo);
        zakoncz(&mut bez_nazwy);
        az(&mut prace, &mut t, |l| {
            l.iter().filter(|p| !p["koniec"].is_null()).count() == 2
        });
        let opis = |k: Vec<KoniecPracy>| k.into_iter().map(|k| (k.nazwa, k.stan, k.wynik)).collect::<Vec<_>>();
        let koniec = |nazwa: &str, wynik: &str| (nazwa.to_owned(), "gotowe".to_owned(), wynik.to_owned());
        assert_eq!(
            opis(prace.wez_konce()),
            [koniec("Astra: przegląd panelu", "Panel przejrzany.")]
        );
        let zapis = prace.zapis().unwrap();
        assert_eq!(zapis.len(), 1);

        // panel nie działa: agent kończy i sprząta po sobie wpis, a po programie wpis zostaje
        dopisz(&sesja_w_przerwie, odpowiedz("Oś przejrzana."));
        zakoncz(&mut w_przerwie);
        zakoncz(&mut program);
        fs::remove_file(s.0.join("w-tle/3.json")).unwrap();
        let mut prace = s.prace_po_starcie(zapis);
        t += CO_ILE_S;
        prace.tik(t, &mut Atrapa);
        assert_eq!(
            opis(prace.wez_konce()),
            [koniec("Neon: przegląd osi", "Oś przejrzana.")]
        );
        assert_eq!(prace.zapis().unwrap(), Vec::<Value>::new());
        for _ in 0..3 {
            t += CO_ILE_S;
            prace.tik(t, &mut Atrapa);
        }
        assert!(prace.wez_konce().is_empty());
    }

    /// Neon 318.5: pomocnik bez programu nad sobą pisze odpowiedź na wyjście, a kroki na wyjście błędów.
    #[cfg(unix)]
    #[test]
    fn logiem_pomocnika_jest_wyjscie_bledow_gdy_zwykle_to_odpowiedz() {
        let s = Skrzynka::nowa();
        let fd = s.0.join("proc/7/fd");
        fs::create_dir_all(&fd).unwrap();
        let (odp, bledy) = (s.0.join("odp.md"), s.0.join("err.log"));
        for (nr, plik) in [("1", &odp), ("2", &bledy)] {
            fs::write(plik, "x").unwrap();
            std::os::unix::fs::symlink(plik, fd.join(nr)).unwrap();
        }
        let proc = s.0.join("proc");
        assert_eq!(log_procesu(&proc, 7, None), Some(odp.clone()));
        assert_eq!(log_procesu(&proc, 7, Some(&odp)), Some(bledy));
    }

    #[test]
    fn transkrypt_nie_do_odczytu_nie_wymusza_zapisu_co_przeglad() {
        let s = Skrzynka::nowa();
        // katalog w miejscu transkryptu: odczyt kończy się błędem innym niż brak pliku
        let sesja = s.0.join("sesja.jsonl");
        fs::create_dir(&sesja).unwrap();
        let znany = json!({"nr": "7", "od": 1, "nazwa": "Neon", "opis": "przegląd", "sesja": sesja});
        let mut prace = s.prace_po_starcie(vec![znany]);
        let mut t = 100.0;
        for _ in 0..3 {
            t += CO_ILE_S;
            prace.tik(t, &mut Atrapa);
            assert!(prace.zapis().is_none());
        }
        assert!(prace.wez_konce().is_empty());
        // transkrypt zniknął: wpis schodzi i zapis jest potrzebny raz
        fs::remove_dir(&sesja).unwrap();
        t += CO_ILE_S;
        prace.tik(t, &mut Atrapa);
        assert_eq!(prace.zapis().unwrap(), Vec::<Value>::new());
        t += CO_ILE_S;
        prace.tik(t, &mut Atrapa);
        assert!(prace.zapis().is_none());
    }

    #[test]
    fn wiersze_logu_bez_kodow_terminala() {
        assert_eq!(
            wiersze_logu("a\r\n10%\r20%\r\n\u{1b}[1;32mok\u{1b}[0m \n\u{1b}]0;tytuł\u{7}koniec"),
            ["a", "20%", "ok", "koniec"]
        );
        assert_eq!(
            agent_z_polecenia(&["python3", "/x/agyr", "--model", "gemini-4", "--effort", "low"].map(str::to_owned)),
            Some(("gemini-4".to_owned(), "low".to_owned(), "agyr".to_owned()))
        );
        assert_eq!(agent_z_polecenia(&["bash", "x.sh", "omp"].map(str::to_owned)), None);
    }
}
