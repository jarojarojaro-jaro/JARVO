//! Chrome DevTools Protocol przez potok, bez zależności (Komputer Jarva natywnie, docs/NATYWNIE.md J02).
//!
//! Przeglądarka nie słucha na żadnym porcie: rozmowę CDP ma tylko proces, który ją uruchomił (usługa Komputera), więc
//! inny program właściciela ani agent z terminalem nie podłączy się do niej po TCP. Wiadomości to JSON zakończony
//! bajtem NUL (format `--remote-debugging-pipe`).
//!
//! POSIX: `posix_spawn` z dup2 na deskryptory 3 (polecenia) i 4 (odpowiedzi), przeglądarka we własnej grupie procesów.
//! Windows: dwa anonimowe potoki, uchwyty dziedziczy tylko przeglądarka (lista `handle_list`), a dostaje je
//! w `--remote-debugging-io-pipes=<odczyt>,<zapis>`.
//!
//! Wątek czytający rozdziela odpowiedzi (po `id`) i zdarzenia; zdarzenia idą do słuchaczy z osobnego wątku, więc
//! słuchacz może sam wysłać polecenie i czekać na odpowiedź. Chrome nie odpowiada na polecenia sesji, która się
//! odłączyła, więc `Target.detachedFromTarget` kończy od razu polecenia tej sesji (`KoniecCelu`).

use std::collections::{HashMap, VecDeque};
#[cfg(unix)]
use std::ffi::CString;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

pub const WINDOWS: bool = cfg!(windows);
pub const MAKS_WIADOMOSC: usize = 64 << 20;
pub const CZAS_POLECENIA: f64 = 30.0;

/// Uchwyt deskryptora (POSIX) albo uchwytu Windows, zawsze w jednym typie dla wspólnego stanu.
type Uchwyt = isize;
const UCHWYT_ZAMKNIETY: Uchwyt = -1;

/// Wywołanie po zamknięciu potoku (w wiązaniu ustawia `threading.Event`).
pub type Zamkniecie = Arc<dyn Fn() + Send + Sync>;

/// Błąd polecenia CDP: odrzucone polecenie, zamknięty potok, odłączony cel albo przerwane czekanie.
#[derive(Debug)]
pub enum BladCdp {
    Blad {
        metoda: String,
        tekst: String,
        kod: Option<Value>,
    },
    KoniecPrzegladarki {
        metoda: String,
        tekst: String,
    },
    KoniecCelu {
        metoda: String,
        tekst: String,
    },
    Przerwane(io::Error),
    System(io::Error),
    ZlyStatus(i32),
}

/// Błąd procesu przeglądarki (czekanie, sygnał, odczyt kodu wyjścia).
#[derive(Debug)]
pub enum BladProcesu {
    Timeout,
    System(io::Error),
    Przerwane(io::Error),
    ZlyStatus(i32),
}

/// Słuchacz zdarzeń CDP; wywoływany z wątku rozsyłającego, po jednym zdarzeniu naraz.
pub trait Sluchacz: Send + Sync {
    fn zdarzenie(&self, metoda: &str, params: &Value, sesja: Option<&Value>);
}

/// Stan wpisu oczekującego na odpowiedź.
#[derive(Debug, Clone)]
pub enum StanWpisu {
    Czeka,
    Wiadomosc(Value),
    Odlaczona,
    Zamknieta,
}

struct Wpis {
    sesja: Option<Value>,
    stan: Mutex<StanWpisu>,
    cv: Condvar,
}

impl Wpis {
    fn nowy(sesja: Option<Value>) -> Self {
        Wpis {
            sesja,
            stan: Mutex::new(StanWpisu::Czeka),
            cv: Condvar::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct Zdarzenie {
    metoda: String,
    params: Value,
    sesja: Option<Value>,
}

struct Stan {
    koniec: Mutex<bool>,
    czeka: Mutex<HashMap<u64, Arc<Wpis>>>,
    lock_pisz: Mutex<()>,
    sluchacze: Mutex<Vec<Arc<dyn Sluchacz>>>,
    zdarzenia: Mutex<VecDeque<Option<Zdarzenie>>>,
    zdarzenia_cv: Condvar,
    fds: Mutex<(Uchwyt, Uchwyt)>,
    proces: Mutex<Option<Arc<Proces>>>,
    next_id: AtomicU64,
    on_close: Option<Zamkniecie>,
}

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn zablokuj_przerywalnie<'a, T>(
    m: &'a Mutex<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<MutexGuard<'a, T>, io::Error> {
    loop {
        match m.try_lock() {
            Ok(g) => return Ok(g),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => {
                przerwanie()?;
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Termin czekania jak `time.monotonic() + timeout`: `None` znaczy bez terminu, `NaN` i `inf` też nie mają terminu
/// (w Pythonie porównanie z `NaN` jest fałszywe), a czas ujemny i zero są już po terminie.
fn termin(timeout: Option<f64>) -> Option<Instant> {
    match timeout {
        None => None,
        Some(t) if t.is_nan() || t == f64::INFINITY => None,
        Some(t) if t == f64::NEG_INFINITY || t <= 0.0 => Some(Instant::now()),
        Some(t) => Instant::now().checked_add(Duration::from_secs_f64(t)),
    }
}

/// Jedno czekanie do terminu: najpierw sygnał Pythona, potem sen najwyżej 10 ms (albo krócej, gdy termin bliżej).
fn czekaj_do(deadline: Option<Instant>, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), io::Error> {
    przerwanie()?;
    let mut krok = Duration::from_millis(10);
    if let Some(d) = deadline {
        let teraz = Instant::now();
        if teraz >= d {
            return Ok(());
        }
        let zostalo = d - teraz;
        if zostalo < krok {
            krok = zostalo;
        }
    }
    thread::sleep(krok);
    Ok(())
}

/// `json.dumps(..., ensure_ascii=False)` dla wartości JSON (domyślne separatory Pythona `, ` i `: `).
fn json_dumps_py(v: &Value) -> String {
    let mut wynik = String::new();
    dumps_wartosc(v, &mut wynik);
    wynik
}

fn dumps_wartosc(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => out.push_str(&crate::manifest::tekst_pythona(v)),
        Value::String(s) => out.push_str(&napis_json(s)),
        Value::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_wartosc(x, out);
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            out.push('{');
            for (i, (k, x)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&napis_json(k));
                out.push_str(": ");
                dumps_wartosc(x, out);
            }
            out.push('}');
        }
    }
}

fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

/// `e.strerror or e` dla błędu zapisu potoku.
fn opis_oserror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => crate::system::opis_bledu(kod),
        None => e.to_string(),
    }
}

/// `str(x)` dla wartości z odpowiedzi CDP.
fn tekst_pythona(v: &Value) -> String {
    crate::manifest::tekst_pythona(v)
}

fn prawdziwa(v: &Value) -> bool {
    crate::manifest::prawdziwa(v)
}

fn wynik_z_wiadomosci(msg: &Value, metoda: &str) -> Result<Value, BladCdp> {
    let Value::Object(mapa) = msg else {
        return Err(BladCdp::Blad {
            metoda: metoda.to_owned(),
            tekst: "błąd".to_owned(),
            kod: None,
        });
    };
    if let Some(blad) = mapa.get("error") {
        let puste = Map::new();
        let slownik = match blad {
            Value::Object(m) => m,
            _ => &puste,
        };
        let tekst = match slownik.get("message") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "błąd".to_owned(),
        };
        let kod = slownik.get("code").cloned();
        return Err(BladCdp::Blad {
            metoda: metoda.to_owned(),
            tekst,
            kod,
        });
    }
    let wynik = mapa.get("result").cloned().unwrap_or(Value::Null);
    if prawdziwa(&wynik) {
        Ok(wynik)
    } else {
        Ok(Value::Object(Map::new()))
    }
}

/// Proces przeglądarki uruchomiony przez `posix_spawn` (POSIX).
#[cfg(unix)]
#[derive(Debug)]
pub struct Proces {
    pid: i32,
    stan: Mutex<Option<i32>>,
}

#[cfg(unix)]
impl Proces {
    fn nowy(pid: i32) -> Self {
        Proces {
            pid,
            stan: Mutex::new(None),
        }
    }

    pub fn z_pid(pid: i32) -> Self {
        Self::nowy(pid)
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn returncode(&self) -> Option<i32> {
        *zablokuj(&self.stan)
    }

    fn status_na_kod(status: libc::c_int) -> Result<i32, BladProcesu> {
        if libc::WIFEXITED(status) {
            Ok(libc::WEXITSTATUS(status))
        } else if libc::WIFSIGNALED(status) {
            Ok(-libc::WTERMSIG(status))
        } else {
            Err(BladProcesu::ZlyStatus(status))
        }
    }

    pub fn poll(&self) -> Result<Option<i32>, BladProcesu> {
        let mut stan = zablokuj(&self.stan);
        if let Some(rc) = *stan {
            return Ok(Some(rc));
        }
        let mut status: libc::c_int = 0;
        // SAFETY: `status` to prawidłowy wskaźnik na zmienną, pid należy do tego procesu.
        let pid = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
        if pid < 0 {
            let blad = io::Error::last_os_error();
            if blad.raw_os_error() == Some(libc::ECHILD) {
                *stan = Some(-1);
                return Ok(Some(-1));
            }
            return Err(BladProcesu::System(blad));
        }
        if pid == 0 {
            return Ok(None);
        }
        let kod = Self::status_na_kod(status)?;
        *stan = Some(kod);
        Ok(Some(kod))
    }

    pub fn wait(
        &self,
        timeout: Option<f64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<i32, BladProcesu> {
        let deadline = termin(timeout);
        loop {
            if let Some(kod) = self.poll()? {
                return Ok(kod);
            }
            if let Some(d) = deadline {
                if Instant::now() >= d {
                    return Err(BladProcesu::Timeout);
                }
            }
            czekaj_do(deadline, przerwanie).map_err(BladProcesu::Przerwane)?;
        }
    }

    pub fn sygnal(&self, sygnal: i32) -> Result<(), BladProcesu> {
        if self.poll()?.is_some() {
            return Ok(());
        }
        // SAFETY: pid to grupa procesów utworzona przy starcie; błąd ignorujemy jak w Pythonie.
        let wynik = unsafe { libc::killpg(self.pid, sygnal) };
        if wynik != 0 {
            // SAFETY: awaryjne wysłanie sygnału samemu procesowi; błąd ignorujemy.
            let _ = unsafe { libc::kill(self.pid, sygnal) };
        }
        Ok(())
    }

    pub fn terminate(&self) -> Result<(), BladProcesu> {
        self.sygnal(libc::SIGTERM)
    }

    pub fn kill(&self) -> Result<(), BladProcesu> {
        self.sygnal(libc::SIGKILL)
    }

    pub fn dobij_grupe(&self) -> Result<(), BladProcesu> {
        // SAFETY: pid to grupa procesów utworzona przy starcie; pusta grupa daje błąd, który ignorujemy.
        let _ = unsafe { libc::killpg(self.pid, libc::SIGKILL) };
        Ok(())
    }

    pub fn jest_posix(&self) -> bool {
        true
    }
}

/// Proces przeglądarki uruchomiony przez `CreateProcessW` (Windows).
#[cfg(windows)]
#[derive(Debug)]
pub struct Proces {
    uchwyt: windows_sys::Win32::Foundation::HANDLE,
    pid: i32,
    stan: Mutex<Option<i32>>,
}

#[cfg(windows)]
// SAFETY: uchwyt procesu jest własnością obiektu i może być używany z różnych wątków (API Win32 jest bezpieczne
// dla uchwytów); dostęp do pola `stan` chroni Mutex.
unsafe impl Send for Proces {}
#[cfg(windows)]
// SAFETY: jak wyżej, wszystkie metody synchronizują dostęp do stanu.
unsafe impl Sync for Proces {}

#[cfg(windows)]
impl Drop for Proces {
    fn drop(&mut self) {
        let nieprawidlowy =
            self.uchwyt.is_null() || self.uchwyt == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        if !nieprawidlowy {
            // SAFETY: uchwyt procesu należy do tego obiektu i zamykamy go raz.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.uchwyt);
            }
        }
    }
}

#[cfg(windows)]
impl Proces {
    fn nowy(uchwyt: windows_sys::Win32::Foundation::HANDLE, pid: i32) -> Self {
        Proces {
            uchwyt,
            pid,
            stan: Mutex::new(None),
        }
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn returncode(&self) -> Option<i32> {
        *zablokuj(&self.stan)
    }

    pub fn poll(&self) -> Result<Option<i32>, BladProcesu> {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

        let mut stan = zablokuj(&self.stan);
        if let Some(rc) = *stan {
            return Ok(Some(rc));
        }
        if self.uchwyt.is_null() || self.uchwyt == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(BladProcesu::System(io::Error::new(
                io::ErrorKind::InvalidInput,
                "brak uchwytu procesu",
            )));
        }
        // SAFETY: uchwyt procesu jest ważny przez cały czas życia obiektu.
        let wynik = unsafe { WaitForSingleObject(self.uchwyt, 0) };
        if wynik == WAIT_TIMEOUT {
            return Ok(None);
        }
        if wynik == WAIT_OBJECT_0 {
            let mut kod: u32 = 0;
            // SAFETY: `kod` to prawidłowy wskaźnik na u32.
            if unsafe { GetExitCodeProcess(self.uchwyt, &mut kod) } == 0 {
                return Err(BladProcesu::System(io::Error::last_os_error()));
            }
            let rc = kod as i32;
            *stan = Some(rc);
            return Ok(Some(rc));
        }
        Err(BladProcesu::System(io::Error::last_os_error()))
    }

    pub fn wait(
        &self,
        timeout: Option<f64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<i32, BladProcesu> {
        let deadline = termin(timeout);
        loop {
            if let Some(kod) = self.poll()? {
                return Ok(kod);
            }
            if let Some(d) = deadline {
                if Instant::now() >= d {
                    return Err(BladProcesu::Timeout);
                }
            }
            czekaj_do(deadline, przerwanie).map_err(BladProcesu::Przerwane)?;
        }
    }

    pub fn sygnal(&self, _sygnal: i32) -> Result<(), BladProcesu> {
        self.kill()
    }

    pub fn terminate(&self) -> Result<(), BladProcesu> {
        self.kill()
    }

    pub fn kill(&self) -> Result<(), BladProcesu> {
        use windows_sys::Win32::System::Threading::TerminateProcess;

        if self.poll()?.is_some() {
            return Ok(());
        }
        if self.uchwyt.is_null() || self.uchwyt == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(BladProcesu::System(io::Error::new(
                io::ErrorKind::InvalidInput,
                "brak uchwytu procesu",
            )));
        }
        // SAFETY: uchwyt procesu jest ważny; kod wyjścia 1 jak w Popen.kill.
        if unsafe { TerminateProcess(self.uchwyt, 1) } == 0 {
            return Err(BladProcesu::System(io::Error::last_os_error()));
        }
        Ok(())
    }

    pub fn dobij_grupe(&self) -> Result<(), BladProcesu> {
        Ok(())
    }

    pub fn jest_posix(&self) -> bool {
        false
    }
}

/// Kopia deskryptora o numerze >= 10 (z CLOEXEC), żeby dup2 na 3 i 4 zawsze tworzył nowy deskryptor.
#[cfg(unix)]
pub fn wyzej(fd: i32) -> Result<i32, io::Error> {
    // SAFETY: fcntl na ważnym deskryptorze; F_DUPFD_CLOEXEC tworzy nowy deskryptor.
    let nowy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
    if nowy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: zamykamy stary deskryptor po utworzeniu kopii.
    unsafe {
        libc::close(fd);
    }
    Ok(nowy)
}

/// CLOEXEC na każdym deskryptorze >= 3 tego procesu (PEP 446 zostawia własne, ale odziedziczone od rodzica mogą
/// nie mieć CLOEXEC).
pub fn bez_dziedziczenia() {
    #[cfg(unix)]
    {
        for katalog in ["/proc/self/fd", "/dev/fd"] {
            let Ok(wpisy) = std::fs::read_dir(katalog) else {
                continue;
            };
            let mut fds = Vec::new();
            for wpis in wpisy.flatten() {
                if let Ok(nazwa) = wpis.file_name().into_string() {
                    if let Ok(fd) = nazwa.parse::<i32>() {
                        fds.push(fd);
                    }
                }
            }
            for fd in fds {
                if fd > 2 {
                    // SAFETY: fcntl na deskryptorze z listy; zamknięty deskryptor daje błąd, który pomijamy.
                    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFD) };
                    if flagi >= 0 && (flagi & libc::FD_CLOEXEC) == 0 {
                        // SAFETY: ustawiamy FD_CLOEXEC na istniejącym deskryptorze.
                        unsafe {
                            libc::fcntl(fd, libc::F_SETFD, flagi | libc::FD_CLOEXEC);
                        }
                    }
                }
            }
            return;
        }
    }
}

#[cfg(unix)]
struct Fd(i32);

#[cfg(unix)]
impl Fd {
    fn nowy(fd: i32) -> Self {
        Fd(fd)
    }

    fn oddaj(mut self) -> i32 {
        let fd = self.0;
        self.0 = -1;
        fd
    }
}

#[cfg(unix)]
impl Drop for Fd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            // SAFETY: deskryptor należy do tego obiektu i zamykamy go raz.
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

#[cfg(unix)]
fn rura() -> Result<(Fd, Fd), io::Error> {
    let mut fds = [0i32; 2];
    // SAFETY: `fds` to prawidłowy wskaźnik na dwa deskryptory.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for &fd in &fds {
        // SAFETY: fcntl na świeżo utworzonym deskryptorze.
        let flagi = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flagi < 0 {
            let blad = io::Error::last_os_error();
            // SAFETY: sprzątanie po błędzie.
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            return Err(blad);
        }
        // SAFETY: ustawiamy FD_CLOEXEC na świeżym deskryptorze.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, flagi | libc::FD_CLOEXEC) } < 0 {
            let blad = io::Error::last_os_error();
            // SAFETY: sprzątanie po błędzie.
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            return Err(blad);
        }
    }
    Ok((Fd::nowy(fds[0]), Fd::nowy(fds[1])))
}

#[cfg(unix)]
fn wyzej_fd(fd: Fd) -> Result<Fd, io::Error> {
    // SAFETY: fcntl na ważnym deskryptorze; F_DUPFD_CLOEXEC tworzy nowy deskryptor.
    let nowy = unsafe { libc::fcntl(fd.0, libc::F_DUPFD_CLOEXEC, 10) };
    if nowy < 0 {
        return Err(io::Error::last_os_error());
    }
    drop(fd);
    Ok(Fd::nowy(nowy))
}

#[cfg(unix)]
struct AkcjePosix(libc::posix_spawn_file_actions_t);

#[cfg(unix)]
impl AkcjePosix {
    fn nowe() -> Result<Self, io::Error> {
        // SAFETY: zerowana struktura jest dopiero inicjalizowana przez posix_spawn_file_actions_init.
        let mut akcje = unsafe { std::mem::zeroed::<libc::posix_spawn_file_actions_t>() };
        // SAFETY: wskaźnik na prawidłową strukturę.
        let r = unsafe { libc::posix_spawn_file_actions_init(&mut akcje) };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        Ok(AkcjePosix(akcje))
    }

    fn dodaj_open(&mut self, fd: i32, sciezka: &CString, flagi: i32, tryb: u32) -> Result<(), io::Error> {
        // SAFETY: struktura jest zainicjalizowana, `sciezka` jest napisem zakończonym zerem.
        let r = unsafe {
            libc::posix_spawn_file_actions_addopen(&mut self.0, fd, sciezka.as_ptr(), flagi, tryb as libc::mode_t)
        };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        Ok(())
    }

    fn dodaj_dup2(&mut self, fd: i32, nowy: i32) -> Result<(), io::Error> {
        // SAFETY: struktura jest zainicjalizowana.
        let r = unsafe { libc::posix_spawn_file_actions_adddup2(&mut self.0, fd, nowy) };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for AkcjePosix {
    fn drop(&mut self) {
        // SAFETY: struktura została zainicjalizowana w `nowe`.
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.0);
        }
    }
}

#[cfg(unix)]
struct AtrybutyPosix(libc::posix_spawnattr_t);

#[cfg(unix)]
impl AtrybutyPosix {
    fn nowe() -> Result<Self, io::Error> {
        // SAFETY: zerowana struktura jest dopiero inicjalizowana przez posix_spawnattr_init.
        let mut attr = unsafe { std::mem::zeroed::<libc::posix_spawnattr_t>() };
        // SAFETY: wskaźnik na prawidłową strukturę.
        let r = unsafe { libc::posix_spawnattr_init(&mut attr) };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        Ok(AtrybutyPosix(attr))
    }

    fn ustaw_grupe(&mut self) -> Result<(), io::Error> {
        // SAFETY: struktura jest zainicjalizowana.
        let r = unsafe { libc::posix_spawnattr_setflags(&mut self.0, libc::POSIX_SPAWN_SETPGROUP as libc::c_short) };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        // SAFETY: struktura jest zainicjalizowana; pgroup 0 znaczy grupa dziecka.
        let r = unsafe { libc::posix_spawnattr_setpgroup(&mut self.0, 0) };
        if r != 0 {
            return Err(io::Error::from_raw_os_error(r));
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for AtrybutyPosix {
    fn drop(&mut self) {
        // SAFETY: struktura została zainicjalizowana w `nowe`.
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.0);
        }
    }
}

#[cfg(unix)]
fn cstring_z_napisu(s: &str) -> Result<CString, io::Error> {
    CString::new(s.as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "embedded null byte"))
}

#[cfg(unix)]
fn cstring_ze_sciezki(p: &Path) -> Result<CString, io::Error> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(p.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "embedded null byte"))
}

#[cfg(unix)]
fn ustaw_nieblokujacy(fd: i32) {
    // SAFETY: fcntl na ważnym deskryptorze potoku; błąd ignorujemy, bo czytanie i pisanie i tak mają pętle.
    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flagi >= 0 {
        // SAFETY: ustawiamy O_NONBLOCK na deskryptorze potoku.
        unsafe {
            libc::fcntl(fd, libc::F_SETFL, flagi | libc::O_NONBLOCK);
        }
    }
}

/// Przeglądarka z poleceniami na fd 3 i odpowiedziami na fd 4 (POSIX).
#[cfg(unix)]
pub fn uruchom_posix(
    program: &str,
    argv: &[String],
    env: &[(String, String)],
    log: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Arc<Proces>, Uchwyt, Uchwyt), io::Error> {
    przerwanie()?;
    bez_dziedziczenia();
    przerwanie()?;
    let (r_pol, w_pol) = rura()?;
    let (r_odp, w_odp) = rura()?;
    let r_pol = wyzej_fd(r_pol)?;
    let w_odp = wyzej_fd(w_odp)?;

    let program_c = cstring_z_napisu(program)?;
    let argv_c: Vec<CString> = argv.iter().map(|a| cstring_z_napisu(a)).collect::<Result<_, _>>()?;
    let env_c: Vec<CString> = env
        .iter()
        .map(|(k, v)| cstring_z_napisu(&format!("{k}={v}")))
        .collect::<Result<_, _>>()?;
    let devnull = cstring_z_napisu("/dev/null")?;

    let log_fd = match log {
        Some(sciezka) => {
            let c = cstring_ze_sciezki(sciezka)?;
            // SAFETY: napis zakończony zerem; O_WRONLY|O_CREAT|O_APPEND jak os.open w Pythonie.
            let fd = unsafe {
                libc::open(
                    c.as_ptr(),
                    libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                    0o600 as libc::mode_t,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Some(wyzej_fd(Fd::nowy(fd))?)
        }
        None => None,
    };

    let mut akcje = AkcjePosix::nowe()?;
    akcje.dodaj_open(0, &devnull, libc::O_RDONLY, 0)?;
    akcje.dodaj_dup2(r_pol.0, 3)?;
    akcje.dodaj_dup2(w_odp.0, 4)?;
    if let Some(fd) = &log_fd {
        akcje.dodaj_dup2(fd.0, 1)?;
        akcje.dodaj_dup2(fd.0, 2)?;
    } else {
        akcje.dodaj_open(1, &devnull, libc::O_WRONLY, 0)?;
        akcje.dodaj_open(2, &devnull, libc::O_WRONLY, 0)?;
    }
    let mut atrybuty = AtrybutyPosix::nowe()?;
    atrybuty.ustaw_grupe()?;

    let mut argv_ptrs: Vec<*mut libc::c_char> = argv_c.iter().map(|a| a.as_ptr() as *mut libc::c_char).collect();
    argv_ptrs.push(std::ptr::null_mut());
    let mut env_ptrs: Vec<*mut libc::c_char> = env_c.iter().map(|a| a.as_ptr() as *mut libc::c_char).collect();
    env_ptrs.push(std::ptr::null_mut());

    let mut pid: libc::pid_t = 0;
    // SAFETY: wskaźniki na napisy, listy i struktury są ważne przez czas wywołania.
    let r = unsafe {
        libc::posix_spawn(
            &mut pid,
            program_c.as_ptr(),
            &akcje.0,
            &atrybuty.0,
            argv_ptrs.as_ptr(),
            env_ptrs.as_ptr(),
        )
    };
    if r != 0 {
        return Err(io::Error::from_raw_os_error(r));
    }
    drop(r_pol);
    drop(w_odp);
    drop(log_fd);

    let r_odp = r_odp.oddaj();
    let w_pol = w_pol.oddaj();
    ustaw_nieblokujacy(r_odp);
    ustaw_nieblokujacy(w_pol);
    Ok((Arc::new(Proces::nowy(pid)), r_odp as Uchwyt, w_pol as Uchwyt))
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreatePipe(
        h_read_pipe: *mut windows_sys::Win32::Foundation::HANDLE,
        h_write_pipe: *mut windows_sys::Win32::Foundation::HANDLE,
        lp_pipe_attributes: *const core::ffi::c_void,
        n_size: u32,
    ) -> windows_sys::core::BOOL;
}

#[cfg(windows)]
struct UchwytWin(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl UchwytWin {
    fn nowy(h: windows_sys::Win32::Foundation::HANDLE) -> Self {
        UchwytWin(h)
    }

    fn oddaj(mut self) -> windows_sys::Win32::Foundation::HANDLE {
        let h = self.0;
        self.0 = std::ptr::null_mut();
        h
    }
}

#[cfg(windows)]
impl Drop for UchwytWin {
    fn drop(&mut self) {
        let nieprawidlowy = self.0.is_null() || self.0 == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        if !nieprawidlowy {
            // SAFETY: uchwyt należy do tego obiektu i zamykamy go raz.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn list2cmdline(argumenty: &[String]) -> String {
    let mut wynik = String::new();
    let mut pierwszy = true;
    for arg in argumenty {
        let mut backslashe: Vec<char> = Vec::new();
        if !pierwszy {
            wynik.push(' ');
        }
        pierwszy = false;
        let cytuj = arg.contains(' ') || arg.contains('\t') || arg.is_empty();
        if cytuj {
            wynik.push('"');
        }
        for z in arg.chars() {
            if z == '\\' {
                backslashe.push(z);
            } else if z == '"' {
                for _ in 0..backslashe.len() * 2 {
                    wynik.push('\\');
                }
                backslashe.clear();
                wynik.push_str("\\\"");
            } else {
                for b in backslashe.drain(..) {
                    wynik.push(b);
                }
                wynik.push(z);
            }
        }
        for b in backslashe.iter() {
            wynik.push(*b);
        }
        if cytuj {
            for b in backslashe.iter() {
                wynik.push(*b);
            }
            wynik.push('"');
        }
    }
    wynik
}

#[cfg(windows)]
fn szeroki(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn ustaw_dziedziczny(h: windows_sys::Win32::Foundation::HANDLE) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    // SAFETY: uchwyt jest ważny; ustawiamy flagę dziedziczenia.
    if unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
struct ListaAtrybutow {
    _bufor: Vec<u8>,
    lista: windows_sys::Win32::System::Threading::LPPROC_THREAD_ATTRIBUTE_LIST,
}

#[cfg(windows)]
impl Drop for ListaAtrybutow {
    fn drop(&mut self) {
        // SAFETY: lista została zainicjalizowana przez InitializeProcThreadAttributeList.
        unsafe {
            windows_sys::Win32::System::Threading::DeleteProcThreadAttributeList(self.lista);
        }
    }
}

#[cfg(windows)]
pub fn uruchom_windows(
    program: &str,
    argv: &[String],
    env: &[(String, String)],
    log: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Arc<Proces>, Uchwyt, Uchwyt), io::Error> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::io::AsRawHandle;
    use std::ptr;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
        STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
    };

    przerwanie()?;
    let mut r_pol: HANDLE = ptr::null_mut();
    let mut w_pol: HANDLE = ptr::null_mut();
    // SAFETY: CreatePipe wypełnia dwa wskaźniki uchwytami; atrybuty zabezpieczeń i rozmiar domyślne.
    if unsafe { CreatePipe(&mut r_pol, &mut w_pol, ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let r_pol = UchwytWin::nowy(r_pol);
    let w_pol = UchwytWin::nowy(w_pol);
    let mut r_odp: HANDLE = ptr::null_mut();
    let mut w_odp: HANDLE = ptr::null_mut();
    // SAFETY: CreatePipe wypełnia dwa wskaźniki uchwytami; atrybuty zabezpieczeń i rozmiar domyślne.
    if unsafe { CreatePipe(&mut r_odp, &mut w_odp, ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let r_odp = UchwytWin::nowy(r_odp);
    let w_odp = UchwytWin::nowy(w_odp);

    ustaw_dziedziczny(r_pol.0)?;
    ustaw_dziedziczny(w_odp.0)?;

    let mut argv2: Vec<String> = Vec::with_capacity(argv.len() + 1);
    if let Some(pierwszy) = argv.first() {
        argv2.push(pierwszy.clone());
    } else {
        argv2.push(program.to_owned());
    }
    argv2.push(format!(
        "--remote-debugging-io-pipes={},{}",
        r_pol.0 as usize, w_odp.0 as usize
    ));
    if argv.len() > 1 {
        argv2.extend_from_slice(&argv[1..]);
    }

    let command_line_tekst = list2cmdline(&argv2);
    let mut command_line = szeroki(std::ffi::OsStr::new(&command_line_tekst));
    let application_name = szeroki(std::ffi::OsStr::new(program));

    let stdin_plik = std::fs::File::open("NUL")?;
    let stdout_plik = match log {
        Some(sciezka) => std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .append(true)
            .open(sciezka)?,
        None => std::fs::OpenOptions::new().write(true).open("NUL")?,
    };
    let stdin_handle = stdin_plik.as_raw_handle() as HANDLE;
    let stdout_handle = stdout_plik.as_raw_handle() as HANDLE;
    ustaw_dziedziczny(stdin_handle)?;
    ustaw_dziedziczny(stdout_handle)?;

    let uchwyty = vec![r_pol.0, w_odp.0, stdin_handle, stdout_handle];
    let mut unikalne: Vec<HANDLE> = Vec::new();
    for h in uchwyty {
        if !unikalne.contains(&h) {
            unikalne.push(h);
        }
    }

    let mut rozmiar: usize = 0;
    // SAFETY: pierwsze wywołanie pyta o rozmiar listy atrybutów.
    unsafe {
        InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut rozmiar);
    }
    if rozmiar == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut bufor = vec![0u8; rozmiar];
    let lista = bufor.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
    // SAFETY: bufor ma rozmiar podany przez pierwsze wywołanie.
    if unsafe { InitializeProcThreadAttributeList(lista, 1, 0, &mut rozmiar) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let atrybuty = ListaAtrybutow { _bufor: bufor, lista };
    // SAFETY: wskaźnik na tablicę uchwytów jest ważny przez czas wywołania.
    let ok = unsafe {
        UpdateProcThreadAttribute(
            atrybuty.lista,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            unikalne.as_ptr() as *const c_void,
            unikalne.len() * size_of::<HANDLE>(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }

    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = stdin_handle;
    si.StartupInfo.hStdOutput = stdout_handle;
    si.StartupInfo.hStdError = stdout_handle;
    si.lpAttributeList = atrybuty.lista;

    let mut srodowisko: Vec<(String, String)> = env.to_vec();
    srodowisko.sort_by_key(|(k, _)| k.to_uppercase());
    let mut blok_env: Vec<u16> = Vec::new();
    for (k, v) in &srodowisko {
        blok_env.extend(std::ffi::OsStr::new(k).encode_wide());
        blok_env.push(u16::from(b'='));
        blok_env.extend(std::ffi::OsStr::new(v).encode_wide());
        blok_env.push(0);
    }
    if blok_env.is_empty() {
        blok_env.push(0);
    }
    blok_env.push(0);

    let mut info = PROCESS_INFORMATION::default();
    let flagi = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | EXTENDED_STARTUPINFO_PRESENT;
    // SAFETY: wszystkie wskaźniki są ważne przez czas wywołania CreateProcessW.
    let ok = unsafe {
        windows_sys::Win32::System::Threading::CreateProcessW(
            application_name.as_ptr(),
            command_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            flagi,
            blok_env.as_ptr() as *const c_void,
            ptr::null(),
            (&si as *const STARTUPINFOEXW).cast::<STARTUPINFOW>(),
            &mut info,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: uchwyt wątku zwrócony przez CreateProcessW zamykamy od razu; proces zostaje.
    unsafe {
        windows_sys::Win32::Foundation::CloseHandle(info.hThread);
    }
    drop(r_pol);
    drop(w_odp);
    drop(stdin_plik);
    drop(stdout_plik);
    drop(atrybuty);

    let proces = Proces::nowy(info.hProcess, info.dwProcessId as i32);
    let r_odp = r_odp.oddaj() as usize as isize;
    let w_pol = w_pol.oddaj() as usize as isize;
    Ok((Arc::new(proces), r_odp, w_pol))
}

#[cfg(unix)]
fn uruchom(
    program: &str,
    argv: &[String],
    opakowanie: &[String],
    env: &[(String, String)],
    log: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Arc<Proces>, Uchwyt, Uchwyt), io::Error> {
    if opakowanie.is_empty() {
        uruchom_posix(program, argv, env, log, przerwanie)
    } else {
        let mut argv_op = opakowanie.to_vec();
        argv_op.extend_from_slice(argv);
        uruchom_posix(&opakowanie[0], &argv_op, env, log, przerwanie)
    }
}

#[cfg(windows)]
fn uruchom(
    program: &str,
    argv: &[String],
    _opakowanie: &[String],
    env: &[(String, String)],
    log: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Arc<Proces>, Uchwyt, Uchwyt), io::Error> {
    uruchom_windows(program, argv, env, log, przerwanie)
}

/// Wysłane polecenie CDP; `wynik(czas)` czeka na odpowiedź (błąd CDP przy błędzie albo braku odpowiedzi).
pub struct Oczekiwanie {
    ident: u64,
    metoda: String,
    wpis: Arc<Wpis>,
    stan: Arc<Stan>,
    wynik: Mutex<Option<Value>>,
}

impl fmt::Debug for Oczekiwanie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Oczekiwanie")
            .field("ident", &self.ident)
            .field("metoda", &self.metoda)
            .finish()
    }
}

impl Oczekiwanie {
    pub fn metoda(&self) -> &str {
        &self.metoda
    }

    pub fn ident(&self) -> u64 {
        self.ident
    }

    /// Czy przyszła odpowiedź (czeka najwyżej `czas` sekund).
    pub fn gotowe(&self, czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladCdp> {
        {
            let stan = zablokuj(&self.wpis.stan);
            if !matches!(*stan, StanWpisu::Czeka) {
                return Ok(true);
            }
        }
        match czekaj_na_wpis(&self.wpis, czas, przerwanie) {
            Ok(Some(_)) => Ok(true),
            Ok(None) => Ok(false),
            Err(e) => Err(BladCdp::Przerwane(e)),
        }
    }

    /// Wynik polecenia (dict z CDP); przy błędzie, braku odpowiedzi albo zamknięciu potoku rzuca błąd CDP.
    pub fn wynik(&self, czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladCdp> {
        if let Some(wynik) = zablokuj(&self.wynik).clone() {
            return Ok(wynik);
        }
        let wynik = odbierz_wpis(&self.stan, &self.wpis, self.ident, &self.metoda, czas, przerwanie)?;
        *zablokuj(&self.wynik) = Some(wynik.clone());
        Ok(wynik)
    }
}

/// Czeka na stan wpisu: `Ok(Some(stan))` gdy odpowiedź, odłączenie albo zamknięcie, `Ok(None)` przy terminie.
fn czekaj_na_wpis(
    wpis: &Wpis,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<StanWpisu>, io::Error> {
    let deadline = termin(Some(czas));
    loop {
        let guard = zablokuj(&wpis.stan);
        if !matches!(*guard, StanWpisu::Czeka) {
            return Ok(Some(guard.clone()));
        }
        if let Some(d) = deadline {
            let teraz = Instant::now();
            if teraz >= d {
                return Ok(None);
            }
            let zostalo = d - teraz;
            let krok = if zostalo < Duration::from_millis(20) {
                zostalo
            } else {
                Duration::from_millis(20)
            };
            let (guard, _) = wpis.cv.wait_timeout(guard, krok).unwrap_or_else(|e| e.into_inner());
            if !matches!(*guard, StanWpisu::Czeka) {
                return Ok(Some(guard.clone()));
            }
        } else {
            let (guard, _) = wpis
                .cv
                .wait_timeout(guard, Duration::from_millis(20))
                .unwrap_or_else(|e| e.into_inner());
            if !matches!(*guard, StanWpisu::Czeka) {
                return Ok(Some(guard.clone()));
            }
        }
        przerwanie()?;
    }
}

fn odbierz_wpis(
    stan: &Arc<Stan>,
    wpis: &Arc<Wpis>,
    ident: u64,
    metoda: &str,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladCdp> {
    match czekaj_na_wpis(wpis, czas, przerwanie) {
        Ok(Some(_)) => {}
        Ok(None) => {
            zablokuj(&stan.czeka).remove(&ident);
            return Err(BladCdp::Blad {
                metoda: metoda.to_owned(),
                tekst: "przeglądarka nie odpowiedziała w czasie".to_owned(),
                kod: None,
            });
        }
        Err(e) => return Err(BladCdp::Przerwane(e)),
    }
    let usuniete = zablokuj(&stan.czeka).remove(&ident);
    let odp = match usuniete {
        Some(w) => zablokuj(&w.stan).clone(),
        None => StanWpisu::Zamknieta,
    };
    match odp {
        StanWpisu::Wiadomosc(msg) => wynik_z_wiadomosci(&msg, metoda),
        StanWpisu::Odlaczona => Err(BladCdp::KoniecCelu {
            metoda: metoda.to_owned(),
            tekst: "cel zamknięty (sesja odłączona przed odpowiedzią)".to_owned(),
        }),
        StanWpisu::Czeka | StanWpisu::Zamknieta => Err(BladCdp::KoniecPrzegladarki {
            metoda: metoda.to_owned(),
            tekst: "przeglądarka zakończyła pracę".to_owned(),
        }),
    }
}

/// Uruchomiona przeglądarka i jej potok CDP. `wyslij` czeka na odpowiedź; `sluchaj` dodaje słuchacza zdarzeń.
pub struct Przegladarka {
    stan: Arc<Stan>,
}

impl fmt::Debug for Przegladarka {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Przegladarka")
    }
}

impl Przegladarka {
    pub fn new(on_close: Option<Zamkniecie>) -> Self {
        Przegladarka {
            stan: Arc::new(Stan {
                koniec: Mutex::new(false),
                czeka: Mutex::new(HashMap::new()),
                lock_pisz: Mutex::new(()),
                sluchacze: Mutex::new(Vec::new()),
                zdarzenia: Mutex::new(VecDeque::new()),
                zdarzenia_cv: Condvar::new(),
                fds: Mutex::new((UCHWYT_ZAMKNIETY, UCHWYT_ZAMKNIETY)),
                proces: Mutex::new(None),
                next_id: AtomicU64::new(1),
                on_close,
            }),
        }
    }

    pub fn koniec(&self) -> bool {
        *zablokuj(&self.stan.koniec)
    }

    pub fn pid(&self) -> Option<i32> {
        zablokuj(&self.stan.proces).as_ref().map(|p| p.pid())
    }

    pub fn proces(&self) -> Option<Arc<Proces>> {
        zablokuj(&self.stan.proces).clone()
    }

    pub fn czyt(&self) -> Uchwyt {
        zablokuj(&self.stan.fds).0
    }

    pub fn pisz(&self) -> Uchwyt {
        zablokuj(&self.stan.fds).1
    }

    pub fn ustaw_czyt(&self, fd: Uchwyt) {
        zablokuj(&self.stan.fds).0 = fd;
    }

    pub fn ustaw_pisz(&self, fd: Uchwyt) {
        zablokuj(&self.stan.fds).1 = fd;
    }

    /// Uruchamia przeglądarkę (opcjonalnie przez `opakowanie`) i wątki czytnika i zdarzeń.
    pub fn start(
        &self,
        program: &str,
        argumenty: &[String],
        opakowanie: &[String],
        env: &[(String, String)],
        log: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Arc<Proces>, io::Error> {
        let mut argv = Vec::with_capacity(1 + argumenty.len());
        argv.push(program.to_owned());
        argv.extend_from_slice(argumenty);
        let (proces, czyt, pisz) = uruchom(program, &argv, opakowanie, env, log, przerwanie)?;
        *zablokuj(&self.stan.proces) = Some(proces.clone());
        *zablokuj(&self.stan.fds) = (czyt, pisz);

        let stan_czytnik = self.stan.clone();
        thread::Builder::new()
            .name("cdp-czytnik".to_owned())
            .spawn(move || czytaj_loop(stan_czytnik))
            .map_err(|e| io::Error::other(e.to_string()))?;
        let stan_zdarzenia = self.stan.clone();
        thread::Builder::new()
            .name("cdp-zdarzenia".to_owned())
            .spawn(move || rozsylaj_loop(stan_zdarzenia))
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(proces)
    }

    pub fn dziala(&self) -> Result<bool, BladCdp> {
        if self.koniec() {
            return Ok(false);
        }
        let proces = zablokuj(&self.stan.proces).clone();
        let Some(proces) = proces else {
            return Ok(false);
        };
        match proces.poll() {
            Ok(Some(_)) => Ok(false),
            Ok(None) => Ok(true),
            Err(e) => Err(blad_z_procesu(e)),
        }
    }

    pub fn sluchaj(
        &self,
        sluchacz: Arc<dyn Sluchacz>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladCdp> {
        przerwanie().map_err(BladCdp::Przerwane)?;
        zablokuj(&self.stan.sluchacze).push(sluchacz);
        Ok(())
    }

    fn zapisz_porcje(
        &self,
        uchwyt: Uchwyt,
        dane: &[u8],
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<usize, io::Error> {
        #[cfg(unix)]
        {
            let fd = uchwyt as i32;
            loop {
                // SAFETY: wskaźnik na `dane` ma podaną długość, fd jest ważny.
                let n = unsafe { libc::write(fd, dane.as_ptr() as *const libc::c_void, dane.len()) };
                if n > 0 {
                    return Ok(n as usize);
                }
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::WriteZero, "write returned 0"));
                }
                let blad = io::Error::last_os_error();
                match blad.raw_os_error() {
                    Some(libc::EINTR) => {
                        przerwanie()?;
                    }
                    Some(libc::EAGAIN) | Some(libc::EWOULDBLOCK) => {
                        przerwanie()?;
                        let mut pfd = libc::pollfd {
                            fd,
                            events: libc::POLLOUT,
                            revents: 0,
                        };
                        // SAFETY: poll na jednym ważnym deskryptorze z limitem 20 ms.
                        let r = unsafe { libc::poll(&mut pfd, 1, 20) };
                        if r < 0 {
                            let e = io::Error::last_os_error();
                            if e.kind() == io::ErrorKind::Interrupted {
                                continue;
                            }
                            return Err(e);
                        }
                    }
                    _ => return Err(blad),
                }
            }
        }
        #[cfg(windows)]
        {
            use std::ptr;
            use windows_sys::Win32::Foundation::HANDLE;
            use windows_sys::Win32::Storage::FileSystem::WriteFile;

            przerwanie()?;
            let h = uchwyt as usize as HANDLE;
            let mut zapisano: u32 = 0;
            // SAFETY: wskaźnik na `dane` ma długość <= u32::MAX, uchwyt jest ważny.
            let ok = unsafe {
                WriteFile(
                    h,
                    dane.as_ptr(),
                    dane.len().min(u32::MAX as usize) as u32,
                    &mut zapisano,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            if zapisano == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "write returned 0"));
            }
            Ok(zapisano as usize)
        }
    }

    pub fn zapisz(&self, dane: &[u8], przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), io::Error> {
        let _blokada = zablokuj_przerywalnie(&self.stan.lock_pisz, przerwanie)?;
        let mut zostalo = dane;
        while !zostalo.is_empty() {
            let uchwyt = zablokuj(&self.stan.fds).1;
            if uchwyt == UCHWYT_ZAMKNIETY {
                return Err(blad_zlego_deskryptora());
            }
            let n = self.zapisz_porcje(uchwyt, zostalo, przerwanie)?;
            zostalo = &zostalo[n..];
        }
        Ok(())
    }

    pub fn nadaj(
        &self,
        metoda: &str,
        params: Value,
        sesja: Option<Value>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Oczekiwanie, BladCdp> {
        let ident = self.stan.next_id.fetch_add(1, Ordering::Relaxed);
        self.nadaj_z_ident(ident, metoda, params, sesja, przerwanie)
    }

    pub fn nadaj_z_ident(
        &self,
        ident: u64,
        metoda: &str,
        params: Value,
        sesja: Option<Value>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Oczekiwanie, BladCdp> {
        if self.koniec() {
            return Err(BladCdp::KoniecPrzegladarki {
                metoda: metoda.to_owned(),
                tekst: "przeglądarka nie działa".to_owned(),
            });
        }
        let mut wiadomosc = Map::new();
        wiadomosc.insert("id".to_owned(), Value::Number(ident.into()));
        wiadomosc.insert("method".to_owned(), Value::String(metoda.to_owned()));
        let params = if prawdziwa(&params) {
            params
        } else {
            Value::Object(Map::new())
        };
        wiadomosc.insert("params".to_owned(), params);
        if let Some(s) = &sesja {
            if prawdziwa(s) {
                wiadomosc.insert("sessionId".to_owned(), s.clone());
            }
        }
        let wpis = Arc::new(Wpis::nowy(sesja));
        zablokuj(&self.stan.czeka).insert(ident, wpis.clone());
        let mut dane = json_dumps_py(&Value::Object(wiadomosc)).into_bytes();
        dane.push(0);
        match self.zapisz(&dane, przerwanie) {
            Ok(()) => {}
            Err(e) => {
                if e.kind() == io::ErrorKind::Interrupted {
                    return Err(BladCdp::Przerwane(e));
                }
                zablokuj(&self.stan.czeka).remove(&ident);
                return Err(BladCdp::KoniecPrzegladarki {
                    metoda: metoda.to_owned(),
                    tekst: format!("potok CDP zamknięty ({})", opis_oserror(&e)),
                });
            }
        }
        Ok(Oczekiwanie {
            ident,
            metoda: metoda.to_owned(),
            wpis,
            stan: self.stan.clone(),
            wynik: Mutex::new(None),
        })
    }

    pub fn wyslij(
        &self,
        metoda: &str,
        params: Value,
        sesja: Option<Value>,
        czas: Option<f64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladCdp> {
        let ident = self.stan.next_id.fetch_add(1, Ordering::Relaxed);
        let oczekiwanie = self.nadaj_z_ident(ident, metoda, params, sesja, przerwanie)?;
        oczekiwanie.wynik(czas.unwrap_or(CZAS_POLECENIA), przerwanie)
    }

    /// Wysyła `Browser.close`, czeka na koniec procesu, po `czas` sekundach zabija i zamyka potoki.
    pub fn zamknij(&self, czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<i32>, BladCdp> {
        let proces = zablokuj(&self.stan.proces).clone();
        let Some(proces) = proces else {
            return Ok(None);
        };
        let dziala = match proces.poll() {
            Ok(v) => v.is_none(),
            Err(e) => return Err(blad_z_procesu(e)),
        };
        if dziala && !self.koniec() {
            let limit = if czas.is_nan() { czas } else { czas.min(5.0) };
            match self.wyslij(
                "Browser.close",
                Value::Object(Map::new()),
                None,
                Some(limit),
                przerwanie,
            ) {
                Ok(_) => {}
                Err(BladCdp::Blad { .. })
                | Err(BladCdp::KoniecPrzegladarki { .. })
                | Err(BladCdp::KoniecCelu { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        self.zamknij_reszta(czas, przerwanie)
    }

    /// Reszta `zamknij` po próbie `Browser.close`: czekanie, zabicie, dobicie grupy i zamknięcie deskryptorów.
    pub fn zamknij_reszta(
        &self,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<i32>, BladCdp> {
        let proces = zablokuj(&self.stan.proces).clone();
        let Some(proces) = proces else {
            return Ok(None);
        };
        match proces.wait(Some(czas), przerwanie) {
            Ok(_) => {}
            Err(BladProcesu::Timeout) => {
                proces.kill().map_err(blad_z_procesu)?;
                match proces.wait(Some(5.0), przerwanie) {
                    Ok(_) | Err(BladProcesu::Timeout) => {}
                    Err(e) => return Err(blad_z_procesu(e)),
                }
            }
            Err(e) => return Err(blad_z_procesu(e)),
        }
        if proces.jest_posix() && proces.poll().map_err(blad_z_procesu)?.is_some() {
            proces.dobij_grupe().map_err(blad_z_procesu)?;
        }
        {
            let mut fds = zablokuj(&self.stan.fds);
            for fd in [fds.0, fds.1] {
                if fd >= 0 {
                    zamknij_uchwyt(fd);
                }
            }
            *fds = (UCHWYT_ZAMKNIETY, UCHWYT_ZAMKNIETY);
        }
        proces.poll().map_err(blad_z_procesu)
    }

    /// Odpowiedź po już ustawionym zdarzeniu `gotowe` (dla `_odbierz`).
    pub fn odbierz_po_gotowym(&self, ident: u64, metoda: &str) -> Result<Value, BladCdp> {
        let usuniete = zablokuj(&self.stan.czeka).remove(&ident);
        let odp = match usuniete {
            Some(w) => zablokuj(&w.stan).clone(),
            None => StanWpisu::Zamknieta,
        };
        match odp {
            StanWpisu::Wiadomosc(msg) => wynik_z_wiadomosci(&msg, metoda),
            StanWpisu::Odlaczona => Err(BladCdp::KoniecCelu {
                metoda: metoda.to_owned(),
                tekst: "cel zamknięty (sesja odłączona przed odpowiedzią)".to_owned(),
            }),
            StanWpisu::Czeka | StanWpisu::Zamknieta => Err(BladCdp::KoniecPrzegladarki {
                metoda: metoda.to_owned(),
                tekst: "przeglądarka zakończyła pracę".to_owned(),
            }),
        }
    }

    pub fn usun_oczekiwanie(&self, ident: u64) {
        zablokuj(&self.stan.czeka).remove(&ident);
    }

    pub fn wpisy_czekania(&self) -> Vec<(u64, Option<Value>, StanWpisu)> {
        let mapa = zablokuj(&self.stan.czeka);
        mapa.iter()
            .map(|(id, w)| (*id, w.sesja.clone(), zablokuj(&w.stan).clone()))
            .collect()
    }

    pub fn oczekiwanie_dla(&self, ident: u64, metoda: &str) -> Oczekiwanie {
        let wpis = zablokuj(&self.stan.czeka)
            .get(&ident)
            .cloned()
            .unwrap_or_else(|| Arc::new(Wpis::nowy(None)));
        Oczekiwanie {
            ident,
            metoda: metoda.to_owned(),
            wpis,
            stan: self.stan.clone(),
            wynik: Mutex::new(None),
        }
    }

    /// Wiadomość z potoku (linia bez NUL): odpowiedź po `id` albo zdarzenie.
    pub fn wiadomosc_z_bajtow(&self, linia: &[u8]) {
        let Ok(wartosc) = serde_json::from_slice::<Value>(linia) else {
            return;
        };
        let Value::Object(mapa) = wartosc else {
            return;
        };
        if let Some(id_val) = mapa.get("id") {
            if let Some(id) = id_val.as_u64() {
                let wpis = zablokuj(&self.stan.czeka).get(&id).cloned();
                if let Some(wpis) = wpis {
                    let mut stan = zablokuj(&wpis.stan);
                    *stan = StanWpisu::Wiadomosc(Value::Object(mapa));
                    wpis.cv.notify_all();
                }
            }
            return;
        }
        let Some(metoda) = mapa.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = match mapa.get("params") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => Value::Object(Map::new()),
        };
        if metoda == "Target.detachedFromTarget" {
            if let Value::Object(p) = &params {
                if let Some(sesja) = p.get("sessionId") {
                    if prawdziwa(sesja) {
                        self.odlaczona_z_value(sesja);
                    }
                }
            }
        }
        let sesja = match mapa.get("sessionId") {
            Some(v) if !v.is_null() => Some(v.clone()),
            _ => None,
        };
        let zdarzenie = Zdarzenie {
            metoda: metoda.to_owned(),
            params,
            sesja,
        };
        let mut kolejka = zablokuj(&self.stan.zdarzenia);
        kolejka.push_back(Some(zdarzenie));
        self.stan.zdarzenia_cv.notify_all();
    }

    /// Polecenia odłączonej sesji kończą się od razu (KoniecCelu).
    pub fn odlaczona_z_value(&self, sesja: &Value) {
        let wpisy: Vec<Arc<Wpis>> = zablokuj(&self.stan.czeka).values().cloned().collect();
        for wpis in wpisy {
            if wpis.sesja.as_ref() != Some(sesja) {
                continue;
            }
            let mut stan = zablokuj(&wpis.stan);
            if matches!(*stan, StanWpisu::Czeka) {
                *stan = StanWpisu::Odlaczona;
                wpis.cv.notify_all();
            }
        }
    }

    /// Czytnik w bieżącym wątku (dla prywatnej metody `_czytaj`).
    pub fn czytaj_w_tym_watku(&self) {
        czytaj_loop(self.stan.clone());
    }

    /// Rozsyłanie zdarzeń w bieżącym wątku (dla prywatnej metody `_rozsylaj`).
    pub fn rozsylaj_w_tym_watku(&self) {
        rozsylaj_loop(self.stan.clone());
    }
}

fn blad_z_procesu(blad: BladProcesu) -> BladCdp {
    match blad {
        BladProcesu::Timeout => BladCdp::System(io::Error::new(io::ErrorKind::TimedOut, "timeout")),
        BladProcesu::System(e) => BladCdp::System(e),
        BladProcesu::Przerwane(e) => BladCdp::Przerwane(e),
        BladProcesu::ZlyStatus(s) => BladCdp::ZlyStatus(s),
    }
}

fn blad_zlego_deskryptora() -> io::Error {
    #[cfg(unix)]
    {
        io::Error::from_raw_os_error(libc::EBADF)
    }
    #[cfg(windows)]
    {
        io::Error::from_raw_os_error(6)
    }
}

#[cfg(unix)]
fn zamknij_uchwyt(fd: Uchwyt) {
    // SAFETY: deskryptor należy do przeglądarki; błąd zamykania ignorujemy jak w Pythonie.
    unsafe {
        libc::close(fd as i32);
    }
}

#[cfg(windows)]
fn zamknij_uchwyt(uchwyt: Uchwyt) {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    let h = uchwyt as usize as HANDLE;
    if !h.is_null() && h != INVALID_HANDLE_VALUE {
        // SAFETY: uchwyt należy do przeglądarki; błąd zamykania ignorujemy.
        unsafe {
            CloseHandle(h);
        }
    }
}

fn czytaj_loop(stan: Arc<Stan>) {
    let mut bufor: Vec<u8> = Vec::new();
    let mut kawalek = vec![0u8; 1 << 20];
    loop {
        let uchwyt = zablokuj(&stan.fds).0;
        if uchwyt == UCHWYT_ZAMKNIETY {
            break;
        }
        match czytaj_porcje(uchwyt, &mut kawalek) {
            Ok(None) => break,
            Ok(Some(0)) => {}
            Ok(Some(ile)) => {
                bufor.extend_from_slice(&kawalek[..ile]);
                while let Some(poz) = bufor.iter().position(|&b| b == 0) {
                    let linia: Vec<u8> = bufor.drain(..=poz).collect();
                    wiadomosc_w_stanie(&stan, &linia[..linia.len().saturating_sub(1)]);
                }
                if bufor.len() > MAKS_WIADOMOSC {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    zakoncz_stan(&stan);
}

#[cfg(unix)]
fn czytaj_porcje(uchwyt: Uchwyt, buf: &mut [u8]) -> Result<Option<usize>, io::Error> {
    let fd = uchwyt as i32;
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll na jednym ważnym deskryptorze z limitem 20 ms.
    let r = unsafe { libc::poll(&mut pfd, 1, 20) };
    if r < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            return Ok(Some(0));
        }
        return Err(e);
    }
    if r == 0 {
        return Ok(Some(0));
    }
    // SAFETY: wskaźnik na `buf` ma podaną długość, fd jest ważny.
    let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
    if n < 0 {
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) | Some(libc::EAGAIN) | Some(libc::EWOULDBLOCK) => return Ok(Some(0)),
            _ => return Err(e),
        }
    }
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(n as usize))
}

#[cfg(windows)]
fn czytaj_porcje(uchwyt: Uchwyt, buf: &mut [u8]) -> Result<Option<usize>, io::Error> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::ReadFile;

    let h = uchwyt as usize as HANDLE;
    let mut przeczytano: u32 = 0;
    // SAFETY: wskaźnik na `buf` ma podaną długość, uchwyt jest ważny.
    let ok = unsafe {
        ReadFile(
            h,
            buf.as_mut_ptr(),
            buf.len().min(u32::MAX as usize) as u32,
            &mut przeczytano,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
            return Ok(None);
        }
        return Err(e);
    }
    if przeczytano == 0 {
        return Ok(None);
    }
    Ok(Some(przeczytano as usize))
}

fn wiadomosc_w_stanie(stan: &Arc<Stan>, linia: &[u8]) {
    let Ok(wartosc) = serde_json::from_slice::<Value>(linia) else {
        return;
    };
    let Value::Object(mapa) = wartosc else {
        return;
    };
    if let Some(id_val) = mapa.get("id") {
        if let Some(id) = id_val.as_u64() {
            let wpis = zablokuj(&stan.czeka).get(&id).cloned();
            if let Some(wpis) = wpis {
                let mut s = zablokuj(&wpis.stan);
                *s = StanWpisu::Wiadomosc(Value::Object(mapa));
                wpis.cv.notify_all();
            }
        }
        return;
    }
    let Some(metoda) = mapa.get("method").and_then(Value::as_str) else {
        return;
    };
    let params = match mapa.get("params") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    if metoda == "Target.detachedFromTarget" {
        if let Value::Object(p) = &params {
            if let Some(sesja) = p.get("sessionId") {
                if prawdziwa(sesja) {
                    odlaczona_w_stanie(stan, sesja);
                }
            }
        }
    }
    let sesja = match mapa.get("sessionId") {
        Some(v) if !v.is_null() => Some(v.clone()),
        _ => None,
    };
    let zdarzenie = Zdarzenie {
        metoda: metoda.to_owned(),
        params,
        sesja,
    };
    let mut kolejka = zablokuj(&stan.zdarzenia);
    kolejka.push_back(Some(zdarzenie));
    stan.zdarzenia_cv.notify_all();
}

fn odlaczona_w_stanie(stan: &Arc<Stan>, sesja: &Value) {
    let wpisy: Vec<Arc<Wpis>> = zablokuj(&stan.czeka).values().cloned().collect();
    for wpis in wpisy {
        if wpis.sesja.as_ref() != Some(sesja) {
            continue;
        }
        let mut s = zablokuj(&wpis.stan);
        if matches!(*s, StanWpisu::Czeka) {
            *s = StanWpisu::Odlaczona;
            wpis.cv.notify_all();
        }
    }
}

fn zakoncz_stan(stan: &Arc<Stan>) {
    *zablokuj(&stan.koniec) = true;
    if let Some(cb) = &stan.on_close {
        cb();
    }
    let wpisy: Vec<Arc<Wpis>> = zablokuj(&stan.czeka).values().cloned().collect();
    for wpis in wpisy {
        let mut s = zablokuj(&wpis.stan);
        if matches!(*s, StanWpisu::Czeka) {
            *s = StanWpisu::Zamknieta;
        }
        wpis.cv.notify_all();
    }
    let mut kolejka = zablokuj(&stan.zdarzenia);
    kolejka.push_back(None);
    stan.zdarzenia_cv.notify_all();
}

fn rozsylaj_loop(stan: Arc<Stan>) {
    loop {
        let zdarzenie = {
            let mut kolejka = zablokuj(&stan.zdarzenia);
            loop {
                if let Some(z) = kolejka.pop_front() {
                    break z;
                }
                let (guard, _) = stan
                    .zdarzenia_cv
                    .wait_timeout(kolejka, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner());
                kolejka = guard;
            }
        };
        let Some(zdarzenie) = zdarzenie else {
            return;
        };
        let sluchacze: Vec<Arc<dyn Sluchacz>> = zablokuj(&stan.sluchacze).clone();
        for sluchacz in sluchacze {
            sluchacz.zdarzenie(&zdarzenie.metoda, &zdarzenie.params, zdarzenie.sesja.as_ref());
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;
    use std::path::PathBuf;

    const ATRAPA: &str = r#"
import json, os, sys, time
if os.name == "nt":
    import msvcrt
    arg = next(a for a in sys.argv if a.startswith("--remote-debugging-io-pipes="))
    r, w = (int(x) for x in arg.split("=", 1)[1].split(","))
    czyt, pisz = msvcrt.open_osfhandle(r, os.O_RDONLY | os.O_BINARY), msvcrt.open_osfhandle(w, os.O_WRONLY | os.O_BINARY)
else:
    czyt, pisz = 3, 4
def wyslij(m):
    os.write(pisz, json.dumps(m).encode() + b"\0")
bufor = b""
while True:
    k = os.read(czyt, 65536)
    if not k:
        break
    bufor += k
    while b"\0" in bufor:
        linia, bufor = bufor.split(b"\0", 1)
        m = json.loads(linia)
        if m["method"] == "Browser.close":
            wyslij({"id": m["id"], "result": {}})
            sys.exit(0)
        if m["method"] == "Test.blad":
            wyslij({"id": m["id"], "error": {"code": -32000, "message": "nie ma"}})
            continue
        if m["method"] == "Test.cisza":
            continue
        if m["method"] == "Test.wisi":
            time.sleep(300)
            continue
        if m["method"] == "Test.odlacz":
            wyslij({"method": "Target.detachedFromTarget", "params": {"sessionId": m["params"]["sesja"]}})
        wyslij({"method": "Test.zdarzenie", "params": {"n": m["id"]}, "sessionId": m.get("sessionId")})
        wyslij({"id": m["id"], "result": {"echo": m["method"], "argv": sys.argv[1:], "params": m.get("params")}})
"#;

    fn python_path() -> String {
        for nazwa in ["python3", "python"] {
            if let Some(p) = crate::system::ktory(std::ffi::OsStr::new(nazwa), None) {
                return p.to_string_lossy().into_owned();
            }
        }
        panic!("brak Pythona do atrapy przeglądarki");
    }

    fn atrapa(katalog: &Katalog) -> PathBuf {
        let python = python_path();
        if cfg!(windows) {
            let skrypt = katalog.sciezka().join("atrapa.py");
            std::fs::write(&skrypt, ATRAPA).unwrap();
            let cmd = katalog.sciezka().join("atrapa.cmd");
            let tresc = format!("@\"{python}\" -I \"{}\" %*\r\n", skrypt.display());
            std::fs::write(&cmd, tresc).unwrap();
            cmd
        } else {
            let p = katalog.sciezka().join("atrapa");
            let tresc = format!("#!{python} -I\n{ATRAPA}");
            std::fs::write(&p, tresc).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        }
    }

    fn przerwanie() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn start_atrapy(katalog: &Katalog) -> (Przegladarka, PathBuf) {
        let program = atrapa(katalog);
        let p = Przegladarka::new(None);
        let env: Vec<(String, String)> = std::env::vars().collect();
        let argumenty = vec![
            "--remote-debugging-pipe".to_owned(),
            "--user-data-dir=x".to_owned(),
            "about:blank".to_owned(),
        ];
        let mut przerwanie = przerwanie();
        p.start(program.to_str().unwrap(), &argumenty, &[], &env, None, &mut przerwanie)
            .unwrap();
        (p, program)
    }

    struct Zbieracz(Arc<Mutex<Vec<(String, Value, Option<Value>)>>>);

    impl Sluchacz for Zbieracz {
        fn zdarzenie(&self, metoda: &str, params: &Value, sesja: Option<&Value>) {
            zablokuj(&self.0).push((metoda.to_owned(), params.clone(), sesja.cloned()));
        }
    }

    fn czekaj_az(mut warunek: impl FnMut() -> bool, opis: &str) {
        let koniec = Instant::now() + Duration::from_secs(3);
        while Instant::now() < koniec {
            if warunek() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("nie doczekano: {opis}");
    }

    fn blad_cdp(wynik: Result<Value, BladCdp>) -> (String, String, Option<Value>) {
        match wynik {
            Err(BladCdp::Blad { metoda, tekst, kod }) => (metoda, tekst, kod),
            inne => panic!("oczekiwano Blad, jest {inne:?}"),
        }
    }

    #[test]
    fn rozmowa_zdarzenia_i_zamkniecie() {
        let katalog = Katalog::nowy();
        let (p, _program) = start_atrapy(&katalog);
        let zdarzenia = Arc::new(Mutex::new(Vec::new()));
        let mut przerwanie = przerwanie();
        p.sluchaj(
            Arc::new(Zbieracz(zdarzenia.clone())) as Arc<dyn Sluchacz>,
            &mut przerwanie,
        )
        .unwrap();
        let w = p
            .wyslij("Browser.getVersion", json!({"a": 1}), None, Some(10.0), &mut przerwanie)
            .unwrap();
        assert_eq!(w["echo"], "Browser.getVersion");
        assert_eq!(w["params"], json!({"a": 1}));
        let argv: Vec<String> = serde_json::from_value(w["argv"].clone()).unwrap();
        assert!(argv.iter().any(|a| a == "--remote-debugging-pipe"));
        assert!(!argv.iter().any(|a| a.contains("remote-debugging-port")));
        let w = p
            .wyslij("Page.enable", json!({}), Some(json!("S1")), Some(10.0), &mut przerwanie)
            .unwrap();
        assert_eq!(w["echo"], "Page.enable");

        let oczekiwania: Vec<Oczekiwanie> = (0..5)
            .map(|i| p.nadaj("Test.x", json!({"i": i}), None, &mut przerwanie).unwrap())
            .collect();
        for (i, o) in oczekiwania.iter().enumerate() {
            assert_eq!(o.metoda(), "Test.x");
            let wynik = o.wynik(10.0, &mut przerwanie).unwrap();
            assert_eq!(wynik["params"]["i"], json!(i as u64));
            assert!(o.gotowe(0.0, &mut przerwanie).unwrap());
        }

        let (metoda, tekst, kod) = blad_cdp(p.wyslij("Test.blad", json!({}), None, Some(10.0), &mut przerwanie));
        assert_eq!((metoda.as_str(), tekst.as_str()), ("Test.blad", "nie ma"));
        assert_eq!(kod, Some(json!(-32000)));

        let (metoda, tekst, _) = blad_cdp(p.wyslij("Test.cisza", json!({}), None, Some(0.05), &mut przerwanie));
        assert_eq!(metoda, "Test.cisza");
        assert_eq!(tekst, "przeglądarka nie odpowiedziała w czasie");

        czekaj_az(
            || {
                zablokuj(&zdarzenia).iter().any(|(m, params, sesja)| {
                    m == "Test.zdarzenie" && params == &json!({"n": 2}) && sesja == &Some(json!("S1"))
                })
            },
            "zdarzenie Test.zdarzenie z sesji S1",
        );
        assert!(p.dziala().unwrap());
        let kod = p.zamknij(10.0, &mut przerwanie).unwrap();
        assert_eq!(kod, Some(0));
        czekaj_az(|| p.koniec(), "koniec przeglądarki po zamknięciu");
        assert!(!p.dziala().unwrap());
        assert!(p.koniec());
        match p.wyslij("Browser.getVersion", json!({}), None, Some(1.0), &mut przerwanie) {
            Err(BladCdp::KoniecPrzegladarki { metoda, tekst }) => {
                assert_eq!(metoda, "Browser.getVersion");
                assert_eq!(tekst, "przeglądarka nie działa");
            }
            inne => panic!("oczekiwano KoniecPrzegladarki, jest {inne:?}"),
        }
    }

    #[test]
    fn padnieta_przegladarka_konczy_czekajacych() {
        let katalog = Katalog::nowy();
        let (p, _program) = start_atrapy(&katalog);
        let mut przerwanie = przerwanie();
        let o = p.nadaj("Test.cisza", json!({}), None, &mut przerwanie).unwrap();
        let proces = p.proces().unwrap();
        proces.kill().unwrap();
        match o.wynik(5.0, &mut przerwanie) {
            Err(BladCdp::KoniecPrzegladarki { metoda, tekst }) => {
                assert_eq!(metoda, "Test.cisza");
                assert_eq!(tekst, "przeglądarka zakończyła pracę");
            }
            inne => panic!("oczekiwano KoniecPrzegladarki, jest {inne:?}"),
        }
        assert!(p.zamknij(5.0, &mut przerwanie).unwrap().is_some());
    }

    #[test]
    fn odlaczona_sesja_konczy_swoje_polecenia_od_razu() {
        let katalog = Katalog::nowy();
        let (p, _program) = start_atrapy(&katalog);
        let mut przerwanie = przerwanie();
        let tej = p
            .nadaj("Test.cisza", json!({}), Some(json!("S1")), &mut przerwanie)
            .unwrap();
        let innej = p
            .nadaj("Test.cisza", json!({}), Some(json!("S2")), &mut przerwanie)
            .unwrap();
        let start = Instant::now();
        p.wyslij("Test.odlacz", json!({"sesja": "S1"}), None, Some(5.0), &mut przerwanie)
            .unwrap();
        match tej.wynik(5.0, &mut przerwanie) {
            Err(BladCdp::KoniecCelu { metoda, tekst }) => {
                assert_eq!(metoda, "Test.cisza");
                assert_eq!(tekst, "cel zamknięty (sesja odłączona przed odpowiedzią)");
            }
            inne => panic!("oczekiwano KoniecCelu, jest {inne:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(!innej.gotowe(0.2, &mut przerwanie).unwrap());
        let (_, tekst, _) = blad_cdp(innej.wynik(0.05, &mut przerwanie));
        assert_eq!(tekst, "przeglądarka nie odpowiedziała w czasie");
        p.zamknij(5.0, &mut przerwanie).unwrap();
    }

    #[test]
    fn protokol_bez_procesu_i_pomocnicze() {
        let p = Przegladarka::new(None);
        assert!(!p.koniec());
        assert_eq!(p.pid(), None);
        assert!(p.proces().is_none());
        assert_eq!(p.czyt(), UCHWYT_ZAMKNIETY);
        assert_eq!(p.pisz(), UCHWYT_ZAMKNIETY);
        p.ustaw_czyt(7);
        p.ustaw_pisz(8);
        assert_eq!(p.czyt(), 7);
        assert_eq!(p.pisz(), 8);
        p.wiadomosc_z_bajtow(b"to nie json");
        p.wiadomosc_z_bajtow(b"[]");
        p.odlaczona_z_value(&json!("S1"));
        assert!(p.wpisy_czekania().is_empty());
        p.usun_oczekiwanie(99);
        match p.odbierz_po_gotowym(99, "X") {
            Err(BladCdp::KoniecPrzegladarki { metoda, tekst }) => {
                assert_eq!(metoda, "X");
                assert_eq!(tekst, "przeglądarka zakończyła pracę");
            }
            inne => panic!("oczekiwano KoniecPrzegladarki, jest {inne:?}"),
        }
        let o = p.oczekiwanie_dla(1, "X");
        assert_eq!(o.metoda(), "X");
        assert_eq!(o.ident(), 1);
        let mut przerwanie = przerwanie();
        assert!(!o.gotowe(0.0, &mut przerwanie).unwrap());
        let (metoda, tekst, _) = blad_cdp(o.wynik(0.0, &mut przerwanie));
        assert_eq!(metoda, "X");
        assert_eq!(tekst, "przeglądarka nie odpowiedziała w czasie");
        assert!(!p.dziala().unwrap());
        assert_eq!(p.zamknij(0.1, &mut przerwanie).unwrap(), None);

        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), json!(1));
        mapa.insert("method".to_owned(), json!("Test.x"));
        mapa.insert("params".to_owned(), json!({"a": "zażółć"}));
        assert_eq!(
            json_dumps_py(&Value::Object(mapa)),
            "{\"id\": 1, \"method\": \"Test.x\", \"params\": {\"a\": \"zażółć\"}}"
        );
        assert_eq!(json_dumps_py(&json!("a\"b\nc")), "\"a\\\"b\\nc\"");
        assert_eq!(json_dumps_py(&json!([1, true, null])), "[1, true, null]");
    }

    #[test]
    fn zamknij_zabija_gdy_brak_odpowiedzi() {
        let katalog = Katalog::nowy();
        let (p, _program) = start_atrapy(&katalog);
        let mut przerwanie = przerwanie();
        let o = p.nadaj("Test.wisi", json!({}), None, &mut przerwanie).unwrap();
        let kod = p.zamknij(0.2, &mut przerwanie).unwrap();
        assert!(kod.is_some());
        assert_ne!(kod, Some(0));
        czekaj_az(|| p.koniec(), "koniec przeglądarki po zabiciu");
        match o.wynik(0.0, &mut przerwanie) {
            Err(BladCdp::KoniecPrzegladarki { tekst, .. }) => {
                assert_eq!(tekst, "przeglądarka zakończyła pracę");
            }
            inne => panic!("oczekiwano KoniecPrzegladarki, jest {inne:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn wyzej_i_bez_dziedziczenia() {
        use std::os::unix::io::AsRawFd;
        let plik = std::fs::OpenOptions::new().read(true).open("/dev/null").unwrap();
        let fd = plik.as_raw_fd();
        // SAFETY: fcntl na ważnym deskryptorze.
        let obcy = unsafe { libc::fcntl(fd, libc::F_DUPFD, 150) };
        assert!(obcy >= 150);
        // SAFETY: fcntl na ważnym deskryptorze.
        let flagi = unsafe { libc::fcntl(obcy, libc::F_GETFD) };
        // SAFETY: fcntl na ważnym deskryptorze.
        unsafe {
            libc::fcntl(obcy, libc::F_SETFD, flagi & !libc::FD_CLOEXEC);
        }
        bez_dziedziczenia();
        // SAFETY: fcntl na ważnym deskryptorze.
        let flagi = unsafe { libc::fcntl(obcy, libc::F_GETFD) };
        assert_ne!(flagi & libc::FD_CLOEXEC, 0);
        // SAFETY: zamykamy nasz deskryptor.
        unsafe {
            libc::close(obcy);
        }

        let mut rura = [0i32; 2];
        // SAFETY: pipe wypełnia dwa deskryptory.
        assert_eq!(unsafe { libc::pipe(rura.as_mut_ptr()) }, 0);
        let nowy = wyzej(rura[0]).unwrap();
        assert!(nowy >= 10);
        // SAFETY: fcntl na starym deskryptorze po zamknięciu.
        assert_eq!(unsafe { libc::fcntl(rura[0], libc::F_GETFD) }, -1);
        // SAFETY: fcntl na nowym deskryptorze.
        let flagi = unsafe { libc::fcntl(nowy, libc::F_GETFD) };
        assert_ne!(flagi & libc::FD_CLOEXEC, 0);
        // SAFETY: zamykamy deskryptory potoku.
        unsafe {
            libc::close(nowy);
            libc::close(rura[1]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn posix_tylko_deskryptory_3_i_4() {
        use std::os::unix::io::AsRawFd;
        let katalog = Katalog::nowy();
        let plik = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(katalog.sciezka().join("odziedziczony"))
            .unwrap();
        let fd = plik.as_raw_fd();
        // SAFETY: fcntl na ważnym deskryptorze.
        let obcy = unsafe { libc::fcntl(fd, libc::F_DUPFD, 150) };
        // SAFETY: fcntl na ważnym deskryptorze.
        let flagi = unsafe { libc::fcntl(obcy, libc::F_GETFD) };
        // SAFETY: fcntl na ważnym deskryptorze.
        unsafe {
            libc::fcntl(obcy, libc::F_SETFD, flagi & !libc::FD_CLOEXEC);
        }
        let (p, _program) = start_atrapy(&katalog);
        let pid = p.pid().unwrap();
        let katalog_fd = PathBuf::from(format!("/proc/{pid}/fd"));
        if katalog_fd.is_dir() {
            let mut fds: Vec<i32> = std::fs::read_dir(&katalog_fd)
                .unwrap()
                .flatten()
                .filter_map(|w| w.file_name().into_string().ok())
                .filter_map(|n| n.parse::<i32>().ok())
                .collect();
            fds.sort();
            for fd in [0, 1, 2, 3, 4] {
                assert!(fds.contains(&fd), "brak fd {fd} w {fds:?}");
            }
            assert!(fds.iter().copied().max().unwrap() < 10, "{fds:?}");
        }
        // SAFETY: fcntl na ważnym deskryptorze.
        let flagi = unsafe { libc::fcntl(obcy, libc::F_GETFD) };
        assert_ne!(flagi & libc::FD_CLOEXEC, 0);
        // SAFETY: getpgid dla naszego procesu.
        assert_eq!(unsafe { libc::getpgid(pid) }, pid);
        let mut przerwanie = przerwanie();
        p.zamknij(5.0, &mut przerwanie).unwrap();
        // SAFETY: zamykamy nasz deskryptor.
        unsafe {
            libc::close(obcy);
        }
    }

    #[cfg(unix)]
    #[test]
    fn proces_wait_timeout_terminate_i_kill() {
        let python = python_path();
        let env: Vec<(String, String)> = std::env::vars().collect();
        let argv = vec![
            python.clone(),
            "-c".to_owned(),
            "import time; time.sleep(30)".to_owned(),
        ];
        let mut przerwanie = przerwanie();
        let (proces, r_odp, w_pol) = uruchom_posix(&python, &argv, &env, None, &mut przerwanie).unwrap();
        assert!(proces.pid() > 0);
        assert_eq!(proces.returncode(), None);
        assert_eq!(proces.poll().unwrap(), None);
        assert!(matches!(
            proces.wait(Some(0.05), &mut przerwanie),
            Err(BladProcesu::Timeout)
        ));
        proces.terminate().unwrap();
        assert_eq!(proces.wait(Some(2.0), &mut przerwanie).unwrap(), -15);
        assert_eq!(proces.returncode(), Some(-15));
        assert_eq!(proces.poll().unwrap(), Some(-15));
        proces.dobj_grupe().unwrap();
        // SAFETY: zamykamy deskryptory potoku.
        unsafe {
            libc::close(r_odp as i32);
            libc::close(w_pol as i32);
        }

        let (proces2, r2, w2) = uruchom_posix(&python, &argv, &env, None, &mut przerwanie).unwrap();
        proces2.kill().unwrap();
        assert_eq!(proces2.wait(Some(2.0), &mut przerwanie).unwrap(), -9);
        // SAFETY: zamykamy deskryptory potoku.
        unsafe {
            libc::close(r2 as i32);
            libc::close(w2 as i32);
        }
    }
}
