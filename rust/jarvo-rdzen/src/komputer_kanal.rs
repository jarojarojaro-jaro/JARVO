//! Kanały usługi Komputera Jarva natywnie (docs/NATYWNIE.md J03, J09): MCP sterownika (`cua`) i sterowanie (`ster`).
//!
//! Adres liczy się z samego korzenia Jarva (JARVO_ROOT), tym samym przepisem co kanał nadzorcy (16 znaków sha256
//! znormalizowanej ścieżki), więc bramka `jarvo_cua.py`, wtyczka Jarva i `jarvo komputer` trafiają w tę samą usługę
//! bez dodatkowych zmiennych:
//!   Windows  `\\.\pipe\jarvo-komputer-cua-<skrót>` i `...-ster-<skrót>`: potok nazwany z DACL tylko dla bieżącego
//!            użytkownika (D:P(A;;GA;;;<SID>)), bez klientów zdalnych (PIPE_REJECT_REMOTE_CLIENTS), pierwsza instancja
//!            zakładana z FILE_FLAG_FIRST_PIPE_INSTANCE (cudzy potok o tej nazwie = usługa nie wstaje). Klient sprawdza,
//!            że potok trzyma proces usługi (GetNamedPipeServerProcessId = pid z `<stan>/komputer/usluga.json`).
//!   POSIX    `<stan>/komputer/cua.sock` i `ster.sock`, 0600 w katalogu 0700 (przy ścieżce ponad 100 bajtów katalog
//!            `jarvo-<uid>-<skrót>-k` w katalogu tymczasowym).
//!
//! Strumień to bajty (wiersze JSON, jak gniazda Komputera w kontenerze). Na Windows wejście i wyjście idą przez I/O
//! z nakładaniem (overlapped), bo synchroniczny uchwyt potoku szereguje odczyt i zapis z dwóch wątków.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::system;

/// Ten kod działa na Windows.
pub const WINDOWS: bool = cfg!(windows);
/// Długość ścieżki gniazda POSIX (sun_path: 104 bajty na macOS, 108 na Linuksie; margines).
pub const MAKS_GNIAZDA: usize = 100;
/// Rozmiar porcji odczytu i zapisu potoku.
pub const BUFOR: usize = 1 << 16;

/// Błąd kanału usługi Komputera (odpowiednik `BladKanalu`, OSError w Pythonie).
fn blad_kanalu(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Kanalu, tekst)
}

/// `e.strerror or e` z Pythona: opis systemu z kodu błędu albo sam tekst wyjątku.
fn opis_oserror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn blad_timeout() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "timed out")
}

/// `os.path.normcase` po `str(Path(root).expanduser().resolve(strict=False))`: 16 znaków sha256.
pub fn skrot(root: &Path) -> Result<String, Blad> {
    let p = system::rozwin_dom(root.as_os_str())?;
    let p = system::realpath(p.as_os_str()).map_err(Blad::bez_sciezki)?;
    let p = system::pathlib(p.as_os_str());
    let norm = system::normcase(p.as_os_str());
    let tekst = norm.to_string_lossy();
    let mut skrot = Sha256::new();
    skrot.update(tekst.as_bytes());
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for bajt in wynik {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{bajt:02x}");
    }
    Ok(hex[..16].to_owned())
}

/// `<stan>/komputer` (stan = <root>/stan, docs/NATYWNIE.md c1).
pub fn katalog_stanu(root: &Path) -> PathBuf {
    let root = system::pathlib(root.as_os_str());
    system::pathlib(root.join("stan").join("komputer").as_os_str())
}

fn tekst_sciezki(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(unix)]
fn dlugosc_bajtow_sciezki(p: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().len()
}

#[cfg(not(unix))]
fn dlugosc_bajtow_sciezki(p: &Path) -> usize {
    p.to_string_lossy().as_bytes().len()
}

#[cfg(unix)]
fn uid_uzytkownika() -> u32 {
    // SAFETY: getuid nie przyjmuje argumentów i nie może zawieść.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn uid_uzytkownika() -> u32 {
    0
}

/// `tempfile._candidate_tempdir_list`: TMPDIR, TEMP, TMP, katalogi systemowe i bieżący.
fn kandydaci_katalogu_tymczasowego() -> Vec<PathBuf> {
    let mut lista = Vec::new();
    for zmienna in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(wartosc) = std::env::var_os(zmienna)
            && !wartosc.is_empty()
        {
            lista.push(system::pathlib(&wartosc));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(dom) = system::rozwin_dom(std::ffi::OsStr::new("~")) {
            lista.push(system::pathlib(
                dom.join("AppData").join("Local").join("Temp").as_os_str(),
            ));
        }
        if let Some(sysroot) = std::env::var_os("SYSTEMROOT") {
            let p = Path::new(sysroot.as_os_str()).join("Temp");
            lista.push(system::pathlib(p.as_os_str()));
        }
        for p in [r"c:\temp", r"c:\tmp", r"\temp", r"\tmp"] {
            lista.push(PathBuf::from(p));
        }
    }
    #[cfg(not(windows))]
    {
        lista.extend([
            PathBuf::from("/tmp"),
            PathBuf::from("/var/tmp"),
            PathBuf::from("/usr/tmp"),
        ]);
    }
    match std::env::current_dir() {
        Ok(p) => lista.push(system::pathlib(p.as_os_str())),
        Err(_) => lista.push(PathBuf::from(".")),
    }
    lista
}

/// Sprawdza, czy w katalogu można utworzyć plik tymczasowy (jak `tempfile._get_default_tempdir`).
fn katalog_zapisywalny(katalog: &Path) -> bool {
    use std::hash::{BuildHasher, Hasher};
    for numer in 0..10u64 {
        let mut skrot = std::collections::hash_map::RandomState::new().build_hasher();
        skrot.write_u64(numer);
        skrot.write_u32(std::process::id());
        let nazwa = format!("jarvo-{:016x}.tmp", skrot.finish());
        let sciezka = katalog.join(nazwa);
        let mut opcje = std::fs::OpenOptions::new();
        opcje.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&sciezka) {
            Ok(mut plik) => {
                let zapis = std::io::Write::write_all(&mut plik, b"blat").is_ok();
                drop(plik);
                let usunieto = std::fs::remove_file(&sciezka).is_ok();
                return zapis && usunieto;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    false
}

/// Pierwszy zapisywalny katalog z listy kandydatów (jak `tempfile._get_default_tempdir`).
fn wybierz_katalog_tymczasowy(kandydaci: &[PathBuf]) -> Result<PathBuf, Blad> {
    for kandydat in kandydaci {
        let sciezka = if kandydat == Path::new(".") {
            PathBuf::from(".")
        } else {
            match system::abspath(kandydat.as_os_str()) {
                Ok(p) => system::pathlib(p.as_os_str()),
                Err(_) => continue,
            }
        };
        if katalog_zapisywalny(&sciezka) {
            return Ok(sciezka);
        }
    }
    let lista = kandydaci
        .iter()
        .map(|p| system::repr_napisu(&tekst_sciezki(p)))
        .collect::<Vec<_>>()
        .join(", ");
    Err(Blad::komunikat(
        Rodzaj::BrakPliku,
        format!("No usable temporary directory found in [{lista}]"),
    ))
}

/// `tempfile.gettempdir()`: TMPDIR, TEMP, TMP, katalogi systemowe, bieżący; pierwszy zapisywalny.
fn katalog_tymczasowy() -> Result<PathBuf, Blad> {
    wybierz_katalog_tymczasowy(&kandydaci_katalogu_tymczasowego())
}

/// Adres kanału `nazwa` ("cua" albo "ster") usługi Komputera tego korzenia.
pub fn adres(root: &Path, nazwa: &str) -> Result<String, Blad> {
    if nazwa != "cua" && nazwa != "ster" {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, nazwa));
    }
    let s = skrot(root)?;
    if WINDOWS {
        return Ok(format!(r"\\.\pipe\jarvo-komputer-{nazwa}-{s}"));
    }
    let p = katalog_stanu(root).join(format!("{nazwa}.sock"));
    if dlugosc_bajtow_sciezki(&p) <= MAKS_GNIAZDA {
        return Ok(tekst_sciezki(&p));
    }
    let uid = uid_uzytkownika();
    let mut ostatni = p;
    for baza in [katalog_tymczasowy()?, PathBuf::from("/tmp")] {
        let katalog = system::pathlib(baza.join(format!("jarvo-{uid}-{s}-k")).as_os_str());
        let p2 = system::pathlib(katalog.join(format!("{nazwa}.sock")).as_os_str());
        if dlugosc_bajtow_sciezki(&p2) <= MAKS_GNIAZDA {
            return Ok(tekst_sciezki(&p2));
        }
        ostatni = p2;
    }
    Ok(tekst_sciezki(&ostatni))
}

/// PID usługi z `<stan>/komputer/usluga.json` (zapisuje go usługa po starcie), albo None.
pub fn pid_uslugi(root: &Path) -> Option<Value> {
    let sciezka = katalog_stanu(root).join("usluga.json");
    let dane = std::fs::read(&sciezka).ok()?;
    let tekst = std::str::from_utf8(&dane).ok()?;
    let wartosc: Value = serde_json::from_str(tekst).ok()?;
    let pid = wartosc.as_object()?.get("pid")?;
    match pid {
        Value::Number(liczba) => {
            if let Some(i) = liczba.as_i64() {
                (i > 0).then(|| Value::Number(i.into()))
            } else if let Some(u) = liczba.as_u64() {
                (u > 0).then(|| Value::Number(u.into()))
            } else {
                None
            }
        }
        // w Pythonie bool jest podklasą int: True > 0 przechodzi
        Value::Bool(true) => Some(Value::Bool(true)),
        _ => None,
    }
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(rodzic) if !rodzic.as_os_str().is_empty() => system::pathlib(rodzic.as_os_str()),
        Some(_) => PathBuf::from("."),
        None => p,
    }
}

#[cfg(unix)]
fn utworz_katalog(katalog: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut budowniczy = std::fs::DirBuilder::new();
    budowniczy.mode(0o700);
    budowniczy.create(katalog)
}

#[cfg(not(unix))]
fn utworz_katalog(katalog: &Path) -> io::Result<()> {
    std::fs::create_dir(katalog)
}

/// `Path(p).mkdir(parents=True, exist_ok=True)` dla rodziców (bez specjalnych praw).
fn utworz_rodzica(p: &Path) -> Result<(), Blad> {
    match std::fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic_pathlib(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_rodzica(&wyzej)?;
            match std::fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

/// `Path(p).mkdir(parents=True, exist_ok=True, mode=0o700)`.
fn utworz_katalog_0700(katalog: &Path) -> Result<(), Blad> {
    match utworz_katalog(katalog) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic_pathlib(katalog);
            if wyzej == katalog {
                return Err(Blad::systemu(e, katalog));
            }
            utworz_rodzica(&wyzej)?;
            match utworz_katalog(katalog) {
                Err(e) if !katalog.is_dir() => Err(Blad::systemu(e, katalog)),
                _ => Ok(()),
            }
        }
        // istniejący katalog (także dowiązanie do katalogu) sprawdza potem lstat
        Err(_) if katalog.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, katalog)),
    }
}

/// Katalog gniazda 0700, nasz i nie dowiązanie (krótka ścieżka bywa we wspólnym katalogu tymczasowym).
pub fn przygotuj_katalog_gniazda(sciezka: &Path) -> Result<(), Blad> {
    let katalog = rodzic_pathlib(sciezka);
    utworz_katalog_0700(&katalog)?;
    let st = std::fs::symlink_metadata(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let nasz = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            !st.file_type().is_symlink() && st.is_dir() && st.uid() == uid_uzytkownika()
        }
        #[cfg(not(unix))]
        {
            !st.file_type().is_symlink() && st.is_dir()
        }
    };
    if !nasz {
        return Err(blad_kanalu(format!(
            "Katalog gniazda Komputera {} nie należy do bieżącego użytkownika.",
            tekst_sciezki(&katalog)
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&katalog, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| Blad::systemu(e, &katalog))?;
    }
    if std::fs::symlink_metadata(sciezka).is_ok() {
        std::fs::remove_file(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    }
    Ok(())
}

/// Usuwa plik gniazda, ignorując błąd (jak `try: os.unlink(...) except OSError: pass`).
pub fn usun_gniazdo(sciezka: &str) {
    let _ = std::fs::remove_file(sciezka);
}

/// Sen przerywalny sygnałem: w kawałkach po 10 ms woła `przerwanie`.
pub fn spij(czas: Duration, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    let koniec = Instant::now() + czas;
    loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let pozostalo = koniec.saturating_duration_since(Instant::now());
        if pozostalo.is_zero() {
            return Ok(());
        }
        std::thread::sleep(pozostalo.min(Duration::from_millis(10)));
    }
}

/// Zajmuje mutex, przerywalnie czekając, gdy inny wątek go trzyma.
fn zajmij_mutex<'a, T>(
    mutex: &'a Mutex<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<std::sync::MutexGuard<'a, T>, Blad> {
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                spij(Duration::from_millis(5), przerwanie)?;
            }
        }
    }
}

#[cfg(unix)]
fn czekaj_fd(
    fd: i32,
    events: i16,
    deadline: Option<Instant>,
    zero: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, Blad> {
    loop {
        let timeout_ms: i32 = if zero {
            0
        } else {
            match deadline {
                Some(koniec) => {
                    let pozostalo = koniec.saturating_duration_since(Instant::now());
                    if pozostalo.is_zero() {
                        return Ok(false);
                    }
                    pozostalo.as_millis().clamp(1, 100) as i32
                }
                None => 100,
            }
        };
        let mut pfd = libc::pollfd { fd, events, revents: 0 };
        // SAFETY: pfd wskazuje poprawną strukturę pollfd na czas wywołania.
        let wynik = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if wynik < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                przerwanie().map_err(Blad::bez_sciezki)?;
                continue;
            }
            return Err(Blad::bez_sciezki(e));
        }
        if wynik == 0 {
            if zero {
                return Ok(false);
            }
            if deadline.is_some_and(|koniec| Instant::now() >= koniec) {
                return Ok(false);
            }
            przerwanie().map_err(Blad::bez_sciezki)?;
            continue;
        }
        if pfd.revents & libc::POLLNVAL != 0 {
            return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EBADF)));
        }
        return Ok(true);
    }
}

/// Słuchacz gniazda POSIX: jedno gniazdo z limitem 0,5 s na accept.
#[cfg(unix)]
#[derive(Debug)]
pub struct Gniazdo {
    listener: std::os::unix::net::UnixListener,
}

#[cfg(unix)]
impl Gniazdo {
    /// Tworzy gniazdo kanału: katalog 0700, gniazdo 0600, backlog 16, accept z limitem 0,5 s.
    pub fn utworz(adres: &str) -> Result<Self, Blad> {
        use std::os::unix::fs::PermissionsExt;
        let sciezka = system::pathlib(Path::new(adres).as_os_str());
        przygotuj_katalog_gniazda(&sciezka)?;
        let listener = std::os::unix::net::UnixListener::bind(adres).map_err(Blad::bez_sciezki)?;
        if let Err(e) = std::fs::set_permissions(Path::new(adres), std::fs::Permissions::from_mode(0o600)) {
            return Err(Blad::systemu(e, Path::new(adres)));
        }
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: deskryptor należy do otwartego gniazda.
            if unsafe { libc::listen(listener.as_raw_fd(), 16) } != 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
        }
        listener.set_nonblocking(true).map_err(Blad::bez_sciezki)?;
        Ok(Gniazdo { listener })
    }

    /// Czeka do 0,5 s na klienta; None = nikt nie przyszedł (timeout jak socket.timeout).
    pub fn przyjmij(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<Strumien>, Blad> {
        use std::os::unix::io::AsRawFd;
        let fd = self.listener.as_raw_fd();
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            if Instant::now() >= deadline {
                return Ok(None);
            }
            if !czekaj_fd(fd, libc::POLLIN, Some(deadline), false, przerwanie)? {
                return Ok(None);
            }
            match self.listener.accept() {
                Ok((strumien, _)) => {
                    ustaw_cloexec(strumien.as_raw_fd()).map_err(Blad::bez_sciezki)?;
                    return Strumien::z_gniazda(strumien, None).map(Some);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    przerwanie().map_err(Blad::bez_sciezki)?;
                }
                Err(e) => return Err(Blad::bez_sciezki(e)),
            }
        }
    }
}

/// Strumień bajtów: gniazdo POSIX albo potok nazwany Windows (overlapped).
#[derive(Debug)]
pub struct Strumien {
    #[cfg(unix)]
    gniazdo: Mutex<Option<Arc<std::os::unix::net::UnixStream>>>,
    #[cfg(windows)]
    potok: Mutex<Option<Arc<Potok>>>,
    timeout: Mutex<Option<f64>>,
    zapis: Mutex<()>,
}

#[cfg(windows)]
#[derive(Debug)]
struct Potok {
    uchwyt: isize,
}

#[cfg(windows)]
impl Drop for Potok {
    fn drop(&mut self) {
        if self.uchwyt != 0 && self.uchwyt != -1 {
            // SAFETY: uchwyt jest własnością tej struktury i nie był jeszcze zamykany.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.uchwyt as windows_sys::Win32::Foundation::HANDLE);
            }
        }
    }
}

// SAFETY: HANDLE Windows może być używany z dowolnego wątku procesu; zamyka go Drop.
#[cfg(windows)]
unsafe impl Send for Potok {}
// SAFETY: jak wyżej; odczyt i zapis na tym samym uchwycie są dozwolone przez FILE_FLAG_OVERLAPPED.
#[cfg(windows)]
unsafe impl Sync for Potok {}

impl Strumien {
    #[cfg(unix)]
    fn z_gniazda(gniazdo: std::os::unix::net::UnixStream, timeout: Option<f64>) -> Result<Self, Blad> {
        gniazdo.set_nonblocking(true).map_err(Blad::bez_sciezki)?;
        Ok(Strumien {
            gniazdo: Mutex::new(Some(Arc::new(gniazdo))),
            timeout: Mutex::new(timeout),
            zapis: Mutex::new(()),
        })
    }

    #[cfg(windows)]
    pub fn z_potoku(uchwyt: isize, timeout: Option<f64>) -> Self {
        Strumien {
            potok: Mutex::new(Some(Arc::new(Potok { uchwyt }))),
            timeout: Mutex::new(timeout),
            zapis: Mutex::new(()),
        }
    }

    /// `stream.settimeout(czas)`: None = bez limitu, 0 = nieblokująco, ujemne i NaN = ValueError.
    pub fn ustaw_timeout(&self, czas: Option<f64>) -> Result<(), Blad> {
        if let Some(wartosc) = czas {
            if wartosc.is_nan() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "Invalid value NaN (not a number)",
                ));
            }
            if wartosc.is_infinite() {
                return Err(Blad::komunikat(
                    Rodzaj::Przepelnienie,
                    "timestamp out of range for platform time_t",
                ));
            }
            if wartosc < 0.0 {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Timeout value out of range"));
            }
        }
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner()) = czas;
        Ok(())
    }

    fn limit(&self) -> Option<f64> {
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `stream.recv(n)`: do n bajtów, b"" przy zamknięciu, TimeoutError po limicie czasu.
    pub fn recv(&self, n: usize, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<u8>, Blad> {
        if n == 0 {
            return Ok(Vec::new());
        }
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let gniazdo = {
                let g = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                match g.as_ref() {
                    Some(x) => Arc::clone(x),
                    None => return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EBADF))),
                }
            };
            let fd = gniazdo.as_raw_fd();
            let timeout = self.limit();
            let zero = timeout == Some(0.0);
            let deadline = timeout
                .filter(|t| *t > 0.0)
                .map(|t| Instant::now() + Duration::from_secs_f64(t));
            let mut bufor = vec![0u8; n];
            loop {
                // SAFETY: fd jest otwartym gniazdem, a bufor ma co najmniej n bajtów.
                let wynik = unsafe { libc::read(fd, bufor.as_mut_ptr().cast(), bufor.len()) };
                if wynik > 0 {
                    bufor.truncate(wynik as usize);
                    return Ok(bufor);
                }
                if wynik == 0 {
                    return Ok(Vec::new());
                }
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::Interrupted => {
                        przerwanie().map_err(Blad::bez_sciezki)?;
                    }
                    io::ErrorKind::WouldBlock => {
                        if zero {
                            return Err(Blad::bez_sciezki(e));
                        }
                        if !czekaj_fd(fd, libc::POLLIN, deadline, false, przerwanie)? {
                            return Err(Blad::bez_sciezki(blad_timeout()));
                        }
                    }
                    _ => return Err(Blad::bez_sciezki(e)),
                }
            }
        }
        #[cfg(windows)]
        {
            self.recv_windows(n, przerwanie)
        }
    }

    /// `stream.sendall(dane)`: cała porcja albo błąd (TimeoutError po limicie czasu).
    pub fn sendall(&self, dane: &[u8], przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        let _straż = zajmij_mutex(&self.zapis, przerwanie)?;
        if dane.is_empty() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let gniazdo = {
                let g = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                match g.as_ref() {
                    Some(x) => Arc::clone(x),
                    None => return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EBADF))),
                }
            };
            let fd = gniazdo.as_raw_fd();
            let timeout = self.limit();
            let zero = timeout == Some(0.0);
            let deadline = timeout
                .filter(|t| *t > 0.0)
                .map(|t| Instant::now() + Duration::from_secs_f64(t));
            let mut wyslane = 0usize;
            while wyslane < dane.len() {
                // SAFETY: fd jest otwartym gniazdem, wskaźnik obejmuje pozostałe bajty porcji.
                let wynik =
                    unsafe { libc::write(fd, dane[wyslane..].as_ptr().cast(), dane.len().saturating_sub(wyslane)) };
                if wynik > 0 {
                    wyslane += wynik as usize;
                    continue;
                }
                if wynik == 0 {
                    return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EPIPE)));
                }
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::Interrupted => {
                        przerwanie().map_err(Blad::bez_sciezki)?;
                    }
                    io::ErrorKind::WouldBlock => {
                        if zero {
                            return Err(Blad::bez_sciezki(e));
                        }
                        if !czekaj_fd(fd, libc::POLLOUT, deadline, false, przerwanie)? {
                            return Err(Blad::bez_sciezki(blad_timeout()));
                        }
                    }
                    _ => return Err(Blad::bez_sciezki(e)),
                }
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            self.wyslij_windows(dane, przerwanie)
        }
    }

    /// `socket.shutdown(how)`: na POSIX zamyka kierunek; na Windows potok nie ma półzamknięcia.
    pub fn shutdown(&self, _how: i32) -> Result<(), Blad> {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let gniazdo = {
                let g = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                match g.as_ref() {
                    Some(x) => Arc::clone(x),
                    None => return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EBADF))),
                }
            };
            // SAFETY: fd jest otwartym gniazdem.
            if unsafe { libc::shutdown(gniazdo.as_raw_fd(), _how) } != 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    /// Zamyka strumień (kolejne wywołanie nic nie robi).
    pub fn zamknij(&self) {
        #[cfg(unix)]
        {
            *self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        #[cfg(windows)]
        {
            *self.potok.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// PID procesu po drugiej stronie połączenia (`serwer = true`: serwer potoku, inaczej klient).
    pub fn pid_drugiej_strony(&self, serwer: bool) -> Option<i32> {
        #[cfg(unix)]
        {
            let _ = serwer;
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::io::AsRawFd;
                let g = self.gniazdo_lock();
                let gniazdo = g.as_ref()?;
                // SAFETY: ucred zerowany jest poprawną wartością przed getsockopt.
                let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
                let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
                // SAFETY: deskryptor jest otwartym gniazdem, wskaźniki poprawne.
                let ok = unsafe {
                    libc::getsockopt(
                        gniazdo.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_PEERCRED,
                        (&mut cred as *mut libc::ucred).cast(),
                        &mut len,
                    )
                };
                if ok == 0 { Some(cred.pid) } else { None }
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        }
        #[cfg(windows)]
        {
            let p = self.potok.lock().unwrap_or_else(|e| e.into_inner());
            let potok = p.as_ref()?;
            if serwer {
                potoki::pid_serwera(potok.uchwyt)
            } else {
                potoki::pid_klienta(potok.uchwyt)
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn gniazdo_lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<std::os::unix::net::UnixStream>>> {
        self.gniazdo.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(unix)]
impl Strumien {
    /// Oddaje deskryptor gniazda z limitem czasu (dla wiązania PyO3: prawdziwy `socket.socket`).
    pub fn przejmij_fd(self) -> Option<(i32, Option<f64>)> {
        use std::os::unix::io::{AsRawFd, IntoRawFd};
        let timeout = self.limit();
        let gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        match Arc::try_unwrap(gniazdo) {
            Ok(stream) => {
                if ustaw_cloexec(stream.as_raw_fd()).is_err() {
                    return None;
                }
                Some((stream.into_raw_fd(), timeout))
            }
            Err(arc) => {
                // SAFETY: deskryptor otwartego gniazda; dup zwraca nowy deskryptor.
                let fd = unsafe { libc::dup(arc.as_raw_fd()) };
                if fd < 0 {
                    return None;
                }
                if ustaw_cloexec(fd).is_err() {
                    // SAFETY: fd jest nowym deskryptorem z dup.
                    unsafe {
                        libc::close(fd);
                    }
                    return None;
                }
                Some((fd, timeout))
            }
        }
    }
}

#[cfg(unix)]
fn czas_polaczenia(czas: f64) -> Result<f64, Blad> {
    let timeout = if 0.05 > czas { 0.05 } else { czas };
    if timeout.is_nan() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Invalid value NaN (not a number)",
        ));
    }
    if timeout.is_infinite() {
        return Err(Blad::komunikat(
            Rodzaj::Przepelnienie,
            "timestamp out of range for platform time_t",
        ));
    }
    Ok(timeout)
}

/// `polacz`: połączenie z kanałem usługi (strumień z recv/sendall/settimeout/close).
pub fn polacz(
    adres_kanalu: &str,
    czas: f64,
    oczekiwany_pid: Option<i64>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Strumien, Blad> {
    #[cfg(unix)]
    {
        let _ = oczekiwany_pid;
        let sciezka = Path::new(adres_kanalu);
        if !sciezka.exists() {
            return Err(blad_kanalu("Komputer Jarva nie działa (brak gniazda usługi)."));
        }
        let timeout = czas_polaczenia(czas)?;
        match polacz_gniazdo(adres_kanalu, timeout, przerwanie) {
            Ok(gniazdo) => Strumien::z_gniazda(gniazdo, Some(timeout)),
            Err(blad) => {
                if blad
                    .zrodlo_systemu()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
                {
                    return Err(blad);
                }
                if let Some(zrodlo) = blad.zrodlo_systemu() {
                    return Err(blad_kanalu(format!(
                        "Kanał Komputera nie odpowiada ({}).",
                        opis_oserror(zrodlo)
                    )));
                }
                Err(blad)
            }
        }
    }
    #[cfg(windows)]
    {
        if czas.is_nan() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "cannot convert float NaN to integer",
            ));
        }
        if czas.is_infinite() {
            return Err(Blad::komunikat(
                Rodzaj::Przepelnienie,
                "cannot convert float infinity to integer",
            ));
        }
        polacz_potok(adres_kanalu, czas, oczekiwany_pid, przerwanie)
    }
}

#[cfg(unix)]
fn ustaw_cloexec(fd: i32) -> io::Result<()> {
    // SAFETY: fcntl na otwartym deskryptorze.
    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flagi < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fcntl na otwartym deskryptorze.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flagi | libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn polacz_gniazdo(
    adres: &str,
    timeout: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<std::os::unix::net::UnixStream, Blad> {
    use std::os::unix::io::FromRawFd;
    let bytes = adres.as_bytes();
    // SAFETY: socket nie przyjmuje wskaźników.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(Blad::bez_sciezki(io::Error::last_os_error()));
    }
    struct Deskryptor(i32);
    impl Drop for Deskryptor {
        fn drop(&mut self) {
            if self.0 >= 0 {
                // SAFETY: zamykamy deskryptor będący własnością tego obiektu.
                unsafe {
                    libc::close(self.0);
                }
            }
        }
    }
    let straz = Deskryptor(fd);
    ustaw_cloexec(fd).map_err(Blad::bez_sciezki)?;
    // SAFETY: fcntl na otwartym deskryptorze.
    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flagi < 0 {
        return Err(Blad::bez_sciezki(io::Error::last_os_error()));
    }
    // SAFETY: fcntl na otwartym deskryptorze.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flagi | libc::O_NONBLOCK) } < 0 {
        return Err(Blad::bez_sciezki(io::Error::last_os_error()));
    }
    // SAFETY: sockaddr_un to struktura C, zerowanie daje poprawną wartość przed wypełnieniem.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    if bytes.len() >= addr.sun_path.len() {
        return Err(Blad::bez_sciezki(io::Error::new(
            io::ErrorKind::InvalidInput,
            "AF_UNIX path too long",
        )));
    }
    for (i, b) in bytes.iter().enumerate() {
        addr.sun_path[i] = *b as libc::c_char;
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        let dlugosc = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as u8;
        addr.sun_len = dlugosc;
    }
    let dlugosc = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    loop {
        // SAFETY: fd jest otwartym gniazdem, addr poprawnie wypełniony.
        let wynik = unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), dlugosc) };
        if wynik == 0 {
            break;
        }
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            przerwanie().map_err(Blad::bez_sciezki)?;
            continue;
        }
        if e.raw_os_error() == Some(libc::EISCONN) {
            break;
        }
        if e.kind() != io::ErrorKind::WouldBlock && e.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(Blad::bez_sciezki(e));
        }
        let deadline = if timeout > 0.0 {
            Some(Instant::now() + Duration::from_secs_f64(timeout))
        } else {
            None
        };
        if !czekaj_fd(fd, libc::POLLOUT, deadline, timeout == 0.0, przerwanie)? {
            if timeout == 0.0 {
                return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EAGAIN)));
            }
            return Err(Blad::bez_sciezki(blad_timeout()));
        }
        let mut blad: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: fd jest otwartym gniazdem, wskaźniki poprawne.
        let ok = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut blad as *mut libc::c_int).cast(),
                &mut len,
            )
        };
        if ok != 0 {
            return Err(Blad::bez_sciezki(io::Error::last_os_error()));
        }
        if blad != 0 {
            return Err(Blad::bez_sciezki(io::Error::from_raw_os_error(blad)));
        }
        break;
    }
    let raw = straz.0;
    std::mem::forget(straz);
    // SAFETY: deskryptor jest połączonym gniazdem i przechodzi na własność UnixStream.
    Ok(unsafe { std::os::unix::net::UnixStream::from_raw_fd(raw) })
}

/// Jeden wiersz (bez końca wiersza) albo to, co przyszło przed zamknięciem połączenia.
/// `recv` woła strumień: zwraca kolejną porcję bajtów (pustą przy końcu).
pub fn czytaj_wiersz<F, E>(mut recv: F, maks: i64) -> Result<Vec<u8>, E>
where
    F: FnMut(usize) -> Result<Vec<u8>, E>,
{
    let mut czesci: Vec<Vec<u8>> = Vec::new();
    let mut razem: i64 = 0;
    while razem < maks {
        let k = recv(BUFOR)?;
        if k.is_empty() {
            break;
        }
        razem += k.len() as i64;
        let ma_koniec = k.contains(&b'\n');
        czesci.push(k);
        if ma_koniec {
            break;
        }
    }
    let mut wynik = Vec::new();
    for czesc in czesci {
        if let Some(i) = czesc.iter().position(|&b| b == b'\n') {
            wynik.extend_from_slice(&czesc[..i]);
            break;
        }
        wynik.extend_from_slice(&czesc);
    }
    Ok(wynik)
}

/// `{x:g}` z Pythona: 6 cyfr znaczących, wykładnik poza -4..6.
fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let ujemny = x < 0.0;
    let abs = x.abs();
    let naukowa = format!("{abs:.5e}");
    let (mantysa, wykladnik) = naukowa.split_once('e').unwrap_or((&naukowa, "0"));
    let wykladnik: i32 = wykladnik.parse().unwrap_or(0);
    let mut cyfry: String = mantysa.chars().filter(|c| *c != '.').collect();
    while cyfry.len() > 1 && cyfry.ends_with('0') {
        cyfry.pop();
    }
    let mut wynik = String::new();
    if ujemny {
        wynik.push('-');
    }
    if !(-4..6).contains(&wykladnik) {
        wynik.push_str(&cyfry[..1]);
        if cyfry.len() > 1 {
            wynik.push('.');
            wynik.push_str(&cyfry[1..]);
        }
        wynik.push('e');
        if wykladnik >= 0 {
            wynik.push('+');
        } else {
            wynik.push('-');
        }
        let e = wykladnik.abs();
        if e < 10 {
            wynik.push('0');
        }
        wynik.push_str(&e.to_string());
    } else if wykladnik >= 0 {
        let pozycja = (wykladnik + 1) as usize;
        if cyfry.len() <= pozycja {
            wynik.push_str(&cyfry);
            for _ in cyfry.len()..pozycja {
                wynik.push('0');
            }
        } else {
            wynik.push_str(&cyfry[..pozycja]);
            wynik.push('.');
            wynik.push_str(&cyfry[pozycja..]);
        }
    } else {
        wynik.push_str("0.");
        for _ in 0..(-wykladnik - 1) {
            wynik.push('0');
        }
        wynik.push_str(&cyfry);
    }
    wynik
}

/// `json.loads` z Pythona dla bajtów: wykrywa BOM UTF-8/16/32, resztę dekoduje jako UTF-8.
fn dekoduj_json(bajty: &[u8]) -> Option<String> {
    if let Some(reszta) = bajty.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(reszta).ok().map(str::to_owned);
    }
    if let Some(reszta) = bajty.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        return dekoduj_utf32(reszta, false);
    }
    if let Some(reszta) = bajty.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        return dekoduj_utf32(reszta, true);
    }
    if let Some(reszta) = bajty.strip_prefix(&[0xFF, 0xFE]) {
        return dekoduj_utf16(reszta, false);
    }
    if let Some(reszta) = bajty.strip_prefix(&[0xFE, 0xFF]) {
        return dekoduj_utf16(reszta, true);
    }
    std::str::from_utf8(bajty).ok().map(str::to_owned)
}

fn dekoduj_utf16(bajty: &[u8], duzy: bool) -> Option<String> {
    if !bajty.len().is_multiple_of(2) {
        return None;
    }
    let jednostki: Vec<u16> = bajty
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            if duzy {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16(&jednostki).ok()
}

fn dekoduj_utf32(bajty: &[u8], duzy: bool) -> Option<String> {
    if !bajty.len().is_multiple_of(4) {
        return None;
    }
    let mut wynik = String::new();
    for c in bajty.as_chunks::<4>().0 {
        let kod = if duzy {
            u32::from_be_bytes([c[0], c[1], c[2], c[3]])
        } else {
            u32::from_le_bytes([c[0], c[1], c[2], c[3]])
        };
        wynik.push(char::from_u32(kod)?);
    }
    Some(wynik)
}

fn parsuj_json(bajty: &[u8]) -> Option<Value> {
    let tekst = dekoduj_json(bajty)?;
    serde_json::from_str(&tekst).ok()
}

/// Jedno polecenie JSON na kanale `ster` i odpowiedź (słownik). `maks`: najdłuższa odpowiedź w bajtach.
pub fn zapytaj(
    adres_kanalu: &str,
    polecenie: &Value,
    czas: f64,
    oczekiwany_pid: Option<i64>,
    maks: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let strumien = polacz(adres_kanalu, czas, oczekiwany_pid, przerwanie)?;
    let wynik = (|| -> Result<Vec<u8>, Blad> {
        strumien.ustaw_timeout(Some(czas))?;
        let tekst = serde_json::to_string(polecenie)
            .map_err(|e| blad_kanalu(format!("Komputer: błąd kodowania polecenia ({e}).")))?;
        let mut dane = tekst.into_bytes();
        dane.push(b'\n');
        strumien.sendall(&dane, przerwanie)?;
        czytaj_wiersz(|n| strumien.recv(n, przerwanie), maks)
    })();
    strumien.zamknij();
    let linia = match wynik {
        Ok(linia) => linia,
        Err(blad) => {
            if let Some(zrodlo) = blad.zrodlo_systemu() {
                if zrodlo.kind() == io::ErrorKind::TimedOut {
                    return Err(blad_kanalu(format!(
                        "Komputer nie odpowiedział w {} s.",
                        format_g(czas)
                    )));
                }
                return Err(blad_kanalu(format!(
                    "Kanał Komputera przerwany ({}).",
                    opis_oserror(zrodlo)
                )));
            }
            return Err(blad);
        }
    };
    let odp = if linia.is_empty() { b"{}".to_vec() } else { linia };
    let wartosc = parsuj_json(&odp).ok_or_else(|| blad_kanalu("Komputer odpowiedział nie po JSON-owemu."))?;
    if wartosc.is_object() {
        Ok(wartosc)
    } else {
        let mut mapa = Map::new();
        mapa.insert("ok".to_owned(), Value::Bool(false));
        mapa.insert("blad".to_owned(), Value::String("zła odpowiedź".to_owned()));
        Ok(Value::Object(mapa))
    }
}

// --------------------------------------------------------------------------- Windows: potoki

#[cfg(windows)]
mod potoki {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA,
        ERROR_OPERATION_ABORTED, ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
        ERROR_SEM_TIMEOUT, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_FAILED, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Security::{GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TokenUser};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, GENERIC_READ, GENERIC_WRITE, OPEN_EXISTING,
        ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject,
    };

    use super::*;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(
            lpname: *const u16,
            dwopenmode: u32,
            dwpipemode: u32,
            nmaxinstances: u32,
            noutbuffersize: u32,
            ninbuffersize: u32,
            ndefaulttimeout: u32,
            lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        ) -> HANDLE;
        fn ConnectNamedPipe(hpipe: HANDLE, lpoverlapped: *mut OVERLAPPED) -> i32;
        fn GetNamedPipeServerProcessId(pipe: HANDLE, serverprocessid: *mut u32) -> i32;
        fn GetNamedPipeClientProcessId(pipe: HANDLE, clientprocessid: *mut u32) -> i32;
        fn WaitNamedPipeW(lpnamedpipename: *const u16, ntimeout: u32) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            sd: *mut *mut c_void,
            sd_size: *mut u32,
        ) -> i32;
    }

    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const PIPE_TYPE_BYTE: u32 = 0;
    const PIPE_READMODE_BYTE: u32 = 0;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 8;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const BLAD_POTOKU: [u32; 4] = [
        ERROR_BROKEN_PIPE,
        ERROR_NO_DATA,
        ERROR_PIPE_NOT_CONNECTED,
        ERROR_OPERATION_ABORTED,
    ];

    fn szeroki(tekst: &str) -> Vec<u16> {
        tekst.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn blad_windows(kod: u32) -> Blad {
        Blad::bez_sciezki(io::Error::from_raw_os_error(kod as i32))
    }

    fn blad_potoku(tekst: &str) -> Blad {
        Blad::bez_sciezki(io::Error::new(io::ErrorKind::BrokenPipe, tekst))
    }

    fn timeout_potoku() -> Blad {
        Blad::bez_sciezki(io::Error::new(
            io::ErrorKind::TimedOut,
            "kanał Komputera: brak danych w terminie",
        ))
    }

    #[derive(Debug)]
    struct Zdarzenie(HANDLE);

    impl Zdarzenie {
        fn nowe() -> io::Result<Self> {
            // SAFETY: CreateEventW nie wymaga wskaźników poza nazwą.
            let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Zdarzenie(h))
        }
    }

    impl Drop for Zdarzenie {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: uchwyt zdarzenia jest własnością tej struktury.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct Nakladanie {
        ov: OVERLAPPED,
        zdarzenie: Zdarzenie,
    }

    impl Nakladanie {
        fn nowe() -> Result<Self, Blad> {
            let zdarzenie = Zdarzenie::nowe().map_err(Blad::bez_sciezki)?;
            let mut ov = OVERLAPPED::default();
            ov.hEvent = zdarzenie.0;
            Ok(Nakladanie { ov, zdarzenie })
        }
    }

    fn czekaj_zdarzenia(
        h: HANDLE,
        deadline: Option<Instant>,
        zero: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, Blad> {
        loop {
            let ms: u32 = if zero {
                0
            } else {
                match deadline {
                    Some(koniec) => {
                        let pozostalo = koniec.saturating_duration_since(Instant::now());
                        if pozostalo.is_zero() {
                            return Ok(false);
                        }
                        pozostalo.as_millis().clamp(1, 100) as u32
                    }
                    None => 100,
                }
            };
            // SAFETY: uchwyt zdarzenia jest poprawny.
            let wynik = unsafe { WaitForSingleObject(h, ms) };
            if wynik == WAIT_OBJECT_0 {
                return Ok(true);
            }
            if wynik == WAIT_TIMEOUT {
                if zero {
                    return Ok(false);
                }
                if deadline.is_some_and(|koniec| Instant::now() >= koniec) {
                    return Ok(false);
                }
                przerwanie().map_err(Blad::bez_sciezki)?;
                continue;
            }
            if wynik == WAIT_FAILED {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            przerwanie().map_err(Blad::bez_sciezki)?;
        }
    }

    fn pid_z_tokenu() -> Option<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: uchwyty i wskaźniki są poprawne.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
        if ok == 0 {
            return None;
        }
        let wynik = (|| {
            let mut n: u32 = 0;
            // SAFETY: GetTokenInformation z pustym buforem zwraca potrzebny rozmiar.
            unsafe {
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut n);
            }
            if n == 0 {
                return None;
            }
            let mut bufor = vec![0u8; n as usize];
            // SAFETY: bufor ma rozmiar n, wskaźniki poprawne.
            let ok = unsafe { GetTokenInformation(token, TokenUser, bufor.as_mut_ptr().cast(), n, &mut n) };
            if ok == 0 {
                return None;
            }
            // SAFETY: TokenUser to struktura, której pierwszym polem jest wskaźnik SID.
            let sid = unsafe { std::ptr::read_unaligned(bufor.as_ptr().cast::<*mut c_void>()) };
            let mut tekst: *mut u16 = std::ptr::null_mut();
            // SAFETY: sid wskazuje poprawny SID, tekst odbierze wskaźnik.
            let ok = unsafe { ConvertSidToStringSidW(sid, &mut tekst) };
            if ok == 0 || tekst.is_null() {
                return None;
            }
            let mut_len = 0usize;
            // SAFETY: tekst to napis zakończony zerem.
            while unsafe { *tekst.add(mut_len) } != 0 {
                mut_len += 1;
            }
            // SAFETY: zakres wskaźnika obejmuje napis i zero.
            let napis = unsafe { std::slice::from_raw_parts(tekst, mut_len) };
            let wynik = String::from_utf16(napis).ok();
            // SAFETY: tekst pochodzi z ConvertSidToStringSidW (LocalAlloc).
            unsafe {
                LocalFree(tekst.cast());
            }
            wynik
        })();
        // SAFETY: token otwarty przez OpenProcessToken.
        unsafe {
            CloseHandle(token);
        }
        wynik
    }

    #[derive(Debug)]
    pub struct Dacl {
        sd: usize,
    }

    impl Dacl {
        pub fn utworz(sid: &str) -> Option<Self> {
            let sddl = szeroki(&format!("D:P(A;;GA;;;{sid})"));
            let mut sd: *mut c_void = std::ptr::null_mut();
            // SAFETY: wskaźniki poprawne, SDDL zakończone zerem.
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut())
            };
            if ok == 0 || sd.is_null() {
                return None;
            }
            Some(Dacl { sd: sd as usize })
        }

        fn atrybuty(&self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.sd as *mut c_void,
                bInheritHandle: 0,
            }
        }
    }

    impl Drop for Dacl {
        fn drop(&mut self) {
            if self.sd != 0 {
                // SAFETY: deskryptor pochodzi z ConvertStringSecurityDescriptorToSecurityDescriptorW.
                unsafe {
                    LocalFree(self.sd as *mut c_void);
                }
            }
        }
    }

    pub fn sid_uzytkownika() -> Option<String> {
        pid_z_tokenu()
    }

    pub fn nowa_instancja(adres: &str, pierwsza: bool, dacl: Option<&Dacl>) -> Result<isize, Blad> {
        let nazwa = szeroki(adres);
        let tryb_otwarcia =
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | if pierwsza { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let tryb = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS;
        let sa = dacl.map(Dacl::atrybuty);
        // SAFETY: wskaźniki są poprawne na czas wywołania.
        let h = unsafe {
            CreateNamedPipeW(
                nazwa.as_ptr(),
                tryb_otwarcia,
                tryb,
                PIPE_UNLIMITED_INSTANCES,
                BUFOR as u32,
                BUFOR as u32,
                0,
                sa.as_ref()
                    .map_or(std::ptr::null(), |a| a as *const SECURITY_ATTRIBUTES),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            // SAFETY: GetLastError nie przyjmuje argumentów.
            let kod = unsafe { GetLastError() };
            if pierwsza && (kod == ERROR_ACCESS_DENIED || kod == ERROR_PIPE_BUSY) {
                return Err(blad_kanalu(format!(
                    "Potok {adres} już istnieje (inna usługa Komputera albo obcy program)."
                )));
            }
            return Err(blad_windows(kod));
        }
        Ok(h as isize)
    }

    pub(super) fn pid_serwera(uchwyt: isize) -> Option<i32> {
        let mut pid: u32 = 0;
        // SAFETY: uchwyt jest otwartym potokiem, wskaźnik poprawny.
        let ok = unsafe { GetNamedPipeServerProcessId(uchwyt as HANDLE, &mut pid) };
        if ok != 0 { Some(pid as i32) } else { None }
    }

    pub(super) fn pid_klienta(uchwyt: isize) -> Option<i32> {
        let mut pid: u32 = 0;
        // SAFETY: uchwyt jest otwartym potokiem, wskaźnik poprawny.
        let ok = unsafe { GetNamedPipeClientProcessId(uchwyt as HANDLE, &mut pid) };
        if ok != 0 { Some(pid as i32) } else { None }
    }

    pub fn zamknij_uchwyt(uchwyt: isize) {
        if uchwyt != 0 && uchwyt != -1 {
            // SAFETY: uchwyt jest własnością wywołującego.
            unsafe {
                CloseHandle(uchwyt as HANDLE);
            }
        }
    }

    pub fn czekaj_na_klienta(
        uchwyt: isize,
        stop: &std::sync::atomic::AtomicBool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<bool>, Blad> {
        let h = uchwyt as HANDLE;
        let nakladanie = Nakladanie::nowe()?;
        // SAFETY: uchwyt potoku i struktura OVERLAPPED są poprawne.
        let ok = unsafe { ConnectNamedPipe(h, &nakladanie.ov as *const OVERLAPPED as *mut OVERLAPPED) };
        if ok == 0 {
            // SAFETY: GetLastError nie przyjmuje argumentów.
            let kod = unsafe { GetLastError() };
            if kod == ERROR_PIPE_CONNECTED {
                return Ok(Some(true));
            }
            if kod != ERROR_IO_PENDING {
                return Ok(Some(false));
            }
        } else {
            return Ok(Some(true));
        }
        loop {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                // SAFETY: anulujemy operację na otwartym uchwycie.
                unsafe {
                    CancelIoEx(h, &nakladanie.ov);
                }
                let mut przniesione: u32 = 0;
                // SAFETY: struktura należy do tej operacji.
                unsafe {
                    GetOverlappedResult(h, &nakladanie.ov, &mut przniesione, 1);
                }
                return Ok(None);
            }
            let signaled = czekaj_zdarzenia(
                nakladanie.zdarzenie.0,
                Some(Instant::now() + Duration::from_millis(500)),
                false,
                przerwanie,
            )?;
            if !signaled {
                continue;
            }
            let mut przniesione: u32 = 0;
            // SAFETY: struktura należy do tej operacji.
            let ok = unsafe { GetOverlappedResult(h, &nakladanie.ov, &mut przniesione, 1) };
            if ok != 0 {
                return Ok(Some(true));
            }
            // SAFETY: GetLastError nie przyjmuje argumentów.
            let kod = unsafe { GetLastError() };
            return Ok(Some(kod == 0 || kod == ERROR_PIPE_CONNECTED));
        }
    }

    pub fn instancja_z_ponowieniem(
        adres: &str,
        dacl: Option<&Dacl>,
        stop: &std::sync::atomic::AtomicBool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Option<isize> {
        for _ in 0..20 {
            if let Ok(h) = nowa_instancja(adres, false, dacl) {
                return Some(h);
            }
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            spij(Duration::from_millis(50), przerwanie).ok()?;
        }
        None
    }

    pub fn polacz_potok(
        adres: &str,
        czas: f64,
        oczekiwany_pid: Option<i64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Strumien, Blad> {
        let nazwa = szeroki(adres);
        let koniec = Instant::now() + Duration::from_secs_f64(czas.max(0.0));
        let mut brak_od: Option<Instant> = None;
        let h = loop {
            let pozostalo = koniec.saturating_duration_since(Instant::now());
            let ms = ((pozostalo.as_millis() as u64).clamp(1, 100)) as u32;
            // SAFETY: nazwa jest zakończona zerem.
            let ok = unsafe { WaitNamedPipeW(nazwa.as_ptr(), ms) };
            let mut kod = 0u32;
            if ok == 0 {
                // SAFETY: GetLastError nie przyjmuje argumentów.
                kod = unsafe { GetLastError() };
            } else {
                // SAFETY: nazwa jest zakończona zerem, wskaźniki poprawne.
                let h = unsafe {
                    CreateFileW(
                        nazwa.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        FILE_FLAG_OVERLAPPED,
                        std::ptr::null_mut(),
                    )
                };
                if h != INVALID_HANDLE_VALUE && !h.is_null() {
                    break h;
                }
                // SAFETY: GetLastError nie przyjmuje argumentów.
                kod = unsafe { GetLastError() };
            }
            let teraz = Instant::now();
            if kod == ERROR_FILE_NOT_FOUND || kod == ERROR_PATH_NOT_FOUND {
                let od = *brak_od.get_or_insert(teraz);
                if teraz.duration_since(od) > Duration::from_millis(300) || teraz >= koniec {
                    return Err(blad_kanalu("Komputer Jarva nie działa (brak kanału usługi)."));
                }
                spij(Duration::from_millis(30), przerwanie)?;
                continue;
            }
            if (kod != ERROR_SEM_TIMEOUT && kod != ERROR_PIPE_BUSY) || teraz >= koniec {
                return Err(blad_kanalu(format!(
                    "Kanał Komputera nie odpowiada ({}).",
                    system::opis_bledu(kod as i32)
                )));
            }
            przerwanie().map_err(Blad::bez_sciezki)?;
        };
        let strumien = Strumien::z_potoku(h as isize, None);
        if let Some(oczekiwany) = oczekiwany_pid {
            let pid = strumien.pid_drugiej_strony(true);
            if pid.map(i64::from) != Some(oczekiwany) {
                strumien.zamknij();
                let pid_tekst = pid.map_or_else(|| "None".to_owned(), |p| p.to_string());
                return Err(blad_kanalu(format!(
                    "Potok Komputera trzyma inny proces (PID {pid_tekst}) niż usługa Jarva (PID {oczekiwany}): połączenie przerwane."
                )));
            }
        }
        let timeout = if czas == 0.0 {
            None
        } else {
            let pozostalo = koniec.saturating_duration_since(Instant::now());
            Some(pozostalo.as_secs_f64().max(0.05))
        };
        strumien.ustaw_timeout(timeout)?;
        Ok(strumien)
    }

    impl Strumien {
        pub(super) fn recv_windows(
            &self,
            n: usize,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Vec<u8>, Blad> {
            let potok = {
                let p = self.potok.lock().unwrap_or_else(|e| e.into_inner());
                match p.as_ref() {
                    Some(x) => Arc::clone(x),
                    None => return Ok(Vec::new()),
                }
            };
            let mut bufor = vec![0u8; n];
            let nakladanie = Nakladanie::nowe()?;
            let mut przeczytane: u32 = 0;
            // SAFETY: uchwyt otwarty, bufor poprawny, OVERLAPPED własny.
            let ok = unsafe {
                ReadFile(
                    potok.uchwyt as HANDLE,
                    bufor.as_mut_ptr(),
                    n as u32,
                    &mut przeczytane,
                    &nakladanie.ov as *const OVERLAPPED as *mut OVERLAPPED,
                )
            };
            if ok == 0 {
                // SAFETY: GetLastError nie przyjmuje argumentów.
                let kod = unsafe { GetLastError() };
                if kod != ERROR_IO_PENDING {
                    if BLAD_POTOKU.contains(&kod) {
                        return Ok(Vec::new());
                    }
                    return Err(blad_windows(kod));
                }
                let timeout = self.limit();
                let zero = timeout == Some(0.0);
                let deadline = timeout
                    .filter(|t| *t > 0.0)
                    .map(|t| Instant::now() + Duration::from_secs_f64(t));
                if !czekaj_zdarzenia(nakladanie.zdarzenie.0, deadline, zero, przerwanie)? {
                    // SAFETY: anulujemy operację na otwartym uchwycie.
                    unsafe {
                        CancelIoEx(potok.uchwyt as HANDLE, &nakladanie.ov);
                    }
                    let mut przniesione: u32 = 0;
                    // SAFETY: struktura należy do tej operacji.
                    unsafe {
                        GetOverlappedResult(potok.uchwyt as HANDLE, &nakladanie.ov, &mut przniesione, 1);
                    }
                    return Err(timeout_potoku());
                }
                let mut przeczytane2: u32 = 0;
                // SAFETY: struktura należy do tej operacji.
                let ok = unsafe { GetOverlappedResult(potok.uchwyt as HANDLE, &nakladanie.ov, &mut przeczytane2, 1) };
                if ok == 0 {
                    // SAFETY: GetLastError nie przyjmuje argumentów.
                    let kod = unsafe { GetLastError() };
                    if BLAD_POTOKU.contains(&kod) {
                        return Ok(Vec::new());
                    }
                    return Err(blad_windows(kod));
                }
                przeczytane = przeczytane2;
            }
            bufor.truncate(przeczytane as usize);
            Ok(bufor)
        }

        pub(super) fn wyslij_windows(
            &self,
            dane: &[u8],
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(), Blad> {
            let potok = {
                let p = self.potok.lock().unwrap_or_else(|e| e.into_inner());
                match p.as_ref() {
                    Some(x) => Arc::clone(x),
                    None => return Err(blad_potoku("kanał Komputera zamknięty")),
                }
            };
            let timeout = self.limit();
            let mut wyslane = 0usize;
            while wyslane < dane.len() {
                let koniec = wyslane + BUFOR.min(dane.len() - wyslane);
                let porcja = &dane[wyslane..koniec];
                let nakladanie = Nakladanie::nowe()?;
                let mut zapisane: u32 = 0;
                // SAFETY: uchwyt otwarty, porcja poprawna, OVERLAPPED własny.
                let ok = unsafe {
                    WriteFile(
                        potok.uchwyt as HANDLE,
                        porcja.as_ptr(),
                        porcja.len() as u32,
                        &mut zapisane,
                        &nakladanie.ov as *const OVERLAPPED as *mut OVERLAPPED,
                    )
                };
                if ok == 0 {
                    // SAFETY: GetLastError nie przyjmuje argumentów.
                    let kod = unsafe { GetLastError() };
                    if kod == ERROR_IO_PENDING {
                        let deadline = timeout.map(|t| {
                            let limit = t.max(30.0);
                            Instant::now() + Duration::from_secs_f64(limit)
                        });
                        if !czekaj_zdarzenia(nakladanie.zdarzenie.0, deadline, false, przerwanie)? {
                            // SAFETY: anulujemy operację na otwartym uchwycie.
                            unsafe {
                                CancelIoEx(potok.uchwyt as HANDLE, &nakladanie.ov);
                            }
                            let mut przniesione: u32 = 0;
                            // SAFETY: struktura należy do tej operacji.
                            unsafe {
                                GetOverlappedResult(potok.uchwyt as HANDLE, &nakladanie.ov, &mut przniesione, 1);
                            }
                            return Err(timeout_potoku());
                        }
                        let mut zapisane2: u32 = 0;
                        // SAFETY: struktura należy do tej operacji.
                        let ok =
                            unsafe { GetOverlappedResult(potok.uchwyt as HANDLE, &nakladanie.ov, &mut zapisane2, 1) };
                        if ok == 0 {
                            // SAFETY: GetLastError nie przyjmuje argumentów.
                            let kod = unsafe { GetLastError() };
                            if BLAD_POTOKU.contains(&kod) {
                                return Err(blad_potoku("kanał Komputera zamknięty"));
                            }
                            return Err(blad_potoku(&format!("kanał Komputera: błąd zapisu {kod}")));
                        }
                        zapisane = zapisane2;
                    } else if BLAD_POTOKU.contains(&kod) {
                        return Err(blad_potoku("kanał Komputera zamknięty"));
                    } else {
                        return Err(blad_windows(kod));
                    }
                }
                if zapisane == 0 {
                    return Err(blad_potoku("kanał Komputera: błąd zapisu 0"));
                }
                wyslane += zapisane as usize;
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
pub use potoki::{
    Dacl, czekaj_na_klienta, instancja_z_ponowieniem, nowa_instancja, polacz_potok, sid_uzytkownika, zamknij_uchwyt,
};

#[cfg(test)]
mod testy {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::testowe::Katalog;

    fn bez_przerwania() -> io::Result<()> {
        Ok(())
    }

    #[cfg(unix)]
    fn polacz_serwer(
        adres: &str,
        obsluz: impl Fn(&Strumien) + Send + Sync + 'static,
    ) -> (Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let gniazdo = Arc::new(Gniazdo::utworz(adres).unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        let obsluz = Arc::new(obsluz);
        let watek = std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                let mut przerwanie = bez_przerwania;
                match gniazdo.przyjmij(&mut przerwanie) {
                    Ok(Some(strumien)) => {
                        (*obsluz)(&strumien);
                        strumien.zamknij();
                    }
                    Ok(None) => continue,
                    Err(_) => break,
                }
            }
        });
        (stop, watek)
    }

    #[test]
    fn skrot_jak_nadzorca_i_adresy() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        std::fs::create_dir_all(&root).unwrap();
        let skrot1 = skrot(&root).unwrap();
        assert_eq!(skrot1.len(), 16);
        assert!(skrot1.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(skrot(&root).unwrap(), skrot1);
        let inny = t.sciezka().join("inny");
        std::fs::create_dir_all(&inny).unwrap();
        assert_ne!(skrot(&inny).unwrap(), skrot1);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, t.sciezka().join("link")).unwrap();
            assert_eq!(skrot(&t.sciezka().join("link")).unwrap(), skrot1);
        }
        let cua = adres(&root, "cua").unwrap();
        let ster = adres(&root, "ster").unwrap();
        if WINDOWS {
            assert_eq!(cua, format!(r"\\.\pipe\jarvo-komputer-cua-{skrot1}"));
            assert!(ster.ends_with(&format!("jarvo-komputer-ster-{skrot1}")));
        } else {
            assert_eq!(
                cua,
                root.join("stan").join("komputer").join("cua.sock").to_string_lossy()
            );
        }
        let blad = adres(&root, "inny").unwrap_err();
        assert_eq!(blad.to_string(), "inny");
    }

    #[test]
    fn katalog_stanu_i_dluga_sciezka_gniazda() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        assert_eq!(katalog_stanu(&root), root.join("stan").join("komputer"));
        assert_eq!(katalog_stanu(Path::new(".")), PathBuf::from("stan").join("komputer"));
        #[cfg(unix)]
        {
            let dlugi = PathBuf::from("/tmp").join("k".repeat(120));
            let adres = adres(&dlugi, "cua").unwrap();
            assert!(dlugosc_bajtow_sciezki(Path::new(&adres)) <= MAKS_GNIAZDA);
            assert!(adres.contains(&format!("jarvo-{}-", uid_uzytkownika())));
        }
    }

    #[test]
    fn pid_uslugi_czyta_stan() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        assert!(pid_uslugi(&root).is_none());
        let katalog = katalog_stanu(&root);
        std::fs::create_dir_all(&katalog).unwrap();
        let p = katalog.join("usluga.json");
        std::fs::write(&p, "{\"pid\": 1234}").unwrap();
        assert_eq!(pid_uslugi(&root), Some(serde_json::json!(1234)));
        std::fs::write(&p, "{\"pid\": true}").unwrap();
        assert_eq!(pid_uslugi(&root), Some(serde_json::json!(true)));
        std::fs::write(&p, "{\"pid\": 0}").unwrap();
        assert!(pid_uslugi(&root).is_none());
        std::fs::write(&p, "zepsute").unwrap();
        assert!(pid_uslugi(&root).is_none());
        std::fs::write(&p, "[1, 2]").unwrap();
        assert!(pid_uslugi(&root).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn przygotuj_katalog_gniazda_wlasciciel_i_stare_gniazdo() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let sciezka = katalog_stanu(&root).join("cua.sock");
        przygotuj_katalog_gniazda(&sciezka).unwrap();
        let katalog = sciezka.parent().unwrap();
        assert_eq!(std::fs::metadata(katalog).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::write(&sciezka, "stare").unwrap();
        przygotuj_katalog_gniazda(&sciezka).unwrap();
        assert!(!sciezka.exists());
        std::fs::write(&sciezka, "stare2").unwrap();
        usun_gniazdo(sciezka.to_str().unwrap());
        assert!(!sciezka.exists());
        usun_gniazdo(sciezka.to_str().unwrap());
        let inny = t.sciezka().join("prawdziwy");
        std::fs::create_dir_all(&inny).unwrap();
        let link = t.sciezka().join("link");
        std::os::unix::fs::symlink(&inny, &link).unwrap();
        let blad = przygotuj_katalog_gniazda(&link.join("cua.sock")).unwrap_err();
        assert!(blad.to_string().contains("nie należy do bieżącego użytkownika"));
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Kanalu,
                ..
            }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn polacz_i_zapytaj_przez_serwer() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let adres = adres(&root, "ster").unwrap();
        let (stop, watek) = polacz_serwer(&adres, |s| {
            let mut przerwanie = bez_przerwania;
            let linia = czytaj_wiersz(|n| s.recv(n, &mut przerwanie), 1 << 20).unwrap();
            let polecenie: Value = serde_json::from_slice(&linia).unwrap_or(Value::Null);
            let pid = s.pid_drugiej_strony(false);
            let odp = serde_json::json!({"ok": true, "echo": polecenie, "pid": pid});
            let mut dane = serde_json::to_vec(&odp).unwrap();
            dane.push(b'\n');
            s.sendall(&dane, &mut przerwanie).unwrap();
        });
        let mut przerwanie = bez_przerwania;
        let odp = zapytaj(
            &adres,
            &serde_json::json!({"polecenie": "stan", "i": 1}),
            5.0,
            None,
            1 << 20,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(odp["ok"], serde_json::json!(true));
        assert_eq!(odp["echo"], serde_json::json!({"polecenie": "stan", "i": 1}));
        #[cfg(target_os = "linux")]
        assert_eq!(odp["pid"], serde_json::json!(std::process::id()));
        let meta = std::fs::metadata(&adres).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let katalog = Path::new(&adres).parent().unwrap();
        assert_eq!(std::fs::metadata(katalog).unwrap().permissions().mode() & 0o777, 0o700);
        stop.store(true, Ordering::Relaxed);
        watek.join().unwrap();
        std::fs::remove_file(&adres).unwrap();
        let blad = zapytaj(
            &adres,
            &serde_json::json!({"polecenie": "stan"}),
            1.0,
            None,
            1 << 20,
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(blad.to_string(), "Komputer Jarva nie działa (brak gniazda usługi).");
    }

    #[cfg(unix)]
    #[test]
    fn odczyt_i_zapis_naraz_na_strumieniu() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let adres = adres(&root, "cua").unwrap();
        let (stop, watek) = polacz_serwer(&adres, |s| {
            let mut przerwanie = bez_przerwania;
            loop {
                let dane = s.recv(65536, &mut przerwanie).unwrap();
                if dane.is_empty() {
                    break;
                }
                s.sendall(&dane, &mut przerwanie).unwrap();
            }
        });
        let mut przerwanie = bez_przerwania;
        let strumien = Arc::new(polacz(&adres, 5.0, None, &mut przerwanie).unwrap());
        let odczyt = {
            let s = Arc::clone(&strumien);
            std::thread::spawn(move || {
                let mut p = bez_przerwania;
                s.recv(64, &mut p).unwrap()
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        strumien.sendall(b"abc\n", &mut przerwanie).unwrap();
        assert_eq!(odczyt.join().unwrap(), b"abc\n");
        strumien.zamknij();
        stop.store(true, Ordering::Relaxed);
        watek.join().unwrap();
    }

    #[test]
    fn czytaj_wiersz_dzieli_i_konczy() {
        let mut porcje = vec![b"abc".to_vec(), b"def\nghi".to_vec()];
        let mut wywolania = 0;
        let wynik: Result<Vec<u8>, ()> = czytaj_wiersz(
            |_| {
                wywolania += 1;
                Ok(porcje.remove(0))
            },
            1 << 20,
        );
        assert_eq!(wynik.unwrap(), b"abcdef");
        assert_eq!(wywolania, 2);
        let mut porcje = vec![b"abc".to_vec()];
        let wynik: Result<Vec<u8>, ()> = czytaj_wiersz(
            |_| {
                Ok(if porcje.is_empty() {
                    Vec::new()
                } else {
                    porcje.remove(0)
                })
            },
            1 << 20,
        );
        assert_eq!(wynik.unwrap(), b"abc");
        let mut wywolania = 0;
        let wynik: Result<Vec<u8>, ()> = czytaj_wiersz(
            |_| {
                wywolania += 1;
                Ok(b"x".to_vec())
            },
            -1,
        );
        assert!(wynik.unwrap().is_empty());
        assert_eq!(wywolania, 0);
        let wynik: Result<Vec<u8>, ()> = czytaj_wiersz(|_| Ok(b"abc\nreszta".to_vec()), 1 << 20);
        assert_eq!(wynik.unwrap(), b"abc");
    }

    #[cfg(unix)]
    #[test]
    fn zapytaj_bledy_i_timeout() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let adres = adres(&root, "ster").unwrap();
        let (stop, watek) = polacz_serwer(&adres, |s| {
            let mut przerwanie = bez_przerwania;
            let _ = czytaj_wiersz(|n| s.recv(n, &mut przerwanie), 1 << 20);
            let _ = s.sendall(b"nie-json\n", &mut przerwanie);
        });
        let mut przerwanie = bez_przerwania;
        let blad = zapytaj(
            &adres,
            &serde_json::json!({"polecenie": "stan"}),
            5.0,
            None,
            1 << 20,
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(blad.to_string(), "Komputer odpowiedział nie po JSON-owemu.");
        stop.store(true, Ordering::Relaxed);
        watek.join().unwrap();

        let (stop, watek) = polacz_serwer(&adres, |s| {
            let mut przerwanie = bez_przerwania;
            let _ = czytaj_wiersz(|n| s.recv(n, &mut przerwanie), 1 << 20);
            let _ = s.sendall(b"[1, 2]\n", &mut przerwanie);
        });
        let odp = zapytaj(
            &adres,
            &serde_json::json!({"polecenie": "stan"}),
            5.0,
            None,
            1 << 20,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(odp, serde_json::json!({"ok": false, "blad": "zła odpowiedź"}));
        stop.store(true, Ordering::Relaxed);
        watek.join().unwrap();

        let (stop, watek) = polacz_serwer(&adres, |s| {
            let mut przerwanie = bez_przerwania;
            let _ = czytaj_wiersz(|n| s.recv(n, &mut przerwanie), 1 << 20);
            std::thread::sleep(Duration::from_millis(300));
            let _ = s.sendall(b"{}\n", &mut przerwanie);
        });
        let blad = zapytaj(
            &adres,
            &serde_json::json!({"polecenie": "stan"}),
            0.1,
            None,
            1 << 20,
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(blad.to_string(), "Komputer nie odpowiedział w 0.1 s.");
        stop.store(true, Ordering::Relaxed);
        watek.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn czekanie_przerywalne_sygnalem() {
        use std::os::unix::net::UnixStream;
        let (a, _b) = UnixStream::pair().unwrap();
        let strumien = Strumien::z_gniazda(a, None).unwrap();
        let mut przerwane = false;
        let mut przerwanie = || {
            if przerwane {
                Ok(())
            } else {
                przerwane = true;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        let blad = strumien.recv(10, &mut przerwanie).unwrap_err();
        assert!(
            blad.zrodlo_systemu()
                .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
        );
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(spij(Duration::from_secs(5), &mut przerwanie).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn strumien_timeout_i_shutdown() {
        use std::io::Read;
        use std::os::unix::net::UnixStream;
        let (a, mut b) = UnixStream::pair().unwrap();
        let strumien = Strumien::z_gniazda(a, Some(0.05)).unwrap();
        let mut przerwanie = bez_przerwania;
        let blad = strumien.recv(10, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::TimedOut)
        );
        assert!(strumien.ustaw_timeout(Some(-1.0)).is_err());
        strumien.ustaw_timeout(None).unwrap();
        strumien.shutdown(libc::SHUT_WR).unwrap();
        b.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut bufor = [0u8; 1];
        assert_eq!(b.read(&mut bufor).unwrap(), 0);
        strumien.zamknij();
    }

    #[test]
    fn format_liczby_g() {
        assert_eq!(format_g(5.0), "5");
        assert_eq!(format_g(1.0), "1");
        assert_eq!(format_g(0.5), "0.5");
        assert_eq!(format_g(10.0), "10");
        assert_eq!(format_g(0.001), "0.001");
        assert_eq!(format_g(0.00001), "1e-05");
        assert_eq!(format_g(1_000_000.0), "1e+06");
        assert_eq!(format_g(1_234_567.0), "1.23457e+06");
        assert_eq!(format_g(0.0), "0");
    }

    #[test]
    fn katalog_tymczasowy_wybor() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("plik");
        std::fs::write(&plik, b"x").unwrap();
        let brak = t.sciezka().join("brak");
        let ok = t.sciezka().join("ok");
        std::fs::create_dir_all(&ok).unwrap();
        let wynik = wybierz_katalog_tymczasowy(&[brak, plik, ok.clone()]).unwrap();
        assert_eq!(
            wynik,
            system::pathlib(system::abspath(ok.as_os_str()).unwrap().as_os_str())
        );
        let blad = wybierz_katalog_tymczasowy(&[]).unwrap_err();
        assert_eq!(blad.to_string(), "No usable temporary directory found in []");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakPliku,
                ..
            }
        ));
        assert!(katalog_tymczasowy().unwrap().is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn przejmij_fd_gniazda() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let strumien = Strumien::z_gniazda(a, Some(1.5)).unwrap();
        let (fd, timeout) = strumien.przejmij_fd().unwrap();
        assert_eq!(timeout, Some(1.5));
        // SAFETY: fd jest otwartym deskryptorem.
        let flagi = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        assert!(flagi >= 0);
        assert_ne!(flagi & libc::FD_CLOEXEC, 0);
        // SAFETY: zamykamy deskryptor przejęty z testu.
        unsafe {
            libc::close(fd);
        }
    }

    #[cfg(unix)]
    #[test]
    fn polacz_odrzuca_niepoprawny_czas() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        std::fs::create_dir_all(&root).unwrap();
        let adres = adres(&root, "ster").unwrap();
        std::fs::create_dir_all(Path::new(&adres).parent().unwrap()).unwrap();
        std::fs::write(&adres, b"nie gniazdo").unwrap();
        let mut przerwanie = bez_przerwania;
        let nan = polacz(&adres, f64::NAN, None, &mut przerwanie).unwrap_err();
        assert_eq!(nan.to_string(), "Invalid value NaN (not a number)");
        assert!(matches!(
            nan,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let inf = polacz(&adres, f64::INFINITY, None, &mut przerwanie).unwrap_err();
        assert_eq!(inf.to_string(), "timestamp out of range for platform time_t");
        assert!(matches!(
            inf,
            Blad::Komunikat {
                rodzaj: Rodzaj::Przepelnienie,
                ..
            }
        ));
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let strumien = Strumien::z_gniazda(a, None).unwrap();
        assert_eq!(
            strumien.ustaw_timeout(Some(f64::NAN)).unwrap_err().to_string(),
            "Invalid value NaN (not a number)"
        );
        assert_eq!(
            strumien.ustaw_timeout(Some(f64::INFINITY)).unwrap_err().to_string(),
            "timestamp out of range for platform time_t"
        );
        assert_eq!(
            strumien.ustaw_timeout(Some(-1.0)).unwrap_err().to_string(),
            "Timeout value out of range"
        );
        assert_eq!(
            strumien.ustaw_timeout(Some(f64::NEG_INFINITY)).unwrap_err().to_string(),
            "timestamp out of range for platform time_t"
        );
    }
}
