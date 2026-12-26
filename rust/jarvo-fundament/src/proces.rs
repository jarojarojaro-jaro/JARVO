//! Proces z własnym drzewem. Limit i przerwanie obejmują też potoki odziedziczone przez potomków.

use std::collections::VecDeque;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;

use super::tekst::bez_sekretow;
#[cfg(unix)]
use crate::sygnaly;
use crate::{Blad, Rodzaj, przenosne, system};

pub(crate) const WZOR_POSTEP: &str = r"\d{1,3}%";
pub(crate) const WZOR_ANSI: &str = r"\x1b\[[0-9;?]*[A-Za-z]";
static POSTEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POSTEP).unwrap());
/// Tekst programu bez kodów kolorów terminala.
pub fn bez_ansi(tekst: &str) -> std::borrow::Cow<'_, str> {
    ANSI.replace_all(tekst, "")
}

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_ANSI).unwrap());

pub fn ma_konsole() -> bool {
    #[cfg(windows)]
    // SAFETY: GetConsoleWindow nie przyjmuje argumentów i zwraca uchwyt okna albo NULL.
    unsafe {
        !windows_sys::Win32::System::Console::GetConsoleWindow().is_null()
    }
    #[cfg(unix)]
    false
}

pub fn kod(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.code().unwrap_or_else(|| -status.signal().unwrap_or(1))
    }
    #[cfg(windows)]
    status.code().unwrap_or(-1)
}

pub fn tekst(dane: &[u8]) -> String {
    przenosne::nowe_linie(&String::from_utf8_lossy(dane)).into_owned()
}

struct Drzewo {
    dziecko: Child,
    #[cfg(windows)]
    zadanie: std::os::windows::io::OwnedHandle,
    #[cfg(unix)]
    _sygnaly: grupy::Wpis,
    zakonczone: bool,
}

/// Ctrl+C z terminala trafia tylko do grupy programu, a polecenia mają własne. Program z domyślną obsługą sygnału
/// (instalator) ginął więc sam, a `git`, `uv` albo `pnpm` pracowały dalej. Program z własną obsługą sygnału kończy
/// polecenia przez `przerwanie`, dlatego tu nic się dla niego nie zmienia.
#[cfg(unix)]
mod grupy {
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::Instant;

    static GRUPY: [AtomicI32; 64] = [const { AtomicI32::new(0) }; 64];
    static STARTUJE: AtomicI32 = AtomicI32::new(0);
    static ODLOZONY: AtomicI32 = AtomicI32::new(0);

    /// Uruchamianie polecenia: od `spawn` do wpisu w `GRUPY` polecenie już pracuje, a obsługa sygnału go nie zna. Sygnał
    /// z tej chwili czeka więc na wpis; inaczej program ginął, a polecenie pracowało dalej bez nadzoru.
    pub(super) struct Start;

    impl Start {
        pub(super) fn nowy() -> Self {
            STARTUJE.fetch_add(1, Ordering::SeqCst);
            for sygnal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                if obsluga(sygnal) == Some(libc::SIG_DFL) {
                    // SAFETY: `zakoncz` woła tylko funkcje dozwolone w obsłudze sygnału.
                    unsafe { libc::signal(sygnal, zakoncz as *const () as libc::sighandler_t) };
                }
            }
            Start
        }
    }

    impl Drop for Start {
        fn drop(&mut self) {
            if STARTUJE.fetch_sub(1, Ordering::SeqCst) == 1 {
                let sygnal = ODLOZONY.swap(0, Ordering::SeqCst);
                if sygnal > 0 {
                    // SAFETY: `raise` nie ma warunków wstępnych.
                    unsafe { libc::raise(sygnal) };
                }
            }
        }
    }

    /// Miejsce grupy w spisie, zwalniane razem z poleceniem.
    pub(super) struct Wpis(Option<&'static AtomicI32>);

    impl Wpis {
        pub(super) fn nowy(pid: u32) -> Self {
            let wolne = |g: &&AtomicI32| {
                g.compare_exchange(0, pid as i32, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            };
            Wpis(GRUPY.iter().find(wolne))
        }
    }

    impl Drop for Wpis {
        fn drop(&mut self) {
            if let Some(g) = self.0 {
                g.store(0, Ordering::SeqCst);
            }
        }
    }

    fn obsluga(sygnal: libc::c_int) -> Option<libc::sighandler_t> {
        // SAFETY: `sigaction` bez nowej akcji tylko odczytuje obecną do struktury na stosie.
        unsafe {
            let mut akcja: libc::sigaction = std::mem::zeroed();
            (libc::sigaction(sygnal, std::ptr::null(), &mut akcja) == 0).then_some(akcja.sa_sigaction)
        }
    }

    /// Kończy grupy poleceń, a potem program tym samym sygnałem, czyli tak, jak skończyłby się bez tej obsługi.
    extern "C" fn zakoncz(sygnal: libc::c_int) {
        // Obsługa założona później (np. przez tokio) może wołać poprzednią: wtedy o końcu programu decyduje tamta.
        if obsluga(sygnal) != Some(zakoncz as *const () as libc::sighandler_t) {
            return;
        }
        // Najpierw zapis, potem pytanie o start: `Start::drop` w innym wątku liczy w odwrotnej kolejności, więc sygnał
        // bierze dokładnie jedno z nich.
        ODLOZONY.store(sygnal, Ordering::SeqCst);
        if STARTUJE.load(Ordering::SeqCst) > 0 || ODLOZONY.swap(0, Ordering::SeqCst) == 0 {
            return;
        }
        let kazda = |zrob: &mut dyn FnMut(libc::pid_t)| {
            GRUPY
                .iter()
                .map(|g| g.load(Ordering::SeqCst))
                .filter(|pid| *pid > 0)
                .for_each(zrob)
        };
        // Liczy się zegar, nie liczba drzemek: macOS wydłuża drzemkę 10 ms do 30 ms i więcej, a program nad nami czeka 2 s.
        let start = Instant::now();
        let limit = super::czas_na_koniec(sygnal == libc::SIGTERM);
        // SAFETY: lider każdej z tych grup to proces uruchomiony przez `Drzewo::start`, a wszystkie funkcje (także
        // `clock_gettime` pod `Instant`) są dozwolone w obsłudze sygnału.
        unsafe {
            kazda(&mut |pid| {
                libc::killpg(pid, libc::SIGTERM);
            });
            while start.elapsed() < limit {
                let mut zyje = false;
                kazda(&mut |pid| {
                    libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG);
                    zyje |= libc::killpg(pid, 0) == 0;
                });
                if !zyje {
                    break;
                }
                libc::nanosleep(
                    &libc::timespec {
                        tv_sec: 0,
                        tv_nsec: 10_000_000,
                    },
                    std::ptr::null_mut(),
                );
            }
            kazda(&mut |pid| {
                libc::killpg(pid, libc::SIGKILL);
            });
        }
        // SAFETY: obie funkcje są dozwolone w obsłudze sygnału.
        unsafe {
            libc::signal(sygnal, libc::SIG_DFL);
            libc::raise(sygnal);
        }
    }
}

impl Drzewo {
    /// Wspólny potok zachowuje kolejność zapisów jak stderr=subprocess.STDOUT.
    fn start_razem(cmd: &mut Command, konsola: bool) -> io::Result<(Self, io::PipeReader)> {
        let (odczyt, zapis) = io::pipe()?;
        cmd.stdout(zapis.try_clone()?).stderr(zapis);
        let drzewo = Self::start(cmd, konsola);
        // Command zachowuje uchwyty do ponownego użycia. Czytelnik musi dostać EOF.
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        Ok((drzewo?, odczyt))
    }

    fn start(cmd: &mut Command, _konsola: bool) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            let _start = grupy::Start::nowy();
            let dziecko = cmd.spawn();
            // Darwin: posix_spawnp gubi ENOTDIR. Dla ścieżki bez wyszukiwania w PATH
            // zwróć dokładny błąd wpisu jak execve w subprocess.
            #[cfg(target_os = "macos")]
            if dziecko.is_err() && std::path::Path::new(cmd.get_program()).is_absolute() {
                std::fs::metadata(cmd.get_program())?;
            }
            let dziecko = dziecko?;
            Ok(Self {
                _sygnaly: grupy::Wpis::nowy(dziecko.id()),
                dziecko,
                zakonczone: false,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
            let flagi = if _konsola { 0 } else { CREATE_NO_WINDOW };
            let mut dziecko = cmd.creation_flags(flagi | CREATE_SUSPENDED).spawn()?;
            match system::windows::uruchom_w_zadaniu(&dziecko) {
                Ok(zadanie) => Ok(Self {
                    dziecko,
                    zadanie,
                    zakonczone: false,
                }),
                Err(e) => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    Err(e)
                }
            }
        }
    }
}

/// Ile polecenie ma na zakończenie po SIGTERM. Program, który sam dostał SIGTERM od programu nad nim, daje swoim
/// poleceniom mniej, niż dostał: inaczej zginąłby od SIGKILL, zanim dobije to, które nie słucha.
#[cfg(unix)]
fn czas_na_koniec(po_sigterm: bool) -> Duration {
    Duration::from_millis(if po_sigterm { 500 } else { 2000 })
}

impl Drzewo {
    /// Najpierw SIGTERM: polecenie, które ma własne polecenia w osobnych grupach (instalator, a w nim `git` i Hermes),
    /// kończy je samo. SIGKILL całej grupy zostawiał je bez nadzoru.
    #[cfg(unix)]
    fn popros_o_koniec(&mut self) {
        let grupa = self.dziecko.id() as libc::pid_t;
        // SAFETY: proces uruchomiony przez start jest liderem własnej grupy, a sygnał 0 tylko pyta, czy grupa istnieje.
        let wyslij = |sygnal| unsafe { libc::killpg(grupa, sygnal) } == 0;
        let start = Instant::now();
        let mut limit = czas_na_koniec(sygnaly::po_sigterm());
        let mut lider_zyje = true;
        let mut jest = wyslij(libc::SIGTERM);
        while jest && start.elapsed() < limit {
            thread::sleep(takt(start.elapsed()));
            if lider_zyje && !matches!(self.dziecko.try_wait(), Ok(None)) {
                lider_zyje = false;
                // reszta grupy bez lidera dostaje tyle, ile trzeba na obsługę sygnału
                limit = limit.min(start.elapsed() + Duration::from_millis(500));
            }
            jest = wyslij(0);
        }
        if jest {
            wyslij(libc::SIGKILL);
        }
    }

    fn zatrzymaj(&mut self) {
        if self.zakonczone {
            return;
        }
        #[cfg(unix)]
        self.popros_o_koniec();
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: posiadamy otwarty uchwyt zadania naszego procesu.
            unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.zadanie.as_raw_handle(), 1) };
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
        self.zakonczone = true;
    }
}

impl Drop for Drzewo {
    fn drop(&mut self) {
        self.zatrzymaj();
    }
}

fn czytaj(mut r: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut dane = Vec::new();
        r.read_to_end(&mut dane)?;
        Ok(dane)
    })
}

/// Timeout to `Ok(None)`, błąd procesu jest niezależny od przerwania zgłoszonego przez gospodarza.
pub fn wynik<E>(
    cmd: &mut Command,
    limit: Duration,
    konsola: bool,
    po_wyjsciu: Option<Duration>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    sen: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<io::Result<Option<Output>>, E> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut drzewo = match Drzewo::start(cmd, konsola) {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    let potoki = potoki(&mut drzewo);
    zbierz(drzewo, potoki, limit, po_wyjsciu, przerwanie, sen)
}

fn potoki(drzewo: &mut Drzewo) -> (Odczyt, Option<Odczyt>) {
    let out = czytaj(drzewo.dziecko.stdout.take().unwrap());
    let err = czytaj(drzewo.dziecko.stderr.take().unwrap());
    (out, Some(err))
}

/// Jak `wynik`, ale oba strumienie trafiają do `stdout` w kolejności zapisu.
pub fn wynik_razem<E>(
    cmd: &mut Command,
    limit: Duration,
    konsola: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<io::Result<Option<Output>>, E> {
    let (drzewo, odczyt) = match Drzewo::start_razem(cmd, konsola) {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    zbierz(drzewo, (czytaj(odczyt), None), limit, None, przerwanie, &mut spij)
}

type Odczyt = thread::JoinHandle<io::Result<Vec<u8>>>;

fn zbierz<E>(
    mut drzewo: Drzewo,
    (out, err): (Odczyt, Option<Odczyt>),
    limit: Duration,
    po_wyjsciu: Option<Duration>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    sen: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<io::Result<Option<Output>>, E> {
    let start = Instant::now();
    let mut koniec = None;
    loop {
        przerwanie()?;
        match drzewo.dziecko.try_wait() {
            Ok(Some(status)) => {
                if out.is_finished() && err.as_ref().is_none_or(Odczyt::is_finished) {
                    drzewo.zakonczone = true;
                    let wynik = |w: Odczyt| w.join().map_err(|_| io::Error::other("błąd odczytu potoku"))?;
                    return Ok(wynik(out).and_then(|stdout| {
                        let stderr = err.map(wynik).transpose()?.unwrap_or_default();
                        Ok(Some(Output { status, stdout, stderr }))
                    }));
                }
                if let Some(czas) = po_wyjsciu {
                    let od = koniec.get_or_insert_with(Instant::now);
                    if od.elapsed() >= czas && !drzewo.zakonczone {
                        drzewo.zatrzymaj();
                    }
                }
            }
            Ok(None) => {}
            Err(e) => return Ok(Err(e)),
        }
        let uplynelo = start.elapsed();
        if uplynelo >= limit {
            return Ok(Ok(None));
        }
        sen(takt(uplynelo).min(limit - uplynelo).as_secs_f64())?;
    }
}

/// Krótkie polecenie sprawdzane co 1 ms, długie co 50 ms: koniec widać najwyżej o jedną dziesiątą czasu za późno.
fn takt(uplynelo: Duration) -> Duration {
    (uplynelo / 10).clamp(Duration::from_millis(1), Duration::from_millis(50))
}

pub fn spij<E>(s: f64) -> Result<(), E> {
    thread::sleep(Duration::from_secs_f64(s));
    Ok(())
}

pub fn proba(cmd: &mut Command, limit: Duration) -> io::Result<Option<Output>> {
    wynik::<io::Error>(cmd, limit, false, None, &mut || Ok(()), &mut spij)?
}

/// Jak `proba`, ale program dostaje `dane` na wejście.
pub fn proba_z_wejsciem(cmd: &mut Command, dane: Vec<u8>, limit: Duration) -> io::Result<Option<Output>> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut drzewo = Drzewo::start(cmd, false)?;
    let mut wejscie = drzewo.dziecko.stdin.take().unwrap();
    // Program może skończyć się przed końcem danych; wtedy liczy się jego kod, nie błąd zapisu.
    thread::spawn(move || wejscie.write_all(&dane));
    let potoki = potoki(&mut drzewo);
    zbierz::<io::Error>(drzewo, potoki, limit, None, &mut || Ok(()), &mut spij)?
}

fn czytaj_linie(mut r: impl Read, tx: mpsc::Sender<io::Result<String>>) {
    let mut buf = [0; 8192];
    let mut linia = Vec::new();
    let mut cr = false;
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        for &b in &buf[..n] {
            if matches!(b, b'\r' | b'\n') {
                if !(cr && b == b'\n') && tx.send(Ok(String::from_utf8_lossy(&linia).into_owned())).is_err() {
                    return;
                }
                linia.clear();
            } else {
                linia.push(b);
            }
            cr = b == b'\r';
        }
    }
    if !linia.is_empty() {
        let _ = tx.send(Ok(String::from_utf8_lossy(&linia).into_owned()));
    }
}

pub fn blad_startu(cmd: &Command, e: io::Error, opis: Option<&str>) -> Blad {
    let p = Path::new(cmd.get_program());
    let nazwa = system::nazwa(p).to_string_lossy();
    let blad = Blad::systemu(e, p);
    let tekst = match opis {
        Some(opis) => format!("{opis}: nie uruchomię {nazwa}: {blad}"),
        None => format!("Nie uruchomię {nazwa}: {blad}"),
    };
    Blad::komunikat(Rodzaj::Hermes, tekst)
}

/// Surowy log polecenia, bez filtra postępu i bez buforowania do końca procesu.
pub fn wiersze<E: From<Blad>>(
    cmd: &mut Command,
    limit: Duration,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<i32, E> {
    let (mut drzewo, odczyt) =
        Drzewo::start_razem(cmd, false).map_err(|e| Blad::systemu(e, Path::new(cmd.get_program())))?;
    let (tx, rx) = mpsc::sync_channel(64);
    thread::spawn(move || {
        for linia in io::BufReader::new(odczyt).split(b'\n') {
            if tx.send(linia).is_err() {
                break;
            }
        }
    });
    let start = Instant::now();
    loop {
        przerwanie()?;
        let pozostalo = limit.saturating_sub(start.elapsed());
        if pozostalo.is_zero() {
            return Ok(124);
        }
        let takt = pozostalo.min(Duration::from_millis(50));
        match rx.recv_timeout(takt) {
            Ok(w) => {
                let dane = w.map_err(Blad::bez_sciezki)?;
                log(String::from_utf8_lossy(&dane).trim_end_matches('\r'))?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(status) = drzewo.dziecko.try_wait().map_err(Blad::bez_sciezki)? {
                    drzewo.zakonczone = true;
                    return Ok(kod(status));
                }
                thread::sleep(takt);
            }
        }
    }
}

/// Wiersze stdout i stderr z filtrem logu oraz ostatnie 40 wierszy do diagnostyki.
pub fn strumien<E: From<Blad>>(
    cmd: &mut Command,
    konsola: bool,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przemilcz: &mut dyn FnMut(&str) -> Result<bool, E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(i32, Vec<String>), E> {
    strumien_linii(cmd, konsola, log, przemilcz, przerwanie, true)
}

/// Budowa floty przekazuje każdy wiersz postępu, instalacja Hermesa ogranicza powtórki.
pub fn strumien_linii<E: From<Blad>>(
    cmd: &mut Command,
    konsola: bool,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przemilcz: &mut dyn FnMut(&str) -> Result<bool, E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    ogranicz_postep: bool,
) -> Result<(i32, Vec<String>), E> {
    let (mut drzewo, odczyt) = Drzewo::start_razem(cmd, konsola).map_err(|e| blad_startu(cmd, e, None))?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || czytaj_linie(odczyt, tx));
    let mut ogon = VecDeque::new();
    let mut postep: Option<Instant> = None;
    let mut koniec = None;
    loop {
        przerwanie()?;
        let surowa = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(w) => w.map_err(Blad::bez_sciezki)?,
            Err(e) => {
                if let Some(status) = drzewo.dziecko.try_wait().map_err(Blad::bez_sciezki)? {
                    if e == mpsc::RecvTimeoutError::Disconnected {
                        drzewo.zakonczone = true;
                        return Ok((kod(status), ogon.into_iter().collect()));
                    }
                    if koniec.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(500) {
                        return Ok((kod(status), ogon.into_iter().collect()));
                    }
                }
                if e == mpsc::RecvTimeoutError::Disconnected {
                    thread::sleep(Duration::from_millis(10));
                }
                continue;
            }
        };
        let czysta = ANSI.replace_all(&surowa, "");
        let linia = bez_sekretow(czysta.trim_end_matches(system::py_isspace));
        if linia.is_empty() {
            continue;
        }
        if ogon.len() == 40 {
            ogon.pop_front();
        }
        ogon.push_back(linia);
        let linia = ogon.back().unwrap();
        if przemilcz(linia)? {
            continue;
        }
        if ogranicz_postep && POSTEP.is_match(linia) && !linia.contains("100%") {
            if postep.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
                continue;
            }
            postep = Some(Instant::now());
        }
        log(&format!("    {linia}"))?;
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn potok_z_roznymi_koncami_linii() {
        let (tx, rx) = mpsc::channel();
        czytaj_linie(&b"a\r\nb\rc\n\n"[..], tx);
        assert_eq!(
            rx.into_iter().collect::<io::Result<Vec<_>>>().unwrap(),
            ["a", "b", "c", ""]
        );
    }

    #[cfg(unix)]
    #[test]
    fn kolejnosc_zapisow_przy_wspolnym_potoku() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo a; echo b >&2; echo c; exit 3"]);
        let out = wynik_razem::<Blad>(&mut cmd, Duration::from_secs(5), false, &mut || Ok(()))
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(kod(out.status), 3);
        assert_eq!(out.stdout, b"a\nb\nc\n");
        assert!(out.stderr.is_empty());
        let log = &mut |_: &str| Ok(());
        let (kod, ogon) = strumien::<Blad>(&mut cmd, false, log, &mut |_| Ok(false), &mut || Ok(())).unwrap();
        assert_eq!(kod, 3);
        assert_eq!(ogon, ["a", "b", "c"]);
    }

    #[cfg(unix)]
    #[test]
    fn blad_logu_przerywa_pracujace_polecenie() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r"printf '\na\r\n'; echo b >&2; sleep 30"]);
        let mut wpisy = Vec::new();
        let mut log = |s: &str| {
            wpisy.push(s.to_owned());
            if s == "b" {
                return Err(Blad::komunikat(Rodzaj::System, "przerwany zapis"));
            }
            Ok(())
        };
        let blad = wiersze(&mut cmd, Duration::from_secs(5), &mut log, &mut || Ok(())).unwrap_err();
        assert_eq!(blad.to_string(), "przerwany zapis");
        assert_eq!(wpisy, ["", "a", "b"]);
    }

    #[cfg(unix)]
    #[test]
    fn log_bez_ansi_i_hasla_z_pelnym_ogonem() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r"printf '\033[31mczerwony\033[0m \t\nbez \033[?25l koloru\nhttps://ktoś:token@example.com/x\nbez http://a/b@c\nhttp://@x\nDownloading 12%%\n50%%\nx 1234%%\n100%%\nabc%%\n'"]);
        let mut log = Vec::new();
        let (_, ogon) = strumien::<Blad>(
            &mut cmd,
            false,
            &mut |s| {
                log.push(s.trim_start().to_owned());
                Ok(())
            },
            &mut |_| Ok(false),
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(
            ogon,
            [
                "czerwony",
                "bez  koloru",
                "https://***@example.com/x",
                "bez http://a/b@c",
                "http://@x",
                "Downloading 12%",
                "50%",
                "x 1234%",
                "100%",
                "abc%"
            ]
        );
        assert_eq!(log, [&ogon[..6], &ogon[8..]].concat());
    }

    /// Pół sekundy czekania to dawniej ok. 450 pobudek, a przy budzeniu Komputera czeka się do 200 s.
    #[cfg(unix)]
    #[test]
    fn czekanie_na_proces_nie_budzi_co_milisekunde() {
        let mut cmd = Command::new("sleep");
        cmd.arg("0.5");
        let mut pobudki = 0;
        let mut sen = |s: f64| {
            pobudki += 1;
            spij::<Blad>(s)
        };
        let limit = Duration::from_secs(20);
        let out = wynik::<Blad>(&mut cmd, limit, false, None, &mut || Ok(()), &mut sen);
        assert!(out.unwrap().unwrap().unwrap().status.success());
        assert!(pobudki < 100, "{pobudki} pobudek w pół sekundy");
    }

    /// Program z domyślną obsługą Ctrl+C (jak `jarvo install`) uruchamia sam siebie, a w środku polecenie. Czytelnikami
    /// potoku wejścia są tylko one, więc zapis pada dopiero, gdy nie żyje żadne z nich.
    #[cfg(unix)]
    #[test]
    fn ctrl_c_konczy_tez_polecenie() {
        use std::os::unix::process::ExitStatusExt;
        const PLIK: &str = "JARVO_TEST_CTRL_C";
        if let Some(plik) = std::env::var_os(PLIK) {
            // SAFETY: domyślna obsługa; polecenie w tle powłoki dziedziczy ignorowanie Ctrl+C.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "echo $$ > \"$0\"; sleep 60"]).arg(plik);
            let _ = proba(&mut cmd, Duration::from_secs(60));
            return;
        }
        let k = crate::testowe::Katalog::nowy();
        let plik = k.sciezka().join("pid");
        let mut program = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "proces::testy::ctrl_c_konczy_tez_polecenie"])
            .env(PLIK, &plik)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let polecenie = czekaj_az(|| std::fs::read_to_string(&plik).ok()?.trim().parse::<i32>().ok()).unwrap();
        // SAFETY: sygnał do własnego procesu potomnego.
        unsafe { libc::kill(program.id() as i32, libc::SIGINT) };
        let mut wejscie = program.stdin.take().unwrap();
        assert_eq!(program.wait().unwrap().signal(), Some(libc::SIGINT));
        let skonczone = czekaj_az(|| wejscie.write_all(b"x").is_err().then_some(()));
        // SAFETY: sprząta grupę polecenia z tego testu.
        unsafe { libc::killpg(polecenie, libc::SIGKILL) };
        assert!(skonczone.is_some(), "polecenie żyje po Ctrl+C");
    }

    /// Sygnał, który przychodzi w trakcie uruchamiania polecenia (wysyła go samo polecenie tuż przed `exec`), kończy program
    /// i to polecenie.
    #[cfg(unix)]
    #[test]
    fn ctrl_c_w_trakcie_uruchamiania_konczy_tez_polecenie() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        const TA: &str = "proces::testy::ctrl_c_w_trakcie_uruchamiania_konczy_tez_polecenie";
        const PROGRAM: &str = "JARVO_TEST_CTRL_C_START";
        if std::env::var_os(PROGRAM).is_some() {
            // SAFETY: domyślna obsługa w osobnym procesie tego testu.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            // SAFETY: między `fork` i `exec` idą tylko `getppid`, `kill` i `usleep`.
            unsafe {
                cmd.pre_exec(|| {
                    libc::kill(libc::getppid(), libc::SIGINT);
                    libc::usleep(200_000);
                    Ok(())
                });
            }
            let _ = proba(&mut cmd, Duration::from_secs(30));
            return;
        }
        let mut program = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TA])
            .env(PROGRAM, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut wejscie = program.stdin.take().unwrap();
        assert_eq!(program.wait().unwrap().signal(), Some(libc::SIGINT));
        let skonczone = czekaj_az(|| wejscie.write_all(b"x").is_err().then_some(()));
        assert!(skonczone.is_some(), "polecenie żyje po Ctrl+C z chwili uruchamiania");
    }

    /// Trzy poziomy, jak `jarvo update`: program nad instalatorem, instalator i jego polecenie, każde we własnej grupie.
    /// Czytelnikami potoku wejścia są tylko dwa ostatnie, więc zapis pada dopiero, gdy nie żyje żadne z nich.
    #[cfg(unix)]
    #[test]
    fn zatrzymanie_programu_konczy_tez_jego_polecenia() {
        const PLIK: &str = "JARVO_TEST_TRZY_POZIOMY";
        const JAK: &str = "JARVO_TEST_TRZY_POZIOMY_JAK";
        const TA: &str = "proces::testy::zatrzymanie_programu_konczy_tez_jego_polecenia";
        let nizej = |plik: &std::ffi::OsStr, jak: &str| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", TA]).env(PLIK, plik).env(JAK, jak);
            cmd
        };
        if let Some(plik) = std::env::var_os(PLIK) {
            let jak = std::env::var(JAK).unwrap();
            for sygnal in [libc::SIGINT, libc::SIGTERM] {
                // SAFETY: domyślna obsługa w osobnym procesie tego testu.
                unsafe { libc::signal(sygnal, libc::SIG_DFL) };
            }
            let limit = Duration::from_secs(60);
            if let Some(jak) = jak.strip_prefix("gora ") {
                // program z domyślną obsługą Ctrl+C, a pod nim instalator
                let _ = proba(&mut nizej(&plik, jak), limit);
                return;
            }
            let uparte = if jak.contains("uparte") { "trap '' TERM; " } else { "" };
            let mut cmd = Command::new("sh");
            cmd.arg("-c")
                .arg(format!("{uparte}echo $$ > \"$0\"; while :; do sleep 1; done"))
                .arg(plik);
            if jak.contains("sprzata") {
                let _handlery = sygnaly::Handlery::zainstaluj();
                let _ = wynik::<io::Error>(&mut cmd, limit, false, None, &mut sygnaly::sprawdz, &mut spij);
            } else {
                let _ = proba(&mut cmd, limit);
            }
            return;
        }
        for jak in [
            "domyslna",
            "domyslna uparte",
            "sprzata",
            "sprzata uparte",
            "gora domyslna",
            "gora domyslna uparte",
            "gora sprzata uparte",
        ] {
            let k = crate::testowe::Katalog::nowy();
            let plik = k.sciezka().join("pid");
            let pid = || std::fs::read_to_string(&plik).ok()?.trim().parse::<i32>().ok();
            let (czyta, mut wejscie) = io::pipe().unwrap();
            let mut cmd = nizej(plik.as_os_str(), jak);
            cmd.stdin(czyta);
            let mut prosba = Instant::now();
            if jak.starts_with("gora") {
                let mut program = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
                czekaj_az(pid).unwrap();
                prosba = Instant::now();
                // SAFETY: sygnał do własnego procesu potomnego.
                unsafe { libc::kill(program.id() as i32, libc::SIGINT) };
                program.wait().unwrap();
            } else {
                let mut przerwanie = || {
                    if pid().is_some() {
                        prosba = Instant::now();
                        Err(io::Error::other("Ctrl+C"))
                    } else {
                        Ok(())
                    }
                };
                let limit = Duration::from_secs(20);
                wynik(&mut cmd, limit, false, None, &mut przerwanie, &mut spij).unwrap_err();
            }
            let zatrzymanie = prosba.elapsed();
            drop(cmd);
            let start = Instant::now();
            let skonczone = czekaj_az(|| wejscie.write_all(b"x").is_err().then_some(()));
            // SAFETY: sprząta grupę polecenia z tego testu.
            unsafe { libc::killpg(pid().unwrap(), libc::SIGKILL) };
            assert!(skonczone.is_some(), "{jak}: polecenie instalatora żyje");
            // instalator ma 0,5 s na uparte polecenie, a po 2 s sam dostaje SIGKILL i je zostawia; próg tuż pod 2 s, bo na
            // obciążonej maszynie 1,5 s padło raz na osiem biegów (26.12), a przeżycie polecenia łapie asercja wyżej
            assert!(
                zatrzymanie < Duration::from_millis(1900),
                "{jak}: zatrzymanie trwało {zatrzymanie:?}"
            );
            assert!(start.elapsed() < Duration::from_secs(5), "{jak}: {:?}", start.elapsed());
        }
    }

    /// Polecenie, które nie słucha SIGTERM, i tak ginie, a posłuszne nie opóźnia programu.
    #[cfg(unix)]
    #[test]
    fn zatrzymanie_nie_czeka_dluzej_niz_trzeba() {
        for (skrypt, od, najdalej) in [
            ("sleep 60", 0, 400),
            ("trap '' TERM; echo a; while :; do sleep 1; done", 1900, 4000),
        ] {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", skrypt]);
            let start = Instant::now();
            assert!(proba(&mut cmd, Duration::from_millis(500)).unwrap().is_none());
            let po_limicie = start.elapsed().as_millis() - 500;
            assert!((od..najdalej).contains(&po_limicie), "{skrypt}: {po_limicie} ms");
        }
    }

    #[cfg(unix)]
    fn czekaj_az<T>(mut gotowe: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        loop {
            let w = gotowe();
            if w.is_some() || start.elapsed() > Duration::from_secs(10) {
                return w;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}
