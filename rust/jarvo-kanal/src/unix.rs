//! Transport kanału na POSIX: gniazdo AF_UNIX i ramki `multiprocessing.connection` (`!i`, `-1` i `!Q`).

use std::ffi::c_void;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::system;
use jarvo_logika_instalacji::nadzorca::{BladPol, Polaczenie, Przerwanie, Sluchacz, TAKT_KANALU};

const BUFSIZE: usize = 65_536;
const PROG_SCALENIA: usize = 16_384;

/// Wypełnia bufor losowymi bajtami z generatora systemu (getrandom/getentropy, zapasowo /dev/urandom).
pub(super) fn wypelnij_losowe(bajty: &mut [u8]) -> Result<(), String> {
    if bajty.is_empty() {
        return Ok(());
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut od = 0usize;
        while od < bajty.len() {
            // SAFETY: wskaźnik i długość opisują niezapisaną część bufora, getrandom wypełnia ją bajtami.
            let n = unsafe { libc::getrandom(bajty[od..].as_mut_ptr().cast::<c_void>(), bajty.len() - od, 0) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if e.raw_os_error() == Some(libc::ENOSYS) {
                    return z_urandom(bajty);
                }
                return Err(e.to_string());
            }
            if n == 0 {
                return Err("getrandom nie zwrócił bajtów".to_owned());
            }
            od += n as usize;
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let mut od = 0usize;
        while od < bajty.len() {
            let porcja = (bajty.len() - od).min(256);
            // SAFETY: getentropy ma limit 256 bajtów, wskaźnik i długość opisują zapisywalną porcję bufora.
            let r = unsafe { libc::getentropy(bajty[od..].as_mut_ptr().cast::<c_void>(), porcja) };
            if r != 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.to_string());
            }
            od += porcja;
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        z_urandom(bajty)
    }
}

#[cfg(not(target_os = "macos"))]
fn z_urandom(bajty: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    let mut plik = fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    plik.read_exact(bajty).map_err(|e| e.to_string())
}

/// `sockaddr_un` z adresem gniazda (ścieżka systemu plików, bez zer w środku).
fn sockaddr_un(adres: &str) -> Result<(libc::sockaddr_un, libc::socklen_t), BladPol> {
    let bajty = adres.as_bytes();
    // SAFETY: sockaddr_un to struktura C z polami całkowitymi i tablicą znaków; zerujemy ją i wypełniamy.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bajty.len() >= addr.sun_path.len() {
        return Err(BladPol::Ose("AF_UNIX path too long".to_owned()));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, b) in bajty.iter().enumerate() {
        addr.sun_path[i] = *b as libc::c_char;
    }
    let dlugosc = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bajty.len() + 1) as libc::socklen_t;
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = dlugosc as u8;
    }
    Ok((addr, dlugosc))
}

/// Nazwa wyjątku Pythona dla błędu systemu (jak `type(e).__name__` w oryginale).
fn nazwa_wyjatku(e: &io::Error) -> &'static str {
    if system::odmowa_dostepu(e) {
        return "PermissionError";
    }
    if let Some(kod) = e.raw_os_error() {
        if kod == libc::ENOENT {
            return "FileNotFoundError";
        }
        if kod == libc::ENOTDIR {
            return "NotADirectoryError";
        }
        if kod == libc::EISDIR {
            return "IsADirectoryError";
        }
        if kod == libc::EEXIST {
            return "FileExistsError";
        }
        if kod == libc::ECHILD {
            return "ChildProcessError";
        }
        if kod == libc::ECONNABORTED {
            return "ConnectionAbortedError";
        }
        if kod == libc::ECONNREFUSED {
            return "ConnectionRefusedError";
        }
        if kod == libc::ECONNRESET {
            return "ConnectionResetError";
        }
        if kod == libc::EINTR {
            return "InterruptedError";
        }
        if kod == libc::EPIPE {
            return "BrokenPipeError";
        }
        if kod == libc::ESRCH {
            return "ProcessLookupError";
        }
        if kod == libc::ETIMEDOUT {
            return "TimeoutError";
        }
        if kod == libc::EAGAIN || kod == libc::EWOULDBLOCK || kod == libc::EINPROGRESS {
            return "BlockingIOError";
        }
    }
    match e.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::WouldBlock => "BlockingIOError",
        io::ErrorKind::TimedOut => "TimeoutError",
        io::ErrorKind::ConnectionRefused => "ConnectionRefusedError",
        io::ErrorKind::ConnectionReset => "ConnectionResetError",
        io::ErrorKind::ConnectionAborted => "ConnectionAbortedError",
        io::ErrorKind::BrokenPipe => "BrokenPipeError",
        io::ErrorKind::Interrupted => "InterruptedError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        _ => "OSError",
    }
}

fn blad_os(e: io::Error) -> BladPol {
    let nazwa = nazwa_wyjatku(&e);
    match nazwa {
        "TimeoutError" => BladPol::Timeout,
        "OSError" => BladPol::Ose(e.to_string()),
        inna => BladPol::Inny(inna.to_owned()),
    }
}

fn zapisz_cala(fd: libc::c_int, mut dane: &[u8]) -> Result<(), BladPol> {
    while !dane.is_empty() {
        // SAFETY: deskryptor należy do otwartego gniazda, a bufor ma długość dane.len().
        let n = unsafe { libc::write(fd, dane.as_ptr().cast::<c_void>(), dane.len()) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(blad_os(e));
        }
        if n == 0 {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        let przyslane = n as usize;
        if przyslane > dane.len() {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        dane = &dane[przyslane..];
    }
    Ok(())
}

fn czytaj_dokladnie(fd: libc::c_int, dlugosc: usize) -> Result<Vec<u8>, BladPol> {
    let mut wynik = vec![0u8; dlugosc];
    let mut od = 0usize;
    while od < dlugosc {
        // SAFETY: deskryptor gniazda i zapisywalna reszta bufora o podanej długości.
        let n = unsafe { libc::read(fd, wynik[od..].as_mut_ptr().cast::<c_void>(), dlugosc - od) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(blad_os(e));
        }
        if n == 0 {
            if od == 0 {
                return Err(BladPol::Eof);
            }
            return Err(BladPol::Ose("got end of file during message".to_owned()));
        }
        od += n as usize;
    }
    Ok(wynik)
}

#[derive(Debug)]
struct PolaczenieUniksowe {
    gniazdo: UnixStream,
    zamkniete: AtomicBool,
    nieczytelne: AtomicBool,
}

impl PolaczenieUniksowe {
    fn nowy(gniazdo: UnixStream) -> Self {
        PolaczenieUniksowe {
            gniazdo,
            zamkniete: AtomicBool::new(false),
            nieczytelne: AtomicBool::new(false),
        }
    }

    fn sprawdz_zamkniete(&self) -> Result<(), BladPol> {
        if self.zamkniete.load(Ordering::SeqCst) {
            Err(BladPol::Ose("handle is closed".to_owned()))
        } else {
            Ok(())
        }
    }

    fn sprawdz_czytelne(&self) -> Result<(), BladPol> {
        self.sprawdz_zamkniete()?;
        if self.nieczytelne.load(Ordering::SeqCst) {
            Err(BladPol::Ose("connection is write-only".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl Polaczenie for PolaczenieUniksowe {
    fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
        self.sprawdz_zamkniete()?;
        let fd = self.gniazdo.as_raw_fd();
        let dlugosc = dane.len() as u64;
        if dlugosc > 0x7fff_ffff {
            zapisz_cala(fd, &(-1i32).to_be_bytes())?;
            zapisz_cala(fd, &dlugosc.to_be_bytes())?;
            zapisz_cala(fd, dane)?;
        } else {
            let naglowek = (dlugosc as u32).to_be_bytes();
            if dane.len() > PROG_SCALENIA {
                zapisz_cala(fd, &naglowek)?;
                zapisz_cala(fd, dane)?;
            } else {
                let mut bufor = Vec::with_capacity(4 + dane.len());
                bufor.extend_from_slice(&naglowek);
                bufor.extend_from_slice(dane);
                zapisz_cala(fd, &bufor)?;
            }
        }
        Ok(())
    }

    fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
        self.sprawdz_czytelne()?;
        let fd = self.gniazdo.as_raw_fd();
        let naglowek = czytaj_dokladnie(fd, 4)?;
        let pierwszy = i32::from_be_bytes([naglowek[0], naglowek[1], naglowek[2], naglowek[3]]);
        let rozmiar: u64 = if pierwszy == -1 {
            let osiem = czytaj_dokladnie(fd, 8)?;
            u64::from_be_bytes([
                osiem[0], osiem[1], osiem[2], osiem[3], osiem[4], osiem[5], osiem[6], osiem[7],
            ])
        } else if pierwszy < 0 {
            return Ok(Vec::new());
        } else {
            pierwszy as u64
        };
        if let Some(maksimum) = maks
            && rozmiar > maksimum as u64
        {
            self.nieczytelne.store(true, Ordering::SeqCst);
            return Err(BladPol::Ose("bad message length".to_owned()));
        }
        let mut wynik = Vec::with_capacity(rozmiar.min(BUFSIZE as u64) as usize);
        if rozmiar == 0 {
            return Ok(wynik);
        }
        let mut bufor = vec![0u8; rozmiar.min(BUFSIZE as u64) as usize];
        let mut pozostalo = rozmiar;
        while pozostalo > 0 {
            let porcja = pozostalo.min(bufor.len() as u64) as usize;
            // SAFETY: deskryptor gniazda i zapisywalny bufor porcji o podanej długości.
            let n = unsafe { libc::read(fd, bufor.as_mut_ptr().cast::<c_void>(), porcja) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(blad_os(e));
            }
            if n == 0 {
                if pozostalo == rozmiar {
                    return Err(BladPol::Eof);
                }
                return Err(BladPol::Ose("got end of file during message".to_owned()));
            }
            wynik.extend_from_slice(&bufor[..n as usize]);
            pozostalo -= n as u64;
        }
        Ok(wynik)
    }

    fn poll(&self, timeout: f64) -> Result<bool, BladPol> {
        self.sprawdz_czytelne()?;
        if timeout.is_nan() {
            return Err(BladPol::Wartosc("timeout".to_owned()));
        }
        let fd = self.gniazdo.as_raw_fd();
        let nieskonczony = timeout.is_infinite() && timeout > 0.0;
        let koniec = if timeout.is_finite() && timeout > 0.0 {
            Some(Instant::now() + Duration::from_secs_f64(timeout.min(1.0e9)))
        } else {
            None
        };
        loop {
            let ms = match koniec {
                Some(koniec) => {
                    let pozostalo = koniec.saturating_duration_since(Instant::now());
                    if pozostalo.is_zero() {
                        return Ok(false);
                    }
                    let ms = (pozostalo.as_secs_f64() * 1000.0).ceil();
                    ms.min(f64::from(i32::MAX)) as i32
                }
                None if nieskonczony => -1,
                None => 0,
            };
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pollfd wskazuje na otwarty deskryptor gniazda; pytamy o jeden wpis.
            let gotowe = unsafe { libc::poll(&mut pfd, 1, ms) };
            if gotowe < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(blad_os(e));
            }
            if gotowe > 0 {
                return Ok(true);
            }
            if koniec.is_none() && !nieskonczony {
                return Ok(false);
            }
            if let Some(koniec) = koniec
                && Instant::now() >= koniec
            {
                return Ok(false);
            }
        }
    }

    fn close(&self) -> Result<(), BladPol> {
        if self.zamkniete.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let _ = self.gniazdo.shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

#[derive(Debug)]
struct SluchaczUniksowy {
    adres: String,
    gniazdo: Mutex<Option<UnixListener>>,
}

pub(super) fn nowy_sluchacz(adres: &str, rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
    if rodzina == "AF_PIPE" {
        return Err(Blad::komunikat(Rodzaj::System, "AF_PIPE jest tylko na Windows"));
    }
    let sciezka = Path::new(adres);
    // SAFETY: umask nie przyjmuje wskaźników; przywracamy poprzednią maskę procesu po bind.
    let stara_maska = unsafe { libc::umask(0o177) };
    let wynik = UnixListener::bind(sciezka);
    // SAFETY: umask przyjmuje tylko wartość maski i nie zmienia pamięci.
    unsafe { libc::umask(stara_maska) };
    let gniazdo = wynik.map_err(|e| Blad::systemu(e, sciezka))?;
    fs::set_permissions(sciezka, fs::Permissions::from_mode(0o600)).map_err(|e| Blad::systemu(e, sciezka))?;
    gniazdo.set_nonblocking(true).map_err(|e| Blad::systemu(e, sciezka))?;
    Ok(Box::new(SluchaczUniksowy {
        adres: adres.to_owned(),
        gniazdo: Mutex::new(Some(gniazdo)),
    }))
}

impl Sluchacz for SluchaczUniksowy {
    fn accept(&self) -> Result<Option<Box<dyn Polaczenie>>, BladPol> {
        let gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
        let Some(gniazdo) = gniazdo.as_ref() else {
            return Err(BladPol::Ose("listener is closed".to_owned()));
        };
        let fd = gniazdo.as_raw_fd();
        let koniec = Instant::now() + Duration::from_secs_f64(TAKT_KANALU);
        loop {
            let pozostalo = koniec.saturating_duration_since(Instant::now());
            if pozostalo.is_zero() {
                return Ok(None);
            }
            let ms = (pozostalo.as_secs_f64() * 1000.0).ceil().min(f64::from(i32::MAX)) as i32;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pollfd wskazuje na otwarty deskryptor słuchacza; pytamy o jeden wpis.
            let gotowe = unsafe { libc::poll(&mut pfd, 1, ms.max(1)) };
            if gotowe < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(BladPol::Ose(e.to_string()));
            }
            if gotowe == 0 {
                continue;
            }
            match gniazdo.accept() {
                Ok((strumien, _)) => {
                    strumien
                        .set_nonblocking(false)
                        .map_err(|e| BladPol::Ose(e.to_string()))?;
                    return Ok(Some(Box::new(PolaczenieUniksowe::nowy(strumien))));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(BladPol::Ose(e.to_string())),
            }
        }
    }

    fn close(&self) -> Result<(), BladPol> {
        let gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).take();
        if gniazdo.is_some() {
            drop(gniazdo);
            let _ = fs::remove_file(&self.adres);
        }
        Ok(())
    }

    fn dacl(&self) -> bool {
        true
    }
}

pub(super) fn polacz_kanal(
    adres: &str,
    rodzina: &str,
    limit: f64,
    przerwanie: &dyn Przerwanie,
) -> Result<Box<dyn Polaczenie>, BladPol> {
    if rodzina == "AF_PIPE" {
        return Err(BladPol::Ose("AF_PIPE jest tylko na Windows".to_owned()));
    }
    let (addr, dlugosc) = sockaddr_un(adres)?;
    // SAFETY: socket() zwraca nowy deskryptor albo -1; własność przejmuje OwnedFd.
    let surowy = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if surowy < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: surowy jest poprawnym deskryptorem zwróconym przez socket().
    let wlasnosc = unsafe { OwnedFd::from_raw_fd(surowy) };
    let fd = wlasnosc.as_raw_fd();
    // SAFETY: fcntl czyta flagi otwartego deskryptora.
    let flagi_fd = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flagi_fd < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: ustawiamy FD_CLOEXEC na otwartym deskryptorze.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flagi_fd | libc::FD_CLOEXEC) } < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: fcntl czyta flagi otwartego deskryptora.
    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flagi < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: ustawiamy O_NONBLOCK na otwartym deskryptorze.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flagi | libc::O_NONBLOCK) } < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    let limit = if limit.is_nan() { 0.05 } else { limit.clamp(0.05, 1.0e9) };
    let koniec = Instant::now() + Duration::from_secs_f64(limit);
    let mut polaczone = false;
    while !polaczone {
        if przerwanie.sprawdz().is_err() {
            return Err(BladPol::Inny("KeyboardInterrupt".to_owned()));
        }
        // SAFETY: addr i dlugosc opisują sockaddr_un, a fd jest otwartym gniazdem.
        let r = unsafe {
            libc::connect(
                fd,
                (&addr as *const libc::sockaddr_un).cast::<libc::sockaddr>(),
                dlugosc,
            )
        };
        if r == 0 {
            break;
        }
        let e = io::Error::last_os_error();
        let kod = e.raw_os_error().unwrap_or(0);
        if kod == libc::EINTR {
            if Instant::now() >= koniec {
                return Err(BladPol::Timeout);
            }
            continue;
        }
        if kod == libc::EISCONN {
            break;
        }
        if kod == libc::EAGAIN || kod == libc::EWOULDBLOCK {
            return Err(BladPol::Inny("BlockingIOError".to_owned()));
        }
        if kod != libc::EINPROGRESS && kod != libc::EALREADY {
            return Err(blad_os(e));
        }
        loop {
            if przerwanie.sprawdz().is_err() {
                return Err(BladPol::Inny("KeyboardInterrupt".to_owned()));
            }
            let pozostalo = koniec.saturating_duration_since(Instant::now());
            if pozostalo.is_zero() {
                return Err(BladPol::Timeout);
            }
            let ms = (pozostalo.as_secs_f64() * 1000.0).ceil().clamp(1.0, 50.0) as i32;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            // SAFETY: pollfd wskazuje na otwarty deskryptor gniazda; pytamy o jeden wpis.
            let gotowe = unsafe { libc::poll(&mut pfd, 1, ms) };
            if gotowe < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(blad_os(e));
            }
            if gotowe == 0 {
                continue;
            }
            let mut blad_so: libc::c_int = 0;
            let mut dlugosc_so = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            // SAFETY: getsockopt zapisuje kod błędu do blad_so i rozmiar do dlugosc_so.
            let g = unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut blad_so as *mut libc::c_int).cast::<c_void>(),
                    &mut dlugosc_so,
                )
            };
            if g < 0 {
                return Err(blad_os(io::Error::last_os_error()));
            }
            if blad_so != 0 {
                return Err(blad_os(io::Error::from_raw_os_error(blad_so)));
            }
            polaczone = true;
            break;
        }
    }
    // SAFETY: fcntl czyta flagi otwartego deskryptora.
    let flagi = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flagi < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: przywracamy tryb blokujący na otwartym deskryptorze (socket.setblocking(True)).
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flagi & !libc::O_NONBLOCK) } < 0 {
        return Err(blad_os(io::Error::last_os_error()));
    }
    // SAFETY: OwnedFd przekazuje własność otwartego gniazda do UnixStream.
    let gniazdo = UnixStream::from(wlasnosc);
    Ok(Box::new(PolaczenieUniksowe::nowy(gniazdo)))
}
