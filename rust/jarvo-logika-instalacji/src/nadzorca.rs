//! Nadzorca procesów Jarva: polecenie `jarvo serwis` (docs/NATYWNIE.md: H04, H09, H22, c2, I10, N03).
//!
//! Logika bez Pythona: pętla nadzoru usług, gotowość, kolejność startu, ponowienia, kanał sterowania, znacznik
//! trwałego zatrzymania, logi z rotacją, odcisk procesu, kto trzyma port, gotowość bramy i panelu, usługi Jarva.
//! Części, które w Pythonie są wywołaniami innych modułów (instalator, lokalny_instalator, odinstalowanie,
//! wiedza_cli, komputer, hermes, sprzatanie_kart) albo obiektami Pythona (subprocess.Popen, multiprocessing.connection,
//! wywołania zwrotne Usluga), wchodzą przez interfejsy zwrotne w tym module; wiązanie PyO3 daje ich prawdziwe
//! implementacje.

use jarvo_fundament::wspolne::Akcja;
use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, repr_wartosci, tekst_pythona, wczytaj_json};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie, Zamek};
use jarvo_fundament::sciezki::{LINUX, MACOS, Uklad, WINDOWS};
use jarvo_fundament::system;

/// EX_TEMPFAIL: brama (i panel przy zajętym porcie) prosi o restart.
pub const KOD_RESTART: i32 = 75;
/// EX_CONFIG: błąd konfiguracji, ponowienie nic nie zmieni.
pub const KOD_POSTOJ: i32 = 78;
pub const PORT_PANELU: i64 = 9119;
pub const WERSJA_STANU: i64 = 1;
pub const LIMIT_STOPU_BRAMY: f64 = 70.0;
pub const LIMIT_STOPU_PANELU: f64 = 30.0;
pub const LIMIT_STOPU_POMOCNIKA: f64 = 10.0;
pub const POMOCNIK: &str = "aktualizacje";
pub const WEKTORY: &str = "wektory";
pub const MODEL_WEKTOROW: &str = "e5-small";
pub const LIMIT_STOPU_WEKTOROW: f64 = 10.0;
pub const KOMPUTER: &str = "komputer";
pub const LIMIT_STOPU_KOMPUTERA: f64 = 30.0;
pub const LLAMA: &str = "llama";
pub const LIMIT_STOPU_LLAMA: f64 = 20.0;
pub const WATKI_WEKTOROW: &str = "2";
pub const CZAS_ZATRZYMANIA: f64 = LIMIT_STOPU_BRAMY + 40.0;
pub const ZNACZNIK_ZATRZYMANIA: &str = "zatrzymany.json";
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
pub const MAKS_GNIAZDA: usize = 100;
pub const MAKS_WIADOMOSCI: usize = 1 << 20;
pub const LIMIT_ROZMOWY: f64 = 10.0;
pub const TAKT_KANALU: f64 = 0.5;
pub const ADRES_LAMY: &str = "http://127.0.0.1:8080/v1";
/// Funkcja logu (w wiązaniu: wywołanie Pythona).
pub type FunkcjaLogu = Arc<dyn Fn(&str) + Send + Sync>;
/// Zewnętrzny log nadzorcy (opcjonalny).
pub type LogZewnetrzny = Option<FunkcjaLogu>;
/// Obsługa polecenia z kanału sterowania.
pub type FunkcjaObslugi = Arc<dyn Fn(Value) -> Result<Value, Blad> + Send + Sync>;
/// (argv, środowisko, katalog roboczy) kompilacji skarbca.
pub type WynikPoleceniaKompilacji = (Vec<String>, Vec<(String, String)>, Option<PathBuf>);

/// Ukryte polecenie `jarvo --ctrl-break PID`: Ctrl+Break wymaga podpięcia się pod konsolę usługi, a to odpina własną,
/// więc robi to osobny proces (Windows).
pub const CTRL_BREAK: &str = "--ctrl-break";

/// Praca procesu `jarvo --ctrl-break PID`; kod wyjścia 0 = sygnał wysłany do grupy procesów PID.
#[cfg(windows)]
pub fn wyslij_ctrl_break(pid: &str) -> u8 {
    use windows_sys::Win32::System::Console::{AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent};
    let Ok(pid) = pid.parse::<u32>() else {
        return 1;
    };
    // SAFETY: funkcje konsoli bez wskaźników; proces żyje tylko dla tego wywołania.
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return 2;
        }
        if GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) == 0 {
            3
        } else {
            0
        }
    }
}

/// Błąd nadzorcy albo kanału sterowania (komunikat po polsku, bez sekretów).
pub fn blad_nadzorcy(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Nadzorca, tekst)
}

/// Inny nadzorca trzyma już blokadę tego korzenia Jarva.
pub fn blad_juz_dziala(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::NadzorcaJuzDziala, tekst)
}

/// Kanał sterowania nie odpowiada: nadzorca nie działa albo dopiero startuje.
pub fn blad_nie_dziala(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::NadzorcaNieDziala, tekst)
}

/// Flota jest trwale zatrzymana (`<stan>/zatrzymany.json`): nadzorca nie startuje usług.
pub fn blad_zatrzymany(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::NadzorcaZatrzymany, tekst)
}

/// Tekst błędu jak `str(e)` w Pythonie.
pub fn tekst_bledu(blad: &Blad) -> String {
    match blad {
        Blad::Komunikat { tekst, .. } => tekst.clone(),
        Blad::System { zrodlo, .. } => match zrodlo.raw_os_error() {
            Some(kod) => system::opis_bledu(kod),
            None => zrodlo.to_string(),
        },
        _ => blad.to_string(),
    }
}

/// Czy błąd oznacza przerwanie sygnałem Pythona.
pub fn jest_przerwanie(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted
    )
}

/// Przerwanie czekania (w wiązaniu: `py.check_signals()`, Ctrl+C daje KeyboardInterrupt).
pub trait Przerwanie: Send + Sync {
    fn sprawdz(&self) -> io::Result<()>;
}

/// Brak przerwania: testy rdzenia.
#[derive(Debug)]
pub struct BezPrzerwania;

impl Przerwanie for BezPrzerwania {
    fn sprawdz(&self) -> io::Result<()> {
        Ok(())
    }
}

fn sprawdz(p: &dyn Przerwanie) -> Result<(), Blad> {
    p.sprawdz().map_err(Blad::bez_sciezki)
}

/// Czekanie przerywalne sygnałem: spa w małych kawałkach.
fn czekaj(czas: Duration, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
    let koniec = Instant::now() + czas;
    loop {
        sprawdz(przerwanie)?;
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        let pozostalo = koniec - teraz;
        thread::sleep(pozostalo.min(Duration::from_millis(10)));
    }
}

fn czekaj_ms(ms: u64, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
    czekaj(Duration::from_millis(ms), przerwanie)
}

/// `time.monotonic()` w sekundach (wspólny początek w procesie).
pub fn teraz_mono() -> f64 {
    use std::sync::LazyLock;
    static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
    POCZATEK.elapsed().as_secs_f64()
}

/// `time.time()` w sekundach.
pub fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Format liczby jak `f"{x:g}"` dla wartości z nadzorcy.
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    let tekst = format!("{x}");
    if let Some(bez) = tekst.strip_suffix(".0") {
        bez.to_owned()
    } else {
        tekst
    }
}

/// `strftime('%Y-%m-%d %H:%M:%S')` czasu lokalnego.
pub fn czas_lokalny() -> String {
    czas_lokalny_w(teraz_epoch().floor() as i64, "%Y-%m-%d %H:%M:%S")
}

/// Czas lokalny chwili `epoch` (sekundy) w podanym formacie; strefa z tamtego dnia, więc data z lata ma czas letni także
/// zimą. Pusty napis poza zakresem kalendarza.
pub fn czas_lokalny_w(epoch: i64, format: &str) -> String {
    chrono::DateTime::from_timestamp(epoch, 0)
        .map(|c| c.with_timezone(&chrono::Local).format(format).to_string())
        .unwrap_or_default()
}

/// Rok, miesiąc, dzień, godzina, minuta, sekunda czasu UTC z epoki.
fn rozbij_utc(sek: i64) -> (i64, u32, u32, u32, u32, u32) {
    let dni = sek.div_euclid(86_400);
    let reszta = sek.rem_euclid(86_400) as u32;
    let (rok, mies, dzien) = cywil_z_dni(dni);
    (rok, mies, dzien, reszta / 3600, (reszta % 3600) / 60, reszta % 60)
}

/// Data cywilna z dni od 1970-01-01 (algorytm Howarda Hinnanta).
fn cywil_z_dni(dni: i64) -> (i64, u32, u32) {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

/// `_iso(t)`: czas epoki jako ISO 8601 w UTC z sekundami albo None.
pub fn iso(t: Option<f64>) -> Option<String> {
    let t = t?;
    let sek = t.floor() as i64;
    let (rok, mies, dzien, godz, min, sek) = rozbij_utc(sek);
    Some(format!(
        "{rok:04}-{mies:02}-{dzien:02}T{godz:02}:{min:02}:{sek:02}+00:00"
    ))
}

/// `_kod_tekst(kod)`: kod wyjścia procesu z sygnałem albo szesnastkowo powyżej 65535.
pub fn kod_tekst(kod: i32) -> String {
    if kod < 0 {
        return format!("{kod} (sygnał {})", -kod);
    }
    if kod > 0xFFFF {
        return format!("{kod} (0x{kod:08X})");
    }
    kod.to_string()
}

/// `_bez_sekretow`: tokeny, klucze i długie ciągi w tekście zamienione na wielokropek.
pub fn bez_sekretow(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let slowo = |z: char| z.is_alphanumeric() || z == '_';
    let dozwolony = |z: char| z.is_ascii_alphanumeric() || z == '_' || z == '-';
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        let brzeg = i == 0 || !slowo(znaki[i - 1]);
        let mut dopasowanie: Option<usize> = None;
        if brzeg && slowo(znaki[i]) {
            let mut j = i;
            while j < znaki.len() && znaki[j].is_ascii_digit() {
                j += 1;
            }
            if j - i >= 6 && j < znaki.len() && znaki[j] == ':' {
                let mut k = j + 1;
                while k < znaki.len() && dozwolony(znaki[k]) {
                    k += 1;
                }
                if k - (j + 1) >= 25 {
                    dopasowanie = Some(k);
                }
            }
            if dopasowanie.is_none() {
                for prefiks in ["sk", "ghp", "gho", "xoxa", "xoxb", "xoxp"] {
                    let p: Vec<char> = prefiks.chars().collect();
                    if znaki.len() >= i + p.len() && znaki[i..i + p.len()] == p[..] {
                        let mut k = i + p.len();
                        if k < znaki.len() && (znaki[k] == '-' || znaki[k] == '_') {
                            k += 1;
                            let start = k;
                            while k < znaki.len() && dozwolony(znaki[k]) {
                                k += 1;
                            }
                            if k - start >= 12 {
                                dopasowanie = Some(k);
                            }
                        }
                    }
                }
            }
        }
        if dopasowanie.is_none() {
            let mut k = i;
            while k < znaki.len() && dozwolony(znaki[k]) {
                k += 1;
            }
            if k - i >= 32 {
                dopasowanie = Some(k);
            }
        }
        match dopasowanie {
            Some(koniec) => {
                wynik.push('…');
                i = koniec;
            }
            None => {
                wynik.push(znaki[i]);
                i += 1;
            }
        }
    }
    wynik
}

/// `_skrot(sciezka)`: 16 znaków sha256 znormalizowanej, rozwiązanej ścieżki.
pub fn skrot(sciezka: &Path) -> String {
    let rozwinieta = system::rozwin_dom_os(sciezka.as_os_str());
    let pelna = system::realpath(&rozwinieta).unwrap_or_else(|_| system::pathlib(&rozwinieta));
    let norm = system::normcase(pelna.as_os_str());
    let mut skrot = Sha256::new();
    skrot.update(system::bajty(&norm));
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(16);
    for bajt in &wynik[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{bajt:02x}");
    }
    hex
}

/// 16 znaków sha256 znormalizowanej, rozwiązanej ścieżki.
pub fn skrot_sciezki(sciezka: &Path) -> String {
    skrot(sciezka)
}

/// `potok_bramy(dane)`: nazwa potoku sterującego bramy Hermesa.
pub fn potok_bramy(dane: &Path) -> String {
    format!("\\\\.\\pipe\\hermes-gateway-{}", skrot(dane))
}

/// Katalog tymczasowy jak `tempfile.gettempdir()`.
fn katalog_tymczasowy() -> PathBuf {
    for nazwa in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(v) = std::env::var_os(nazwa)
            && !v.is_empty()
        {
            return PathBuf::from(v);
        }
    }
    #[cfg(unix)]
    {
        for p in ["/tmp", "/var/tmp", "/usr/tmp"] {
            if Path::new(p).is_dir() {
                return PathBuf::from(p);
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/tmp"))
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir()
    }
}

/// `adres_kanalu(u)`: (adres, rodzina) kanału nadzorcy.
pub fn adres_kanalu(u: &Uklad) -> (String, String) {
    let s = skrot(&u.root);
    if WINDOWS {
        return (format!("\\\\.\\pipe\\jarvo-nadzorca-{s}"), "AF_PIPE".to_owned());
    }
    let p = u.stan.join("nadzorca.sock");
    if system::bajty(p.as_os_str()).len() <= MAKS_GNIAZDA {
        return (p.to_string_lossy().into_owned(), "AF_UNIX".to_owned());
    }
    let uid = {
        #[cfg(unix)]
        {
            // SAFETY: getuid nie przyjmuje argumentów i nie zmienia pamięci.
            unsafe { libc::getuid() }
        }
        #[cfg(not(unix))]
        {
            0u32
        }
    };
    let bazy = [katalog_tymczasowy(), PathBuf::from("/tmp")];
    let p = bazy
        .iter()
        .map(|baza| baza.join(format!("jarvo-{uid}-{s}")).join("nadzorca.sock"))
        .find(|p| system::bajty(p.as_os_str()).len() <= MAKS_GNIAZDA)
        .unwrap_or_else(|| bazy[1].join(format!("jarvo-{uid}-{s}")).join("nadzorca.sock"));
    (p.to_string_lossy().into_owned(), "AF_UNIX".to_owned())
}

/// Katalog gniazda 0700, nasz i nie dowiązanie; usuwa stare gniazdo.
fn przygotuj_gniazdo(sciezka: &Path) -> Result<(), Blad> {
    let katalog = sciezka.parent().unwrap_or_else(|| Path::new("."));
    if let Err(e) = fs::create_dir_all(katalog) {
        return Err(Blad::systemu(e, katalog));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let st = fs::symlink_metadata(katalog).map_err(|e| Blad::systemu(e, katalog))?;
        let uid = {
            // SAFETY: getuid nie przyjmuje argumentów.
            unsafe { libc::getuid() }
        };
        if st.file_type().is_symlink() || !st.is_dir() || st.uid() != uid {
            return Err(blad_nadzorcy(format!(
                "Katalog gniazda nadzorcy {} nie należy do bieżącego użytkownika.",
                katalog.display()
            )));
        }
        fs::set_permissions(katalog, fs::Permissions::from_mode(0o700)).map_err(|e| Blad::systemu(e, katalog))?;
    }
    if fs::symlink_metadata(sciezka).is_ok() {
        let _ = fs::remove_file(sciezka);
    }
    Ok(())
}

/// SID bieżącego użytkownika jako tekst `S-1-5-...` (tylko Windows).
#[cfg(windows)]
pub fn sid_uzytkownika() -> Option<String> {
    use std::ffi::c_void;
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: token i bufor TOKEN_USER żyją do końca odczytu SID; uchwyt tokenu zamykany raz.
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let wynik = (|| {
            let mut n = 0u32;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut n);
            if n == 0 {
                return None;
            }
            let mut bufor = vec![0usize; (n as usize).div_ceil(std::mem::size_of::<usize>())];
            let dane = bufor.as_mut_ptr().cast::<c_void>();
            if GetTokenInformation(token, TokenUser, dane, n, &mut n) == 0 {
                return None;
            }
            let wpis = &*dane.cast::<TOKEN_USER>();
            let mut tekst: *mut u16 = ptr::null_mut();
            if ConvertSidToStringSidW(wpis.User.Sid, &mut tekst) == 0 {
                return None;
            }
            let mut dlugosc = 0usize;
            while *tekst.add(dlugosc) != 0 {
                dlugosc += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(tekst, dlugosc));
            LocalFree(tekst.cast::<c_void>());
            Some(s)
        })();
        CloseHandle(token);
        wynik
    }
}

/// Kanał sterowania na Windows: potok z DACL właściciela i odmową klientów zdalnych.
#[cfg(windows)]
pub mod potoki {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::io;
    use std::mem;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_SEM_TIMEOUT, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
        WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

    use super::{Blad, BladPol, Polaczenie, Przerwanie, Rodzaj};

    const PIPE_TYPE_MESSAGE: u32 = 0x0000_0004;
    const PIPE_READMODE_MESSAGE: u32 = 0x0000_0002;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const NMPWAIT_WAIT_FOREVER: u32 = 0xFFFF_FFFF;
    const BUFSIZE: u32 = 65_536;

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
        fn ConnectNamedPipe(hnamedpipe: HANDLE, lpoverlapped: *mut OVERLAPPED) -> i32;
        fn WaitNamedPipeW(lpnamedpipename: *const u16, ntimeout: u32) -> i32;
        fn SetNamedPipeHandleState(
            hnamedpipe: HANDLE,
            lpmode: *const u32,
            lpmaxcollectioncount: *const u32,
            lpcollectdatatimeout: *const u32,
        ) -> i32;
        fn PeekNamedPipe(
            hnamedpipe: HANDLE,
            lpbuffer: *mut c_void,
            nbuffersize: u32,
            lpbytesread: *mut u32,
            lptotalbytesavail: *mut u32,
            lpbytesleftthismessage: *mut u32,
        ) -> i32;
    }

    fn szeroki(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn last_error() -> u32 {
        io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
    }

    fn blad_io(kod: u32) -> BladPol {
        BladPol::Ose(io::Error::from_raw_os_error(kod as i32).to_string())
    }

    fn blad_systemu(kod: u32) -> Blad {
        Blad::bez_sciezki(io::Error::from_raw_os_error(kod as i32))
    }

    struct Operacja {
        ov: OVERLAPPED,
        _event: OwnedHandle,
    }

    impl Operacja {
        fn nowa() -> io::Result<Self> {
            // SAFETY: zdarzenie tworzone bez nazwy i zamykane przez OwnedHandle.
            let h = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: h jest poprawnym uchwytem zdarzenia zwróconym przez CreateEventW.
            let event = unsafe { OwnedHandle::from_raw_handle(h) };
            let ov = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..Default::default()
            };
            Ok(Operacja { ov, _event: event })
        }
    }

    fn czekaj_na_io(handle: HANDLE, ov: &mut OVERLAPPED, wynik: i32, mut bajty: u32) -> (u32, u32) {
        if wynik != 0 {
            return (bajty, 0);
        }
        let kod = last_error();
        if kod != ERROR_IO_PENDING {
            return (bajty, kod);
        }
        // SAFETY: zdarzenie należy do tej operacji, czekamy na jej zakończenie.
        let czekanie = unsafe { WaitForSingleObject(ov.hEvent, INFINITE) };
        if czekanie != WAIT_OBJECT_0 {
            return (0, last_error());
        }
        // SAFETY: uchwyt i OVERLAPPED są poprawne, odczyt wyniku nie zmienia pamięci.
        let ok = unsafe { GetOverlappedResult(handle, ov as *const OVERLAPPED, &mut bajty, 1) };
        if ok != 0 { (bajty, 0) } else { (bajty, last_error()) }
    }

    /// Połączenie przez potok w trybie komunikatów (zgodne z multiprocessing.connection.PipeConnection).
    #[derive(Debug, Clone)]
    pub struct Potok {
        handle: Arc<Mutex<Option<OwnedHandle>>>,
    }

    impl Potok {
        fn nowy(handle: OwnedHandle) -> Self {
            Potok {
                handle: Arc::new(Mutex::new(Some(handle))),
            }
        }

        fn raw(&self) -> Result<HANDLE, BladPol> {
            let g = self.handle.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref()
                .map(|h| h.as_raw_handle())
                .ok_or_else(|| BladPol::Ose("handle is closed".to_owned()))
        }

        pub fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
            let handle = self.raw()?;
            let len = u32::try_from(dane.len()).map_err(|_| BladPol::Ose("message too large".to_owned()))?;
            let mut op = Operacja::nowa().map_err(|e| BladPol::Ose(e.to_string()))?;
            let mut zapisane = 0u32;
            // SAFETY: uchwyt i bufor są poprawne, operacja ma własny OVERLAPPED.
            let wynik = unsafe { WriteFile(handle, dane.as_ptr(), len, &mut zapisane, &mut op.ov) };
            let (bajty, kod) = czekaj_na_io(handle, &mut op.ov, wynik, zapisane);
            if kod != 0 {
                return Err(blad_io(kod));
            }
            if bajty != len {
                return Err(BladPol::Ose("krótki zapis potoku".to_owned()));
            }
            Ok(())
        }

        pub fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
            let handle = self.raw()?;
            // W trybie komunikatów interesuje nas rozmiar jednego komunikatu, nie całej kolejki.
            let mut bufor = Vec::new();
            loop {
                let mut zostalo = 0;
                // SAFETY: bez bufora danych, odczyt wyłącznie rozmiaru bieżącego komunikatu.
                let ok = unsafe {
                    PeekNamedPipe(
                        handle,
                        ptr::null_mut(),
                        0,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        &mut zostalo,
                    )
                };
                if ok == 0 {
                    return Err(blad_io(last_error()));
                }
                let n = if zostalo == 0 { 128 } else { zostalo as usize };
                let od = bufor.len();
                if maks.is_some_and(|m| od + n > m) {
                    return Err(BladPol::Ose("bad message length".to_owned()));
                }
                bufor.resize(od + n, 0u8);
                let mut op = Operacja::nowa().map_err(|e| BladPol::Ose(e.to_string()))?;
                let mut przeczytane = 0;
                // SAFETY: bufor i OVERLAPPED żyją aż do zakończenia operacji.
                let wynik =
                    unsafe { ReadFile(handle, bufor[od..].as_mut_ptr(), n as u32, &mut przeczytane, &mut op.ov) };
                let (bajty, kod) = czekaj_na_io(handle, &mut op.ov, wynik, przeczytane);
                match kod {
                    0 => {
                        bufor.truncate(od + bajty as usize);
                        return Ok(bufor);
                    }
                    // ReadFile z OVERLAPPED nie gwarantuje licznika w parametrze wyjściowym przy ERROR_MORE_DATA.
                    ERROR_MORE_DATA => bufor.truncate(od + op.ov.InternalHigh),
                    ERROR_BROKEN_PIPE | ERROR_NO_DATA => return Err(BladPol::Eof),
                    _ => return Err(blad_io(kod)),
                }
            }
        }

        pub fn poll(&self, timeout: f64) -> Result<bool, BladPol> {
            let handle = self.raw()?;
            let koniec = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
            loop {
                let mut dostepne = 0u32;
                let mut zostalo = 0u32;
                // SAFETY: pyta tylko o stan potoku, bez bufora.
                let ok =
                    unsafe { PeekNamedPipe(handle, ptr::null_mut(), 0, ptr::null_mut(), &mut dostepne, &mut zostalo) };
                if ok == 0 {
                    let kod = last_error();
                    if kod == ERROR_BROKEN_PIPE || kod == ERROR_NO_DATA {
                        return Ok(true);
                    }
                    return Err(blad_io(kod));
                }
                if dostepne > 0 || zostalo > 0 {
                    return Ok(true);
                }
                if Instant::now() >= koniec {
                    return Ok(false);
                }
                let pozostalo = koniec.saturating_duration_since(Instant::now());
                std::thread::sleep(pozostalo.min(Duration::from_millis(10)));
            }
        }

        pub fn close(&self) -> Result<(), BladPol> {
            let uchwyt = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(uchwyt) = uchwyt {
                let raw = uchwyt.as_raw_handle();
                // SAFETY: anulowanie oczekującej operacji na własnym uchwycie.
                unsafe {
                    CancelIoEx(raw, ptr::null());
                }
                drop(uchwyt);
            }
            Ok(())
        }
    }

    impl Polaczenie for Potok {
        fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
            Potok::send_bytes(self, dane)
        }

        fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
            Potok::recv_bytes(self, maks)
        }

        fn poll(&self, timeout: f64) -> Result<bool, BladPol> {
            Potok::poll(self, timeout)
        }

        fn close(&self) -> Result<(), BladPol> {
            Potok::close(self)
        }
    }

    /// Słuchacz potoku z DACL tylko dla bieżącego użytkownika i bez klientów zdalnych.
    #[derive(Debug)]
    pub struct PotokWlasciciela {
        adres: Vec<u16>,
        sd: Mutex<usize>,
        dacl: bool,
        kolejka: Mutex<VecDeque<OwnedHandle>>,
    }

    impl PotokWlasciciela {
        pub fn nowy(adres: &str) -> Result<Self, Blad> {
            let mut sd_addr = 0usize;
            if let Some(sid) = super::sid_uzytkownika() {
                let sddl = szeroki(&format!("D:P(A;;GA;;;{sid})"));
                let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
                // SAFETY: SDDL z SID-em użytkownika, wskaźnik na wskaźnik deskryptora.
                let ok = unsafe {
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, ptr::null_mut())
                };
                if ok != 0 && !sd.is_null() {
                    sd_addr = sd as usize;
                }
            }
            let potok = PotokWlasciciela {
                adres: szeroki(adres),
                sd: Mutex::new(sd_addr),
                dacl: sd_addr != 0,
                kolejka: Mutex::new(VecDeque::new()),
            };
            let pierwszy = potok.nowy_uchwyt(true).map_err(Blad::bez_sciezki)?;
            potok
                .kolejka
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(pierwszy);
            Ok(potok)
        }

        pub fn dacl(&self) -> bool {
            self.dacl
        }

        fn nowy_uchwyt(&self, pierwszy: bool) -> io::Result<OwnedHandle> {
            let sd = *self.sd.lock().unwrap_or_else(|e| e.into_inner());
            let sa = (sd != 0).then_some(SECURITY_ATTRIBUTES {
                nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd as *mut c_void,
                bInheritHandle: 0,
            });
            let pierwsza = if pierwszy { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
            let flagi = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | pierwsza;
            let tryb = PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS;
            // SAFETY: nazwa potoku zakończona zerem, atrybuty bezpieczeństwa żyją do końca wywołania.
            let h = unsafe {
                CreateNamedPipeW(
                    self.adres.as_ptr(),
                    flagi,
                    tryb,
                    PIPE_UNLIMITED_INSTANCES,
                    BUFSIZE,
                    BUFSIZE,
                    NMPWAIT_WAIT_FOREVER,
                    sa.as_ref().map_or(ptr::null(), |s| s as *const SECURITY_ATTRIBUTES),
                )
            };
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: h jest poprawnym uchwytem potoku; własność przejmuje OwnedHandle.
            Ok(unsafe { OwnedHandle::from_raw_handle(h) })
        }

        pub fn accept(&self) -> Result<Potok, Blad> {
            let nowy = self.nowy_uchwyt(false).map_err(Blad::bez_sciezki)?;
            let uchwyt = {
                let mut kolejka = self.kolejka.lock().unwrap_or_else(|e| e.into_inner());
                kolejka.push_back(nowy);
                kolejka
                    .pop_front()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::System, "listener is closed"))?
            };
            let handle = uchwyt.as_raw_handle();
            let mut op = Operacja::nowa().map_err(Blad::bez_sciezki)?;
            // SAFETY: uchwyt potoku i OVERLAPPED są poprawne.
            let wynik = unsafe { ConnectNamedPipe(handle, &mut op.ov) };
            let (_, kod) = czekaj_na_io(handle, &mut op.ov, wynik, 0);
            if kod == 0 || kod == ERROR_NO_DATA || kod == ERROR_PIPE_CONNECTED {
                Ok(Potok::nowy(uchwyt))
            } else {
                Err(blad_systemu(kod))
            }
        }

        pub fn close(&self) {
            let uchwyty: Vec<OwnedHandle> = {
                let mut kolejka = self.kolejka.lock().unwrap_or_else(|e| e.into_inner());
                kolejka.drain(..).collect()
            };
            drop(uchwyty);
            let sd = {
                let mut g = self.sd.lock().unwrap_or_else(|e| e.into_inner());
                let sd = *g;
                *g = 0;
                sd
            };
            if sd != 0 {
                // SAFETY: deskryptor pochodzi z ConvertStringSecurityDescriptor... i nie był zwalniany.
                unsafe {
                    LocalFree(sd as *mut c_void);
                }
            }
        }
    }

    impl Drop for PotokWlasciciela {
        fn drop(&mut self) {
            let sd = {
                let mut g = self.sd.lock().unwrap_or_else(|e| e.into_inner());
                let sd = *g;
                *g = 0;
                sd
            };
            if sd != 0 {
                // SAFETY: deskryptor pochodzi z ConvertStringSecurityDescriptor... i nie był zwalniany.
                unsafe {
                    LocalFree(sd as *mut c_void);
                }
            }
        }
    }

    #[test]
    fn potok_zachowuje_granice_komunikatow_statusu() {
        let adres = format!(r"\\.\pipe\jarvo-test-{}", std::process::id());
        let sluchacz = PotokWlasciciela::nowy(&adres).unwrap();
        let serwer = std::thread::spawn(move || {
            let p = sluchacz.accept().unwrap();
            p.send_bytes(&[1; 512]).unwrap();
            p.send_bytes(b"koniec").unwrap();
        });
        let p = polacz(&adres, 5.0, &super::BezPrzerwania).unwrap();
        assert!(p.poll(5.0).unwrap());
        assert_eq!(p.recv_bytes(Some(512)).unwrap(), [1; 512]);
        assert!(p.poll(5.0).unwrap());
        assert_eq!(p.recv_bytes(Some(6)).unwrap(), b"koniec");
        serwer.join().unwrap();
    }

    /// Połączenie z potokiem nadzorcy z pełnym oczekiwaniem na wolną instancję i limitem czasu.
    pub fn polacz(adres: &str, limit: f64, przerwanie: &dyn Przerwanie) -> Result<Potok, BladPol> {
        let nazwa = szeroki(adres);
        let koniec = Instant::now() + Duration::from_secs_f64(limit.max(0.0));
        loop {
            if przerwanie.sprawdz().is_err() {
                return Err(BladPol::Inny("KeyboardInterrupt".to_owned()));
            }
            let pozostalo = koniec.saturating_duration_since(Instant::now());
            if pozostalo.is_zero() {
                return Err(BladPol::Ose("potok nadzorcy zajęty".to_owned()));
            }
            let ms = (pozostalo.as_millis().min(100) as u64).max(1) as u32;
            // SAFETY: nazwa potoku zakończona zerem.
            let ok = unsafe { WaitNamedPipeW(nazwa.as_ptr(), ms) };
            if ok == 0 {
                let kod = last_error();
                if (kod == ERROR_SEM_TIMEOUT || kod == ERROR_PIPE_BUSY) && Instant::now() < koniec {
                    continue;
                }
                return Err(blad_io(kod));
            }
            // SAFETY: nazwa potoku zakończona zerem; uchwyt zamykany przy błędzie.
            let h = unsafe {
                CreateFileW(
                    nazwa.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                let kod = last_error();
                if (kod == ERROR_SEM_TIMEOUT || kod == ERROR_PIPE_BUSY) && Instant::now() < koniec {
                    continue;
                }
                return Err(blad_io(kod));
            }
            let tryb = PIPE_READMODE_MESSAGE;
            // SAFETY: uchwyt potoku i wskaźnik na tryb są poprawne.
            let ok = unsafe { SetNamedPipeHandleState(h, &tryb, ptr::null(), ptr::null()) };
            if ok == 0 {
                let kod = last_error();
                // SAFETY: uchwyt z CreateFileW, zamykany raz.
                unsafe {
                    CloseHandle(h);
                }
                return Err(blad_io(kod));
            }
            // SAFETY: h jest poprawnym uchwytem potoku; własność przejmuje OwnedHandle.
            let owned = unsafe { OwnedHandle::from_raw_handle(h) };
            return Ok(Potok::nowy(owned));
        }
    }
}

/// `_ZLimitem`: połączenie z terminem (deadline w sekundach monotonicznych).
pub struct ZLimitem {
    c: Box<dyn Polaczenie>,
    koniec: Instant,
}

impl std::fmt::Debug for ZLimitem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZLimitem").field("koniec", &self.koniec).finish()
    }
}

impl ZLimitem {
    pub fn nowy(c: Box<dyn Polaczenie>, koniec: Instant) -> Self {
        ZLimitem { c, koniec }
    }

    pub fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
        self.c.send_bytes(dane)
    }

    pub fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
        let pozostalo = self.koniec.saturating_duration_since(Instant::now()).as_secs_f64();
        if !self.c.poll(pozostalo)? {
            return Err(BladPol::Timeout);
        }
        self.c.recv_bytes(maks)
    }

    pub fn close(&self) {
        let _ = self.c.close();
    }
}

/// Błąd połączenia kanału.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BladPol {
    Timeout,
    Uwierzytelnienie,
    Eof,
    Ose(String),
    Wartosc(String),
    Inny(String),
}

impl BladPol {
    /// Nazwa wyjątku Pythona dla komunikatu "dopiero startuje".
    pub fn nazwa(&self) -> String {
        match self {
            BladPol::Timeout => "TimeoutError".to_owned(),
            BladPol::Uwierzytelnienie => "AuthenticationError".to_owned(),
            BladPol::Eof => "EOFError".to_owned(),
            BladPol::Ose(_) => "OSError".to_owned(),
            BladPol::Wartosc(_) => "ValueError".to_owned(),
            BladPol::Inny(n) => n.clone(),
        }
    }
}

/// Połączenie kanału (w wiązaniu: multiprocessing.connection.Connection).
pub trait Polaczenie: Send + Sync {
    fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol>;
    fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol>;
    fn poll(&self, timeout: f64) -> Result<bool, BladPol>;
    fn close(&self) -> Result<(), BladPol>;
}

/// Słuchacz kanału (w wiązaniu: gniazdo albo potok).
pub trait Sluchacz: Send + Sync {
    fn accept(&self) -> Result<Option<Box<dyn Polaczenie>>, BladPol>;
    fn close(&self) -> Result<(), BladPol>;
    fn dacl(&self) -> bool {
        true
    }
}

/// Zależności kanału: losowe bajty i tworzenie połączeń.
pub trait KanalZaleznosci: Send + Sync {
    fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad>;
    fn nowy_sluchacz(&self, adres: &str, rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad>;
    fn polacz_kanal(
        &self,
        adres: &str,
        rodzina: &str,
        limit: f64,
        przerwanie: &dyn Przerwanie,
    ) -> Result<Box<dyn Polaczenie>, BladPol>;
}

fn hmac_sha256(klucz: &[u8], dane: &[u8]) -> [u8; 32] {
    const BLOK: usize = 64;
    let mut k = [0u8; BLOK];
    if klucz.len() > BLOK {
        let skrot = Sha256::digest(klucz);
        k[..skrot.len()].copy_from_slice(&skrot);
    } else {
        k[..klucz.len()].copy_from_slice(klucz);
    }
    let mut wewnatrz = Sha256::new();
    let mut zewnatrz = Sha256::new();
    let mut ipad = [0u8; BLOK];
    let mut opad = [0u8; BLOK];
    for (b, (ip, op)) in k.iter().zip(ipad.iter_mut().zip(opad.iter_mut())) {
        *ip = b ^ 0x36;
        *op = b ^ 0x5c;
    }
    wewnatrz.update(ipad);
    wewnatrz.update(dane);
    let wewn = wewnatrz.finalize();
    zewnatrz.update(opad);
    zewnatrz.update(wewn);
    let wynik = zewnatrz.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&wynik);
    out
}

const CHALLENGE: &[u8] = b"#CHALLENGE#";
const FAILURE: &[u8] = b"#FAILURE#";
const WELCOME: &[u8] = b"#WELCOME#";

fn losowe_40(z: &dyn KanalZaleznosci) -> Result<Vec<u8>, Blad> {
    z.losowe_bajty(40)
}

/// Strona serwera: wysyła wyzwanie i sprawdza odpowiedź klienta.
pub fn deliver_challenge(z: &ZLimitem, klucz: &[u8], zal: &dyn KanalZaleznosci) -> Result<(), BladPol> {
    let mut losowe = match losowe_40(zal) {
        Ok(l) => l,
        Err(_) => return Err(BladPol::Inny("Błąd".to_owned())),
    };
    losowe.truncate(40);
    while losowe.len() < 40 {
        losowe.push(0);
    }
    let mut message = b"{sha256}".to_vec();
    message.extend_from_slice(&losowe);
    let mut pelne = CHALLENGE.to_vec();
    pelne.extend_from_slice(&message);
    z.send_bytes(&pelne)?;
    let response = z.recv_bytes(Some(256))?;
    let (digest, mac) = if response.starts_with(b"{sha256}") {
        ("sha256", &response[8..])
    } else if response.starts_with(b"{md5}") {
        ("md5", &response[5..])
    } else {
        ("md5", &response[..])
    };
    let expected: Vec<u8> = if digest == "sha256" {
        hmac_sha256(klucz, &message).to_vec()
    } else {
        hmac_md5(klucz, &message).to_vec()
    };
    if mac != expected.as_slice() {
        let _ = z.send_bytes(FAILURE);
        return Err(BladPol::Uwierzytelnienie);
    }
    z.send_bytes(WELCOME)?;
    Ok(())
}

/// Strona klienta: odpowiada na wyzwanie serwera i sprawdza odpowiedź.
pub fn answer_challenge(z: &ZLimitem, klucz: &[u8]) -> Result<(), BladPol> {
    let message = z.recv_bytes(Some(256))?;
    if !message.starts_with(CHALLENGE) {
        return Err(BladPol::Uwierzytelnienie);
    }
    let reszta = &message[CHALLENGE.len()..];
    if reszta.len() < 20 {
        return Err(BladPol::Uwierzytelnienie);
    }
    let odpowiedz: Vec<u8> = if reszta.starts_with(b"{sha256}") {
        let mut w = b"{sha256}".to_vec();
        w.extend_from_slice(&hmac_sha256(klucz, reszta));
        w
    } else if reszta.starts_with(b"{md5}") {
        let mut w = b"{md5}".to_vec();
        w.extend_from_slice(&hmac_md5(klucz, reszta));
        w
    } else {
        hmac_md5(klucz, reszta).to_vec()
    };
    z.send_bytes(&odpowiedz)?;
    let response = z.recv_bytes(Some(256))?;
    if response != WELCOME {
        return Err(BladPol::Uwierzytelnienie);
    }
    Ok(())
}

/// MD5 dla starszego protokołu multiprocessing.connection (Python przed 3.12).
fn hmac_md5(klucz: &[u8], dane: &[u8]) -> [u8; 16] {
    const BLOK: usize = 64;
    let mut k = [0u8; BLOK];
    if klucz.len() > BLOK {
        let skrot = md5(klucz);
        k[..skrot.len()].copy_from_slice(&skrot);
    } else {
        k[..klucz.len()].copy_from_slice(klucz);
    }
    let mut ipad = Vec::with_capacity(BLOK + dane.len());
    let mut opad = Vec::with_capacity(BLOK + 16);
    for &b in &k {
        ipad.push(b ^ 0x36);
        opad.push(b ^ 0x5c);
    }
    ipad.extend_from_slice(dane);
    let wewn = md5(&ipad);
    opad.extend_from_slice(&wewn);
    md5(&opad)
}

fn md5(dane: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14,
        20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6,
        10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8,
        0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340,
        0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87,
        0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
        0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039,
        0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92,
        0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;
    let mut wiadomosc = dane.to_vec();
    let bitow = (dane.len() as u64).wrapping_mul(8);
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&bitow.to_le_bytes());
    for blok in wiadomosc.chunks(64) {
        let mut m = [0u32; 16];
        for (i, m_i) in m.iter_mut().enumerate() {
            let mut b = [0u8; 4];
            b.copy_from_slice(&blok[i * 4..i * 4 + 4]);
            *m_i = u32::from_le_bytes(b);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for (i, (s_i, k_i)) in S.iter().zip(K.iter()).enumerate() {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(*k_i).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(*s_i));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// `_Dziennik`: plik logu z rotacją kopiuj i przytnij.
pub trait Dziennik: Send + Sync {
    fn sciezka(&self) -> &Path;
    fn otworz(&self) -> Result<Box<dyn Any + Send>, Blad>;
    fn dopisz(&self, tekst: &str);
    fn rotuj(&self, wymus: bool) -> Result<bool, Blad>;
}

/// Dziennik plikowy w czystym Ruście (testy rdzenia i awaryjna implementacja).
#[derive(Debug)]
pub struct DziennikPlik {
    sciezka: PathBuf,
    maks: u64,
    kopie: u32,
    blokada: Mutex<()>,
}

impl DziennikPlik {
    pub fn nowy(sciezka: &Path, maks: u64, kopie: u32) -> Self {
        DziennikPlik {
            sciezka: system::pathlib(sciezka.as_os_str()),
            maks,
            kopie,
            blokada: Mutex::new(()),
        }
    }
}

fn zamien_plik(stara: &Path, nowa: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::zamien(stara, nowa)
    }
    #[cfg(unix)]
    {
        fs::rename(stara, nowa)
    }
}

/// Otwiera plik logu tylko do dopisywania: POSIX 0600 i O_APPEND, Windows `FILE_APPEND_DATA` z
/// `FILE_SHARE_READ | WRITE | DELETE` (rotacja i podgląd działają, gdy usługa pisze).
pub fn otworz_plik_logu(sciezka: &Path) -> Result<fs::File, Blad> {
    if let Some(katalog) = sciezka.parent()
        && !katalog.as_os_str().is_empty()
    {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opcje = OpenOptions::new();
        opcje.write(true).create(true).append(true).mode(0o600);
        opcje.open(sciezka).map_err(|e| Blad::systemu(e, sciezka))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::FromRawHandle;
        use std::ptr;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_ALWAYS, SYNCHRONIZE,
        };
        let szeroka: Vec<u16> = sciezka.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: nazwa zakończona zerem; uchwyt przejmuje File.
        let h = unsafe {
            CreateFileW(
                szeroka.as_ptr(),
                FILE_APPEND_DATA | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(Blad::systemu(io::Error::last_os_error(), sciezka));
        }
        // SAFETY: h jest poprawnym uchwytem pliku zwróconym przez CreateFileW.
        Ok(unsafe { fs::File::from_raw_handle(h) })
    }
}

impl Dziennik for DziennikPlik {
    fn sciezka(&self) -> &Path {
        &self.sciezka
    }

    fn otworz(&self) -> Result<Box<dyn Any + Send>, Blad> {
        Ok(Box::new(otworz_plik_logu(&self.sciezka)?))
    }

    fn dopisz(&self, tekst: &str) {
        if let Ok(mut plik) = otworz_plik_logu(&self.sciezka) {
            let _ = plik.write_all(tekst.as_bytes());
        }
    }

    fn rotuj(&self, wymus: bool) -> Result<bool, Blad> {
        let _g = self.blokada.lock().unwrap_or_else(|e| e.into_inner());
        if !wymus {
            match fs::metadata(&self.sciezka) {
                Ok(m) if m.len() < self.maks => return Ok(false),
                Ok(_) => {}
                Err(_) => return Ok(false),
            }
        }
        let nazwa = system::nazwa(&self.sciezka).to_string_lossy().into_owned();
        let katalog = self
            .sciezka
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        for i in (1..self.kopie).rev() {
            let stara = katalog.join(format!("{nazwa}.{i}"));
            if stara.exists() {
                let nowa = katalog.join(format!("{nazwa}.{}", i + 1));
                zamien_plik(&stara, &nowa).map_err(|e| Blad::systemu2(e, &stara, &nowa))?;
            }
        }
        if self.kopie > 0 {
            let kopia = katalog.join(format!("{nazwa}.1"));
            fs::copy(&self.sciezka, &kopia).map_err(|e| Blad::systemu2(e, &self.sciezka, &kopia))?;
        }
        let mut opcje = OpenOptions::new();
        opcje.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
            opcje.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
        }
        let plik = opcje.open(&self.sciezka).map_err(|e| Blad::systemu(e, &self.sciezka))?;
        plik.set_len(0).map_err(|e| Blad::systemu(e, &self.sciezka))?;
        Ok(true)
    }
}

/// Proces pod nadzorem (w wiązaniu: subprocess.Popen).
pub trait Proces: Send + Sync {
    fn pid(&self) -> i64;
    fn poll(&self) -> Option<i32>;
    fn kill(&self) -> Result<(), Blad>;
    fn jako_any(&self) -> &dyn Any;

    /// Obiekt Pythona (Popen) do udostępnienia wiązaniu; rdzeń zwraca None.
    fn jako_any_owned(&self) -> Option<Box<dyn Any + Send + Sync>> {
        None
    }
}

/// Błąd uruchomienia procesu.
#[derive(Debug)]
pub enum BladProcesu {
    BrakDostepu,
    Ose(String),
    Wartosc(String),
    Inny(String),
}

/// Uruchamianie procesów usług i kompilacji skarbca.
pub trait Procesy: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    fn uruchom(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        plik: Box<dyn Any + Send>,
        naglowek: &str,
        breakaway: &AtomicBool,
        log: &dyn Fn(&str),
    ) -> Result<Box<dyn Proces>, BladProcesu>;

    fn uruchom_kompilacje(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<Box<dyn Proces>, BladProcesu>;
}

/// `Zdarzenie`: znacznik z warunkiem (threading.Event).
#[derive(Debug, Default)]
pub struct Zdarzenie {
    stan: Mutex<bool>,
    cv: Condvar,
}

impl Zdarzenie {
    pub fn new() -> Self {
        Zdarzenie::default()
    }
}

impl Zdarzenie {
    pub fn set(&self) {
        let mut s = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        *s = true;
        self.cv.notify_all();
    }

    pub fn clear(&self) {
        let mut s = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        *s = false;
    }

    pub fn is_set(&self) -> bool {
        *self.stan.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn wait(&self, timeout: Option<Duration>) -> bool {
        let s = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if *s {
            return true;
        }
        match timeout {
            Some(t) => {
                let (s, _) = self.cv.wait_timeout(s, t).unwrap_or_else(|e| e.into_inner());
                *s
            }
            None => {
                drop(self.cv.wait_while(s, |s| !*s).unwrap_or_else(|e| e.into_inner()));
                true
            }
        }
    }

    pub fn wait_przerwanie(&self, timeout: Duration, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
        let koniec = Instant::now() + timeout;
        loop {
            sprawdz(przerwanie)?;
            let teraz = Instant::now();
            if teraz >= koniec {
                return Ok(self.is_set());
            }
            let kawalek = (koniec - teraz).min(Duration::from_millis(20));
            if self.wait(Some(kawalek)) {
                return Ok(true);
            }
        }
    }
}

/// Wątek z możliwością sprawdzenia końca i dołączenia.
#[derive(Debug)]
pub struct Watek {
    zakonczony: Arc<AtomicBool>,
    uchwyt: Mutex<Option<JoinHandle<()>>>,
}

impl Watek {
    pub fn nowy<F: FnOnce() + Send + 'static>(zadanie: F) -> Arc<Self> {
        let zakonczony = Arc::new(AtomicBool::new(false));
        let flaga = zakonczony.clone();
        let uchwyt = thread::spawn(move || {
            let _strażnik = ZakonczenieWatek(flaga);
            zadanie();
        });
        Arc::new(Watek {
            zakonczony,
            uchwyt: Mutex::new(Some(uchwyt)),
        })
    }

    pub fn is_alive(&self) -> bool {
        !self.zakonczony.load(Ordering::Acquire)
    }

    pub fn is_finished(&self) -> bool {
        !self.is_alive()
    }

    pub fn zbierz(&self) {
        let mut u = self.uchwyt.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = u.take() {
            let _ = h.join();
        }
    }

    pub fn join(&self, timeout: Option<Duration>, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
        let koniec = timeout.map(|t| Instant::now() + t);
        loop {
            sprawdz(przerwanie)?;
            if self.is_finished() {
                self.zbierz();
                return Ok(true);
            }
            if let Some(k) = koniec
                && Instant::now() >= k
            {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[derive(Debug)]
struct ZakonczenieWatek(Arc<AtomicBool>);

impl Drop for ZakonczenieWatek {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// `_Kanal`: wątek kanału sterowania.
pub struct KanalCore {
    pub adres: String,
    pub rodzina: String,
    plik_klucza: PathBuf,
    klucz: Mutex<Vec<u8>>,
    sluchacz: Mutex<Option<Box<dyn Sluchacz>>>,
    watek: Mutex<Option<JoinHandle<()>>>,
    pub koniec: Arc<Zdarzenie>,
    rozmowy: Mutex<Vec<JoinHandle<()>>>,
    zaleznosci: Arc<dyn KanalZaleznosci>,
    obsluz: FunkcjaObslugi,
    log: FunkcjaLogu,
    katalog_stanu: PathBuf,
}

impl std::fmt::Debug for KanalCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KanalCore")
            .field("adres", &self.adres)
            .field("rodzina", &self.rodzina)
            .finish()
    }
}

impl KanalCore {
    #[allow(clippy::too_many_arguments)]
    pub fn nowy(
        adres: String,
        rodzina: String,
        plik_klucza: PathBuf,
        zaleznosci: Arc<dyn KanalZaleznosci>,
        obsluz: FunkcjaObslugi,
        log: FunkcjaLogu,
        katalog_stanu: PathBuf,
    ) -> Arc<Self> {
        Arc::new(KanalCore {
            adres,
            rodzina,
            plik_klucza,
            klucz: Mutex::new(Vec::new()),
            sluchacz: Mutex::new(None),
            watek: Mutex::new(None),
            koniec: Arc::new(Zdarzenie::new()),
            rozmowy: Mutex::new(Vec::new()),
            zaleznosci,
            obsluz,
            log,
            katalog_stanu,
        })
    }

    pub fn start(self: &Arc<Self>) -> Result<(), Blad> {
        let klucz = self.zaleznosci.losowe_bajty(32)?;
        *self.klucz.lock().unwrap_or_else(|e| e.into_inner()) = klucz.clone();
        przenosne::zapisz_atomowo(&self.plik_klucza, &klucz, Some(0o600), 20)?;
        przenosne::chron(&self.plik_klucza, None)?;
        if self.rodzina == "AF_UNIX" {
            przygotuj_gniazdo(Path::new(&self.adres))?;
        }
        let sluchacz = self.zaleznosci.nowy_sluchacz(&self.adres, &self.rodzina)?;
        if !sluchacz.dacl() {
            (self.log)("kanał: potok bez własnej DACL (system nie podał SID-u), chroni go klucz");
        }
        *self.sluchacz.lock().unwrap_or_else(|e| e.into_inner()) = Some(sluchacz);
        let kopia = Arc::clone(self);
        let uchwyt = thread::spawn(move || kopia.petla());
        *self.watek.lock().unwrap_or_else(|e| e.into_inner()) = Some(uchwyt);
        Ok(())
    }

    fn petla(self: Arc<Self>) {
        while !self.koniec.is_set() {
            let wynik = {
                let s = self.sluchacz.lock().unwrap_or_else(|e| e.into_inner());
                s.as_ref().map(|s| s.accept())
            };
            let Some(wynik) = wynik else { break };
            let polaczenie = match wynik {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(BladPol::Timeout) => continue,
                Err(blad) => {
                    if self.koniec.is_set() {
                        break;
                    }
                    if !matches!(&blad, BladPol::Ose(_) | BladPol::Eof | BladPol::Wartosc(_)) {
                        (self.log)(&format!("kanał: błąd ({})", blad.nazwa()));
                    }
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            if self.koniec.is_set() {
                let _ = polaczenie.close();
                break;
            }
            let kopia = Arc::clone(&self);
            let uchwyt = thread::spawn(move || kopia.obsluz_polaczenie(polaczenie));
            let mut rozmowy = self.rozmowy.lock().unwrap_or_else(|e| e.into_inner());
            rozmowy.retain(|h| !h.is_finished());
            rozmowy.push(uchwyt);
        }
    }

    fn obsluz_polaczenie(self: Arc<Self>, polaczenie: Box<dyn Polaczenie>) {
        self.rozmowa(polaczenie);
    }

    fn rozmowa(self: &Arc<Self>, polaczenie: Box<dyn Polaczenie>) {
        let koniec = Instant::now() + Duration::from_secs_f64(LIMIT_ROZMOWY);
        let z = ZLimitem::nowy(polaczenie, koniec);
        let klucz = self.klucz.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let wynik = (|| -> Result<(), BladPol> {
            deliver_challenge(&z, &klucz, self.zaleznosci.as_ref())?;
            answer_challenge(&z, &klucz)?;
            let surowe = z.recv_bytes(Some(MAKS_WIADOMOSCI))?;
            let tekst = String::from_utf8(surowe).map_err(|_| BladPol::Wartosc("utf-8".to_owned()))?;
            let zadanie: Value =
                jarvo_fundament::json::loads(&tekst).map_err(|_| BladPol::Wartosc("json".to_owned()))?;
            let odp = if zadanie.is_object() {
                match (self.obsluz)(zadanie) {
                    Ok(v) => v,
                    Err(blad) => serde_json::json!({"ok": false, "blad": tekst_bledu(&blad)}),
                }
            } else {
                serde_json::json!({"ok": false, "blad": "Wiadomość musi być obiektem JSON."})
            };
            let wyslane = serde_json::to_vec(&odp).map_err(|_| BladPol::Wartosc("json".to_owned()))?;
            z.send_bytes(&wyslane)
        })();
        if let Err(BladPol::Uwierzytelnienie) = wynik
            && !self.koniec.is_set()
        {
            (self.log)("kanał: odrzucone połączenie bez właściwego klucza");
        }
        z.close();
    }

    pub fn zamknij(&self, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
        self.koniec.set();
        for _ in 0..3 {
            let zywy = self
                .watek
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|h| !h.is_finished());
            if !zywy {
                break;
            }
            if let Ok(polaczenie) = self
                .zaleznosci
                .polacz_kanal(&self.adres, &self.rodzina, 1.0, przerwanie)
            {
                let _ = polaczenie.close();
            }
            let koniec = Instant::now() + Duration::from_secs(2);
            loop {
                let zywy = self
                    .watek
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .is_some_and(|h| !h.is_finished());
                if !zywy || Instant::now() >= koniec {
                    break;
                }
                czekaj_ms(10, przerwanie)?;
            }
        }
        let zywy = self
            .watek
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|h| !h.is_finished());
        if zywy {
            (self.log)("kanał: wątek kanału nie skończył się, zostaje w tle do końca procesu");
        } else if let Some(h) = self.watek.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
        let termin = Instant::now() + Duration::from_secs(1);
        let rozmowy: Vec<JoinHandle<()>> = {
            let mut r = self.rozmowy.lock().unwrap_or_else(|e| e.into_inner());
            r.drain(..).collect()
        };
        for rozmowa in rozmowy {
            loop {
                if rozmowa.is_finished() || Instant::now() >= termin {
                    break;
                }
                czekaj_ms(10, przerwanie)?;
            }
            if rozmowa.is_finished() {
                let _ = rozmowa.join();
            }
        }
        if let Some(s) = self.sluchacz.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = s.close();
        }
        if self.rodzina == "AF_UNIX" {
            let adres = Path::new(&self.adres);
            if let Some(katalog) = adres.parent()
                && katalog != self.katalog_stanu.as_path()
            {
                let _ = fs::remove_dir(katalog);
            }
        }
        let _ = fs::remove_file(&self.plik_klucza);
        Ok(())
    }
}

/// Klient kanału nadzorcy.
#[derive(Debug, Clone)]
pub struct Klient {
    pub u: Uklad,
    pub limit: f64,
    pub adres: String,
    pub rodzina: String,
}

impl Klient {
    pub fn nowy(u: Uklad, limit: f64) -> Self {
        let (adres, rodzina) = adres_kanalu(&u);
        Klient {
            u,
            limit,
            adres,
            rodzina,
        }
    }

    pub fn klucz(&self) -> Result<Vec<u8>, Blad> {
        let plik = self.u.stan.join("nadzorca.klucz");
        fs::read(&plik).map_err(|_| {
            blad_nie_dziala(format!(
                "Nadzorca Jarva nie działa dla {} (brak klucza kanału). Uruchom `jarvo up` albo `jarvo serwis`.",
                self.u.root.display()
            ))
        })
    }

    fn nie_dziala_z(&self, blad: BladPol) -> Blad {
        match blad {
            BladPol::Timeout => blad_nie_dziala(format!("Nadzorca nie odpowiedział w {} s.", fmt_g(self.limit))),
            BladPol::Uwierzytelnienie => blad_nadzorcy(
                "Kanał nadzorcy odrzucił klucz (nadzorca właśnie startuje od nowa?). Spróbuj jeszcze raz.",
            ),
            inny => blad_nie_dziala(format!(
                "Nadzorca Jarva nie działa albo dopiero startuje ({}).",
                inny.nazwa()
            )),
        }
    }

    pub fn zapytaj(&self, zadanie: Value, z: &dyn KanalZaleznosci, przerwanie: &dyn Przerwanie) -> Result<Value, Blad> {
        let klucz = self.klucz()?;
        let koniec = Instant::now() + Duration::from_secs_f64(self.limit);
        let polaczenie = z
            .polacz_kanal(&self.adres, &self.rodzina, self.limit, przerwanie)
            .map_err(|b| self.nie_dziala_z(b))?;
        let zlimit = ZLimitem::nowy(polaczenie, koniec);
        let wynik = (|| -> Result<Value, BladPol> {
            answer_challenge(&zlimit, &klucz)?;
            deliver_challenge(&zlimit, &klucz, z)?;
            let wyslane = serde_json::to_vec(&zadanie).map_err(|_| BladPol::Wartosc("json".to_owned()))?;
            zlimit.send_bytes(&wyslane)?;
            let surowe = zlimit.recv_bytes(Some(MAKS_WIADOMOSCI))?;
            let tekst = String::from_utf8(surowe).map_err(|_| BladPol::Wartosc("utf-8".to_owned()))?;
            jarvo_fundament::json::loads(&tekst).map_err(|_| BladPol::Wartosc("json".to_owned()))
        })();
        zlimit.close();
        let odp = wynik.map_err(|b| self.nie_dziala_z(b))?;
        let ok = odp.as_object().and_then(|m| m.get("ok")).and_then(Value::as_bool);
        if ok != Some(true) {
            let tekst = odp
                .as_object()
                .and_then(|m| m.get("blad"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Nadzorca odrzucił polecenie.");
            return Err(blad_nadzorcy(tekst));
        }
        Ok(odp)
    }

    pub fn status(&self, z: &dyn KanalZaleznosci, przerwanie: &dyn Przerwanie) -> Result<Value, Blad> {
        let odp = self.zapytaj(serde_json::json!({"polecenie": "status"}), z, przerwanie)?;
        Ok(odp.get("stan").cloned().unwrap_or(Value::Null))
    }

    pub fn restart(&self, nazwa: &str, z: &dyn KanalZaleznosci, przerwanie: &dyn Przerwanie) -> Result<Value, Blad> {
        self.zapytaj(
            serde_json::json!({"polecenie": "restart", "nazwa": nazwa}),
            z,
            przerwanie,
        )
    }

    pub fn stop(
        &self,
        czekaj_s: f64,
        powod: &str,
        z: &dyn KanalZaleznosci,
        przerwanie: &dyn Przerwanie,
    ) -> Result<Value, Blad> {
        let powod = if powod.is_empty() { "stop z kanału" } else { powod };
        let odp = self.zapytaj(serde_json::json!({"polecenie": "stop", "powod": powod}), z, przerwanie)?;
        if czekaj_s > 0.0 {
            let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s);
            let odcisk = odp.get("odcisk").cloned().unwrap_or(Value::Null);
            let pid = odp.get("pid").and_then(Value::as_i64);
            while odcisk
                .as_str()
                .is_some_and(|o| odcisk_procesu(pid).as_deref() == Some(o))
            {
                if Instant::now() >= koniec {
                    return Err(blad_nadzorcy(format!(
                        "Nadzorca nie zatrzymał się w {} s (pid {}).",
                        fmt_g(czekaj_s),
                        pid.unwrap_or(0)
                    )));
                }
                czekaj_ms(100, przerwanie)?;
            }
        }
        Ok(odp)
    }
}

/// Tworzy klienta kanału; `NadzorcaNieDziala`, gdy brak klucza kanału.
pub fn polacz_klient(u: Uklad, limit: f64) -> Result<Klient, Blad> {
    let k = Klient::nowy(u, limit);
    k.klucz()?;
    Ok(k)
}

/// Wynik odcisku z libproc na macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikOdcisk {
    Napis(String),
    Brak,
    Niedostepne,
}

#[cfg(windows)]
mod win_proc {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;
    pub const INVALID_HANDLE: Handle = usize::MAX as Handle;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Filetime {
        pub low: u32,
        pub high: u32,
    }

    #[repr(C)]
    pub struct ProcessEntry32W {
        pub size: u32,
        pub usage: u32,
        pub process_id: u32,
        pub default_heap_id: usize,
        pub module_id: u32,
        pub threads: u32,
        pub parent_process_id: u32,
        pub pri_class_base: i32,
        pub flags: u32,
        pub exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateToolhelp32Snapshot(dwflags: u32, th32processid: u32) -> Handle;
        pub fn Process32FirstW(h: Handle, lppe: *mut ProcessEntry32W) -> i32;
        pub fn Process32NextW(h: Handle, lppe: *mut ProcessEntry32W) -> i32;
        pub fn OpenProcess(dostep: u32, dziedzic: i32, pid: u32) -> Handle;
        pub fn GetExitCodeProcess(h: Handle, kod: *mut u32) -> i32;
        pub fn GetProcessTimes(
            h: Handle,
            utworzenie: *mut Filetime,
            wyjscie: *mut Filetime,
            jadro: *mut Filetime,
            uzytkownik: *mut Filetime,
        ) -> i32;
        pub fn TerminateProcess(h: Handle, kod: u32) -> i32;
        pub fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
        pub fn CloseHandle(h: Handle) -> i32;
    }

    pub fn nazwa_z_szerokiej(s: &[u16]) -> String {
        let koniec = s.iter().position(|&z| z == 0).unwrap_or(s.len());
        String::from_utf16_lossy(&s[..koniec])
    }
}

/// Procesy komputera: (PID, PID rodzica, nazwa pliku programu).
#[cfg(windows)]
pub fn procesy_windows() -> Vec<(i64, i64, String)> {
    use win_proc::*;
    let mut wynik = Vec::new();
    // SAFETY: wywołanie systemowe z poprawnymi argumentami; uchwyt zamykany poniżej.
    let migawka = unsafe { CreateToolhelp32Snapshot(0x2, 0) };
    if migawka.is_null() || migawka == INVALID_HANDLE {
        return wynik;
    }
    // SAFETY: struktura jest zerowana i ma podany rozmiar; uchwyt żyje do CloseHandle.
    unsafe {
        let mut wpis: ProcessEntry32W = std::mem::zeroed();
        wpis.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut jest = Process32FirstW(migawka, &mut wpis);
        while jest != 0 {
            wynik.push((
                i64::from(wpis.process_id),
                i64::from(wpis.parent_process_id),
                nazwa_z_szerokiej(&wpis.exe_file),
            ));
            jest = Process32NextW(migawka, &mut wpis);
        }
        CloseHandle(migawka);
    }
    wynik
}

#[cfg(windows)]
fn czas_startu_windows(h: win_proc::Handle) -> Option<u64> {
    use win_proc::*;
    let mut t = [
        Filetime { low: 0, high: 0 },
        Filetime { low: 0, high: 0 },
        Filetime { low: 0, high: 0 },
        Filetime { low: 0, high: 0 },
    ];
    // SAFETY: uchwyt procesu i cztery poprawne struktury.
    let ok = unsafe { GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) };
    (ok != 0).then(|| (u64::from(t[0].high) << 32) | u64::from(t[0].low))
}

/// Czas startu procesu jako tekst: odróżnia go od innego procesu z tym samym PID-em.
pub fn odcisk_procesu(pid: Option<i64>) -> Option<String> {
    let pid = pid?;
    if pid <= 0 {
        return None;
    }
    #[cfg(windows)]
    {
        use win_proc::*;
        // SAFETY: OpenProcess z prawem zapytania; uchwyt zamykany w finally.
        let h = unsafe { OpenProcess(0x1000, 0, pid as u32) };
        if h.is_null() || h == INVALID_HANDLE {
            return None;
        }
        let wynik = (|| {
            let mut kod: u32 = 0;
            // SAFETY: uchwyt procesu i wskaźnik na kod wyjścia.
            if unsafe { GetExitCodeProcess(h, &mut kod) } == 0 || kod != 259 {
                return None;
            }
            czas_startu_windows(h).map(|c| c.to_string())
        })();
        // SAFETY: uchwyt z OpenProcess, zamykany raz.
        unsafe { CloseHandle(h) };
        wynik
    }
    #[cfg(target_os = "linux")]
    {
        let tekst = fs::read(format!("/proc/{pid}/stat")).ok()?;
        let tekst = String::from_utf8_lossy(&tekst);
        let (_, reszta) = tekst.rsplit_once(')')?;
        let pola: Vec<&str> = reszta.split_whitespace().collect();
        if pola.len() > 19 && pola[0] != "Z" && pola[0] != "X" {
            Some(pola[19].to_owned())
        } else {
            None
        }
    }
    #[cfg(target_os = "macos")]
    {
        match odcisk_bsd(pid) {
            WynikOdcisk::Napis(s) => Some(s),
            WynikOdcisk::Brak => None,
            WynikOdcisk::Niedostepne => odcisk_ps(pid),
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn info_bsd(pid: i64) -> Option<libc::proc_bsdinfo> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: proc_bsdinfo zawiera wyłącznie liczby i tablice liczb.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let rozmiar = std::mem::size_of_val(&info) as i32;
    // SAFETY: PROC_PIDTBSDINFO zapisuje strukturę proc_bsdinfo do bufora podanego rozmiaru.
    let n = unsafe { libc::proc_pidinfo(pid, 3, 0, std::ptr::from_mut(&mut info).cast(), rozmiar) };
    (n == rozmiar && info.pbi_pid == pid as u32).then_some(info)
}

/// macOS: czas startu z jądra (libproc), niezależny od locale i strefy.
pub fn odcisk_bsd(pid: i64) -> WynikOdcisk {
    #[cfg(target_os = "macos")]
    {
        static DOSTEPNE: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| info_bsd(i64::from(std::process::id())).is_some());
        if !*DOSTEPNE {
            return WynikOdcisk::Niedostepne;
        }
        let Some(info) = info_bsd(pid) else {
            return WynikOdcisk::Brak;
        };
        if info.pbi_status == 5 {
            return WynikOdcisk::Brak;
        }
        WynikOdcisk::Napis(format!("bsd:{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        WynikOdcisk::Niedostepne
    }
}

/// Odcisk z `ps` w locale C i strefie UTC (macOS bez libproc).
pub fn odcisk_ps(pid: i64) -> Option<String> {
    let ps = if Path::new("/bin/ps").exists() { "/bin/ps" } else { "ps" };
    let mut polecenie = Command::new(ps);
    polecenie
        .args(["-o", "stat=", "-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .env("TZ", "UTC0")
        .stdin(std::process::Stdio::null());
    let wyjscie = proces::proba(&mut polecenie, Duration::from_secs(10)).ok().flatten()?;
    if !wyjscie.status.success() {
        return None;
    }
    let tekst = String::from_utf8_lossy(&wyjscie.stdout);
    let tekst = tekst.trim();
    let (stan, start) = tekst.split_once(' ').unwrap_or((tekst, ""));
    let start = start.split_whitespace().collect::<Vec<_>>().join(" ");
    if stan.is_empty() || stan.starts_with('Z') || start.is_empty() {
        return None;
    }
    Some(format!("ps:{start}"))
}

/// Nazwa programu procesu (Windows: plik .exe, Linux: comm, macOS: nazwa z jądra) albo None.
pub fn nazwa_procesu(pid: i64) -> Option<String> {
    if WINDOWS {
        #[cfg(windows)]
        {
            return procesy_windows()
                .into_iter()
                .find(|(p, _, _)| *p == pid)
                .map(|(_, _, exe)| exe)
                .filter(|s| !s.is_empty());
        }
        #[cfg(not(windows))]
        {
            let _ = pid;
            return None;
        }
    }
    if LINUX {
        let dane = fs::read(format!("/proc/{pid}/comm")).ok()?;
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = system::py_strip(&tekst);
        return (!tekst.is_empty()).then(|| tekst.to_owned());
    }
    if MACOS {
        #[cfg(target_os = "macos")]
        {
            let info = info_bsd(pid)?;
            let nazwa: &[libc::c_char] = if info.pbi_name[0] != 0 {
                &info.pbi_name
            } else {
                &info.pbi_comm
            };
            let koniec = nazwa.iter().position(|&z| z == 0).unwrap_or(nazwa.len());
            // SAFETY: c_char ma rozmiar bajtu, odczyt tylko do końca tablicy.
            let bajty = unsafe { std::slice::from_raw_parts(nazwa.as_ptr().cast(), koniec) };
            return (!bajty.is_empty()).then(|| String::from_utf8_lossy(bajty).into_owned());
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = pid;
            return None;
        }
    }
    None
}

/// Bezpośrednie dzieci procesu na Windows jako (pid, odcisk), bez conhost.exe i starszych od rodzica.
pub fn dzieci(pid: i64) -> Vec<(i64, String)> {
    if !WINDOWS {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        let Some(rodzic) = odcisk_procesu(Some(pid)) else {
            return Vec::new();
        };
        let Ok(rodzic_czas) = rodzic.parse::<i64>() else {
            return Vec::new();
        };
        let mut wynik = Vec::new();
        for (d, ppid, exe) in procesy_windows() {
            if ppid != pid || d == 0 || d == pid || exe.eq_ignore_ascii_case("conhost.exe") {
                continue;
            }
            if let Some(odcisk) = odcisk_procesu(Some(d))
                && let Ok(czas) = odcisk.parse::<i64>()
                && czas >= rodzic_czas
            {
                wynik.push((d, odcisk));
            }
        }
        wynik
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Vec::new()
    }
}

/// Twarde zabicie jednego procesu (bez drzewa), z odciskiem tylko gdy to dalej ten sam proces.
pub fn zabij_pid(pid: i64, odcisk: Option<&str>) -> bool {
    if WINDOWS {
        #[cfg(windows)]
        {
            use win_proc::*;
            // SAFETY: OpenProcess z prawami zakończenia i zapytania.
            let h = unsafe { OpenProcess(0x0001 | 0x1000 | 0x0010_0000, 0, pid as u32) };
            if h.is_null() || h == INVALID_HANDLE {
                return false;
            }
            let wynik = (|| {
                if let Some(odcisk) = odcisk {
                    let czas = czas_startu_windows(h).map(|c| c.to_string());
                    if czas.as_deref() != Some(odcisk) {
                        return false;
                    }
                }
                // SAFETY: uchwyt procesu z prawem zakończenia.
                if unsafe { TerminateProcess(h, 1) } == 0 {
                    return false;
                }
                // SAFETY: czekanie na uchwycie procesu.
                unsafe { WaitForSingleObject(h, 5000) };
                true
            })();
            // SAFETY: uchwyt z OpenProcess, zamykany raz.
            unsafe { CloseHandle(h) };
            return wynik;
        }
        #[cfg(not(windows))]
        {
            return false;
        }
    }
    if let Some(odcisk) = odcisk
        && odcisk_procesu(Some(pid)).as_deref() != Some(odcisk)
    {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: kill z pidem i sygnałem SIGKILL.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Prośba o zakończenie: POSIX SIGTERM, Windows Ctrl+Break do grupy procesów.
pub fn lagodnie(pid: i64) -> bool {
    if !WINDOWS {
        #[cfg(unix)]
        {
            // SAFETY: kill z pidem i sygnałem SIGTERM.
            return unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) == 0 };
        }
        #[cfg(not(unix))]
        {
            return false;
        }
    }
    #[cfg(windows)]
    {
        let Ok(jarvo) = std::env::current_exe() else {
            return false;
        };
        let mut polecenie = Command::new(jarvo);
        polecenie
            .args([CTRL_BREAK, &pid.to_string()])
            .stdin(std::process::Stdio::null());
        matches!(
            proces::proba(&mut polecenie, Duration::from_secs(15)),
            Ok(Some(wyjscie)) if wyjscie.status.success()
        )
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Czy argv[0] usługi jest launcher em (Windows: `Scripts\\python.exe` venvu).
pub fn czy_launcher(usluga: &Usluga) -> bool {
    if !WINDOWS {
        return false;
    }
    if let Some(l) = usluga.launcher {
        return l;
    }
    let pierwszy = usluga.argv.first().cloned().unwrap_or_default();
    let p = PathBuf::from(&pierwszy);
    let nazwa = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let rodzic = p
        .parent()
        .and_then(|n| n.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    (nazwa == "python.exe" || nazwa == "pythonw.exe")
        && rodzic == "scripts"
        && p.parent()
            .and_then(|d| d.parent())
            .map(|d| d.join("pyvenv.cfg").is_file())
            .unwrap_or(false)
}

#[cfg(windows)]
fn pid_portu_windows(port: i64) -> Option<i64> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut rozmiar = 0;
    let rodzina = u32::from(AF_INET);
    // SAFETY: null z zerowym rozmiarem pyta o wymaganą liczbę bajtów.
    unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut rozmiar,
            0,
            rodzina,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    let mut tabela = Vec::<u32>::new();
    for _ in 0..4 {
        // Zapewnij miejsce na porty otwarte od zapytania o rozmiar.
        rozmiar = rozmiar.checked_add(4096)?;
        tabela.resize((rozmiar as usize).div_ceil(4), 0);
        // SAFETY: bufor wyrównany dla DWORD ma co najmniej rozmiar bajtów.
        let kod = unsafe {
            GetExtendedTcpTable(
                tabela.as_mut_ptr().cast(),
                &mut rozmiar,
                0,
                rodzina,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if kod == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if kod != ERROR_SUCCESS {
            return None;
        }
        // MIB_TCPTABLE_OWNER_PID: licznik i po sześć DWORD na wiersz MIB_TCPROW_OWNER_PID.
        let (&ile, wpisy) = tabela.split_first()?;
        return wpisy
            .as_chunks::<6>()
            .0
            .iter()
            .take(ile as usize)
            .filter(|w| i64::from(u16::from_be(w[2] as u16)) == port)
            .map(|w| (!matches!(w[1], 0 | 0x0100007f), w[5]))
            .min()
            .map(|(_, pid)| i64::from(pid));
    }
    None
}

#[cfg(target_os = "linux")]
fn pid_portu_linux(port: i64) -> Option<i64> {
    let port_hex = format!("{port:04X}");
    let mut gniazda = std::collections::HashSet::new();
    for plik in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(dane) = fs::read(plik) else { continue };
        let tekst = String::from_utf8_lossy(&dane);
        for linia in tekst.lines().skip(1) {
            let pola: Vec<&str> = linia.split_whitespace().collect();
            if pola.len() > 9
                && pola[3] == "0A"
                && pola[9] != "0"
                && pola[1].rsplit(':').next().unwrap_or("").eq_ignore_ascii_case(&port_hex)
            {
                gniazda.insert(format!("socket:[{}]", pola[9]));
            }
        }
    }
    if gniazda.is_empty() {
        return None;
    }
    let Ok(procesy) = fs::read_dir("/proc") else {
        return None;
    };
    for proces in procesy.flatten() {
        let nazwa = proces.file_name();
        let nazwa = nazwa.to_string_lossy();
        if !nazwa.chars().all(|z| z.is_ascii_digit()) {
            continue;
        }
        let Ok(deskryptory) = fs::read_dir(proces.path().join("fd")) else {
            continue;
        };
        for fd in deskryptory.flatten() {
            if let Ok(cel) = fs::read_link(fd.path())
                && gniazda.contains(cel.to_string_lossy().as_ref())
                && let Ok(pid) = nazwa.parse::<i64>()
            {
                return Some(pid);
            }
        }
    }
    None
}

fn pid_portu_macos(port: i64) -> (Option<i64>, Option<String>) {
    let lsof = if Path::new("/usr/sbin/lsof").exists() {
        "/usr/sbin/lsof".to_owned()
    } else {
        match system::ktory(std::ffi::OsStr::new("lsof"), std::env::var_os("PATH").as_deref()) {
            Some(p) => p.to_string_lossy().into_owned(),
            None => return (None, None),
        }
    };
    let mut polecenie = Command::new(lsof);
    polecenie
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpc"])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null());
    let Some(wyjscie) = proces::proba(&mut polecenie, Duration::from_secs(5)).ok().flatten() else {
        return (None, None);
    };
    let tekst = String::from_utf8_lossy(&wyjscie.stdout);
    let mut pid = None;
    let mut nazwa = None;
    for linia in tekst.lines() {
        if let Some(rest) = linia.strip_prefix('p')
            && pid.is_none()
            && rest.chars().all(|z| z.is_ascii_digit())
        {
            pid = rest.parse::<i64>().ok();
        } else if let Some(rest) = linia.strip_prefix('c')
            && pid.is_some()
            && nazwa.is_none()
        {
            nazwa = (!rest.is_empty()).then(|| rest.to_owned());
        }
    }
    (pid, nazwa)
}

/// Kto słucha na 127.0.0.1:<port>: (PID, nazwa), (None, None), gdy port zajęty bez właściciela, albo None.
pub fn wlasciciel_portu(port: i64) -> Option<(Option<i64>, Option<String>)> {
    let adres = SocketAddr::from(([127, 0, 0, 1], port as u16));
    let Ok(_polaczenie) = TcpStream::connect_timeout(&adres, Duration::from_secs(1)) else {
        return None;
    };
    let (pid, nazwa) = if MACOS {
        pid_portu_macos(port)
    } else {
        #[cfg(target_os = "linux")]
        let pid = pid_portu_linux(port);
        #[cfg(windows)]
        let pid = pid_portu_windows(port);
        #[cfg(not(any(windows, target_os = "linux")))]
        let pid = None;
        (pid, None)
    };
    Some((pid, nazwa.or_else(|| pid.and_then(nazwa_procesu))))
}

/// Opis właściciela portu do komunikatu kodu 75.
pub fn opis_wlasciciela(pid: Option<i64>, nazwa: Option<&str>) -> String {
    let Some(pid) = pid else {
        return "system nie podał, który".to_owned();
    };
    match nazwa.filter(|s| !s.is_empty()) {
        Some(nazwa) => format!("PID {pid}, {nazwa}"),
        None => format!("PID {pid}"),
    }
}

fn parsuj_http(adres: &str) -> Option<(String, u16, String)> {
    let reszta = adres.strip_prefix("http://")?;
    let (host_port, sciezka) = match reszta.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (reszta, "/".to_owned()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_owned(), p.parse::<u16>().ok()?),
        None => (host_port.to_owned(), 80),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port, sciezka))
}

fn polacz_tcp(host: &str, port: u16, koniec: Instant, przerwanie: &dyn Przerwanie) -> Result<Option<TcpStream>, Blad> {
    let Ok(adresy) = format!("{host}:{port}").to_socket_addrs() else {
        return Ok(None);
    };
    for adres in adresy {
        sprawdz(przerwanie)?;
        let pozostalo = koniec.saturating_duration_since(Instant::now());
        if pozostalo.is_zero() {
            return Ok(None);
        }
        if let Ok(s) = TcpStream::connect_timeout(&adres, pozostalo) {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

fn http_get(
    adres: &str,
    limit: f64,
    przerwanie: &dyn Przerwanie,
    czytaj_cialo: bool,
) -> Result<Option<(u16, Vec<u8>)>, Blad> {
    let Some((host, port, sciezka)) = parsuj_http(adres) else {
        return Ok(None);
    };
    let koniec = Instant::now() + Duration::from_secs_f64(limit.max(0.0));
    let Some(mut s) = polacz_tcp(&host, port, koniec, przerwanie)? else {
        return Ok(None);
    };
    let zapytanie = format!(
        "GET {sciezka} HTTP/1.1\r\nHost: {host}:{port}\r\nUser-Agent: jarvo-nadzorca/1\r\nConnection: close\r\n\r\n"
    );
    if s.set_write_timeout(Some(Duration::from_millis(100))).is_err() {
        return Ok(None);
    }
    let bajty = zapytanie.as_bytes();
    let mut wyslane = 0;
    while wyslane < bajty.len() {
        sprawdz(przerwanie)?;
        if Instant::now() >= koniec {
            return Ok(None);
        }
        match s.write(&bajty[wyslane..]) {
            Ok(0) => return Ok(None),
            Ok(n) => wyslane += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => continue,
            Err(_) => return Ok(None),
        }
    }
    if s.set_read_timeout(Some(Duration::from_millis(100))).is_err() {
        return Ok(None);
    }
    let mut bufor = Vec::new();
    let mut naglowki_koniec = None;
    let mut tresc_dlugosc: Option<usize> = None;
    let mut kod = 0u16;
    loop {
        sprawdz(przerwanie)?;
        if Instant::now() >= koniec {
            return Ok(None);
        }
        let mut kawalek = [0u8; 4096];
        match s.read(&mut kawalek) {
            Ok(0) => break,
            Ok(n) => {
                bufor.extend_from_slice(&kawalek[..n]);
                if bufor.len() > MAKS_WIADOMOSCI + 8192 {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => continue,
            Err(_) => return Ok(None),
        }
        if naglowki_koniec.is_none()
            && let Some(pozycja) = bufor.windows(4).position(|w| w == b"\r\n\r\n")
        {
            naglowki_koniec = Some(pozycja + 4);
            let naglowki = String::from_utf8_lossy(&bufor[..pozycja]);
            let mut linie = naglowki.lines();
            let pierwsza = linie.next().unwrap_or("");
            kod = pierwsza
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            for linia in linie {
                if let Some((klucz, wartosc)) = linia.split_once(':')
                    && klucz.trim().eq_ignore_ascii_case("content-length")
                {
                    tresc_dlugosc = wartosc.trim().parse::<usize>().ok();
                }
            }
            if !czytaj_cialo {
                return Ok(Some((kod, Vec::new())));
            }
        }
        if let Some(k) = naglowki_koniec {
            let dlugosc_ciala = bufor.len() - k;
            if let Some(wymagane) = tresc_dlugosc
                && dlugosc_ciala >= wymagane
            {
                break;
            }
        }
    }
    let Some(k) = naglowki_koniec else {
        return Ok(None);
    };
    let mut cialo = bufor[k..].to_vec();
    if let Some(wymagane) = tresc_dlugosc {
        cialo.truncate(wymagane.min(cialo.len()));
    }
    if cialo.len() > MAKS_WIADOMOSCI {
        cialo.truncate(MAKS_WIADOMOSCI);
    }
    Ok(Some((kod, cialo)))
}

/// GET `adres` (pętla zwrotna, bez proxy systemu) zwraca 200.
pub fn http_gotowa_z(adres: &str, limit: f64, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
    Ok(matches!(http_get(adres, limit, przerwanie, false)?, Some((200, _))))
}

/// GET `adres` zwraca 200.
pub fn http_gotowa(adres: &str, limit: f64) -> bool {
    http_gotowa_z(adres, limit, &BezPrzerwania).unwrap_or(false)
}

/// `_ta_sama_sciezka`: porównanie po normcase, expanduser i realpath.
pub fn ta_sama_sciezka(a: &str, b: &str) -> bool {
    let pelna = |s: &str| -> Option<String> {
        let rozwinieta = system::rozwin_dom_os(std::ffi::OsStr::new(s));
        let p = system::pathlib(&rozwinieta);
        let real = system::realpath(p.as_os_str()).ok()?;
        Some(system::normcase(real.as_os_str()).to_string_lossy().into_owned())
    };
    match (pelna(a), pelna(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Panel TEGO HERMES_HOME odpowiada: 200 i `hermes_home` wskazuje `dane` albo `auth_required`.
pub fn panel_gotowy_z(adres: &str, dane: &Path, limit: f64, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
    let Some((kod, cialo)) = http_get(adres, limit, przerwanie, true)? else {
        return Ok(false);
    };
    if kod != 200 {
        return Ok(false);
    }
    let tekst = String::from_utf8_lossy(&cialo);
    let Ok(tresc) = jarvo_fundament::json::loads(&tekst) else {
        return Ok(false);
    };
    let Some(mapa) = tresc.as_object() else {
        return Ok(false);
    };
    match mapa.get("hermes_home") {
        None | Some(Value::Null) => Ok(mapa.get("auth_required") == Some(&Value::Bool(true))),
        Some(Value::String(dom)) => Ok(ta_sama_sciezka(dom, &dane.to_string_lossy())),
        _ => Ok(false),
    }
}

/// Panel TEGO HERMES_HOME odpowiada.
pub fn panel_gotowy(adres: &str, dane: &Path, limit: f64) -> bool {
    panel_gotowy_z(adres, dane, limit, &BezPrzerwania).unwrap_or(false)
}

#[cfg(unix)]
fn gniazdo_bramy(dane: &Path) -> Option<PathBuf> {
    let bezposrednie = dane.join("gateway.sock");
    if bezposrednie.exists() {
        return Some(bezposrednie);
    }
    let wskaznik = dane.join("gateway.sock.path");
    let cel = fs::read_to_string(wskaznik).ok()?;
    let cel = system::py_strip(&cel);
    if cel.is_empty() {
        return None;
    }
    let p = PathBuf::from(cel);
    p.exists().then_some(p)
}

fn czytaj_linie<F>(mut czytaj: F, koniec: Instant, przerwanie: &dyn Przerwanie) -> Result<Option<Vec<u8>>, Blad>
where
    F: FnMut() -> io::Result<Vec<u8>>,
{
    let mut kawalki: Vec<Vec<u8>> = Vec::new();
    let mut suma = 0usize;
    while Instant::now() < koniec {
        sprawdz(przerwanie)?;
        let k = match czytaj() {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        };
        if k.is_empty() {
            break;
        }
        suma += k.len();
        let ma_linie = k.contains(&b'\n');
        kawalki.push(k);
        if ma_linie || suma > MAKS_WIADOMOSCI {
            break;
        }
    }
    let wszystkie: Vec<u8> = kawalki.concat();
    let linia = wszystkie.split(|&b| b == b'\n').next().unwrap_or(&[]);
    if linia.is_empty() {
        Ok(None)
    } else {
        Ok(Some(linia.to_vec()))
    }
}

/// Jedno pytanie do kanału sterującego bramy; None, gdy brama nie odpowiada.
pub fn zapytaj_brame_z(
    dane: &Path,
    polecenie: &str,
    limit: f64,
    przerwanie: &dyn Przerwanie,
) -> Result<Option<Value>, Blad> {
    let zadanie = serde_json::json!({"verb": polecenie, "id": 1, "protocol": 1});
    let mut linia = serde_json::to_vec(&zadanie).unwrap_or_default();
    linia.push(b'\n');
    let koniec = Instant::now() + Duration::from_secs_f64(limit.max(0.0));
    let surowe = if WINDOWS {
        let nazwa = potok_bramy_sciezka(dane);
        let mut plik = loop {
            sprawdz(przerwanie)?;
            match OpenOptions::new().read(true).write(true).open(&nazwa) {
                Ok(f) => break f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(_) => {
                    if Instant::now() >= koniec {
                        return Ok(None);
                    }
                    czekaj_ms(50, przerwanie)?;
                }
            }
        };
        if plik.write_all(&linia).is_err() {
            return Ok(None);
        }
        czytaj_linie(
            || {
                let mut b = vec![0u8; 65536];
                let n = plik.read(&mut b)?;
                b.truncate(n);
                Ok(b)
            },
            koniec,
            przerwanie,
        )?
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::net::UnixStream;
            let Some(sciezka) = gniazdo_bramy(dane) else {
                return Ok(None);
            };
            let Ok(mut s) = UnixStream::connect(&sciezka) else {
                return Ok(None);
            };
            let _ = s.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
            let mut wyslane = 0;
            while wyslane < linia.len() {
                sprawdz(przerwanie)?;
                if Instant::now() >= koniec {
                    return Ok(None);
                }
                match s.write(&linia[wyslane..]) {
                    Ok(0) => return Ok(None),
                    Ok(n) => wyslane += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                        continue;
                    }
                    Err(_) => return Ok(None),
                }
            }
            czytaj_linie(
                || {
                    let mut b = vec![0u8; 65536];
                    let n = s.read(&mut b)?;
                    b.truncate(n);
                    Ok(b)
                },
                koniec,
                przerwanie,
            )?
        }
        #[cfg(not(unix))]
        {
            let _ = dane;
            None
        }
    };
    let Some(surowe) = surowe else {
        return Ok(None);
    };
    let tekst = String::from_utf8_lossy(&surowe);
    let Ok(odp) = jarvo_fundament::json::loads(&tekst) else {
        return Ok(None);
    };
    let wynik = odp
        .as_object()
        .filter(|m| m.get("ok") == Some(&Value::Bool(true)))
        .and_then(|m| m.get("result"))
        .filter(|v| v.is_object())
        .cloned();
    Ok(wynik)
}

fn potok_bramy_sciezka(dane: &Path) -> String {
    potok_bramy(dane)
}

/// Jedno pytanie do kanału sterującego bramy.
pub fn zapytaj_brame(dane: &Path, polecenie: &str, limit: f64) -> Option<Value> {
    zapytaj_brame_z(dane, polecenie, limit, &BezPrzerwania).unwrap_or(None)
}

/// Port API bramy z `<dane>/.env` albo None bez klucza API.
pub fn port_api_bramy(dane: &Path) -> Option<i64> {
    api_bramy(dane).map(|(port, _)| port)
}

/// Port i klucz API bramy z `<dane>/.env` albo None bez klucza API.
pub fn api_bramy(dane: &Path) -> Option<(i64, String)> {
    let plik = dane.join(".env");
    let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 10).ok()?;
    let mut wartosci: HashMap<String, String> = HashMap::new();
    for linia in tekst.lines() {
        let linia = system::py_strip(linia);
        let linia = linia.strip_prefix("export ").unwrap_or(linia);
        let (klucz, wartosc) = match linia.split_once('=') {
            Some((k, w)) => (k, w),
            None => (linia, ""),
        };
        let wartosc = system::py_strip(wartosc).trim_matches(|z| z == '\'' || z == '"');
        wartosci.insert(system::py_strip(klucz).to_owned(), wartosc.to_owned());
    }
    let klucz = wartosci.remove("API_SERVER_KEY").filter(|k| k.chars().count() >= 16)?;
    let port = match wartosci.get("API_SERVER_PORT").filter(|s| !s.is_empty()) {
        Some(s) => s.parse::<i64>().unwrap_or(8642),
        None => 8642,
    };
    Some((port, klucz))
}

/// Brama tego HERMES_HOME odpowiada na `identify`, a z włączonym API także na `/health`.
pub fn brama_gotowa_z(dane: &Path, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
    if zapytaj_brame_z(dane, "identify", 2.0, przerwanie)?.is_none() {
        return Ok(false);
    }
    match port_api_bramy(dane) {
        None => Ok(true),
        Some(port) => http_gotowa_z(&format!("http://127.0.0.1:{port}/health"), 2.0, przerwanie),
    }
}

/// Brama tego HERMES_HOME odpowiada.
pub fn brama_gotowa(dane: &Path) -> bool {
    brama_gotowa_z(dane, &BezPrzerwania).unwrap_or(false)
}

/// `_powod_bramy`: powód zatrzymania z gateway_state.json bez tokenów.
pub fn powod_bramy(dane: &Path) -> Option<String> {
    let dane_json = wczytaj_json(&dane.join("gateway_state.json"));
    let powod = dane_json.get("exit_reason").filter(|v| prawdziwa(v));
    powod.map(|v| {
        let tekst = bez_sekretow(&tekst_pythona(v));
        tekst.chars().take(300).collect()
    })
}

/// `_plik_zatrzymania(u)`.
pub fn plik_zatrzymania(u: &Uklad) -> PathBuf {
    u.stan.join(ZNACZNIK_ZATRZYMANIA)
}

/// Znacznik trwałego zatrzymania `<stan>/zatrzymany.json`.
pub fn oznacz_zatrzymanie(u: &Uklad, powod: &str) -> Result<(), Blad> {
    let powod_tekst = bez_sekretow(powod);
    let powod_tekst: String = system::py_strip(&powod_tekst).chars().take(200).collect();
    let powod_value = if powod_tekst.is_empty() {
        Value::Null
    } else {
        Value::String(powod_tekst)
    };
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), Value::from(1));
    mapa.insert(
        "kiedy".to_owned(),
        Value::String(iso(Some(teraz_epoch())).unwrap_or_default()),
    );
    mapa.insert("powod".to_owned(), powod_value);
    mapa.insert("pid".to_owned(), Value::from(std::process::id()));
    let dane = Value::Object(mapa);
    let mut tekst = serde_json::to_string_pretty(&dane).unwrap_or_else(|_| "{}".to_owned());
    tekst.push('\n');
    przenosne::zapisz_atomowo(&plik_zatrzymania(u), tekst.as_bytes(), None, 20)
}

/// Usuwa znacznik zatrzymania; True, gdy był.
pub fn zdejmij_zatrzymanie(u: &Uklad, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
    let plik = plik_zatrzymania(u);
    for proba in 0..20 {
        match fs::remove_file(&plik) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) if system::odmowa_dostepu(&e) => {
                if !WINDOWS || proba == 19 {
                    return Err(Blad::systemu(e, &plik));
                }
                czekaj(Duration::from_secs_f64(0.05 * f64::from(proba + 1)), przerwanie)?;
            }
            Err(e) => return Err(Blad::systemu(e, &plik)),
        }
    }
    Ok(false)
}

/// Czy flota jest trwale zatrzymana.
pub fn zatrzymany(u: &Uklad) -> bool {
    plik_zatrzymania(u).is_file()
}

/// `_komunikat_zatrzymany(u)`.
pub fn komunikat_zatrzymany(u: &Uklad) -> String {
    let z = wczytaj_json(&plik_zatrzymania(u));
    let mapa = z.as_object();
    let opis: Vec<String> = ["powod", "kiedy"]
        .iter()
        .filter_map(|k| mapa.and_then(|m| m.get(*k)).filter(|v| prawdziwa(v)).map(tekst_pythona))
        .collect();
    let opis = opis.join(", ");
    format!(
        "Serwis Jarva jest zatrzymany{}, więc autostart go nie uruchamia. Start: `jarvo up` albo `jarvo serwis --wznow`.",
        if opis.is_empty() {
            String::new()
        } else {
            format!(" ({opis})")
        }
    )
}

/// Ostatni zapisany stan nadzorcy z polami `dziala` i `zatrzymanie`.
pub fn stan_z_pliku(u: &Uklad) -> Value {
    let dane = wczytaj_json(&u.stan.join("nadzorca.json"));
    let Some(mapa) = dane.as_object() else {
        return Value::Object(Map::new());
    };
    if mapa.is_empty() {
        return Value::Object(Map::new());
    }
    let mut wynik = mapa.clone();
    let n = wynik.get("nadzorca").and_then(Value::as_object);
    let stan = n.and_then(|m| m.get("stan")).and_then(Value::as_str);
    let odcisk = n.and_then(|m| m.get("odcisk")).and_then(Value::as_str);
    let pid = n.and_then(|m| m.get("pid")).and_then(Value::as_i64);
    let dziala =
        stan != Some("zatrzymany") && odcisk.is_some_and(|o| !o.is_empty()) && odcisk_procesu(pid).as_deref() == odcisk;
    wynik.insert("dziala".to_owned(), Value::Bool(dziala));
    let zatrzymanie = if zatrzymany(u) {
        let z = wczytaj_json(&plik_zatrzymania(u));
        if prawdziwa(&z) {
            z
        } else {
            let mut m = Map::new();
            m.insert("kiedy".to_owned(), Value::Null);
            Value::Object(m)
        }
    } else {
        Value::Null
    };
    wynik.insert("zatrzymanie".to_owned(), zatrzymanie);
    Value::Object(wynik)
}

/// `_komunikat_juz_dziala(u)`.
pub fn komunikat_juz_dziala(u: &Uklad) -> String {
    let dane = wczytaj_json(&u.stan.join("nadzorca.json"));
    let n = dane.get("nadzorca").and_then(Value::as_object);
    let pid = n.and_then(|m| m.get("pid")).filter(|v| prawdziwa(v));
    let pid = pid.map(|v| format!(" (pid {})", tekst_pythona(v))).unwrap_or_default();
    format!(
        "Nadzorca Jarva już działa dla {}{pid}. Stan: `jarvo serwis --status`, zatrzymanie: `jarvo serwis --stop`.",
        u.root.display()
    )
}

/// Czy blokada korzenia jest zajęta przez innego nadzorcę.
pub fn zajety(u: &Uklad, przerwanie: &dyn Przerwanie) -> Result<bool, Blad> {
    let zamek = Zamek::new(&u.stan.join("nadzorca.lock"), false);
    let mut p = || przerwanie.sprawdz();
    match zamek.zajmij(&mut p) {
        Ok(blokada) => {
            let _ = blokada.zwolnij();
            Ok(false)
        }
        Err(Blad::System { zrodlo, .. }) => {
            #[cfg(unix)]
            {
                let kod = zrodlo.raw_os_error().unwrap_or(0);
                if kod == libc::EWOULDBLOCK || kod == libc::EAGAIN {
                    return Ok(true);
                }
            }
            Err(Blad::System {
                zrodlo,
                sciezka: None,
                sciezka2: None,
            })
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        }) => Ok(true),
        Err(blad) => Err(blad),
    }
}

/// Przygotowanie polecenia usługi tuż przed startem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Przygotowanie {
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Option<Vec<(String, String)>>,
}

/// Wynik `lokalny_instalator.przygotuj_usluge`.
#[derive(Debug, Clone)]
pub struct PrzygotowanieLamy {
    pub argv: Vec<String>,
    pub katalog: String,
    pub silnik: String,
    pub env: Vec<(String, String)>,
}

/// Wynik obniżenia ustawienia modelu lokalnego.
#[derive(Debug, Clone)]
pub struct ZmianaLamy {
    pub kontekst: String,
    pub kv: String,
}

pub type FGotowa = Arc<dyn Fn() -> Result<bool, String> + Send + Sync>;
pub type FPrzedStopem = Arc<dyn Fn(Vec<i64>) -> Result<(), String> + Send + Sync>;
pub type FPowodPostoju = Arc<dyn Fn() -> Result<Option<String>, String> + Send + Sync>;
pub type FWlaczona = Arc<dyn Fn() -> Result<bool, String> + Send + Sync>;
pub type FPrzygotuj = Arc<dyn Fn() -> Result<Przygotowanie, String> + Send + Sync>;
pub type FSamonaprawa = Arc<dyn Fn() -> Result<Option<String>, String> + Send + Sync>;

/// Metadane gotowości dla wiązania PyO3 (partial jak w Pythonie).
#[derive(Debug, Clone)]
pub enum MetaGotowej {
    Brama { dane: PathBuf },
    Panel { adres: String, dane: PathBuf },
    Wektory { app: PathBuf, stan: PathBuf },
}

/// Proces pod nadzorem.
#[derive(Clone)]
pub struct Usluga {
    pub nazwa: String,
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Option<Vec<(String, String)>>,
    pub gotowa: Option<FGotowa>,
    pub kolejnosc: i64,
    pub przed_stopem: Option<FPrzedStopem>,
    pub powod_postoju: Option<FPowodPostoju>,
    pub launcher: Option<bool>,
    pub limit_stopu: Option<f64>,
    pub port: Option<i64>,
    pub wlaczona: Option<FWlaczona>,
    pub przygotuj: Option<FPrzygotuj>,
    pub samonaprawa: Option<FSamonaprawa>,
    pub gotowa_meta: Option<MetaGotowej>,
    /// Usługa wewnętrzna (np. Hermes dashboard za panelem): działa pod nadzorcą, ale nie trafia do statusu.
    pub ukryta: bool,
}

impl std::fmt::Debug for Usluga {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Usluga")
            .field("nazwa", &self.nazwa)
            .field("argv", &self.argv)
            .field("cwd", &self.cwd)
            .field("kolejnosc", &self.kolejnosc)
            .field("launcher", &self.launcher)
            .field("limit_stopu", &self.limit_stopu)
            .field("port", &self.port)
            .finish()
    }
}

impl Usluga {
    /// Pusta usługa z nazwą i argv (do budowania w testach i wiązaniu).
    pub fn nowa(nazwa: impl Into<String>, argv: Vec<String>) -> Self {
        Usluga {
            nazwa: nazwa.into(),
            argv,
            cwd: None,
            env: None,
            gotowa: None,
            kolejnosc: 0,
            przed_stopem: None,
            powod_postoju: None,
            launcher: None,
            limit_stopu: None,
            port: None,
            wlaczona: None,
            przygotuj: None,
            samonaprawa: None,
            gotowa_meta: None,
            ukryta: false,
        }
    }
}

/// `_znacznik_planowanego_stopu`: pomocnik Hermesa `python -m gateway.systemd_stop_mark <pid>` z limitem 30 s.
pub fn uruchom_znacznik_stopu(python: &Path, env: &[(String, String)], pidy: &[i64]) -> Result<(), Blad> {
    let Some(&pid) = pidy.first() else {
        return Ok(());
    };
    let mut polecenie = Command::new(python);
    polecenie
        .args(["-m", "gateway.systemd_stop_mark", &pid.to_string()])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(std::process::Stdio::null());
    match proces::proba(&mut polecenie, Duration::from_secs(30)) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Blad::komunikat(
            Rodzaj::System,
            "gateway.systemd_stop_mark nie skończył się w 30 s",
        )),
        Err(e) => Err(Blad::bez_sciezki(e)),
    }
}

/// Panel Jarva w Ruście (`jarvo-panel`) i prywatny port Hermesa za nim.
#[derive(Debug, Clone)]
pub struct PanelJarva {
    pub argv: Vec<String>,
    pub hermes_port: i64,
}

/// Zależności z innych modułów Pythona (prawdziwe sąsiady przez PyO3).
pub trait Sasiedzi: Send + Sync {
    fn argv_hermesa(&self, checkout: &Path, argumenty: &[String]) -> Result<Vec<String>, Blad>;
    /// Panel Jarva (`jarvo-panel`) zamiast dashboardu Hermesa na porcie panelu; None = dashboard Hermesa.
    fn panel_jarva(&self, _u: &Uklad, _port: i64, _env: &[(String, String)]) -> Result<Option<PanelJarva>, Blad> {
        Ok(None)
    }
    /// Losowy token sesji panelu (co najmniej 32 bajty), wspólny dla jarvo-panel i Hermesa za nim.
    fn token_panelu(&self) -> Result<String, Blad> {
        Ok(String::new())
    }
    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad>;
    fn argumenty_korzenia(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<String>, Blad>;
    fn env_podprocesu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<(String, String)>, Blad>;
    fn komputer_nakladka_bramki(&self, u: &Uklad, app: &Path) -> Result<(), Blad>;
    fn komputer_dziala(&self, u: &Uklad) -> Result<bool, Blad>;
    fn komputer_do_startu(&self, u: &Uklad, env: &[(String, String)]) -> Result<bool, Blad>;
    fn wektory_zdrowie(&self, app: &Path, stan: &Path) -> Result<bool, Blad>;
    fn lokalny_przygotuj_usluge(&self, u: &Uklad) -> Result<PrzygotowanieLamy, Blad>;
    fn lokalny_stan_uslugi(&self, u: &Uklad) -> Result<Value, Blad>;
    fn lokalny_migawka_logow(&self, u: &Uklad, log_plik: Option<&Path>) -> Result<Value, Blad>;
    fn lokalny_usluga_gotowa(
        &self,
        adres: &str,
        logi_od: &Value,
        sprawdz_odpowiedz: bool,
        silnik: &str,
    ) -> Result<(bool, Option<String>), Blad>;
    fn lokalny_obniz(&self, u: &Uklad, powod: &str) -> Result<Option<ZmianaLamy>, Blad>;
    fn lokalny_pod_nadzorca(&self, u: &Uklad) -> Result<bool, Blad>;
    fn wiedza_archiwizuj_briefy(&self, u: &Uklad) -> Result<Vec<String>, Blad>;
    fn wiedza_pora_kompilacji(&self, u: &Uklad) -> Result<bool, Blad>;
    fn wiedza_polecenie_kompilacji(
        &self,
        u: &Uklad,
        env: &[(String, String)],
    ) -> Result<WynikPoleceniaKompilacji, Blad>;
    fn wiedza_opis_kompilacji(&self, u: &Uklad, kod: i32) -> Result<String, Blad>;
    fn wiedza_rutyny_czekaja(&self, u: &Uklad) -> Result<bool, Blad>;
    fn wiedza_wlacz_po_mozgu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Option<Value>, Blad>;
    fn sprzatanie_sprzataj(&self, dane: &Path) -> Result<Vec<(String, f64)>, Blad>;
    fn instalator_stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad>;
    fn instalator_usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad>;
    fn instalator_czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad>;
    fn znacznik_planowanego_stopu(&self, python: &Path, env: &[(String, String)], pidy: &[i64]) -> Result<(), Blad>;
    fn srodowisko_jarva(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad>;
    fn uklad_z_otoczenia(&self) -> Result<Uklad, Blad>;
}

fn mapa_get<'a>(pary: &'a [(String, String)], klucz: &str) -> Option<&'a str> {
    pary.iter().find(|(k, _)| k == klucz).map(|(_, v)| v.as_str())
}

fn ustaw_zmienna(pary: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = pary.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        pary.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

/// `_port_panelu(env)`.
pub fn port_panelu(env: &[(String, String)]) -> Result<i64, Blad> {
    let tekst = match mapa_get(env, "JARVO_PANEL_PORT").filter(|s| !s.is_empty()) {
        Some(s) => s.to_owned(),
        None => PORT_PANELU.to_string(),
    };
    let tekst = system::py_strip(&tekst).to_owned();
    let port = if !tekst.is_empty() && tekst.chars().all(|z| z.is_ascii_digit()) {
        tekst.parse::<i64>().unwrap_or(0)
    } else {
        0
    };
    if !(1..=65535).contains(&port) {
        return Err(blad_nadzorcy(format!(
            "JARVO_PANEL_PORT={}: potrzebny numer portu od 1 do 65535.",
            system::repr_napisu(&tekst)
        )));
    }
    Ok(port)
}

/// Pomocnik aktualizacji z kodu bieżącej wersji albo None.
pub fn usluga_pomocnika(
    z: &Arc<dyn Sasiedzi>,
    u: &Uklad,
    env: &[(String, String)],
    app: Option<&Path>,
) -> Result<Option<Usluga>, Blad> {
    let Some(app) = app.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(None);
    };
    let start = app.join("jarvo").join("start.py");
    if !start.is_file() {
        return Ok(None);
    }
    let python = z.python_jarva(u)?;
    let argumenty = z.argumenty_korzenia(u, env)?;
    let env_pod = z.env_podprocesu(u, env)?;
    let mut argv = vec![
        python.to_string_lossy().into_owned(),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        start.to_string_lossy().into_owned(),
    ];
    argv.extend(argumenty);
    argv.push("update".to_owned());
    argv.push("--pomocnik".to_owned());
    let mut usluga = Usluga::nowa(POMOCNIK, argv);
    usluga.cwd = Some(u.stan.clone());
    usluga.env = Some(env_pod);
    usluga.kolejnosc = 2;
    usluga.limit_stopu = Some(LIMIT_STOPU_POMOCNIKA);
    Ok(Some(usluga))
}

/// Usługa wektorów odpowiada na /zdrowie z tokenem.
pub fn wektory_gotowe(z: &dyn Sasiedzi, app: &Path, stan: &Path) -> Result<bool, Blad> {
    z.wektory_zdrowie(app, stan)
}

/// Usługa `wektory` z kodu bieżącej wersji, biblioteki ONNX Runtime i modelu e5-small.
pub fn usluga_wektorow(
    z: &Arc<dyn Sasiedzi>,
    u: &Uklad,
    env: &[(String, String)],
    app: Option<&Path>,
) -> Result<Option<Usluga>, Blad> {
    let Some(app) = app.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(None);
    };
    let Some(argv) = crate::wywolania::wektory_usluga(u, app, MODEL_WEKTOROW, WATKI_WEKTOROW) else {
        return Ok(None);
    };
    let stan = u.jarvo_dane().join("state");
    let z2 = z.clone();
    let app2 = app.to_path_buf();
    let stan2 = stan.clone();
    let gotowa: FGotowa = Arc::new(move || wektory_gotowe(z2.as_ref(), &app2, &stan2).map_err(|b| tekst_bledu(&b)));
    let mut usluga = Usluga::nowa(WEKTORY, argv);
    usluga.cwd = Some(u.stan.clone());
    usluga.env = Some(env.to_vec());
    usluga.gotowa = Some(gotowa);
    usluga.kolejnosc = 3;
    usluga.limit_stopu = Some(LIMIT_STOPU_WEKTOROW);
    usluga.gotowa_meta = Some(MetaGotowej::Wektory {
        app: app.to_path_buf(),
        stan,
    });
    Ok(Some(usluga))
}

/// Usługa Komputera odpowiada na `stan` na kanale `ster`.
pub fn komputer_gotowy(z: &dyn Sasiedzi, u: &Uklad) -> Result<bool, Blad> {
    z.komputer_dziala(u)
}

/// Usługa `komputer` z kodu bieżącej wersji albo None.
pub fn usluga_komputera(
    z: &Arc<dyn Sasiedzi>,
    u: &Uklad,
    env: &[(String, String)],
    app: Option<&Path>,
) -> Result<Option<Usluga>, Blad> {
    let Some(app) = app.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(None);
    };
    let program = app
        .join("jarvo")
        .join(format!("jarvo-komputer{}", std::env::consts::EXE_SUFFIX));
    if !program.is_file() {
        return Ok(None);
    }
    if let Err(blad) = z.komputer_nakladka_bramki(u, app)
        && !matches!(
            &blad,
            Blad::System { .. }
                | Blad::Komunikat {
                    rodzaj: Rodzaj::System,
                    ..
                }
        )
    {
        return Err(blad);
    }
    let argv = vec![
        program.to_string_lossy().into_owned(),
        "usluga".to_owned(),
        "--korzen".to_owned(),
        u.root.to_string_lossy().into_owned(),
        "--zastap".to_owned(),
    ];
    let z1 = z.clone();
    let u1 = u.clone();
    let gotowa: FGotowa = Arc::new(move || komputer_gotowy(z1.as_ref(), &u1).map_err(|b| tekst_bledu(&b)));
    let z2 = z.clone();
    let u2 = u.clone();
    let env2 = env.to_vec();
    let wlaczona: FWlaczona = Arc::new(move || z2.komputer_do_startu(&u2, &env2).map_err(|b| tekst_bledu(&b)));
    let mut usluga = Usluga::nowa(KOMPUTER, argv);
    usluga.cwd = Some(u.stan.clone());
    usluga.env = Some(env.to_vec());
    usluga.gotowa = Some(gotowa);
    usluga.kolejnosc = 2;
    usluga.limit_stopu = Some(LIMIT_STOPU_KOMPUTERA);
    usluga.wlaczona = Some(wlaczona);
    Ok(Some(usluga))
}

#[derive(Debug)]
struct StanSondy {
    logi_od: Mutex<Value>,
    zweryfikowany: AtomicBool,
    blad_pamieci: Mutex<String>,
}

/// Usługa `llama` z bramką i samonaprawą.
pub fn usluga_llama(z: &Arc<dyn Sasiedzi>, u: &Uklad, env: &[(String, String)]) -> Result<Usluga, Blad> {
    let sondy = Arc::new(StanSondy {
        logi_od: Mutex::new(Value::Null),
        zweryfikowany: AtomicBool::new(false),
        blad_pamieci: Mutex::new(String::new()),
    });
    let z_p = z.clone();
    let u_p = u.clone();
    let env_p = env.to_vec();
    let sondy_p = sondy.clone();
    let przygotuj: FPrzygotuj = Arc::new(move || {
        let d = z_p.lokalny_przygotuj_usluge(&u_p).map_err(|b| tekst_bledu(&b))?;
        let stan_u = z_p.lokalny_stan_uslugi(&u_p).map_err(|b| tekst_bledu(&b))?;
        let log_p = stan_u
            .get("log_plik")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let migawka = z_p
            .lokalny_migawka_logow(&u_p, log_p.as_deref())
            .map_err(|b| tekst_bledu(&b))?;
        *sondy_p.logi_od.lock().unwrap_or_else(|e| e.into_inner()) = migawka;
        sondy_p.zweryfikowany.store(false, Ordering::Release);
        sondy_p.blad_pamieci.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut env_l = env_p.clone();
        for (k, v) in d.env {
            ustaw_zmienna(&mut env_l, &k, &v);
        }
        if LINUX && d.silnik != "mlx" {
            let stara = mapa_get(&env_l, "LD_LIBRARY_PATH").unwrap_or("");
            let nowa = if stara.is_empty() {
                d.katalog.clone()
            } else {
                format!("{}:{stara}", d.katalog)
            };
            ustaw_zmienna(&mut env_l, "LD_LIBRARY_PATH", &nowa);
        }
        Ok(Przygotowanie {
            argv: d.argv,
            cwd: Some(PathBuf::from(d.katalog)),
            env: Some(env_l),
        })
    });
    let z_g = z.clone();
    let u_g = u.clone();
    let sondy_g = sondy.clone();
    let gotowa: FGotowa = Arc::new(move || {
        let stan_u = z_g.lokalny_stan_uslugi(&u_g).map_err(|b| tekst_bledu(&b))?;
        let adres = stan_u
            .get("adres")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(ADRES_LAMY)
            .to_owned();
        let silnik = stan_u
            .get("silnik")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("llama")
            .to_owned();
        let logi_od = sondy_g.logi_od.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let sprawdz = !sondy_g.zweryfikowany.load(Ordering::Acquire);
        let (ok, blad) = z_g
            .lokalny_usluga_gotowa(&adres, &logi_od, sprawdz, &silnik)
            .map_err(|b| tekst_bledu(&b))?;
        if ok {
            sondy_g.zweryfikowany.store(true, Ordering::Release);
            sondy_g.blad_pamieci.lock().unwrap_or_else(|e| e.into_inner()).clear();
            return Ok(true);
        }
        if let Some(blad) = blad.filter(|b| !b.is_empty()) {
            *sondy_g.blad_pamieci.lock().unwrap_or_else(|e| e.into_inner()) = blad;
        }
        Ok(false)
    });
    let z_s = z.clone();
    let u_s = u.clone();
    let sondy_s = sondy.clone();
    let samonaprawa: FSamonaprawa = Arc::new(move || {
        let powod = sondy_s.blad_pamieci.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if powod.is_empty() {
            return Ok(None);
        }
        let zmiana = z_s.lokalny_obniz(&u_s, &powod).map_err(|b| tekst_bledu(&b))?;
        let Some(zmiana) = zmiana else {
            return Ok(None);
        };
        sondy_s.blad_pamieci.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(Some(format!("{powod}; okno {}, KV {}", zmiana.kontekst, zmiana.kv)))
    });
    let z_w = z.clone();
    let u_w = u.clone();
    let wlaczona: FWlaczona = Arc::new(move || z_w.lokalny_pod_nadzorca(&u_w).map_err(|b| tekst_bledu(&b)));
    let mut usluga = Usluga::nowa(LLAMA, Vec::new());
    usluga.env = Some(env.to_vec());
    usluga.gotowa = Some(gotowa);
    usluga.kolejnosc = 3;
    usluga.limit_stopu = Some(LIMIT_STOPU_LLAMA);
    usluga.wlaczona = Some(wlaczona);
    usluga.przygotuj = Some(przygotuj);
    usluga.samonaprawa = Some(samonaprawa);
    Ok(usluga)
}

/// Brama i panel Hermesa, Komputer, pomocnik aktualizacji, wektory i model lokalny.
pub fn uslugi_jarva(z: &Arc<dyn Sasiedzi>, u: &Uklad, env: &[(String, String)]) -> Result<Vec<Usluga>, Blad> {
    let biez = srodowisko::biezace(u);
    let hermes = biez
        .get("hermes")
        .filter(|v| prawdziwa(v))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let Some(hermes) = hermes else {
        return Err(blad_nadzorcy(format!(
            "Nie ma zainstalowanego Hermesa: {} nie wskazuje checkoutu. Uruchom instalację Jarva (`jarvo instaluj`).",
            u.program.join("current.json").display()
        )));
    };
    let checkout = PathBuf::from(hermes);
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Err(blad_nadzorcy(format!(
            "Brak Pythona Hermesa ({}): instalacja jest niepełna. Uruchom `jarvo instaluj` jeszcze raz.",
            python.display()
        )));
    }
    let port = port_panelu(env)?;
    let dane = match mapa_get(env, "HERMES_HOME").filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => u.dane.clone(),
    };
    let katalog = if dane.is_dir() { dane.clone() } else { checkout.clone() };
    let mut env_bramy = env.to_vec();
    ustaw_zmienna(&mut env_bramy, "HERMES_GATEWAY_DETACHED", "1");
    ustaw_zmienna(&mut env_bramy, "HERMES_SUPERVISED_CHILD", "1");
    let mut env_panelu = env.to_vec();
    ustaw_zmienna(&mut env_panelu, "HERMES_SUPERVISED_CHILD", "1");
    if let Some(web) = biez.get("web_dist").filter(|v| prawdziwa(v)).and_then(Value::as_str)
        && Path::new(web).join("index.html").is_file()
    {
        ustaw_zmienna(&mut env_panelu, "HERMES_WEB_DIST", web);
    }
    let argv_bramy = z.argv_hermesa(
        &checkout,
        &[
            "gateway".to_owned(),
            "run".to_owned(),
            "--external-supervisor".to_owned(),
        ],
    )?;
    let dane_g = dane.clone();
    let gotowa_bramy: FGotowa = Arc::new(move || Ok(brama_gotowa(&dane_g)));
    let z_stop = z.clone();
    let python_stop = python.clone();
    let env_stop = env_bramy.clone();
    let przed_stopem: FPrzedStopem = Arc::new(move |pidy| {
        z_stop
            .znacznik_planowanego_stopu(&python_stop, &env_stop, &pidy)
            .map_err(|b| tekst_bledu(&b))
    });
    let dane_p = dane.clone();
    let powod_postoju: FPowodPostoju = Arc::new(move || Ok(powod_bramy(&dane_p)));
    let mut brama = Usluga::nowa("brama", argv_bramy);
    brama.cwd = Some(katalog.clone());
    brama.env = Some(env_bramy);
    brama.gotowa = Some(gotowa_bramy);
    brama.kolejnosc = 0;
    brama.przed_stopem = Some(przed_stopem);
    brama.powod_postoju = Some(powod_postoju);
    brama.limit_stopu = Some(LIMIT_STOPU_BRAMY);
    brama.gotowa_meta = Some(MetaGotowej::Brama { dane: dane.clone() });

    let panel_jarva = z.panel_jarva(u, port, env)?;
    let port_hermesa = match &panel_jarva {
        Some(p) => {
            if !(1..=65535).contains(&p.hermes_port) {
                return Err(blad_nadzorcy(format!(
                    "JARVO_HERMES_PORT={}: potrzebny numer portu od 1 do 65535.",
                    p.hermes_port
                )));
            }
            if p.hermes_port == port {
                return Err(blad_nadzorcy(format!(
                    "panel i Hermes na tym samym porcie {port}: zmień JARVO_PANEL_PORT albo JARVO_HERMES_PORT."
                )));
            }
            p.hermes_port
        }
        None => port,
    };
    let adres = format!("http://127.0.0.1:{port}/api/status");
    let argv_hermes_dashboard = z.argv_hermesa(
        &checkout,
        &[
            "dashboard".to_owned(),
            "--host".to_owned(),
            "127.0.0.1".to_owned(),
            "--port".to_owned(),
            port_hermesa.to_string(),
            "--no-open".to_owned(),
            "--skip-build".to_owned(),
        ],
    )?;
    let mut ukryty_hermes = None;
    let panel = if let Some(spec) = &panel_jarva {
        let token = z.token_panelu()?;
        if token.len() < 32 {
            return Err(blad_nadzorcy(
                "panel Jarva wymaga losowego tokenu sesji (co najmniej 32 bajty)".to_owned(),
            ));
        }
        let adres_h = format!("http://127.0.0.1:{port_hermesa}/api/status");
        let mut env_h = env_panelu.clone();
        ustaw_zmienna(&mut env_h, "HERMES_DASHBOARD_SESSION_TOKEN", &token);
        ustaw_zmienna(&mut env_h, "JARVO_HQ_SILNIK", "0");
        ustaw_zmienna(&mut env_h, "JARVO_HQ_SIEC", "0");
        env_h.retain(|(k, _)| k != "JARVO_PANEL_KEY" && k != "JARVO_PANEL_OBSERWATOR");
        let adres_hg = adres_h.clone();
        let dane_h = dane.clone();
        let gotowa_h: FGotowa = Arc::new(move || Ok(panel_gotowy(&adres_hg, &dane_h, 5.0)));
        let mut hermes_panel = Usluga::nowa("hermes-panel", argv_hermes_dashboard);
        hermes_panel.cwd = Some(katalog.clone());
        hermes_panel.env = Some(env_h);
        hermes_panel.gotowa = Some(gotowa_h);
        hermes_panel.kolejnosc = 0;
        hermes_panel.limit_stopu = Some(LIMIT_STOPU_PANELU);
        hermes_panel.port = Some(port_hermesa);
        hermes_panel.gotowa_meta = Some(MetaGotowej::Panel {
            adres: adres_h,
            dane: dane.clone(),
        });
        hermes_panel.ukryta = true;
        ukryty_hermes = Some(hermes_panel);

        let python_s = python.to_string_lossy().into_owned();
        let mut env_p = env_panelu;
        ustaw_zmienna(
            &mut env_p,
            "HERMES_HOME",
            &jarvo_fundament::sciezka::tekst_sciezki(&dane),
        );
        ustaw_zmienna(&mut env_p, "JARVO_PANEL_PORT", &port.to_string());
        ustaw_zmienna(&mut env_p, "JARVO_HERMES_PORT", &port_hermesa.to_string());
        ustaw_zmienna(&mut env_p, "JARVO_PANEL_KEY", &token);
        ustaw_zmienna(&mut env_p, "JARVO_HERMES_PYTHON", &python_s);
        ustaw_zmienna(&mut env_p, "JARVO_PANEL_OBSERWATOR", "1");
        ustaw_zmienna(&mut env_p, "JARVO_PANEL_BEZ_STDIN", "1");
        env_p.retain(|(k, _)| k != "HERMES_DASHBOARD_SESSION_TOKEN");
        let adres_g = adres.clone();
        let dane_g2 = dane.clone();
        let gotowa_panelu: FGotowa = Arc::new(move || Ok(panel_gotowy(&adres_g, &dane_g2, 5.0)));
        let mut panel = Usluga::nowa("panel", spec.argv.clone());
        panel.cwd = Some(katalog);
        panel.env = Some(env_p);
        panel.gotowa = Some(gotowa_panelu);
        panel.kolejnosc = 1;
        panel.limit_stopu = Some(LIMIT_STOPU_PANELU);
        panel.port = Some(port);
        panel.gotowa_meta = Some(MetaGotowej::Panel {
            adres,
            dane: dane.clone(),
        });
        panel
    } else {
        let adres_g = adres.clone();
        let dane_g2 = dane.clone();
        let gotowa_panelu: FGotowa = Arc::new(move || Ok(panel_gotowy(&adres_g, &dane_g2, 5.0)));
        let mut panel = Usluga::nowa("panel", argv_hermes_dashboard);
        panel.cwd = Some(katalog);
        panel.env = Some(env_panelu);
        panel.gotowa = Some(gotowa_panelu);
        panel.kolejnosc = 1;
        panel.limit_stopu = Some(LIMIT_STOPU_PANELU);
        panel.port = Some(port);
        panel.gotowa_meta = Some(MetaGotowej::Panel {
            adres,
            dane: dane.clone(),
        });
        panel
    };

    let app = biez.get("app").filter(|v| prawdziwa(v)).and_then(Value::as_str);
    let app_path = app.filter(|s| !s.is_empty()).map(Path::new);
    let komputer = usluga_komputera(z, u, env, app_path)?;
    let pomocnik = usluga_pomocnika(z, u, env, app_path)?;
    let wektory = usluga_wektorow(z, u, env, app_path)?;
    let llama = usluga_llama(z, u, env)?;
    let mut wynik = vec![brama];
    if let Some(h) = ukryty_hermes {
        wynik.push(h);
    }
    wynik.push(panel);
    wynik.extend(komputer);
    wynik.extend(pomocnik);
    wynik.extend(wektory);
    wynik.push(llama);
    Ok(wynik)
}

/// Czasy i progi pętli nadzorcy (domyślne jak w planie c2).
#[derive(Debug, Clone)]
pub struct Konfiguracja {
    pub przerwa_restartu: f64,
    pub przerwa_min: f64,
    pub przerwa_max: f64,
    pub reset_po: f64,
    pub szybki_restart: f64,
    pub limit_stopu: f64,
    pub limit_kolejnosci: f64,
    pub co_ile_gotowosc: f64,
    pub co_ile_zycie: f64,
    pub co_ile_rotacja: f64,
    pub co_ile_znacznik: f64,
    pub co_ile_sprzatanie: f64,
    pub co_ile_kompilacja: f64,
    pub co_ile_rutyny: f64,
    pub co_ile_wlaczona: f64,
    pub takt: f64,
    pub log_max: u64,
    pub log_kopie: u32,
    pub kanal: bool,
    pub szanuj_zatrzymanie: bool,
}

impl Default for Konfiguracja {
    fn default() -> Self {
        Konfiguracja {
            przerwa_restartu: 5.0,
            przerwa_min: 5.0,
            przerwa_max: 300.0,
            reset_po: 600.0,
            szybki_restart: 60.0,
            limit_stopu: 30.0,
            limit_kolejnosci: 60.0,
            co_ile_gotowosc: 1.0,
            co_ile_zycie: 30.0,
            co_ile_rotacja: 5.0,
            co_ile_znacznik: 1.0,
            co_ile_sprzatanie: 300.0,
            co_ile_kompilacja: 60.0,
            co_ile_rutyny: 300.0,
            co_ile_wlaczona: 1.0,
            takt: 0.25,
            log_max: 10 * (1 << 20),
            log_kopie: 3,
            kanal: true,
            szanuj_zatrzymanie: false,
        }
    }
}

struct Stan {
    u: Usluga,
    dziennik: Arc<dyn Dziennik>,
    stan: String,
    proces: Option<Box<dyn Proces>>,
    pid: Option<i64>,
    odcisk: Option<String>,
    pidy: Vec<i64>,
    launcher: bool,
    od: Option<f64>,
    start_mono: f64,
    generacja: u64,
    restarty: i64,
    bledy: i64,
    szybkie_75: i64,
    ostatni_kod: Option<i32>,
    gotowa: Option<bool>,
    gotowa_od: Option<f64>,
    powod: Option<String>,
    nastepny: f64,
    nastepny_wall: Option<f64>,
    termin: f64,
    po_zatrzymaniu: String,
    zabity: bool,
    sonda: Option<JoinHandle<()>>,
    wynik_sondy: Arc<Mutex<Option<(u64, bool)>>>,
    ostatnia_sonda: f64,
    szukaj_dzieci: f64,
    czekanie_zgloszone: bool,
    ostatnia_bramka: f64,
    blad_bramki: bool,
}

impl Stan {
    fn nowy(u: Usluga, dziennik: Arc<dyn Dziennik>) -> Self {
        Stan {
            u,
            dziennik,
            stan: "czeka".to_owned(),
            proces: None,
            pid: None,
            odcisk: None,
            pidy: Vec::new(),
            launcher: false,
            od: None,
            start_mono: 0.0,
            generacja: 0,
            restarty: 0,
            bledy: 0,
            szybkie_75: 0,
            ostatni_kod: None,
            gotowa: None,
            gotowa_od: None,
            powod: None,
            nastepny: 0.0,
            nastepny_wall: None,
            termin: 0.0,
            po_zatrzymaniu: "stop".to_owned(),
            zabity: false,
            sonda: None,
            wynik_sondy: Arc::new(Mutex::new(None)),
            ostatnia_sonda: 0.0,
            szukaj_dzieci: 0.0,
            czekanie_zgloszone: false,
            ostatnia_bramka: 0.0,
            blad_bramki: false,
        }
    }
}

struct Sterowanie {
    u: Uklad,
    env: Vec<(String, String)>,
    cfg: Konfiguracja,
    stop: Zdarzenie,
    budzik: Zdarzenie,
    polecenia: Mutex<VecDeque<(String, String)>>,
    migawka: Mutex<Value>,
    brudny: AtomicBool,
    calosc: AtomicBool,
    koniec_calosci: Mutex<Option<f64>>,
    od: Mutex<Option<f64>>,
    odcisk_wlasny: Mutex<Option<String>>,
    kanal: Mutex<Option<Arc<KanalCore>>>,
    kompilacja: Mutex<Option<Box<dyn Proces>>>,
    rutyny: Mutex<Option<Arc<Watek>>>,
    rutyny_nie_przed: Mutex<f64>,
    blad_rutyn: Mutex<Option<String>>,
    blad_briefow: Mutex<Option<String>>,
    breakaway: AtomicBool,
    log_zewn: LogZewnetrzny,
    dziennik: Arc<dyn Dziennik>,
    blokada_logu: Mutex<()>,
    plik_stanu: PathBuf,
    sasiedzi: Arc<dyn Sasiedzi>,
    procesy: Arc<dyn Procesy>,
    kanal_zaleznosci: Arc<dyn KanalZaleznosci>,
    obsluz: FunkcjaObslugi,
}

/// Wejście konstruktora nadzorcy.
pub struct WejscieNadzorcy {
    pub u: Uklad,
    pub stany: Vec<(Usluga, Arc<dyn Dziennik>)>,
    pub dziennik: Arc<dyn Dziennik>,
    pub env: Vec<(String, String)>,
    pub cfg: Konfiguracja,
    pub log_zewn: LogZewnetrzny,
    pub sasiedzi: Arc<dyn Sasiedzi>,
    pub procesy: Arc<dyn Procesy>,
    pub kanal_zaleznosci: Arc<dyn KanalZaleznosci>,
    pub obsluz: FunkcjaObslugi,
}

impl std::fmt::Debug for WejscieNadzorcy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WejscieNadzorcy")
            .field("u", &self.u)
            .field("stany", &self.stany.len())
            .field("env", &self.env.len())
            .field("cfg", &self.cfg)
            .finish()
    }
}

/// Pętla nadzoru usług jednego korzenia Jarva.
pub struct Nadzorca {
    ster: Arc<Sterowanie>,
    stany: Mutex<Vec<Stan>>,
    nazwy: Vec<String>,
}

impl std::fmt::Debug for Nadzorca {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nadzorca")
            .field("nazwy", &self.nazwy)
            .field("root", &self.ster.u.root)
            .finish()
    }
}

fn poprawna_nazwa(nazwa: &str) -> bool {
    let mut znaki = nazwa.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !(pierwszy.is_ascii_lowercase() || pierwszy.is_ascii_digit()) {
        return false;
    }
    if nazwa.len() > 32 {
        return false;
    }
    znaki.all(|z| z.is_ascii_lowercase() || z.is_ascii_digit() || z == '-' || z == '_')
}

/// Tworzy nadzorcę; waliduje nazwy usług (ValueError).
pub fn nadzorca_nowy(w: WejscieNadzorcy) -> Result<Arc<Nadzorca>, Blad> {
    let mut nazwy: Vec<String> = Vec::with_capacity(w.stany.len());
    for (u, _) in &w.stany {
        if nazwy.contains(&u.nazwa) {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "nazwy usług muszą być różne"));
        }
        if !poprawna_nazwa(&u.nazwa) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "zła nazwa usługi {}: małe litery, cyfry, - i _",
                    system::repr_napisu(&u.nazwa)
                ),
            ));
        }
        nazwy.push(u.nazwa.clone());
    }
    let mut stany_wejsciowe = w.stany;
    stany_wejsciowe.sort_by_key(|(u, _)| u.kolejnosc);
    let stany: Vec<Stan> = stany_wejsciowe.into_iter().map(|(u, d)| Stan::nowy(u, d)).collect();
    let nazwy: Vec<String> = stany.iter().map(|s| s.u.nazwa.clone()).collect();
    let cfg = w.cfg;
    let plik_stanu = w.u.stan.join("nadzorca.json");
    let ster = Arc::new(Sterowanie {
        u: w.u,
        env: w.env,
        cfg,
        stop: Zdarzenie::new(),
        budzik: Zdarzenie::new(),
        polecenia: Mutex::new(VecDeque::new()),
        migawka: Mutex::new(Value::Object(Map::new())),
        brudny: AtomicBool::new(true),
        calosc: AtomicBool::new(false),
        koniec_calosci: Mutex::new(None),
        od: Mutex::new(None),
        odcisk_wlasny: Mutex::new(None),
        kanal: Mutex::new(None),
        kompilacja: Mutex::new(None),
        rutyny: Mutex::new(None),
        rutyny_nie_przed: Mutex::new(0.0),
        blad_rutyn: Mutex::new(None),
        blad_briefow: Mutex::new(None),
        breakaway: AtomicBool::new(true),
        log_zewn: w.log_zewn,
        dziennik: w.dziennik,
        blokada_logu: Mutex::new(()),
        plik_stanu,
        sasiedzi: w.sasiedzi,
        procesy: w.procesy,
        kanal_zaleznosci: w.kanal_zaleznosci,
        obsluz: w.obsluz,
    });
    Ok(Arc::new(Nadzorca {
        ster,
        stany: Mutex::new(stany),
        nazwy,
    }))
}

impl Nadzorca {
    pub fn u(&self) -> &Uklad {
        &self.ster.u
    }

    pub fn nazwy(&self) -> &[String] {
        &self.nazwy
    }

    pub fn env(&self) -> Vec<(String, String)> {
        self.ster.env.clone()
    }

    pub fn breakaway(&self) -> bool {
        self.ster.breakaway.load(Ordering::Acquire)
    }

    pub fn breakaway_atomic(&self) -> &AtomicBool {
        &self.ster.breakaway
    }

    pub fn ustaw_breakaway(&self, wartosc: bool) {
        self.ster.breakaway.store(wartosc, Ordering::Release);
    }

    pub fn kanal(&self) -> Option<Arc<KanalCore>> {
        self.ster.kanal.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn kompilacja_py(&self) -> Option<Box<dyn Any + Send + Sync>> {
        let k = self.ster.kompilacja.lock().unwrap_or_else(|e| e.into_inner());
        k.as_ref().and_then(|p| p.jako_any_owned())
    }

    pub fn rutyny(&self) -> Option<Arc<Watek>> {
        self.ster.rutyny.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn log(&self, tekst: &str) {
        let linia = format!("{} {}", czas_lokalny(), tekst);
        {
            let _g = self.ster.blokada_logu.lock().unwrap_or_else(|e| e.into_inner());
            self.ster.dziennik.dopisz(&format!("{linia}\n"));
        }
        if let Some(log) = &self.ster.log_zewn {
            log(&linia);
        }
    }

    pub fn zatrzymaj(&self) {
        self.ster.stop.set();
        self.ster.budzik.set();
    }

    pub fn restart(&self, nazwa: &str) -> Result<(), Blad> {
        if !self.nazwy.iter().any(|n| n == nazwa) {
            return Err(blad_nadzorcy(format!(
                "Nie ma usługi {}; są: {}.",
                system::repr_napisu(nazwa),
                self.nazwy.join(", ")
            )));
        }
        self.ster
            .polecenia
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(("restart".to_owned(), nazwa.to_owned()));
        self.ster.budzik.set();
        Ok(())
    }

    pub fn stan(&self) -> Value {
        self.ster.migawka.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn obsluz(&self, zadanie: Value) -> Result<Value, Blad> {
        let polecenie = zadanie.get("polecenie").cloned().unwrap_or(Value::Null);
        let nazwa_polecenia = polecenie.as_str();
        match nazwa_polecenia {
            Some("status") => {
                let stan = self.ster.migawka.lock().unwrap_or_else(|e| e.into_inner()).clone();
                Ok(serde_json::json!({"ok": true, "stan": stan}))
            }
            Some("restart") => {
                if self.ster.stop.is_set() {
                    return Ok(serde_json::json!({"ok": false, "blad": "Nadzorca właśnie się zatrzymuje."}));
                }
                let nazwa_val = zadanie.get("nazwa").cloned().unwrap_or(Value::Null);
                let nazwa = tekst_pythona(&nazwa_val);
                match self.restart(&nazwa) {
                    Ok(()) => Ok(serde_json::json!({"ok": true, "nazwa": nazwa_val})),
                    Err(e) => Ok(serde_json::json!({"ok": false, "blad": tekst_bledu(&e)})),
                }
            }
            Some("stop") => {
                let powod_val = zadanie.get("powod").cloned().unwrap_or(Value::Null);
                let powod = if prawdziwa(&powod_val) {
                    tekst_pythona(&powod_val)
                } else {
                    "stop z kanału".to_owned()
                };
                let powod: String = system::py_strip(&bez_sekretow(&powod)).chars().take(200).collect();
                let trwale = match oznacz_zatrzymanie(&self.ster.u, &powod) {
                    Ok(()) => true,
                    Err(e) => {
                        self.log(&format!(
                            "nadzorca: nie zapisałem znacznika zatrzymania ({})",
                            tekst_bledu(&e)
                        ));
                        false
                    }
                };
                self.log(&format!("nadzorca: stop na polecenie ({powod})"));
                self.zatrzymaj();
                let odcisk = self
                    .ster
                    .odcisk_wlasny
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                Ok(serde_json::json!({
                    "ok": true,
                    "pid": std::process::id(),
                    "odcisk": odcisk,
                    "trwale": trwale,
                }))
            }
            _ => {
                let opis = if polecenie.is_null() {
                    "None".to_owned()
                } else {
                    repr_wartosci(&polecenie)
                };
                Ok(serde_json::json!({
                    "ok": false,
                    "blad": format!("Nieznane polecenie {opis} (są: status, restart, stop)."),
                }))
            }
        }
    }

    fn limit(&self, s: &Stan) -> f64 {
        s.u.limit_stopu.unwrap_or(self.ster.cfg.limit_stopu)
    }

    fn przerwa(&self, bledy: i64) -> f64 {
        let wykladnik = (bledy - 1).clamp(0, 30) as i32;
        (self.ster.cfg.przerwa_min * 2f64.powi(wykladnik)).min(self.ster.cfg.przerwa_max)
    }

    fn ponow(&self, s: &mut Stan, przerwa: f64) {
        s.stan = "ponowienie".to_owned();
        s.nastepny = teraz_mono() + przerwa;
        s.nastepny_wall = Some(teraz_epoch() + przerwa);
    }

    fn nieudany_start(&self, s: &mut Stan, powod: &str) {
        s.proces = None;
        s.bledy += 1;
        let przerwa = self.przerwa(s.bledy);
        self.ponow(s, przerwa);
        s.powod = Some(format!("{powod}; ponowienie za {} s", fmt_g(przerwa)));
        let powod = s.powod.clone().unwrap_or_default();
        self.log(&format!("{}: {powod}", s.u.nazwa));
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn wlaczona(&self, s: &mut Stan) -> bool {
        let Some(f) = s.u.wlaczona.clone() else {
            return true;
        };
        match f() {
            Ok(wynik) => {
                s.blad_bramki = false;
                wynik
            }
            Err(msg) => {
                if !s.blad_bramki {
                    s.blad_bramki = true;
                    self.log(&format!(
                        "{}: nie sprawdziłem, czy usługa jest włączona ({msg}); zostaje, jak jest",
                        s.u.nazwa
                    ));
                }
                s.stan == "dziala" || s.stan == "zatrzymywanie"
            }
        }
    }

    fn wylacz(&self, s: &mut Stan) {
        if s.stan != "wylaczona" {
            self.log(&format!("{}: wyłączona, nie startuję", s.u.nazwa));
        }
        s.stan = "wylaczona".to_owned();
        s.powod = None;
        s.nastepny_wall = None;
        s.bledy = 0;
        s.szybkie_75 = 0;
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn bramka(&self, s: &mut Stan) {
        let wlaczona = self.wlaczona(s);
        if wlaczona && s.stan == "wylaczona" {
            self.log(&format!("{}: włączona", s.u.nazwa));
            s.stan = "czeka".to_owned();
            s.czekanie_zgloszone = false;
            self.ster.brudny.store(true, Ordering::Release);
        } else if !wlaczona && matches!(s.stan.as_str(), "czeka" | "ponowienie" | "postoj") {
            self.wylacz(s);
        } else if !wlaczona && s.stan == "dziala" {
            self.log(&format!("{}: wyłączona, zatrzymuję", s.u.nazwa));
            self.zatrzymaj_usluge(s, "stop");
        }
    }

    fn start(&self, s: &mut Stan) {
        if !self.wlaczona(s) {
            self.wylacz(s);
            return;
        }
        if let Some(f) = s.u.przygotuj.clone() {
            match f() {
                Ok(nowe) => {
                    s.u.argv = nowe.argv;
                    if let Some(cwd) = nowe.cwd {
                        s.u.cwd = Some(cwd);
                    }
                    if let Some(env) = nowe.env {
                        s.u.env = Some(env);
                    }
                }
                Err(msg) => {
                    self.nieudany_start(s, &format!("nie przygotowałem polecenia {}: {msg}", s.u.nazwa));
                    return;
                }
            }
        }
        let env = s.u.env.clone().unwrap_or_else(|| self.ster.env.clone());
        s.generacja += 1;
        if s.generacja > 1 {
            s.restarty += 1;
        }
        s.gotowa = if s.u.gotowa.is_some() { Some(false) } else { None };
        s.gotowa_od = None;
        *s.wynik_sondy.lock().unwrap_or_else(|e| e.into_inner()) = None;
        s.zabity = false;
        s.pidy.clear();
        let _ = s.dziennik.rotuj(false);
        let plik = match s.dziennik.otworz() {
            Ok(p) => p,
            Err(e) => {
                self.nieudany_start(
                    s,
                    &format!(
                        "nie otworzę logu {}: {}",
                        s.dziennik.sciezka().display(),
                        tekst_bledu(&e)
                    ),
                );
                return;
            }
        };
        let naglowek = format!("\n=== {} nadzorca: start {} ===\n", czas_lokalny(), s.u.nazwa);
        let log_fn = |t: &str| self.log(t);
        let wynik = self.ster.procesy.uruchom(
            &s.u.argv,
            s.u.cwd.as_deref(),
            &env,
            plik,
            &naglowek,
            &self.ster.breakaway,
            &log_fn,
        );
        let proces = match wynik {
            Ok(p) => p,
            Err(blad) => {
                let opis = match blad {
                    BladProcesu::BrakDostepu => "Odmowa dostępu".to_owned(),
                    BladProcesu::Ose(m) | BladProcesu::Wartosc(m) | BladProcesu::Inny(m) => m,
                };
                let nazwa_pliku =
                    s.u.argv
                        .first()
                        .map(|a| {
                            Path::new(a)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| a.clone())
                        })
                        .unwrap_or_else(|| "?".to_owned());
                self.nieudany_start(s, &format!("nie uruchomiłem {nazwa_pliku}: {opis}"));
                return;
            }
        };
        s.pid = Some(proces.pid());
        s.odcisk = odcisk_procesu(s.pid);
        s.launcher = czy_launcher(&s.u);
        s.pidy = if s.launcher {
            Vec::new()
        } else {
            s.pid.into_iter().collect()
        };
        s.od = Some(teraz_epoch());
        s.start_mono = teraz_mono();
        s.ostatnia_sonda = s.start_mono;
        s.szukaj_dzieci = s.start_mono;
        s.proces = Some(proces);
        s.stan = "dziala".to_owned();
        s.powod = None;
        s.nastepny_wall = None;
        let pid = s.pid.unwrap_or(0);
        self.log(&format!(
            "{}: start (pid {pid}){}",
            s.u.nazwa,
            if s.restarty > 0 {
                format!(", restart nr {}", s.restarty)
            } else {
                String::new()
            }
        ));
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn zajety_port(&self, s: &Stan) -> Option<String> {
        let port = s.u.port?;
        let kto = wlasciciel_portu(port)?;
        let (pid, nazwa) = kto;
        Some(format!(
            "port {port} zajęty przez inny program ({})",
            opis_wlasciciela(pid, nazwa.as_deref())
        ))
    }

    fn po_wyjsciu(&self, s: &mut Stan, kod: i32) {
        let czas = teraz_mono() - s.start_mono;
        s.ostatni_kod = Some(kod);
        s.proces = None;
        s.gotowa = if s.u.gotowa.is_some() { Some(false) } else { None };
        s.dziennik.dopisz(&format!(
            "=== {} nadzorca: {} zakończony kodem {} po {czas:.0} s ===\n",
            czas_lokalny(),
            s.u.nazwa,
            kod_tekst(kod)
        ));
        if !self.wlaczona(s) {
            self.log(&format!(
                "{}: zakończona kodem {} po {czas:.0} s",
                s.u.nazwa,
                kod_tekst(kod)
            ));
            self.wylacz(s);
            return;
        }
        let szybko = czas < self.ster.cfg.szybki_restart;
        if !szybko {
            s.szybkie_75 = 0;
        }
        if kod == KOD_RESTART {
            s.szybkie_75 = if szybko { s.szybkie_75 + 1 } else { 0 };
            let wykladnik = (s.szybkie_75 - 1).clamp(0, 30) as i32;
            let przerwa = (self.ster.cfg.przerwa_restartu * 2f64.powi(wykladnik))
                .min(self.ster.cfg.przerwa_max.max(self.ster.cfg.przerwa_restartu));
            self.ponow(s, przerwa);
            let prosba = if s.u.port.is_some() { self.zajety_port(s) } else { None }
                .unwrap_or_else(|| "usługa poprosiła o restart".to_owned());
            let z_rzedu = if s.szybkie_75 > 1 {
                format!(", {}. raz z rzędu po {czas:.0} s działania", s.szybkie_75)
            } else {
                String::new()
            };
            s.powod = Some(format!("kod 75: {prosba}{z_rzedu}; ponowienie za {} s", fmt_g(przerwa)));
        } else if kod == KOD_POSTOJ {
            s.stan = "postoj".to_owned();
            s.nastepny_wall = None;
            let dodatek =
                s.u.powod_postoju
                    .clone()
                    .and_then(|f| f().ok().flatten())
                    .map(|t| bez_sekretow(&t).chars().take(300).collect::<String>())
                    .filter(|t| !t.is_empty());
            s.powod = Some(format!(
                "kod 78: błąd konfiguracji{}; po poprawce: `jarvo serwis --restart {}`",
                dodatek.map_or_else(String::new, |d| format!(" ({d})")),
                s.u.nazwa
            ));
        } else {
            if czas >= self.ster.cfg.reset_po {
                s.bledy = 0;
            }
            s.bledy += 1;
            let przerwa = self.przerwa(s.bledy);
            self.ponow(s, przerwa);
            s.powod = Some(format!(
                "kod {} po {czas:.0} s działania; ponowienie za {} s",
                kod_tekst(kod),
                fmt_g(przerwa)
            ));
        }
        let powod = s.powod.clone().unwrap_or_default();
        self.log(&format!("{}: {powod}", s.u.nazwa));
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn pidy_wlasciwe(&self, s: &Stan) -> Vec<i64> {
        if s.launcher {
            let d: Vec<i64> = dzieci(s.pid.unwrap_or(0)).into_iter().map(|(p, _)| p).collect();
            if !d.is_empty() {
                return d;
            }
        }
        s.pid.into_iter().collect()
    }

    fn zatrzymaj_usluge(&self, s: &mut Stan, po: &str) {
        if s.stan == "zatrzymywanie" {
            s.po_zatrzymaniu = po.to_owned();
            return;
        }
        if s.stan != "dziala" {
            if po == "restart" {
                s.bledy = 0;
                s.szybkie_75 = 0;
                self.start(s);
            } else if s.stan == "czeka" || s.stan == "ponowienie" {
                s.stan = "zatrzymana".to_owned();
                s.powod = None;
                s.nastepny_wall = None;
                self.ster.brudny.store(true, Ordering::Release);
            }
            return;
        }
        s.stan = "zatrzymywanie".to_owned();
        s.po_zatrzymaniu = po.to_owned();
        let pid = s.pid.unwrap_or(0);
        self.log(&format!("{}: zatrzymuję (pid {pid})", s.u.nazwa));
        if let Some(f) = s.u.przed_stopem.clone() {
            let pidy = self.pidy_wlasciwe(s);
            if let Err(msg) = f(pidy) {
                self.log(&format!("{}: przygotowanie zatrzymania nie wyszło ({msg})", s.u.nazwa));
            }
        }
        lagodnie(pid);
        s.termin = teraz_mono() + self.limit(s);
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn zabij(&self, s: &mut Stan) {
        s.zabity = true;
        let mut zabite = Vec::new();
        let pid = s.pid.unwrap_or(0);
        if s.launcher {
            for (p, odcisk) in dzieci(pid) {
                if zabij_pid(p, Some(&odcisk)) {
                    zabite.push(p);
                }
            }
        }
        if let Some(proces) = &s.proces {
            let _ = proces.kill();
        }
        let dzieci_tekst = if zabite.is_empty() {
            String::new()
        } else {
            format!(
                " i dzieci {}",
                zabite.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")
            )
        };
        self.log(&format!(
            "{}: nie skończył się w {} s, zabity pid {pid}{dzieci_tekst}",
            s.u.nazwa,
            fmt_g(self.limit(s))
        ));
    }

    fn po_zatrzymaniu(&self, s: &mut Stan, kod: i32) {
        s.ostatni_kod = Some(kod);
        s.proces = None;
        s.gotowa = if s.u.gotowa.is_some() { Some(false) } else { None };
        s.dziennik.dopisz(&format!(
            "=== {} nadzorca: {} zatrzymany (kod {}) ===\n",
            czas_lokalny(),
            s.u.nazwa,
            kod_tekst(kod)
        ));
        self.log(&format!("{}: zatrzymany (kod {})", s.u.nazwa, kod_tekst(kod)));
        if s.po_zatrzymaniu == "restart" && !self.ster.calosc.load(Ordering::Acquire) {
            s.bledy = 0;
            s.szybkie_75 = 0;
            self.start(s);
        } else if s.u.wlaczona.is_some() && !self.ster.calosc.load(Ordering::Acquire) {
            self.wylacz(s);
        } else {
            s.stan = "zatrzymana".to_owned();
            s.powod = None;
            s.nastepny_wall = None;
        }
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn zatrzymaj_wszystko(&self, stany: &mut [Stan]) {
        self.ster.calosc.store(true, Ordering::Release);
        self.log("nadzorca: zatrzymuję usługi");
        for idx in (0..stany.len()).rev() {
            self.zatrzymaj_usluge(&mut stany[idx], "stop");
        }
        let koniec = stany
            .iter()
            .filter(|s| s.stan == "zatrzymywanie")
            .map(|s| s.termin)
            .fold(f64::NEG_INFINITY, f64::max);
        let koniec = if koniec.is_finite() { koniec } else { teraz_mono() } + 10.0;
        *self.ster.koniec_calosci.lock().unwrap_or_else(|e| e.into_inner()) = Some(koniec);
        self.ster.brudny.store(true, Ordering::Release);
    }

    fn sprzatnij_awaryjnie(&self, stany: &mut [Stan], przerwanie: &dyn Przerwanie) {
        for s in stany.iter_mut() {
            let zywy = s.proces.as_ref().is_some_and(|p| p.poll().is_none());
            if zywy {
                self.zabij(s);
                let koniec = Instant::now() + Duration::from_secs(10);
                while s.proces.as_ref().is_some_and(|p| p.poll().is_none()) && Instant::now() < koniec {
                    if czekaj_ms(10, przerwanie).is_err() {
                        break;
                    }
                }
            }
            if let Some(proces) = &s.proces
                && let Some(kod) = proces.poll()
            {
                s.ostatni_kod = Some(kod);
                s.proces = None;
                s.stan = "zatrzymana".to_owned();
            }
        }
    }

    fn szukaj_dzieci(&self, s: &mut Stan, teraz: f64) {
        if s.launcher && s.pidy.is_empty() && teraz >= s.szukaj_dzieci {
            s.szukaj_dzieci = teraz + 0.5;
            let d: Vec<i64> = dzieci(s.pid.unwrap_or(0)).into_iter().map(|(p, _)| p).collect();
            if !d.is_empty() {
                s.pidy = d;
                self.ster.brudny.store(true, Ordering::Release);
            }
        }
    }

    fn sonda(&self, s: &mut Stan, teraz: f64) {
        if s.u.gotowa.is_none() {
            return;
        }
        if let Some(uchwyt) = &s.sonda {
            if !uchwyt.is_finished() {
                return;
            }
            let uchwyt = s.sonda.take();
            if let Some(h) = uchwyt {
                let _ = h.join();
            }
            let wynik = s.wynik_sondy.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some((generacja, ok)) = wynik
                && generacja == s.generacja
            {
                if ok && s.gotowa != Some(true) {
                    s.gotowa = Some(true);
                    s.gotowa_od = Some(teraz_epoch());
                    self.log(&format!("{}: gotowa po {:.1} s", s.u.nazwa, teraz - s.start_mono));
                    self.ster.brudny.store(true, Ordering::Release);
                } else if !ok {
                    if s.gotowa == Some(true) {
                        s.gotowa = Some(false);
                        s.gotowa_od = None;
                        self.log(&format!("{}: przestała odpowiadać", s.u.nazwa));
                        self.ster.brudny.store(true, Ordering::Release);
                    }
                    if let Some(f) = s.u.samonaprawa.clone() {
                        let powod = match f() {
                            Ok(p) => p,
                            Err(msg) => {
                                self.log(&format!("{}: błąd samonaprawy ({msg})", s.u.nazwa));
                                None
                            }
                        };
                        if let Some(powod) = powod.filter(|p| !p.is_empty()) {
                            self.log(&format!(
                                "{}: samonaprawa ({powod}), restartuję z lżejszym ustawieniem",
                                s.u.nazwa
                            ));
                            self.zatrzymaj_usluge(s, "restart");
                            return;
                        }
                    }
                }
            }
        }
        let prog = if s.gotowa == Some(true) {
            self.ster.cfg.co_ile_zycie
        } else {
            self.ster.cfg.co_ile_gotowosc
        };
        if teraz - s.ostatnia_sonda < prog {
            return;
        }
        s.ostatnia_sonda = teraz;
        let generacja = s.generacja;
        let Some(sprawdz) = s.u.gotowa.clone() else {
            return;
        };
        let wynik = s.wynik_sondy.clone();
        let ster = self.ster.clone();
        let uchwyt = thread::spawn(move || {
            let ok = sprawdz().unwrap_or(false);
            *wynik.lock().unwrap_or_else(|e| e.into_inner()) = Some((generacja, ok));
            ster.budzik.set();
        });
        s.sonda = Some(uchwyt);
    }

    fn kolej_na(&self, stany: &[Stan], idx: usize, teraz: f64) -> (bool, Option<String>) {
        let kolejnosc = stany[idx].u.kolejnosc;
        let nazwa = stany[idx].u.nazwa.clone();
        let mut wiadomosc = None;
        for (i, inna) in stany.iter().enumerate() {
            if i == idx || inna.u.kolejnosc >= kolejnosc {
                continue;
            }
            if inna.stan == "czeka" {
                return (false, wiadomosc);
            }
            if inna.stan == "dziala" && inna.gotowa == Some(false) {
                if teraz - inna.start_mono < self.ster.cfg.limit_kolejnosci {
                    return (false, wiadomosc);
                }
                if !stany[idx].czekanie_zgloszone && wiadomosc.is_none() {
                    wiadomosc = Some(format!(
                        "{nazwa}: {} nie zgłosiła gotowości w {} s, startuję mimo to",
                        inna.u.nazwa,
                        fmt_g(self.ster.cfg.limit_kolejnosci)
                    ));
                }
            }
        }
        (true, wiadomosc)
    }

    fn krok(&self, stany: &mut [Stan], idx: usize, teraz: f64) {
        let wlaczona_bramka = stany[idx].u.wlaczona.is_some();
        if wlaczona_bramka
            && !self.ster.calosc.load(Ordering::Acquire)
            && teraz - stany[idx].ostatnia_bramka >= self.ster.cfg.co_ile_wlaczona
        {
            stany[idx].ostatnia_bramka = teraz;
            let s = &mut stany[idx];
            self.bramka(s);
        }
        let stan = stany[idx].stan.clone();
        match stan.as_str() {
            "czeka" => {
                if !self.ster.calosc.load(Ordering::Acquire) {
                    let (ok, wiadomosc) = self.kolej_na(stany, idx, teraz);
                    if let Some(w) = wiadomosc {
                        stany[idx].czekanie_zgloszone = true;
                        self.log(&w);
                    }
                    if ok {
                        let s = &mut stany[idx];
                        self.start(s);
                    }
                }
            }
            "dziala" => {
                let kod = stany[idx].proces.as_ref().and_then(|p| p.poll());
                if let Some(kod) = kod {
                    let s = &mut stany[idx];
                    self.po_wyjsciu(s, kod);
                    return;
                }
                self.szukaj_dzieci(&mut stany[idx], teraz);
                self.sonda(&mut stany[idx], teraz);
            }
            "zatrzymywanie" => {
                let kod = stany[idx].proces.as_ref().and_then(|p| p.poll());
                if let Some(kod) = kod {
                    let s = &mut stany[idx];
                    self.po_zatrzymaniu(s, kod);
                } else if teraz >= stany[idx].termin && !stany[idx].zabity {
                    let s = &mut stany[idx];
                    self.zabij(s);
                }
            }
            "ponowienie" if !self.ster.calosc.load(Ordering::Acquire) && teraz >= stany[idx].nastepny => {
                let s = &mut stany[idx];
                self.start(s);
            }
            _ => {}
        }
    }

    fn obsluz_polecenia(&self, stany: &mut [Stan]) {
        loop {
            let polecenie = self
                .ster
                .polecenia
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            let Some((rodzaj, nazwa)) = polecenie else {
                return;
            };
            if rodzaj == "restart" && !self.ster.calosc.load(Ordering::Acquire) {
                self.log(&format!("{nazwa}: restart na polecenie"));
                if let Some(idx) = stany.iter().position(|s| s.u.nazwa == nazwa) {
                    self.zatrzymaj_usluge(&mut stany[idx], "restart");
                }
            }
        }
    }

    fn rotuj_logi(&self, stany: &[Stan]) {
        let mut wszystkie: Vec<&dyn Dziennik> = vec![self.ster.dziennik.as_ref()];
        for s in stany {
            wszystkie.push(s.dziennik.as_ref());
        }
        for d in wszystkie {
            if let Err(e) = d.rotuj(false) {
                self.log(&format!(
                    "nadzorca: rotacja {} nie wyszła ({})",
                    d.sciezka()
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    tekst_bledu(&e)
                ));
            }
        }
    }

    fn opis(&self, s: &Stan) -> Value {
        let zyje = s.proces.is_some();
        let mut m = Map::new();
        m.insert("stan".to_owned(), Value::String(s.stan.clone()));
        m.insert(
            "pid".to_owned(),
            if zyje {
                s.pid.map_or(Value::Null, Value::from)
            } else {
                Value::Null
            },
        );
        m.insert(
            "pidy".to_owned(),
            if zyje {
                Value::Array(s.pidy.iter().copied().map(Value::from).collect())
            } else {
                Value::Array(Vec::new())
            },
        );
        m.insert(
            "odcisk".to_owned(),
            if zyje {
                s.odcisk.clone().map_or(Value::Null, Value::String)
            } else {
                Value::Null
            },
        );
        m.insert("launcher".to_owned(), Value::Bool(s.launcher));
        m.insert(
            "od".to_owned(),
            if zyje {
                iso(s.od).map_or(Value::Null, Value::String)
            } else {
                Value::Null
            },
        );
        m.insert("restarty".to_owned(), Value::from(s.restarty));
        m.insert("bledy_z_rzedu".to_owned(), Value::from(s.bledy));
        m.insert("szybkie_75_z_rzedu".to_owned(), Value::from(s.szybkie_75));
        m.insert("ostatni_kod".to_owned(), s.ostatni_kod.map_or(Value::Null, Value::from));
        m.insert("gotowa".to_owned(), s.gotowa.map_or(Value::Null, Value::Bool));
        m.insert(
            "gotowa_od".to_owned(),
            iso(s.gotowa_od).map_or(Value::Null, Value::String),
        );
        m.insert("powod".to_owned(), s.powod.clone().map_or(Value::Null, Value::String));
        m.insert(
            "nastepny_start".to_owned(),
            if s.stan == "ponowienie" {
                iso(s.nastepny_wall).map_or(Value::Null, Value::String)
            } else {
                Value::Null
            },
        );
        m.insert("kolejnosc".to_owned(), Value::from(s.u.kolejnosc));
        m.insert("limit_stopu".to_owned(), Value::from(self.limit(s)));
        m.insert("port".to_owned(), s.u.port.map_or(Value::Null, Value::from));
        m.insert(
            "log".to_owned(),
            Value::String(s.dziennik.sciezka().to_string_lossy().into_owned()),
        );
        Value::Object(m)
    }

    fn zapisz_stan(&self, stany: &[Stan], koniec: bool) {
        let odcisk = self
            .ster
            .odcisk_wlasny
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let od = *self.ster.od.lock().unwrap_or_else(|e| e.into_inner());
        let kanal = self
            .ster
            .kanal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|k| Value::String(k.adres.clone()))
            .unwrap_or(Value::Null);
        let stan_nadzorcy = if koniec {
            "zatrzymany"
        } else if self.ster.calosc.load(Ordering::Acquire) {
            "zatrzymuje"
        } else {
            "dziala"
        };
        let mut nadzorca = Map::new();
        nadzorca.insert("pid".to_owned(), Value::from(std::process::id()));
        nadzorca.insert("odcisk".to_owned(), odcisk.map_or(Value::Null, Value::String));
        nadzorca.insert("od".to_owned(), iso(od).map_or(Value::Null, Value::String));
        nadzorca.insert("stan".to_owned(), Value::String(stan_nadzorcy.to_owned()));
        nadzorca.insert(
            "korzen".to_owned(),
            Value::String(self.ster.u.root.to_string_lossy().into_owned()),
        );
        nadzorca.insert("kanal".to_owned(), kanal);
        let mut uslugi = Map::new();
        let mut ukryte = Map::new();
        for s in stany {
            if s.u.ukryta {
                ukryte.insert(s.u.nazwa.clone(), self.opis(s));
            } else {
                uslugi.insert(s.u.nazwa.clone(), self.opis(s));
            }
        }
        let mut dane = Map::new();
        dane.insert("wersja".to_owned(), Value::from(WERSJA_STANU));
        dane.insert("nadzorca".to_owned(), Value::Object(nadzorca));
        dane.insert("uslugi".to_owned(), Value::Object(uslugi));
        dane.insert(
            "zapisano".to_owned(),
            Value::String(iso(Some(teraz_epoch())).unwrap_or_default()),
        );
        let dane = Value::Object(dane);
        *self.ster.migawka.lock().unwrap_or_else(|e| e.into_inner()) = dane.clone();
        self.ster.brudny.store(false, Ordering::Release);
        let mut tekst = serde_json::to_string_pretty(&dane).unwrap_or_else(|_| "{}".to_owned());
        tekst.push('\n');
        if let Err(e) = przenosne::zapisz_atomowo(&self.ster.plik_stanu, tekst.as_bytes(), None, 20) {
            self.log(&format!("nadzorca: nie zapisałem stanu ({})", tekst_bledu(&e)));
        }
        let plik_ukryty = self.ster.u.stan.join("nadzorca-ukryte.json");
        if ukryte.is_empty() {
            let _ = przenosne::usun_plik(&plik_ukryty);
        } else {
            let mut dane_u = Map::new();
            dane_u.insert("wersja".to_owned(), Value::from(WERSJA_STANU));
            dane_u.insert("uslugi".to_owned(), Value::Object(ukryte));
            dane_u.insert(
                "zapisano".to_owned(),
                Value::String(iso(Some(teraz_epoch())).unwrap_or_default()),
            );
            let mut tekst_u = serde_json::to_string_pretty(&Value::Object(dane_u)).unwrap_or_else(|_| "{}".to_owned());
            tekst_u.push('\n');
            if let Err(e) = przenosne::zapisz_atomowo(&plik_ukryty, tekst_u.as_bytes(), None, 20) {
                self.log(&format!(
                    "nadzorca: nie zapisałem stanu usług ukrytych ({})",
                    tekst_bledu(&e)
                ));
            }
        }
    }

    fn posprzataj_po_poprzednim(&self, stany: &[Stan], przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
        let mut poprzednie: Vec<Map<String, Value>> = Vec::new();
        for plik in [
            self.ster.plik_stanu.clone(),
            self.ster.u.stan.join("nadzorca-ukryte.json"),
        ] {
            let stary = wczytaj_json(&plik);
            if let Some(mapa) = stary.get("uslugi").and_then(Value::as_object) {
                poprzednie.push(mapa.clone());
            }
        }
        let mut zywe: Vec<(String, i64, String, bool, f64, f64)> = Vec::new();
        for stare_uslugi in &poprzednie {
            for (nazwa, wpis) in stare_uslugi {
                let Some(wpis) = wpis.as_object() else { continue };
                let Some(pid) = wpis.get("pid").and_then(Value::as_i64) else {
                    continue;
                };
                let Some(odcisk) = wpis.get("odcisk").and_then(Value::as_str) else {
                    continue;
                };
                if odcisk_procesu(Some(pid)).as_deref() != Some(odcisk) {
                    continue;
                }
                let launcher = wpis.get("launcher").is_some_and(prawdziwa) && WINDOWS;
                self.log(&format!(
                    "{nazwa}: proces {pid} po poprzednim nadzorcy dalej działa, zatrzymuję go"
                ));
                let s = stany.iter().find(|s| &s.u.nazwa == nazwa);
                if let Some(s) = s
                    && let Some(f) = s.u.przed_stopem.clone()
                {
                    let pidy: Vec<i64> = if launcher {
                        dzieci(pid).into_iter().map(|(p, _)| p).collect()
                    } else {
                        vec![pid]
                    };
                    let _ = f(pidy);
                }
                lagodnie(pid);
                let limit = s.map_or(self.ster.cfg.limit_stopu, |s| self.limit(s));
                zywe.push((
                    nazwa.clone(),
                    pid,
                    odcisk.to_owned(),
                    launcher,
                    teraz_mono() + limit,
                    limit,
                ));
            }
        }
        while !zywe.is_empty() {
            let mut dalej = Vec::new();
            for (nazwa, pid, odcisk, launcher, termin, limit) in zywe {
                if odcisk_procesu(Some(pid)).as_deref() != Some(odcisk.as_str()) {
                    continue;
                }
                if teraz_mono() < termin {
                    dalej.push((nazwa, pid, odcisk, launcher, termin, limit));
                    continue;
                }
                if launcher {
                    for (d, o) in dzieci(pid) {
                        zabij_pid(d, Some(&o));
                    }
                }
                zabij_pid(pid, Some(&odcisk));
                self.log(&format!(
                    "{nazwa}: proces {pid} nie skończył się w {} s, zabity",
                    fmt_g(limit)
                ));
            }
            zywe = dalej;
            if !zywe.is_empty() {
                let czas = self.ster.cfg.takt.min(0.2);
                czekaj(Duration::from_secs_f64(czas.max(0.0)), przerwanie)?;
            }
        }
        Ok(())
    }

    fn przygotuj(&self) -> Result<(), Blad> {
        fs::create_dir_all(&self.ster.u.stan).map_err(|e| Blad::systemu(e, &self.ster.u.stan))?;
        fs::create_dir_all(&self.ster.u.logi).map_err(|e| Blad::systemu(e, &self.ster.u.logi))?;
        przenosne::chron(&self.ster.u.stan, Some(true))?;
        if !WINDOWS {
            przenosne::chron(&self.ster.u.logi, Some(true))?;
        }
        let _ = self.ster.dziennik.rotuj(false);
        if let Err(e) = self.ster.dziennik.otworz() {
            self.log(&format!(
                "nadzorca: nie otworzę dziennika {} ({})",
                self.ster.dziennik.sciezka().display(),
                tekst_bledu(&e)
            ));
        }
        *self.ster.od.lock().unwrap_or_else(|e| e.into_inner()) = Some(teraz_epoch());
        *self.ster.odcisk_wlasny.lock().unwrap_or_else(|e| e.into_inner()) =
            odcisk_procesu(Some(i64::from(std::process::id())));
        Ok(())
    }

    fn petla(&self, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
        let mut stany = self.stany.lock().unwrap_or_else(|e| e.into_inner());
        let mut ostatnia_rotacja = teraz_mono();
        let mut ostatni_zapis = ostatnia_rotacja;
        let mut ostatni_znacznik = ostatnia_rotacja;
        let mut ostatnie_sprzatanie = ostatnia_rotacja;
        let mut ostatnia_kompilacja = ostatnia_rotacja;
        loop {
            let teraz = teraz_mono();
            if self.ster.calosc.load(Ordering::Acquire)
                && let Some(koniec) = *self.ster.koniec_calosci.lock().unwrap_or_else(|e| e.into_inner())
                && teraz > koniec
            {
                return Ok(());
            }
            if self.ster.cfg.szanuj_zatrzymanie
                && !self.ster.stop.is_set()
                && teraz - ostatni_znacznik >= self.ster.cfg.co_ile_znacznik
            {
                ostatni_znacznik = teraz;
                if zatrzymany(&self.ster.u) {
                    self.log("nadzorca: pojawił się znacznik zatrzymania, zatrzymuję usługi");
                    self.zatrzymaj();
                }
            }
            if self.ster.stop.is_set() && !self.ster.calosc.load(Ordering::Acquire) {
                self.zatrzymaj_wszystko(&mut stany);
            }
            self.obsluz_polecenia(&mut stany);
            for idx in 0..stany.len() {
                self.krok(&mut stany, idx, teraz);
            }
            if teraz - ostatnia_rotacja >= self.ster.cfg.co_ile_rotacja {
                ostatnia_rotacja = teraz;
                self.rotuj_logi(&stany);
            }
            if LINUX
                && self.ster.cfg.co_ile_sprzatanie > 0.0
                && !self.ster.calosc.load(Ordering::Acquire)
                && teraz - ostatnie_sprzatanie >= self.ster.cfg.co_ile_sprzatanie
            {
                ostatnie_sprzatanie = teraz;
                if let Err(e) = self.sprzataj_karty() {
                    self.log(&format!(
                        "nadzorca: błąd pętli: {}",
                        tekst_bledu(&e).chars().take(200).collect::<String>()
                    ));
                }
            }
            if self.ster.cfg.co_ile_kompilacja > 0.0
                && !self.ster.stop.is_set()
                && teraz - ostatnia_kompilacja >= self.ster.cfg.co_ile_kompilacja
            {
                ostatnia_kompilacja = teraz;
                self.archiwizuj_briefy();
                if let Err(e) = self.kompiluj_skarbiec() {
                    self.log(&format!(
                        "nadzorca: błąd pętli: {}",
                        tekst_bledu(&e).chars().take(200).collect::<String>()
                    ));
                }
                if let Err(e) = self.wlacz_rutyny(teraz) {
                    self.log(&format!(
                        "nadzorca: błąd pętli: {}",
                        tekst_bledu(&e).chars().take(200).collect::<String>()
                    ));
                }
            }
            if self.ster.brudny.load(Ordering::Acquire) || teraz - ostatni_zapis >= 30.0 {
                ostatni_zapis = teraz;
                self.zapisz_stan(&stany, false);
            }
            if self.ster.calosc.load(Ordering::Acquire) {
                let pracuja = stany.iter().any(|s| s.stan == "dziala" || s.stan == "zatrzymywanie");
                let po_czasie = self
                    .ster
                    .koniec_calosci
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some_and(|k| teraz > k);
                if !pracuja || po_czasie {
                    return Ok(());
                }
            }
            let takt = Duration::from_secs_f64(self.ster.cfg.takt.max(0.0));
            match self.ster.budzik.wait_przerwanie(takt, przerwanie) {
                Ok(_) => self.ster.budzik.clear(),
                Err(e) if jest_przerwanie(&e) => self.zatrzymaj(),
                Err(e) => return Err(e),
            }
        }
    }

    fn sprzataj_karty(&self) -> Result<(), Blad> {
        let dane = match mapa_get(&self.ster.env, "HERMES_HOME").filter(|s| !s.is_empty()) {
            Some(s) => PathBuf::from(s),
            None => self.ster.u.dane.clone(),
        };
        let wynik = self.ster.sasiedzi.sprzatanie_sprzataj(&dane)?;
        for (nazwa, po) in wynik {
            self.log(&format!(
                "nadzorca: zatrzymałem {nazwa}: przebieg karty skończył się {} min temu, a jego procesy dalej działały",
                (po / 60.0).trunc() as i64
            ));
        }
        Ok(())
    }

    fn archiwizuj_briefy(&self) {
        match self.ster.sasiedzi.wiedza_archiwizuj_briefy(&self.ster.u) {
            Ok(nowe) => {
                *self.ster.blad_briefow.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if !nowe.is_empty() {
                    self.log(&format!("nadzorca: archiwum briefów: zapisane {}", nowe.join(", ")));
                }
            }
            Err(e) => {
                let opis = tekst_bledu(&e).chars().take(160).collect::<String>();
                let mut poprzedni = self.ster.blad_briefow.lock().unwrap_or_else(|e| e.into_inner());
                if poprzedni.as_deref() != Some(opis.as_str()) {
                    *poprzedni = Some(opis.clone());
                    drop(poprzedni);
                    self.log(&format!("nadzorca: archiwum briefów: {opis}"));
                }
            }
        }
    }

    pub fn kompiluj_skarbiec(&self) -> Result<(), Blad> {
        {
            let mut kompilacja = self.ster.kompilacja.lock().unwrap_or_else(|e| e.into_inner());
            let kod = if let Some(proces) = kompilacja.as_ref() {
                let Some(kod) = proces.poll() else {
                    return Ok(());
                };
                Some(kod)
            } else {
                None
            };
            if let Some(kod) = kod {
                *kompilacja = None;
                drop(kompilacja);
                let opis = self.ster.sasiedzi.wiedza_opis_kompilacji(&self.ster.u, kod)?;
                self.log(&format!("nadzorca: kompilacja skarbca: {opis}"));
                return Ok(());
            }
        }
        if !self.ster.sasiedzi.wiedza_pora_kompilacji(&self.ster.u)? {
            return Ok(());
        }
        let (argv, env, cwd) = self
            .ster
            .sasiedzi
            .wiedza_polecenie_kompilacji(&self.ster.u, &self.ster.env)?;
        let proces = self
            .ster
            .procesy
            .uruchom_kompilacje(&argv, &env, cwd.as_deref())
            .map_err(|b| match b {
                BladProcesu::BrakDostepu => Blad::komunikat(Rodzaj::System, "Odmowa dostępu"),
                BladProcesu::Ose(m) | BladProcesu::Wartosc(m) | BladProcesu::Inny(m) => {
                    Blad::komunikat(Rodzaj::System, m)
                }
            })?;
        let pid = proces.pid();
        *self.ster.kompilacja.lock().unwrap_or_else(|e| e.into_inner()) = Some(proces);
        self.log(&format!(
            "nadzorca: kompilacja skarbca: szkice czekają, start (pid {pid})"
        ));
        Ok(())
    }

    pub fn wlacz_rutyny(&self, teraz: f64) -> Result<(), Blad> {
        let zywy = self
            .ster
            .rutyny
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|w| w.is_alive());
        if zywy
            || teraz < *self.ster.rutyny_nie_przed.lock().unwrap_or_else(|e| e.into_inner())
            || !self.ster.sasiedzi.wiedza_rutyny_czekaja(&self.ster.u)?
        {
            return Ok(());
        }
        *self.ster.rutyny_nie_przed.lock().unwrap_or_else(|e| e.into_inner()) = teraz + self.ster.cfg.co_ile_rutyny;
        let ster = self.ster.clone();
        let sasiedzi = self.ster.sasiedzi.clone();
        let u = self.ster.u.clone();
        let env = self.ster.env.clone();
        let watek = Watek::nowy(move || {
            let (stan, blad) = match sasiedzi.wiedza_wlacz_po_mozgu(&u, &env) {
                Ok(Some(v)) => {
                    let wyniki = v.get("wyniki").and_then(Value::as_object);
                    let blad = wyniki
                        .map(|m| {
                            m.iter()
                                .filter(|(_, w)| w.as_str() != Some("ok"))
                                .map(|(i, w)| format!("{i}: {}", tekst_pythona(w)))
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .filter(|s| !s.is_empty());
                    (Some(v), blad)
                }
                Ok(None) => return,
                Err(e) => (None, Some(tekst_bledu(&e).chars().take(160).collect::<String>())),
            };
            let liczba = stan
                .as_ref()
                .and_then(|v| v.get("wyniki"))
                .and_then(Value::as_object)
                .map_or(0, Map::len);
            if stan.is_some() && blad.is_none() {
                linia_logu(
                    &ster,
                    &format!("nadzorca: rutyny Jarva włączone ({liczba}): mózg jest podłączony"),
                );
            } else if let Some(b) = &blad {
                let mut poprzedni = ster.blad_rutyn.lock().unwrap_or_else(|e| e.into_inner());
                if poprzedni.as_deref() != Some(b.as_str()) {
                    *poprzedni = Some(b.clone());
                    drop(poprzedni);
                    linia_logu(&ster, &format!("nadzorca: rutyny Jarva: {b}"));
                }
            }
            *ster.blad_rutyn.lock().unwrap_or_else(|e| e.into_inner()) = blad;
        });
        *self.ster.rutyny.lock().unwrap_or_else(|e| e.into_inner()) = Some(watek);
        Ok(())
    }

    fn uruchom_pod_blokada(&self, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
        let wynik = (|| -> Result<(), Blad> {
            self.przygotuj()?;
            self.log(&format!(
                "nadzorca: start (pid {}), usługi: {}",
                std::process::id(),
                self.nazwy.join(", ")
            ));
            {
                let stany = self.stany.lock().unwrap_or_else(|e| e.into_inner());
                self.posprzataj_po_poprzednim(&stany, przerwanie)?;
            }
            if self.ster.cfg.kanal {
                let (adres, rodzina) = adres_kanalu(&self.ster.u);
                let plik_klucza = self.ster.u.stan.join("nadzorca.klucz");
                let ster = self.ster.clone();
                let log_fn: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |t: &str| {
                    let linia = format!("{} {t}", czas_lokalny());
                    {
                        let _g = ster.blokada_logu.lock().unwrap_or_else(|e| e.into_inner());
                        ster.dziennik.dopisz(&format!("{linia}\n"));
                    }
                    if let Some(log) = &ster.log_zewn {
                        log(&linia);
                    }
                });
                let kanal = KanalCore::nowy(
                    adres,
                    rodzina,
                    plik_klucza,
                    self.ster.kanal_zaleznosci.clone(),
                    self.ster.obsluz.clone(),
                    log_fn,
                    self.ster.u.stan.clone(),
                );
                *self.ster.kanal.lock().unwrap_or_else(|e| e.into_inner()) = Some(kanal);
            }
            {
                let stany = self.stany.lock().unwrap_or_else(|e| e.into_inner());
                self.zapisz_stan(&stany, false);
            }
            if let Some(kanal) = self.kanal() {
                kanal.start()?;
            }
            self.petla(przerwanie)
        })();
        {
            let mut stany = self.stany.lock().unwrap_or_else(|e| e.into_inner());
            self.sprzatnij_awaryjnie(&mut stany, przerwanie);
            if let Some(kanal) = self.kanal()
                && let Err(e) = kanal.zamknij(przerwanie)
            {
                self.log(&format!("nadzorca: sprzątanie kanału nie wyszło: {}", tekst_bledu(&e)));
            }
            self.zapisz_stan(&stany, true);
            self.log("nadzorca: koniec");
        }
        wynik
    }

    pub fn uruchom(&self, przerwanie: &dyn Przerwanie) -> Result<(), Blad> {
        let zamek = Zamek::new(&self.ster.u.stan.join("nadzorca.lock"), false);
        let mut p = || przerwanie.sprawdz();
        let blokada = match zamek.zajmij(&mut p) {
            Ok(b) => b,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Zajety, ..
            }) => return Err(blad_juz_dziala(komunikat_juz_dziala(&self.ster.u))),
            Err(Blad::System { zrodlo, .. }) => {
                #[cfg(unix)]
                {
                    let kod = zrodlo.raw_os_error().unwrap_or(0);
                    if kod == libc::EWOULDBLOCK || kod == libc::EAGAIN {
                        return Err(blad_juz_dziala(komunikat_juz_dziala(&self.ster.u)));
                    }
                }
                return Err(Blad::bez_sciezki(zrodlo));
            }
            Err(e) => return Err(e),
        };
        if self.ster.cfg.szanuj_zatrzymanie && zatrzymany(&self.ster.u) {
            let _ = blokada.zwolnij();
            return Err(blad_zatrzymany(komunikat_zatrzymany(&self.ster.u)));
        }
        let wynik = self.uruchom_pod_blokada(przerwanie);
        let _ = blokada.zwolnij();
        wynik
    }
}

fn linia_logu(ster: &Arc<Sterowanie>, tekst: &str) {
    let linia = format!("{} {tekst}", czas_lokalny());
    {
        let _g = ster.blokada_logu.lock().unwrap_or_else(|e| e.into_inner());
        ster.dziennik.dopisz(&format!("{linia}\n"));
    }
    if let Some(log) = &ster.log_zewn {
        log(&linia);
    }
}

/// Czy błąd jest jednym z wyjątków BladNadzorcy.
pub fn czy_blad_nadzorcy(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::Nadzorca
                | Rodzaj::NadzorcaJuzDziala
                | Rodzaj::NadzorcaNieDziala
                | Rodzaj::NadzorcaZatrzymany,
            ..
        }
    )
}

/// Czy błąd to NadzorcaNieDziala.
pub fn czy_nie_dziala(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::NadzorcaNieDziala,
            ..
        }
    )
}

/// `str(e)` dla wyjątku Pythona w komunikacie.
pub fn blad_py_string(blad: &Blad) -> String {
    match blad {
        Blad::Komunikat { tekst, .. } => tekst.clone(),
        _ => blad.to_string(),
    }
}

/// Klient kanału w interfejsie `main`.
pub trait KlientApi: Send + Sync {
    fn status(&self) -> Result<Value, Blad>;
    fn restart(&self, nazwa: &str) -> Result<Value, Blad>;
    fn stop(&self, czekaj: f64, powod: &str) -> Result<Value, Blad>;
}

/// Zależności polecenia `jarvo serwis`.
pub trait GlowneZaleznosci: Send + Sync {
    fn uklad(&self) -> Result<Uklad, Blad>;
    fn wypisz(&self, tekst: &str, blad: bool);
    fn polacz(&self, u: &Uklad, limit: f64) -> Result<Box<dyn KlientApi>, Blad>;
    fn srodowisko(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad>;
    fn uslugi_jarva(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<Usluga>, Blad>;
    fn uruchom_serwis(&self, u: &Uklad, env: &[(String, String)], uslugi: Vec<Usluga>) -> Result<i32, Blad>;

    fn szerokosc_terminala(&self) -> usize {
        jarvo_fundament::system::kolumny_terminala()
    }

    /// Tłumaczenie komunikatów argparse (w CLI `jarvo` podmienia `argparse._` na polskie napisy).
    fn tlumacz(&self, tekst: &str) -> String {
        tekst.to_owned()
    }
}

const PROGRAM: &str = "jarvo serwis";
const OPIS: &str = "Nadzorca procesów Jarva: brama i panel Hermesa, włączony Komputer Jarva, restart po awarii, logi i stan dla `jarvo status`.";
const UZYCIE_CZESCI: [&str; 5] = ["[-h]", "[--status |", "--restart USLUGA |", "--stop |", "--wznow]"];

enum WynikParsowania {
    Akcja(Akcja),
    Wyjscie { tekst: String, blad: bool, kod: i32 },
}

/// Wynik `main`: kod wyjścia i informacja, czy argparse zakończył przez SystemExit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WynikMain {
    pub kod: i32,
    pub wyjscie: bool,
}

fn dlugosc(tekst: &str) -> usize {
    tekst.chars().count()
}

fn biale_ascii(znak: char) -> bool {
    matches!(znak, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
}

fn normalizuj_tekst(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut spacja = false;
    for znak in tekst.chars() {
        if biale_ascii(znak) {
            spacja = true;
            continue;
        }
        if spacja && !wynik.is_empty() {
            wynik.push(' ');
        }
        spacja = false;
        wynik.push(znak);
    }
    wynik
}

/// Zawijanie tekstu jak `textwrap.wrap` (spacje, dzielenie zbyt długich słów), ze wcięciami linii.
fn zawijaj(tekst: &str, szerokosc: usize, pierwsze: &str, kolejne: &str) -> Vec<String> {
    let tekst = normalizuj_tekst(tekst);
    if tekst.is_empty() {
        return Vec::new();
    }
    let mut kawalki: Vec<String> = Vec::new();
    for (i, slowo) in tekst.split(' ').enumerate() {
        if i > 0 {
            kawalki.push(" ".to_owned());
        }
        kawalki.push(slowo.to_owned());
    }
    kawalki.reverse();
    let mut linie = Vec::new();
    while !kawalki.is_empty() {
        let mut linia: Vec<String> = Vec::new();
        let mut dlugosc_linii = 0usize;
        let wciecie = if linie.is_empty() { pierwsze } else { kolejne };
        let szerokosc_linii = szerokosc.saturating_sub(dlugosc(wciecie));
        if !linie.is_empty() && kawalki.last().is_some_and(|k| k.trim().is_empty()) {
            kawalki.pop();
        }
        while let Some(kawalek) = kawalki.last() {
            let l = dlugosc(kawalek);
            if dlugosc_linii + l <= szerokosc_linii {
                if let Some(kawalek) = kawalki.pop() {
                    linia.push(kawalek);
                }
                dlugosc_linii += l;
            } else {
                break;
            }
        }
        if let Some(kawalek) = kawalki.last()
            && dlugosc(kawalek) > szerokosc_linii
        {
            let miejsce = if szerokosc_linii < 1 {
                1
            } else {
                szerokosc_linii.saturating_sub(dlugosc_linii)
            };
            if miejsce > 0
                && let Some(kawalek) = kawalki.pop()
            {
                let podzial = kawalek
                    .char_indices()
                    .nth(miejsce)
                    .map(|(i, _)| i)
                    .unwrap_or(kawalek.len());
                let (poczatek, reszta) = kawalek.split_at(podzial);
                linia.push(poczatek.to_owned());
                if !reszta.is_empty() {
                    kawalki.push(reszta.to_owned());
                }
            }
        }
        if linia.last().is_some_and(|k| k.trim().is_empty()) {
            linia.pop();
        }
        if !linia.is_empty() {
            linie.push(format!("{wciecie}{}", linia.join("")));
        }
    }
    linie
}

fn linie_uzycia(czesci: &[&str], wciecie: &str, prefiks: Option<&str>, text_width: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia: Vec<&str> = Vec::new();
    let dl_wciecia = dlugosc(wciecie) as isize;
    let mut dl_linii = match prefiks {
        Some(p) => dlugosc(p) as isize - 1,
        None => dl_wciecia - 1,
    };
    for czesc in czesci {
        let dl_czesci = dlugosc(czesc) as isize;
        if dl_linii + 1 + dl_czesci > text_width as isize && !linia.is_empty() {
            linie.push(format!("{wciecie}{}", linia.join(" ")));
            linia.clear();
            dl_linii = dl_wciecia - 1;
        }
        linia.push(czesc);
        dl_linii += dl_czesci + 1;
    }
    if !linia.is_empty() {
        linie.push(format!("{wciecie}{}", linia.join(" ")));
    }
    if prefiks.is_some()
        && let Some(pierwsza) = linie.first()
    {
        linie[0] = pierwsza.chars().skip(dlugosc(wciecie)).collect();
    }
    linie
}

fn uzycie_tekst(z: &dyn GlowneZaleznosci, kolumny: usize) -> String {
    let prefiks = z.tlumacz("usage: ");
    let szerokosc = kolumny.saturating_sub(2);
    let pelne = format!("{PROGRAM} {}", UZYCIE_CZESCI.join(" "));
    if dlugosc(&prefiks) + dlugosc(&pelne) <= szerokosc {
        return format!("{prefiks}{pelne}");
    }
    let dl_prefiksu = dlugosc(&prefiks) as isize;
    let dl_programu = dlugosc(PROGRAM) as isize;
    let linie = if (dl_prefiksu + dl_programu) * 4 <= (szerokosc as isize) * 3 {
        let wciecie = " ".repeat((dl_prefiksu + dl_programu + 1) as usize);
        let mut czesci: Vec<&str> = vec![PROGRAM];
        czesci.extend_from_slice(&UZYCIE_CZESCI);
        linie_uzycia(&czesci, &wciecie, Some(&prefiks), szerokosc)
    } else {
        let wciecie = " ".repeat(dl_prefiksu as usize);
        let mut linie = linie_uzycia(&UZYCIE_CZESCI, &wciecie, None, szerokosc);
        linie.insert(0, PROGRAM.to_owned());
        linie
    };
    format!("{prefiks}{}", linie.join("\n"))
}

fn formatuj_akcje(z: &dyn GlowneZaleznosci, szerokosc: usize) -> String {
    let akcje = [
        ("-h, --help", z.tlumacz("show this help message and exit")),
        ("--status", "stan działającego nadzorcy (JSON)".to_owned()),
        (
            "--restart USLUGA",
            "uruchom usługę ponownie (brama, panel, komputer, aktualizacje, wektory)".to_owned(),
        ),
        (
            "--stop",
            "zatrzymaj nadzorcę i usługi; autostart nie uruchomi ich, aż do `jarvo up`".to_owned(),
        ),
        (
            "--wznow",
            "zdejmij znacznik zatrzymania (po `jarvo down`) i uruchom nadzorcę".to_owned(),
        ),
    ];
    let action_max_length = akcje
        .iter()
        .map(|(naglowek, _)| dlugosc(naglowek) + 2)
        .max()
        .unwrap_or(0);
    let max_help_position = (szerokosc as isize - 20).clamp(4, 24) as usize;
    let help_position = (action_max_length + 2).min(max_help_position);
    let help_width = szerokosc.saturating_sub(help_position).max(11);
    let action_width = help_position.saturating_sub(4);
    let mut wynik = String::new();
    for (naglowek, opis) in akcje {
        let dl_naglowka = dlugosc(naglowek);
        let wciecie_pierwsze = if dl_naglowka <= action_width {
            wynik.push_str("  ");
            wynik.push_str(naglowek);
            wynik.push_str(&" ".repeat(action_width - dl_naglowka));
            wynik.push_str("  ");
            0
        } else {
            wynik.push_str("  ");
            wynik.push_str(naglowek);
            wynik.push('\n');
            help_position
        };
        let linie = zawijaj(&opis, help_width, "", "");
        if let Some((pierwsza, reszta)) = linie.split_first() {
            wynik.push_str(&" ".repeat(wciecie_pierwsze));
            wynik.push_str(pierwsza);
            wynik.push('\n');
            for linia in reszta {
                wynik.push_str(&" ".repeat(help_position));
                wynik.push_str(linia);
                wynik.push('\n');
            }
        }
    }
    wynik
}

fn pomoc_tekst(z: &dyn GlowneZaleznosci, kolumny: usize) -> String {
    let szerokosc = kolumny.saturating_sub(2);
    let usage = uzycie_tekst(z, kolumny);
    let opis = zawijaj(OPIS, szerokosc.max(11), "", "").join("\n");
    let akcje = formatuj_akcje(z, szerokosc);
    let mut tekst = format!("{usage}\n\n{opis}\n\n{}:\n{akcje}", z.tlumacz("options"));
    if tekst.ends_with('\n') {
        tekst.pop();
    }
    tekst
}

fn pomoz_tekst(z: &dyn GlowneZaleznosci) -> String {
    pomoc_tekst(z, z.szerokosc_terminala())
}

fn blad_argparse(z: &dyn GlowneZaleznosci, wiadomosc: &str) -> String {
    let usage = uzycie_tekst(z, z.szerokosc_terminala());
    let szablon = z.tlumacz("%(prog)s: error: %(message)s\n");
    let linia = szablon.replace("%(prog)s", PROGRAM).replace("%(message)s", wiadomosc);
    format!("{usage}\n{}", linia.trim_end_matches('\n'))
}

fn wiadomosc_argumentu(z: &dyn GlowneZaleznosci, nazwa: &str, wiadomosc: &str) -> String {
    z.tlumacz("argument %(argument_name)s: %(message)s")
        .replace("%(argument_name)s", nazwa)
        .replace("%(message)s", wiadomosc)
}

fn wiadomosc_ignorowanego_argumentu(z: &dyn GlowneZaleznosci, wartosc: &str) -> String {
    z.tlumacz("ignored explicit argument %r")
        .replace("%r", &system::repr_napisu(wartosc))
}

fn wyglada_na_opcje(arg: &str) -> bool {
    if !arg.starts_with('-') || arg == "-" {
        return false;
    }
    if arg.len() > 1 && arg[1..].chars().all(|z| z.is_ascii_digit() || z == '.') {
        return false;
    }
    true
}

fn dopasuj_dluga(opcja: &str) -> Result<&'static str, Vec<&'static str>> {
    const DLUGIE: [&str; 5] = ["--help", "--status", "--restart", "--stop", "--wznow"];
    if let Some(dokladna) = DLUGIE.iter().find(|o| **o == opcja) {
        return Ok(dokladna);
    }
    let pasujace: Vec<&'static str> = DLUGIE.iter().copied().filter(|o| o.starts_with(opcja)).collect();
    match pasujace.len() {
        1 => Ok(pasujace[0]),
        0 => Err(Vec::new()),
        _ => Err(pasujace),
    }
}

fn parsuj_argumenty(argv: &[String], z: &dyn GlowneZaleznosci) -> WynikParsowania {
    let mut akcja: Option<Akcja> = None;
    let mut grupa: Option<&'static str> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut po_kresce = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = argv[i].as_str();
        i += 1;
        if po_kresce {
            extras.push(arg.to_owned());
            continue;
        }
        if arg == "--" {
            po_kresce = true;
            continue;
        }
        if let Some(w) = arg.strip_prefix("-h=") {
            let wiadomosc = wiadomosc_argumentu(z, "-h/--help", &wiadomosc_ignorowanego_argumentu(z, w));
            return WynikParsowania::Wyjscie {
                tekst: blad_argparse(z, &wiadomosc),
                blad: true,
                kod: 2,
            };
        }
        if arg.starts_with("-h") && !arg.starts_with("--") {
            return WynikParsowania::Wyjscie {
                tekst: pomoz_tekst(z),
                blad: false,
                kod: 0,
            };
        }
        if !arg.starts_with("--") {
            extras.push(arg.to_owned());
            continue;
        }
        let (opcja, wartosc_wprost) = match arg.split_once('=') {
            Some((o, w)) => (o, Some(w)),
            None => (arg, None),
        };
        let opcja = match dopasuj_dluga(opcja) {
            Ok(o) => o,
            Err(pasujace) if pasujace.is_empty() => {
                extras.push(arg.to_owned());
                continue;
            }
            Err(pasujace) => {
                let szablon = z.tlumacz("ambiguous option: %(option)s could match %(matches)s");
                let pasujace_tekst = pasujace.join(", ");
                let wiadomosc = szablon
                    .replace("%(option)s", opcja)
                    .replace("%(matches)s", pasujace_tekst.as_str());
                return WynikParsowania::Wyjscie {
                    tekst: blad_argparse(z, &wiadomosc),
                    blad: true,
                    kod: 2,
                };
            }
        };
        if opcja == "--help" {
            if let Some(w) = wartosc_wprost {
                let wiadomosc = wiadomosc_argumentu(z, "-h/--help", &wiadomosc_ignorowanego_argumentu(z, w));
                return WynikParsowania::Wyjscie {
                    tekst: blad_argparse(z, &wiadomosc),
                    blad: true,
                    kod: 2,
                };
            }
            return WynikParsowania::Wyjscie {
                tekst: pomoz_tekst(z),
                blad: false,
                kod: 0,
            };
        }
        if opcja != "--restart"
            && let Some(w) = wartosc_wprost
        {
            let wiadomosc = wiadomosc_argumentu(z, opcja, &wiadomosc_ignorowanego_argumentu(z, w));
            return WynikParsowania::Wyjscie {
                tekst: blad_argparse(z, &wiadomosc),
                blad: true,
                kod: 2,
            };
        }
        let wartosc_restart = if opcja == "--restart" {
            Some(match wartosc_wprost {
                Some(w) => w.to_owned(),
                None => match argv.get(i) {
                    Some(w) if !wyglada_na_opcje(w) => {
                        i += 1;
                        w.clone()
                    }
                    _ => {
                        let wiadomosc = wiadomosc_argumentu(z, "--restart", &z.tlumacz("expected one argument"));
                        return WynikParsowania::Wyjscie {
                            tekst: blad_argparse(z, &wiadomosc),
                            blad: true,
                            kod: 2,
                        };
                    }
                },
            })
        } else {
            None
        };
        if let Some(poprzednia) = grupa
            && poprzednia != opcja
        {
            let powod = z.tlumacz("not allowed with argument %s").replace("%s", poprzednia);
            let wiadomosc = wiadomosc_argumentu(z, opcja, &powod);
            return WynikParsowania::Wyjscie {
                tekst: blad_argparse(z, &wiadomosc),
                blad: true,
                kod: 2,
            };
        }
        grupa = Some(opcja);
        match opcja {
            "--status" => akcja = Some(Akcja::Status),
            "--stop" => akcja = Some(Akcja::Stop),
            "--wznow" => akcja = Some(Akcja::Wznow),
            "--restart" => {
                if let Some(wartosc) = wartosc_restart {
                    akcja = Some(Akcja::Restart(wartosc));
                }
            }
            _ => {}
        }
    }
    if !extras.is_empty() {
        let szablon = z.tlumacz("unrecognized arguments: %s");
        let extras_tekst = extras.join(" ");
        let wiadomosc = szablon.replace("%s", extras_tekst.as_str());
        return WynikParsowania::Wyjscie {
            tekst: blad_argparse(z, &wiadomosc),
            blad: true,
            kod: 2,
        };
    }
    WynikParsowania::Akcja(akcja.unwrap_or(Akcja::Serwis))
}

fn stop_z_polecenia(u: &Uklad, z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> i32 {
    let powod = "jarvo serwis --stop";
    let klient = match z.polacz(u, 15.0) {
        Ok(k) => Some(k),
        Err(e) if czy_nie_dziala(&e) => None,
        Err(e) if czy_blad_nadzorcy(&e) => {
            z.wypisz(&tekst_bledu(&e), true);
            return 1;
        }
        Err(e) => {
            z.wypisz(&blad_py_string(&e), true);
            return 1;
        }
    };
    let odp = match klient {
        Some(k) => match k.stop(CZAS_ZATRZYMANIA + 10.0, powod) {
            Ok(odp) => Some(odp),
            Err(e) if czy_nie_dziala(&e) => None,
            Err(e) if czy_blad_nadzorcy(&e) => {
                z.wypisz(&tekst_bledu(&e), true);
                return 1;
            }
            Err(e) => {
                z.wypisz(&blad_py_string(&e), true);
                return 1;
            }
        },
        None => None,
    };
    let trwale = odp.as_ref().and_then(|o| o.get("trwale")).is_some_and(prawdziwa);
    if (odp.is_none() || !trwale)
        && let Err(e) = oznacz_zatrzymanie(u, powod)
    {
        z.wypisz(
            &format!(
                "Nie zapisałem znacznika zatrzymania ({}): autostart może uruchomić serwis znowu.",
                blad_py_string(&e)
            ),
            true,
        );
        return 1;
    }
    let _ = przerwanie;
    z.wypisz(
        &format!(
            "{} Autostart go nie uruchomi, aż do `jarvo up` albo `jarvo serwis --wznow`.",
            if odp.is_none() {
                "Nadzorca Jarva nie działał."
            } else {
                "Nadzorca Jarva zatrzymany."
            }
        ),
        false,
    );
    0
}

/// `jarvo serwis`: nadzorca na pierwszym planie albo polecenia do działającego nadzorcy.
pub fn main(argv: &[String], z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> i32 {
    main_z_wynikiem(argv, z, przerwanie).kod
}

/// Wynik `main` z informacją o `SystemExit` z argparse (pomoc i błędy argumentów).
pub fn main_z_wynikiem(argv: &[String], z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> WynikMain {
    let akcja = match parsuj_argumenty(argv, z) {
        WynikParsowania::Akcja(a) => a,
        WynikParsowania::Wyjscie { tekst, blad, kod } => {
            z.wypisz(&tekst, blad);
            return WynikMain { kod, wyjscie: true };
        }
    };
    WynikMain {
        kod: wykonaj_main(akcja, z, przerwanie),
        wyjscie: false,
    }
}

fn wykonaj_main(akcja: Akcja, z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> i32 {
    let u = match z.uklad() {
        Ok(u) => u,
        Err(e) => {
            z.wypisz(&tekst_bledu(&e), true);
            return 1;
        }
    };
    match akcja {
        Akcja::Status | Akcja::Restart(_) => {
            let klient = match z.polacz(&u, 15.0) {
                Ok(k) => k,
                Err(e) => {
                    z.wypisz(&tekst_bledu(&e), true);
                    if czy_nie_dziala(&e) && zatrzymany(&u) {
                        z.wypisz(&komunikat_zatrzymany(&u), true);
                    }
                    return 1;
                }
            };
            match akcja {
                Akcja::Status => match klient.status() {
                    Ok(stan) => {
                        let tekst = serde_json::to_string_pretty(&stan).unwrap_or_else(|_| "null".to_owned());
                        z.wypisz(&tekst, false);
                        0
                    }
                    Err(e) => {
                        z.wypisz(&tekst_bledu(&e), true);
                        if czy_nie_dziala(&e) && zatrzymany(&u) {
                            z.wypisz(&komunikat_zatrzymany(&u), true);
                        }
                        1
                    }
                },
                Akcja::Restart(nazwa) => match klient.restart(&nazwa) {
                    Ok(_) => {
                        z.wypisz(&format!("{nazwa}: restart zlecony."), false);
                        0
                    }
                    Err(e) => {
                        z.wypisz(&tekst_bledu(&e), true);
                        if czy_nie_dziala(&e) && zatrzymany(&u) {
                            z.wypisz(&komunikat_zatrzymany(&u), true);
                        }
                        1
                    }
                },
                _ => 0,
            }
        }
        Akcja::Stop => stop_z_polecenia(&u, z, przerwanie),
        Akcja::Wznow | Akcja::Serwis => {
            let wznow = akcja == Akcja::Wznow;
            if wznow {
                if let Err(e) = zdejmij_zatrzymanie(&u, przerwanie) {
                    z.wypisz(
                        &format!(
                            "Nie zdjąłem znacznika zatrzymania {}: {}",
                            plik_zatrzymania(&u).display(),
                            blad_py_string(&e)
                        ),
                        true,
                    );
                    return 1;
                }
            } else if zatrzymany(&u) {
                z.wypisz(&komunikat_zatrzymany(&u), false);
                return 0;
            }
            match zajety(&u, przerwanie) {
                Ok(true) => {
                    z.wypisz(&komunikat_juz_dziala(&u), true);
                    return 1;
                }
                Ok(false) => {}
                Err(e) => {
                    z.wypisz(&tekst_bledu(&e), true);
                    return 1;
                }
            }
            let env = match z.srodowisko(&u) {
                Ok(e) => e,
                Err(e) => {
                    z.wypisz(&tekst_bledu(&e), true);
                    return 1;
                }
            };
            let uslugi = match z.uslugi_jarva(&u, &env) {
                Ok(u) => u,
                Err(e) => {
                    z.wypisz(&tekst_bledu(&e), true);
                    return 1;
                }
            };
            match z.uruchom_serwis(&u, &env, uslugi) {
                Ok(kod) => kod,
                Err(e) => {
                    z.wypisz(&tekst_bledu(&e), true);
                    1
                }
            }
        }
    }
}

/// Zależności `zrestartuj_brame`.
pub trait RestartZaleznosci: Send + Sync {
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad>;
    fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad>;
    fn czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad>;
    fn polacz_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), Blad>;
    fn brama_gotowa(&self, dane: &Path) -> Result<bool, Blad>;
}

/// Restart bramy Jarva przez nadzorcę, gdy brama działa pod nim.
pub fn zrestartuj_brame_z(u: &Uklad, z: &dyn RestartZaleznosci) -> Result<String, Blad> {
    let (stan, _) = z.stan_serwisu(u)?;
    if let Some(stan) = stan {
        let brama = z.usluga_nadzorcy(&stan, "brama")?;
        let mapa = brama.as_object();
        let b_stan = mapa.and_then(|m| m.get("stan")).and_then(Value::as_str);
        let ma_pid = mapa.and_then(|m| m.get("pid")).is_some_and(prawdziwa);
        if (b_stan.is_none() || b_stan == Some("zatrzymana")) && !ma_pid {
            return Ok("nie_dziala".to_owned());
        }
        let wynik = (|| -> Result<(), Blad> {
            z.czekaj_na_tury(u)?;
            z.polacz_restart(u, "brama")
        })();
        return match wynik {
            Ok(()) => Ok("zrestartowana".to_owned()),
            Err(e) if czy_blad_nadzorcy(&e) => Ok(format!("blad: {}", tekst_bledu(&e))),
            Err(e) => Err(e),
        };
    }
    if z.brama_gotowa(&u.dane)? {
        Ok("bez_nadzorcy".to_owned())
    } else {
        Ok("nie_dziala".to_owned())
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs::File;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    fn uklad_t(t: &Katalog) -> Uklad {
        let mut env: HashMap<String, OsString> = HashMap::new();
        env.insert(
            "JARVO_ROOT".to_owned(),
            OsString::from(t.sciezka().to_string_lossy().into_owned()),
        );
        jarvo_fundament::sciezki::uklad(&env).unwrap()
    }

    fn napisz(p: &Path, tekst: &str) {
        if let Some(k) = p.parent() {
            fs::create_dir_all(k).unwrap();
        }
        fs::write(p, tekst).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn czas_lokalny_liczy_strefe_z_dnia_ktorego_dotyczy() {
        const NAZWA: &str = "nadzorca::testy::czas_lokalny_liczy_strefe_z_dnia_ktorego_dotyczy";
        if std::env::var_os("JARVO_PROBA_CZASU").is_some() {
            let format = "%Y-%m-%d %H:%M";
            // 12:00 UTC pierwszego lipca i pierwszego grudnia, a na końcu 22:30 UTC latem: w Polsce już następny dzień
            assert_eq!(czas_lokalny_w(1_782_907_200, format), "2026-07-01 14:00");
            assert_eq!(czas_lokalny_w(1_796_126_400, format), "2026-12-01 13:00");
            assert_eq!(czas_lokalny_w(1_782_945_000, format), "2026-07-02 00:30");
            assert_eq!(czas_lokalny_w(i64::MAX, format), "");
            assert_eq!(czas_lokalny().len(), "2026-07-01 14:00:00".len());
            return;
        }
        // strefa jest w zmiennej procesu, więc próba idzie w osobnym
        let wynik = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAZWA, "--nocapture"])
            .env("JARVO_PROBA_CZASU", "1")
            .env("TZ", "CET-1CEST,M3.5.0,M10.5.0/3")
            .output()
            .unwrap();
        assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
    }

    struct Atrapa {
        python: PathBuf,
        komputer: bool,
        wektory: bool,
        lokalny_stan: Value,
        lokalny_przygotuj: PrzygotowanieLamy,
        lokalny_gotowa: bool,
        lokalny_blad: Option<String>,
        obniz: Option<ZmianaLamy>,
        pod_nadzorca: bool,
        panel: Option<PanelJarva>,
        token: String,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Atrapa {
                python: PathBuf::from("/usr/bin/python3"),
                komputer: false,
                wektory: false,
                lokalny_stan: serde_json::json!({}),
                lokalny_przygotuj: PrzygotowanieLamy {
                    argv: vec!["llama-server".to_owned()],
                    katalog: "/tmp".to_owned(),
                    silnik: "llama".to_owned(),
                    env: Vec::new(),
                },
                lokalny_gotowa: false,
                lokalny_blad: None,
                obniz: None,
                pod_nadzorca: false,
                panel: None,
                token: String::new(),
            }
        }
    }

    impl Sasiedzi for Atrapa {
        fn argv_hermesa(&self, _checkout: &Path, argumenty: &[String]) -> Result<Vec<String>, Blad> {
            let mut w = vec![
                self.python.to_string_lossy().into_owned(),
                "-P".to_owned(),
                "-m".to_owned(),
                "hermes_cli.main".to_owned(),
            ];
            w.extend_from_slice(argumenty);
            Ok(w)
        }

        fn panel_jarva(&self, _u: &Uklad, _port: i64, _env: &[(String, String)]) -> Result<Option<PanelJarva>, Blad> {
            Ok(self.panel.clone())
        }

        fn token_panelu(&self) -> Result<String, Blad> {
            Ok(self.token.clone())
        }

        fn python_jarva(&self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.python.clone())
        }

        fn argumenty_korzenia(&self, u: &Uklad, _env: &[(String, String)]) -> Result<Vec<String>, Blad> {
            Ok(vec!["--korzen".to_owned(), u.root.to_string_lossy().into_owned()])
        }

        fn env_podprocesu(&self, _u: &Uklad, env: &[(String, String)]) -> Result<Vec<(String, String)>, Blad> {
            Ok(env
                .iter()
                .filter(|(k, _)| {
                    let k = k.to_uppercase();
                    k != "JARVO_TOKEN" && k != "JARVO_REF"
                })
                .cloned()
                .collect())
        }

        fn komputer_nakladka_bramki(&self, _u: &Uklad, _app: &Path) -> Result<(), Blad> {
            Ok(())
        }

        fn komputer_dziala(&self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(self.komputer)
        }

        fn komputer_do_startu(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<bool, Blad> {
            Ok(self.komputer)
        }

        fn wektory_zdrowie(&self, _app: &Path, _stan: &Path) -> Result<bool, Blad> {
            Ok(self.wektory)
        }

        fn lokalny_przygotuj_usluge(&self, _u: &Uklad) -> Result<PrzygotowanieLamy, Blad> {
            Ok(self.lokalny_przygotuj.clone())
        }

        fn lokalny_stan_uslugi(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.lokalny_stan.clone())
        }

        fn lokalny_migawka_logow(&self, _u: &Uklad, _log_plik: Option<&Path>) -> Result<Value, Blad> {
            Ok(serde_json::json!({}))
        }

        fn lokalny_usluga_gotowa(
            &self,
            _adres: &str,
            _logi_od: &Value,
            _sprawdz_odpowiedz: bool,
            _silnik: &str,
        ) -> Result<(bool, Option<String>), Blad> {
            Ok((self.lokalny_gotowa, self.lokalny_blad.clone()))
        }

        fn lokalny_obniz(&self, _u: &Uklad, _powod: &str) -> Result<Option<ZmianaLamy>, Blad> {
            Ok(self.obniz.clone())
        }

        fn lokalny_pod_nadzorca(&self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(self.pod_nadzorca)
        }

        fn wiedza_archiwizuj_briefy(&self, _u: &Uklad) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }

        fn wiedza_pora_kompilacji(&self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(false)
        }

        fn wiedza_polecenie_kompilacji(
            &self,
            _u: &Uklad,
            _env: &[(String, String)],
        ) -> Result<WynikPoleceniaKompilacji, Blad> {
            Ok((Vec::new(), Vec::new(), None))
        }

        fn wiedza_opis_kompilacji(&self, _u: &Uklad, kod: i32) -> Result<String, Blad> {
            Ok(format!("wynik kod {kod}"))
        }

        fn wiedza_rutyny_czekaja(&self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(false)
        }

        fn wiedza_wlacz_po_mozgu(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<Option<Value>, Blad> {
            Ok(None)
        }

        fn sprzatanie_sprzataj(&self, _dane: &Path) -> Result<Vec<(String, f64)>, Blad> {
            Ok(Vec::new())
        }

        fn instalator_stan_serwisu(&self, _u: &Uklad) -> Result<(Option<Value>, String), Blad> {
            Ok((None, "nie działa".to_owned()))
        }

        fn instalator_usluga_nadzorcy(&self, _stan: &Value, _nazwa: &str) -> Result<Value, Blad> {
            Ok(serde_json::json!({}))
        }

        fn instalator_czekaj_na_tury(&self, _u: &Uklad) -> Result<(), Blad> {
            Ok(())
        }

        fn znacznik_planowanego_stopu(
            &self,
            _python: &Path,
            _env: &[(String, String)],
            _pidy: &[i64],
        ) -> Result<(), Blad> {
            Ok(())
        }

        fn srodowisko_jarva(&self, _u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
            Ok(Vec::new())
        }

        fn uklad_z_otoczenia(&self) -> Result<Uklad, Blad> {
            Ok(Uklad::z_pol(std::array::from_fn(|_| PathBuf::new())))
        }
    }

    struct ProcesyBrak;

    impl Procesy for ProcesyBrak {
        fn uruchom(
            &self,
            _argv: &[String],
            _cwd: Option<&Path>,
            _env: &[(String, String)],
            _plik: Box<dyn Any + Send>,
            _naglowek: &str,
            _breakaway: &AtomicBool,
            _log: &dyn Fn(&str),
        ) -> Result<Box<dyn Proces>, BladProcesu> {
            Err(BladProcesu::BrakDostepu)
        }

        fn uruchom_kompilacje(
            &self,
            _argv: &[String],
            _env: &[(String, String)],
            _cwd: Option<&Path>,
        ) -> Result<Box<dyn Proces>, BladProcesu> {
            Err(BladProcesu::BrakDostepu)
        }
    }

    struct KanalBrak;

    impl KanalZaleznosci for KanalBrak {
        fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad> {
            Ok(vec![0u8; n])
        }

        fn nowy_sluchacz(&self, _adres: &str, _rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
            Err(blad_nadzorcy("brak kanału w teście"))
        }

        fn polacz_kanal(
            &self,
            _adres: &str,
            _rodzina: &str,
            _limit: f64,
            _przerwanie: &dyn Przerwanie,
        ) -> Result<Box<dyn Polaczenie>, BladPol> {
            Err(BladPol::Ose("brak kanału".to_owned()))
        }
    }

    fn nadzorca_test(u: &Uklad, uslugi: Vec<Usluga>, cfg: Konfiguracja) -> Result<Arc<Nadzorca>, Blad> {
        let mut stany = Vec::new();
        for usluga in uslugi {
            let dz = DziennikPlik::nowy(&u.logi.join(format!("{}.log", usluga.nazwa)), 1_000_000, 3);
            stany.push((usluga, Arc::new(dz) as Arc<dyn Dziennik>));
        }
        let dziennik: Arc<dyn Dziennik> = Arc::new(DziennikPlik::nowy(&u.logi.join("nadzorca.log"), 1_000_000, 3));
        let sasiedzi: Arc<dyn Sasiedzi> = Arc::new(Atrapa::nowa());
        let procesy: Arc<dyn Procesy> = Arc::new(ProcesyBrak);
        let kanal: Arc<dyn KanalZaleznosci> = Arc::new(KanalBrak);
        nadzorca_nowy(WejscieNadzorcy {
            u: u.clone(),
            stany,
            dziennik,
            env: Vec::new(),
            cfg,
            log_zewn: None,
            sasiedzi,
            procesy,
            kanal_zaleznosci: kanal,
            obsluz: Arc::new(|_| Ok(Value::Null)),
        })
    }

    #[test]
    fn sekrety_iso_kod_i_port() {
        assert_eq!(
            bez_sekretow("token 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw koniec"),
            "token … koniec"
        );
        assert_eq!(bez_sekretow("bez sekretu"), "bez sekretu");
        assert!(bez_sekretow(&"a".repeat(40)).contains('…'));
        assert_eq!(iso(None), None);
        assert_eq!(iso(Some(0.0)), Some("1970-01-01T00:00:00+00:00".to_owned()));
        assert_eq!(kod_tekst(75), "75");
        assert_eq!(kod_tekst(-9), "-9 (sygnał 9)");
        assert_eq!(kod_tekst(0x1_0000), "65536 (0x00010000)");
        assert_eq!(fmt_g(0.4), "0.4");
        assert_eq!(fmt_g(10.0), "10");
        assert_eq!(port_panelu(&[]).unwrap(), PORT_PANELU);
        assert_eq!(
            port_panelu(&[("JARVO_PANEL_PORT".to_owned(), "19123".to_owned())]).unwrap(),
            19123
        );
        let blad = port_panelu(&[("JARVO_PANEL_PORT".to_owned(), "abc".to_owned())]).unwrap_err();
        assert!(tekst_bledu(&blad).contains("JARVO_PANEL_PORT='abc'"));
        assert_eq!(opis_wlasciciela(None, None), "system nie podał, który");
        assert_eq!(opis_wlasciciela(Some(12), Some("python.exe")), "PID 12, python.exe");
    }

    #[test]
    fn skrot_adres_i_potok() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let s = skrot_sciezki(t.sciezka());
        assert_eq!(s.len(), 16);
        assert_eq!(s, skrot_sciezki(t.sciezka()));
        assert!(potok_bramy(&u.dane).starts_with("\\\\.\\pipe\\hermes-gateway-"));
        let mut u = u;
        u.stan = PathBuf::from("/tmp/stan");
        let (adres, rodzina) = adres_kanalu(&u);
        if WINDOWS {
            assert_eq!(rodzina, "AF_PIPE");
            assert!(adres.starts_with("\\\\.\\pipe\\jarvo-nadzorca-"));
        } else {
            assert_eq!(rodzina, "AF_UNIX");
            assert_eq!(adres, "/tmp/stan/nadzorca.sock");
            u.stan.push("x".repeat(MAKS_GNIAZDA));
            let (krotki, rodzina) = adres_kanalu(&u);
            assert_eq!(rodzina, "AF_UNIX");
            assert!(krotki.len() <= MAKS_GNIAZDA);
            assert!(krotki.ends_with(&format!("-{}/nadzorca.sock", skrot(&u.root))));
        }
    }

    #[test]
    fn znacznik_zatrzymania_i_stan_z_pliku() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        assert!(!zatrzymany(&u));
        assert!(!zdejmij_zatrzymanie(&u, &BezPrzerwania).unwrap());
        oznacz_zatrzymanie(&u, "jarvo down, token 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw").unwrap();
        assert!(zatrzymany(&u));
        let z: Value = jarvo_fundament::json::z_bajtow(&fs::read(plik_zatrzymania(&u)).unwrap()).unwrap();
        let powod = z["powod"].as_str().unwrap();
        assert!(powod.starts_with("jarvo down") && !powod.contains("AAHdq"));
        assert!(z["kiedy"].as_str().is_some());
        assert_eq!(z["pid"].as_u64(), Some(u64::from(std::process::id())));
        assert_eq!(stan_z_pliku(&u), Value::Object(Map::new()));
        assert!(zdejmij_zatrzymanie(&u, &BezPrzerwania).unwrap());
        assert!(!zatrzymany(&u));
        assert!(komunikat_zatrzymany(&u).contains("Serwis Jarva jest zatrzymany"));
        oznacz_zatrzymanie(&u, "jarvo down").unwrap();
        assert!(komunikat_zatrzymany(&u).contains("jarvo up"));
        assert!(komunikat_zatrzymany(&u).contains("--wznow"));
    }

    #[test]
    fn dziennik_rotacja_przy_zajetej_kopii_zostawia_plik() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("x.log");
        napisz(&p, &"a".repeat(150));
        fs::create_dir_all(p.with_file_name("x.log.1")).unwrap();
        let d = DziennikPlik::nowy(&p, 100, 1);
        assert!(d.rotuj(false).is_err());
        assert_eq!(fs::read(&p).unwrap(), vec![b'a'; 150]);
    }

    #[test]
    fn dziennik_rotacja_kopiuj_i_przytnij() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("x.log");
        let d = DziennikPlik::nowy(&p, 100, 2);
        let mut f = d.otworz().unwrap();
        let plik = f.downcast_mut::<File>().unwrap();
        plik.write_all(&[b'a'; 150]).unwrap();
        assert!(d.rotuj(false).unwrap());
        plik.write_all(&[b'b'; 10]).unwrap();
        assert_eq!(fs::read(&p).unwrap(), vec![b'b'; 10]);
        assert_eq!(fs::read(p.with_file_name("x.log.1")).unwrap(), vec![b'a'; 150]);
        assert!(!d.rotuj(false).unwrap());
        plik.write_all(&[b'c'; 95]).unwrap();
        assert!(d.rotuj(false).unwrap());
        assert!(d.rotuj(true).unwrap());
        plik.write_all(b"d").unwrap();
        drop(f);
        assert_eq!(fs::read(&p).unwrap(), b"d".to_vec());
        assert_eq!(
            fs::read(p.with_file_name("x.log.2")).unwrap(),
            [vec![b'b'; 10], vec![b'c'; 95]].concat()
        );
    }

    #[test]
    fn port_api_bramy_i_http_gotowa() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        assert_eq!(port_api_bramy(&dane), None);
        napisz(&dane.join(".env"), "API_SERVER_KEY=krotki\n");
        assert_eq!(port_api_bramy(&dane), None);
        napisz(
            &dane.join(".env"),
            "\u{feff}export API_SERVER_KEY='kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk'\n",
        );
        assert_eq!(port_api_bramy(&dane), Some(8642));
        napisz(
            &dane.join(".env"),
            "API_SERVER_KEY=kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk\nAPI_SERVER_PORT=19177\n",
        );
        assert_eq!(port_api_bramy(&dane), Some(19177));
        let port = uruchom_serwer_http("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        assert!(http_gotowa(&format!("http://127.0.0.1:{port}/api/status"), 2.0));
        let port = uruchom_serwer_http("HTTP/1.1 503 Service\r\nContent-Length: 0\r\n\r\n");
        assert!(!http_gotowa(&format!("http://127.0.0.1:{port}/api/status"), 2.0));
    }

    fn uruchom_serwer_http(odpowiedz: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut bufor = [0u8; 2048];
                let _ = s.read(&mut bufor);
                let _ = s.write_all(odpowiedz.as_bytes());
            }
        });
        port
    }

    fn uruchom_serwer_http_json(odpowiedz: Value) -> u16 {
        let cialo = serde_json::to_vec(&odpowiedz).unwrap();
        let naglowek = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            cialo.len()
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut bufor = [0u8; 2048];
                let _ = s.read(&mut bufor);
                let _ = s.write_all(naglowek.as_bytes());
                let _ = s.write_all(&cialo);
            }
        });
        port
    }

    #[test]
    fn panel_gotowy_tylko_dla_wlasnego_hermes_home() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        fs::create_dir_all(&dane).unwrap();
        let port = uruchom_serwer_http_json(serde_json::json!({
            "version": "0.21.5",
            "hermes_home": dane.to_string_lossy().into_owned(),
            "auth_required": false
        }));
        let adres = format!("http://127.0.0.1:{port}/api/status");
        assert!(panel_gotowy(&adres, &dane, 2.0));
        let port = uruchom_serwer_http_json(serde_json::json!({
            "version": "0.21.5",
            "hermes_home": t.sciezka().join("prywatny-hermes").to_string_lossy().into_owned(),
            "auth_required": false
        }));
        assert!(!panel_gotowy(
            &format!("http://127.0.0.1:{port}/api/status"),
            &dane,
            2.0
        ));
        let port = uruchom_serwer_http_json(serde_json::json!({
            "version": "0.21.5",
            "auth_required": true
        }));
        assert!(panel_gotowy(&format!("http://127.0.0.1:{port}/api/status"), &dane, 2.0));
    }

    #[cfg(unix)]
    #[test]
    fn zapytaj_brame_i_brama_gotowa() {
        use std::os::unix::net::UnixListener;
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        fs::create_dir_all(&dane).unwrap();
        assert!(zapytaj_brame(&dane, "identify", 1.0).is_none());
        let gniazdo = dane.join("gateway.sock");
        let listener = UnixListener::bind(&gniazdo).unwrap();
        let watek = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut s, _)) = listener.accept() {
                    let mut bufor = [0u8; 1024];
                    let _ = s.read(&mut bufor);
                    let odp =
                        serde_json::json!({"ok": true, "protocol": 1, "result": {"kind": "gateway", "pid": 4242}});
                    let _ = s.write_all(format!("{odp}\n").as_bytes());
                }
            }
        });
        assert_eq!(
            zapytaj_brame(&dane, "identify", 2.0),
            Some(serde_json::json!({"kind": "gateway", "pid": 4242}))
        );
        assert!(brama_gotowa(&dane));
        watek.join().unwrap();
        assert!(!brama_gotowa(&dane));
    }

    #[test]
    fn wlasciciel_portu_i_odcisk() {
        let port = {
            let s = TcpListener::bind("127.0.0.1:0").unwrap();
            s.local_addr().unwrap().port()
        };
        assert!(wlasciciel_portu(i64::from(port)).is_none());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let kto = wlasciciel_portu(i64::from(port)).unwrap();
        if LINUX || WINDOWS {
            assert_eq!(kto.0, Some(i64::from(std::process::id())));
            assert!(kto.1.is_some());
        }
        drop(listener);
        let odcisk = odcisk_procesu(Some(i64::from(std::process::id())));
        assert!(odcisk.is_some());
        assert_eq!(odcisk_procesu(Some(0)), None);
        assert_eq!(odcisk_procesu(None), None);
        assert!(nazwa_procesu(i64::from(std::process::id())).is_some() || !LINUX);
        assert!(dzieci(i64::from(std::process::id())).is_empty() || WINDOWS);
    }

    #[test]
    fn usluga_pomocnika_argv_env_i_limity() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let python = t.sciezka().join("python");
        napisz(&python, "");
        let mut atrapa = Atrapa::nowa();
        atrapa.python = python;
        let z: Arc<dyn Sasiedzi> = Arc::new(atrapa);
        let app = t.sciezka().join("app");
        let env = vec![
            ("JARVO_TOKEN".to_owned(), "x".to_owned()),
            ("JARVO_REF".to_owned(), "z-okna".to_owned()),
            ("JARVO_ROOT".to_owned(), u.root.to_string_lossy().into_owned()),
        ];
        assert!(usluga_pomocnika(&z, &u, &env, None).unwrap().is_none());
        assert!(usluga_pomocnika(&z, &u, &env, Some(&app)).unwrap().is_none());
        napisz(&app.join("jarvo").join("start.py"), "# atrapa\n");
        let usluga = usluga_pomocnika(&z, &u, &env, Some(&app)).unwrap().unwrap();
        assert_eq!(usluga.nazwa, POMOCNIK);
        assert_eq!(usluga.kolejnosc, 2);
        assert_eq!(usluga.limit_stopu, Some(LIMIT_STOPU_POMOCNIKA));
        let start = app.join("jarvo").join("start.py");
        assert_eq!(
            usluga.argv[1..5].to_vec(),
            vec![
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                start.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(
            usluga.argv[5..].to_vec(),
            vec![
                "--korzen".to_owned(),
                u.root.to_string_lossy().into_owned(),
                "update".to_owned(),
                "--pomocnik".to_owned()
            ]
        );
        assert_eq!(usluga.cwd.as_deref(), Some(u.stan.as_path()));
        let env_p = usluga.env.unwrap();
        assert!(!env_p.iter().any(|(k, _)| k == "JARVO_TOKEN" || k == "JARVO_REF"));
        assert!(env_p.iter().any(|(k, _)| k == "JARVO_ROOT"));
    }

    #[test]
    fn usluga_wektorow_komputer_i_llama() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let app = t.sciezka().join("app");
        let python = t.sciezka().join("python");
        napisz(&python, "");
        let venv = t.sciezka().join("venv");
        crate::onnx::atrapa_w_venvie(&venv);
        let model = u.jarvo_dane().join("models").join("e5-small");
        fs::create_dir_all(&model).unwrap();
        let spis = serde_json::json!({
            "venv-narzedzia": {"python": venv.join("bin").join("python")},
            "model-e5-small": {"katalog": model.to_string_lossy().into_owned()}
        });
        napisz(&u.stan.join("narzedzia.json"), &serde_json::to_string(&spis).unwrap());
        let mut atrapa = Atrapa::nowa();
        atrapa.python = python.clone();
        let z: Arc<dyn Sasiedzi> = Arc::new(atrapa);
        let env = vec![("JARVO_ROOT".to_owned(), u.root.to_string_lossy().into_owned())];
        let wek = usluga_wektorow(&z, &u, &env, Some(&app)).unwrap().unwrap();
        assert_eq!(wek.nazwa, WEKTORY);
        assert_eq!(wek.kolejnosc, 3);
        assert_eq!(wek.limit_stopu, Some(LIMIT_STOPU_WEKTOROW));
        assert_eq!(wek.argv[1..4], ["skrypt", "wektory", "serwuj"]);
        assert_eq!(wek.argv.last().map(String::as_str), Some("2"));
        assert!(!wek.gotowa.as_ref().unwrap()().unwrap());
        let wek2 = wektory_gotowe(z.as_ref(), &app, &u.jarvo_dane().join("state")).unwrap();
        assert!(!wek2);

        assert!(usluga_komputera(&z, &u, &env, Some(&app)).unwrap().is_none());
        napisz(
            &app.join("jarvo")
                .join(format!("jarvo-komputer{}", std::env::consts::EXE_SUFFIX)),
            "#\n",
        );
        let komp = usluga_komputera(&z, &u, &env, Some(&app)).unwrap().unwrap();
        assert_eq!(komp.nazwa, KOMPUTER);
        assert_eq!(komp.limit_stopu, Some(LIMIT_STOPU_KOMPUTERA));
        assert!(!komputer_gotowy(z.as_ref(), &u).unwrap());
        assert!(!komp.wlaczona.as_ref().unwrap()().unwrap());

        let mut atrapa2 = Atrapa::nowa();
        atrapa2.python = python;
        atrapa2.lokalny_stan = serde_json::json!({"adres": "http://127.0.0.1:8080/v1", "silnik": "llama"});
        atrapa2.lokalny_przygotuj = PrzygotowanieLamy {
            argv: vec!["llama-server".to_owned()],
            katalog: t.sciezka().to_string_lossy().into_owned(),
            silnik: "llama".to_owned(),
            env: Vec::new(),
        };
        atrapa2.lokalny_gotowa = false;
        let z2: Arc<dyn Sasiedzi> = Arc::new(atrapa2);
        let llama = usluga_llama(&z2, &u, &env).unwrap();
        assert_eq!(llama.nazwa, LLAMA);
        assert_eq!(llama.kolejnosc, 3);
        assert_eq!(llama.limit_stopu, Some(LIMIT_STOPU_LLAMA));
        let p = llama.przygotuj.as_ref().unwrap()().unwrap();
        assert_eq!(p.argv, vec!["llama-server".to_owned()]);
        assert_eq!(p.cwd, Some(t.sciezka().to_path_buf()));
        if LINUX_ALIAS {
            assert!(p.env.as_ref().unwrap().iter().any(|(k, _)| k == "LD_LIBRARY_PATH"));
        }
        assert!(!llama.gotowa.as_ref().unwrap()().unwrap());
        assert!(!llama.wlaczona.as_ref().unwrap()().unwrap());
    }

    const LINUX_ALIAS: bool = LINUX;

    #[test]
    fn uslugi_jarva_argv_srodowisko_i_limity() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let mut atrapa = Atrapa::nowa();
        let python = t.sciezka().join("python-hermes");
        napisz(&python, "");
        atrapa.python = python.clone();
        let z: Arc<dyn Sasiedzi> = Arc::new(atrapa);
        let blad = uslugi_jarva(&z, &u, &[]).unwrap_err();
        assert!(tekst_bledu(&blad).contains("current.json"));
        let checkout = u.program.join("hermes").join("f97608f");
        let py = crate::srodowisko::hermes_python(&checkout);
        napisz(
            &u.program.join("current.json"),
            &serde_json::json!({"hermes": checkout.to_string_lossy().into_owned()}).to_string(),
        );
        let blad = uslugi_jarva(&z, &u, &[]).unwrap_err();
        assert!(tekst_bledu(&blad).contains("Brak Pythona Hermesa"));
        napisz(&py, "");
        let env = vec![
            ("PATH".to_owned(), "/usr/bin".to_owned()),
            ("JARVO_PANEL_PORT".to_owned(), "19123".to_owned()),
        ];
        let uslugi = uslugi_jarva(&z, &u, &env).unwrap();
        assert_eq!(uslugi[0].nazwa, "brama");
        assert_eq!(uslugi[1].nazwa, "panel");
        assert_eq!(uslugi[0].kolejnosc, 0);
        assert_eq!(uslugi[1].kolejnosc, 1);
        assert_eq!(uslugi[0].limit_stopu, Some(LIMIT_STOPU_BRAMY));
        assert_eq!(uslugi[1].limit_stopu, Some(LIMIT_STOPU_PANELU));
        assert_eq!(uslugi[1].port, Some(19123));
        let env_b = usluga_env(&uslugi[0]);
        assert_eq!(mapa_get(&env_b, "HERMES_GATEWAY_DETACHED"), Some("1"));
        assert_eq!(mapa_get(&env_b, "HERMES_SUPERVISED_CHILD"), Some("1"));
        let env_p = usluga_env(&uslugi[1]);
        assert_eq!(mapa_get(&env_p, "HERMES_SUPERVISED_CHILD"), Some("1"));
        assert_eq!(mapa_get(&env_p, "HERMES_GATEWAY_DETACHED"), None);
        let m = uslugi[1].argv.iter().position(|x| x == "-m").unwrap();
        assert_eq!(
            uslugi[1].argv[m..].to_vec(),
            vec![
                "-m".to_owned(),
                "hermes_cli.main".to_owned(),
                "dashboard".to_owned(),
                "--host".to_owned(),
                "127.0.0.1".to_owned(),
                "--port".to_owned(),
                "19123".to_owned(),
                "--no-open".to_owned(),
                "--skip-build".to_owned()
            ]
        );
        let blad = uslugi_jarva(&z, &u, &[("JARVO_PANEL_PORT".to_owned(), "abc".to_owned())]).unwrap_err();
        assert!(tekst_bledu(&blad).contains("JARVO_PANEL_PORT"));
    }

    #[test]
    fn uslugi_jarva_z_panelem_rust_i_hermesem_za_nim() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let mut atrapa = Atrapa::nowa();
        let checkout = u.program.join("hermes").join("a6a70598");
        let py = crate::srodowisko::hermes_python(&checkout);
        napisz(&py, "");
        napisz(
            &u.program.join("current.json"),
            &serde_json::json!({"hermes": checkout.to_string_lossy().into_owned()}).to_string(),
        );
        let token = "a".repeat(64);
        atrapa.panel = Some(PanelJarva {
            argv: vec!["/opt/jarvo/bin/jarvo-panel".to_owned()],
            hermes_port: 9121,
        });
        atrapa.token = token.clone();
        let z: Arc<dyn Sasiedzi> = Arc::new(atrapa);
        let env = vec![
            ("PATH".to_owned(), "/usr/bin".to_owned()),
            ("JARVO_PANEL_PORT".to_owned(), "19123".to_owned()),
            ("HERMES_HOME".to_owned(), u.dane.to_string_lossy().into_owned()),
        ];
        let uslugi = uslugi_jarva(&z, &u, &env).unwrap();
        assert_eq!(uslugi[0].nazwa, "brama");
        assert_eq!(uslugi[1].nazwa, "hermes-panel");
        assert!(uslugi[1].ukryta);
        assert_eq!(uslugi[2].nazwa, "panel");
        assert!(!uslugi[2].ukryta);
        assert_eq!(uslugi[2].argv, vec!["/opt/jarvo/bin/jarvo-panel".to_owned()]);
        assert_eq!(uslugi[2].kolejnosc, 1);
        assert_eq!(uslugi[2].port, Some(19123));
        let env_h = usluga_env(&uslugi[1]);
        assert_eq!(mapa_get(&env_h, "HERMES_DASHBOARD_SESSION_TOKEN"), Some(token.as_str()));
        assert_eq!(mapa_get(&env_h, "JARVO_HQ_SILNIK"), Some("0"));
        assert_eq!(mapa_get(&env_h, "JARVO_HQ_SIEC"), Some("0"));
        let m = uslugi[1].argv.iter().position(|x| x == "-m").unwrap();
        assert_eq!(
            uslugi[1].argv[m..].to_vec(),
            vec![
                "-m".to_owned(),
                "hermes_cli.main".to_owned(),
                "dashboard".to_owned(),
                "--host".to_owned(),
                "127.0.0.1".to_owned(),
                "--port".to_owned(),
                "9121".to_owned(),
                "--no-open".to_owned(),
                "--skip-build".to_owned()
            ]
        );
        let env_p = usluga_env(&uslugi[2]);
        assert_eq!(mapa_get(&env_p, "HERMES_HOME"), Some(u.dane.to_string_lossy().as_ref()));
        assert_eq!(mapa_get(&env_p, "JARVO_PANEL_PORT"), Some("19123"));
        assert_eq!(mapa_get(&env_p, "JARVO_HERMES_PORT"), Some("9121"));
        assert_eq!(mapa_get(&env_p, "JARVO_PANEL_KEY"), Some(token.as_str()));
        assert_eq!(mapa_get(&env_p, "JARVO_PANEL_OBSERWATOR"), Some("1"));
        assert_eq!(mapa_get(&env_p, "JARVO_PANEL_BEZ_STDIN"), Some("1"));
        let py_s = py.to_string_lossy().into_owned();
        assert_eq!(mapa_get(&env_p, "JARVO_HERMES_PYTHON"), Some(py_s.as_str()));
        assert_eq!(mapa_get(&env_p, "HERMES_DASHBOARD_SESSION_TOKEN"), None);
    }

    fn usluga_env(u: &Usluga) -> Vec<(String, String)> {
        u.env.clone().unwrap_or_default()
    }

    #[test]
    fn nadzorca_walidacja_restart_i_obsluz() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let cfg = Konfiguracja {
            kanal: false,
            takt: 0.01,
            ..Konfiguracja::default()
        };
        let blad = nadzorca_test(
            &u,
            vec![Usluga::nowa("a", Vec::new()), Usluga::nowa("a", Vec::new())],
            cfg.clone(),
        )
        .unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let blad = nadzorca_test(&u, vec![Usluga::nowa("Zle", Vec::new())], cfg.clone()).unwrap_err();
        assert!(tekst_bledu(&blad).contains("zła nazwa usługi 'Zle'"));
        let n = nadzorca_test(&u, vec![Usluga::nowa("a", Vec::new())], cfg).unwrap();
        assert_eq!(n.nazwy(), &["a".to_owned()]);
        let blad = n.restart("nie-ma").unwrap_err();
        assert!(tekst_bledu(&blad).contains("Nie ma usługi 'nie-ma'"));
        let odp = n.obsluz(serde_json::json!({"polecenie": "status"})).unwrap();
        assert_eq!(odp["ok"], true);
        assert_eq!(odp["stan"], serde_json::json!({}));
        let odp = n
            .obsluz(serde_json::json!({"polecenie": "restart", "nazwa": "a"}))
            .unwrap();
        assert_eq!(odp["ok"], true);
        let odp = n
            .obsluz(serde_json::json!({"polecenie": "stop", "powod": "próba kanału"}))
            .unwrap();
        assert_eq!(odp["ok"], true);
        assert_eq!(odp["trwale"], true);
        assert!(zatrzymany(&u));
        let odp = n.obsluz(serde_json::json!({"polecenie": "nie-ma"})).unwrap();
        assert_eq!(odp["ok"], false);
        assert!(odp["blad"].as_str().unwrap().contains("Nieznane polecenie"));
    }

    #[test]
    fn nadzorca_uruchom_szanuje_znacznik_i_konczy_po_stopie() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        oznacz_zatrzymanie(&u, "jarvo down").unwrap();
        let cfg = Konfiguracja {
            kanal: false,
            szanuj_zatrzymanie: true,
            takt: 0.01,
            ..Konfiguracja::default()
        };
        let n = nadzorca_test(&u, Vec::new(), cfg.clone()).unwrap();
        let blad = n.uruchom(&BezPrzerwania).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::NadzorcaZatrzymany,
                ..
            }
        ));
        assert!(!u.stan.join("nadzorca.json").exists());
        zdejmij_zatrzymanie(&u, &BezPrzerwania).unwrap();
        let n = nadzorca_test(&u, Vec::new(), cfg).unwrap();
        n.zatrzymaj();
        n.uruchom(&BezPrzerwania).unwrap();
        let stan = stan_z_pliku(&u);
        assert_eq!(stan["nadzorca"]["stan"], "zatrzymany");
        assert_eq!(stan["dziala"], false);
    }

    #[test]
    fn klient_brak_klucza_i_kanal_milczy() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let blad = polacz_klient(u.clone(), 1.0).unwrap_err();
        assert!(tekst_bledu(&blad).contains("brak klucza kanału"));
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(u.stan.join("nadzorca.klucz"), b"k".repeat(32)).unwrap();
        let k = Klient::nowy(u, 1.0);
        assert_eq!(k.limit, 1.0);
        assert_eq!(k.rodzina, if WINDOWS { "AF_PIPE" } else { "AF_UNIX" });
    }

    struct FakePol {
        recv_n: Mutex<u32>,
        send_n: Mutex<u32>,
        klucz: Vec<u8>,
        odpowiedz: Value,
        zadanie: Arc<Mutex<Option<Value>>>,
    }

    impl Polaczenie for FakePol {
        fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
            let mut n = self.send_n.lock().unwrap();
            if *n == 3 {
                let tekst = String::from_utf8_lossy(dane);
                let v: Value = jarvo_fundament::json::loads(&tekst).map_err(|_| BladPol::Wartosc("json".into()))?;
                *self.zadanie.lock().unwrap() = Some(v);
            }
            *n += 1;
            Ok(())
        }

        fn recv_bytes(&self, _maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
            let mut n = self.recv_n.lock().unwrap();
            let wynik = match *n {
                0 => {
                    let mut w = b"#CHALLENGE#".to_vec();
                    w.extend_from_slice(b"{sha256}");
                    w.extend_from_slice(&[7u8; 40]);
                    w
                }
                2 => {
                    let mut m = b"{sha256}".to_vec();
                    m.extend_from_slice(&[0u8; 40]);
                    let mut w = b"{sha256}".to_vec();
                    w.extend_from_slice(&hmac_sha256(&self.klucz, &m));
                    w
                }
                3 => serde_json::to_vec(&self.odpowiedz).unwrap(),
                _ => b"#WELCOME#".to_vec(),
            };
            *n += 1;
            Ok(wynik)
        }

        fn poll(&self, _timeout: f64) -> Result<bool, BladPol> {
            Ok(true)
        }

        fn close(&self) -> Result<(), BladPol> {
            Ok(())
        }
    }

    struct FakeKanal {
        klucz: Vec<u8>,
        odpowiedz: Value,
        zadanie: Arc<Mutex<Option<Value>>>,
    }

    impl KanalZaleznosci for FakeKanal {
        fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad> {
            Ok(vec![0u8; n])
        }

        fn nowy_sluchacz(&self, _adres: &str, _rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
            Err(blad_nadzorcy("brak"))
        }

        fn polacz_kanal(
            &self,
            _adres: &str,
            _rodzina: &str,
            _limit: f64,
            _przerwanie: &dyn Przerwanie,
        ) -> Result<Box<dyn Polaczenie>, BladPol> {
            Ok(Box::new(FakePol {
                recv_n: Mutex::new(0),
                send_n: Mutex::new(0),
                klucz: self.klucz.clone(),
                odpowiedz: self.odpowiedz.clone(),
                zadanie: self.zadanie.clone(),
            }))
        }
    }

    #[test]
    fn klient_status_restart_stop_i_blad() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        fs::create_dir_all(&u.stan).unwrap();
        let klucz = b"k".repeat(32);
        fs::write(u.stan.join("nadzorca.klucz"), &klucz).unwrap();
        let zadanie = Arc::new(Mutex::new(None));
        let z = FakeKanal {
            klucz: klucz.clone(),
            odpowiedz: serde_json::json!({"ok": true, "stan": {"nadzorca": {"pid": 1}, "uslugi": {}}}),
            zadanie: zadanie.clone(),
        };
        let k = Klient::nowy(u, 5.0);
        let stan = k.status(&z, &BezPrzerwania).unwrap();
        assert_eq!(stan["nadzorca"]["pid"], 1);
        assert_eq!(zadanie.lock().unwrap().as_ref().unwrap()["polecenie"], "status");
        let z2 = FakeKanal {
            klucz,
            odpowiedz: serde_json::json!({"ok": false, "blad": "Nie ma usługi 'x'; są: a."}),
            zadanie,
        };
        let blad = k.restart("x", &z2, &BezPrzerwania).unwrap_err();
        assert!(tekst_bledu(&blad).contains("Nie ma usługi"));
    }

    struct KlientApiTest {
        status: Value,
        restart: Mutex<Vec<String>>,
        stop: Mutex<Vec<(f64, String)>>,
        trwale: bool,
    }

    impl KlientApi for KlientApiTest {
        fn status(&self) -> Result<Value, Blad> {
            Ok(self.status.clone())
        }

        fn restart(&self, nazwa: &str) -> Result<Value, Blad> {
            self.restart.lock().unwrap().push(nazwa.to_owned());
            Ok(serde_json::json!({"ok": true}))
        }

        fn stop(&self, czekaj: f64, powod: &str) -> Result<Value, Blad> {
            self.stop.lock().unwrap().push((czekaj, powod.to_owned()));
            Ok(serde_json::json!({"ok": true, "trwale": self.trwale}))
        }
    }

    struct GlowneTest {
        u: Uklad,
        polacz: Result<(), Blad>,
        wypisane: Mutex<Vec<(bool, String)>>,
        uruchomione: Mutex<u32>,
        klient: Mutex<Option<Box<dyn KlientApi>>>,
    }

    impl GlowneZaleznosci for GlowneTest {
        fn uklad(&self) -> Result<Uklad, Blad> {
            Ok(self.u.clone())
        }

        fn wypisz(&self, tekst: &str, blad: bool) {
            self.wypisane.lock().unwrap().push((blad, tekst.to_owned()));
        }

        fn polacz(&self, _u: &Uklad, _limit: f64) -> Result<Box<dyn KlientApi>, Blad> {
            match &self.polacz {
                Ok(()) => Ok(self.klient.lock().unwrap().take().unwrap()),
                Err(e) => {
                    let rodzaj = match e {
                        Blad::Komunikat { rodzaj, .. } => *rodzaj,
                        _ => Rodzaj::Nadzorca,
                    };
                    Err(Blad::komunikat(rodzaj, tekst_bledu(e)))
                }
            }
        }

        fn srodowisko(&self, _u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
            Ok(Vec::new())
        }

        fn uslugi_jarva(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<Vec<Usluga>, Blad> {
            Ok(Vec::new())
        }

        fn uruchom_serwis(&self, _u: &Uklad, _env: &[(String, String)], _uslugi: Vec<Usluga>) -> Result<i32, Blad> {
            *self.uruchomione.lock().unwrap() += 1;
            Ok(0)
        }
    }

    #[test]
    fn main_przy_znaczniku_status_bez_nadzorcy_i_stop() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        oznacz_zatrzymanie(&u, "jarvo down").unwrap();
        let glowne = GlowneTest {
            u: u.clone(),
            polacz: Err(blad_nie_dziala("Nadzorca Jarva nie działa")),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(None),
        };
        assert_eq!(main(&[], &glowne, &BezPrzerwania), 0);
        {
            let wypisane = glowne.wypisane.lock().unwrap();
            assert!(wypisane[0].1.contains("zatrzymany (jarvo down"));
            assert!(wypisane[0].1.contains("jarvo up"));
        }
        assert_eq!(main(&["--status".to_owned()], &glowne, &BezPrzerwania), 1);
        {
            let wypisane = glowne.wypisane.lock().unwrap();
            assert!(wypisane.iter().any(|(b, t)| *b && t.contains("jarvo up")));
        }
        assert_eq!(main(&["--wznow".to_owned()], &glowne, &BezPrzerwania), 0);
        assert!(!zatrzymany(&u));
        let glowne2 = GlowneTest {
            u: u.clone(),
            polacz: Err(blad_nie_dziala("Nadzorca Jarva nie działa")),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(None),
        };
        assert_eq!(main(&["--stop".to_owned()], &glowne2, &BezPrzerwania), 0);
        assert!(zatrzymany(&u));
        {
            let wypisane = glowne2.wypisane.lock().unwrap();
            assert!(wypisane.iter().any(|(_, t)| t.contains("nie działał")));
        }
    }

    #[test]
    fn main_status_i_restart_z_klientem() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let klient = KlientApiTest {
            status: serde_json::json!({"nadzorca": {"pid": 1}}),
            restart: Mutex::new(Vec::new()),
            stop: Mutex::new(Vec::new()),
            trwale: true,
        };
        let glowne = GlowneTest {
            u: u.clone(),
            polacz: Ok(()),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(Some(Box::new(klient))),
        };
        assert_eq!(main(&["--status".to_owned()], &glowne, &BezPrzerwania), 0);
        {
            let wypisane = glowne.wypisane.lock().unwrap();
            assert!(wypisane[0].1.contains("\"pid\": 1"));
        }
        let klient = KlientApiTest {
            status: serde_json::json!({}),
            restart: Mutex::new(Vec::new()),
            stop: Mutex::new(Vec::new()),
            trwale: true,
        };
        let glowne2 = GlowneTest {
            u,
            polacz: Ok(()),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(Some(Box::new(klient))),
        };
        assert_eq!(
            main(&["--restart".to_owned(), "a".to_owned()], &glowne2, &BezPrzerwania),
            0
        );
        {
            let wypisane = glowne2.wypisane.lock().unwrap();
            assert!(wypisane[0].1.contains("a: restart zlecony."));
        }
    }

    struct RestartTest {
        stan: Option<Value>,
        gotowa: bool,
        restart: Mutex<Vec<String>>,
    }

    impl RestartZaleznosci for RestartTest {
        fn stan_serwisu(&self, _u: &Uklad) -> Result<(Option<Value>, String), Blad> {
            Ok((self.stan.clone(), String::new()))
        }

        fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
            Ok(stan
                .get("uslugi")
                .and_then(|u| u.get(nazwa))
                .cloned()
                .unwrap_or(serde_json::json!({})))
        }

        fn czekaj_na_tury(&self, _u: &Uklad) -> Result<(), Blad> {
            Ok(())
        }

        fn polacz_restart(&self, _u: &Uklad, nazwa: &str) -> Result<(), Blad> {
            self.restart.lock().unwrap().push(nazwa.to_owned());
            Ok(())
        }

        fn brama_gotowa(&self, _dane: &Path) -> Result<bool, Blad> {
            Ok(self.gotowa)
        }
    }

    #[test]
    fn zrestartuj_brame_wyniki() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let mut r = RestartTest {
            stan: Some(serde_json::json!({"uslugi": {"brama": {"stan": "dziala", "pid": 7}}})),
            gotowa: true,
            restart: Mutex::new(Vec::new()),
        };
        assert_eq!(zrestartuj_brame_z(&u, &r).unwrap(), "zrestartowana");
        assert_eq!(*r.restart.lock().unwrap(), vec!["brama".to_owned()]);
        r.stan = Some(serde_json::json!({"uslugi": {"brama": {"stan": "zatrzymana"}}}));
        assert_eq!(zrestartuj_brame_z(&u, &r).unwrap(), "nie_dziala");
        r.stan = None;
        assert_eq!(zrestartuj_brame_z(&u, &r).unwrap(), "bez_nadzorcy");
        r.gotowa = false;
        assert_eq!(zrestartuj_brame_z(&u, &r).unwrap(), "nie_dziala");
    }

    #[test]
    fn parser_help_bledy_i_restart() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let glowne = GlowneTest {
            u,
            polacz: Err(blad_nie_dziala("brak")),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(None),
        };
        match parsuj_argumenty(&["--help".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { tekst, blad, kod } => {
                assert!(!blad);
                assert_eq!(kod, 0);
                assert!(tekst.starts_with("usage: jarvo serwis"));
                assert!(tekst.contains("--restart USLUGA"));
            }
            _ => panic!("oczekiwano pomocy"),
        }
        match parsuj_argumenty(&["-hx".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { blad, kod, .. } => {
                assert!(!blad);
                assert_eq!(kod, 0);
            }
            _ => panic!("oczekiwano pomocy"),
        }
        match parsuj_argumenty(&["-h=x".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { tekst, blad, kod } => {
                assert!(blad);
                assert_eq!(kod, 2);
                assert!(tekst.contains("argument -h/--help: ignored explicit argument 'x'"));
            }
            _ => panic!("oczekiwano błędu"),
        }
        match parsuj_argumenty(&["--status".to_owned(), "--stop".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { tekst, blad, kod } => {
                assert!(blad);
                assert_eq!(kod, 2);
                assert!(tekst.contains("argument --stop: not allowed with argument --status"));
            }
            _ => panic!("oczekiwano błędu"),
        }
        match parsuj_argumenty(&["--restart".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { tekst, blad, kod } => {
                assert!(blad);
                assert_eq!(kod, 2);
                assert!(tekst.contains("argument --restart: expected one argument"));
            }
            _ => panic!("oczekiwano błędu"),
        }
        match parsuj_argumenty(&["--s".to_owned()], &glowne) {
            WynikParsowania::Wyjscie { tekst, blad, kod } => {
                assert!(blad);
                assert_eq!(kod, 2);
                assert!(tekst.contains("ambiguous option: --s could match --status, --stop"));
            }
            _ => panic!("oczekiwano błędu"),
        }
        match parsuj_argumenty(&["--restart=-5".to_owned()], &glowne) {
            WynikParsowania::Akcja(Akcja::Restart(wartosc)) => assert_eq!(wartosc, "-5"),
            _ => panic!("oczekiwano restartu"),
        }
    }

    #[test]
    fn pomoc_zawija_wedlug_kolumn() {
        let t = Katalog::nowy();
        let glowne = GlowneTest {
            u: uklad_t(&t),
            polacz: Err(blad_nie_dziala("brak")),
            wypisane: Mutex::new(Vec::new()),
            uruchomione: Mutex::new(0),
            klient: Mutex::new(None),
        };
        let waska = pomoc_tekst(&glowne, 40);
        assert!(waska.starts_with(
            "usage: jarvo serwis [-h] [--status |\n                    --restart USLUGA |\n                    --stop | --wznow]\n\n"
        ));
        assert!(waska.contains("  --restart USLUGA\n                  uruchom usługę\n"));
        let szeroka = pomoc_tekst(&glowne, 100);
        assert!(szeroka.contains(
            "Nadzorca procesów Jarva: brama i panel Hermesa, włączony Komputer Jarva, restart po awarii, logi i\nstan dla `jarvo status`.\n"
        ));
        assert!(
            szeroka.contains(
                "  --restart USLUGA  uruchom usługę ponownie (brama, panel, komputer, aktualizacje, wektory)\n"
            )
        );
        assert_eq!(
            pomoc_tekst(&glowne, 80),
            concat!(
                "usage: jarvo serwis [-h] [--status | --restart USLUGA | --stop | --wznow]\n",
                "\n",
                "Nadzorca procesów Jarva: brama i panel Hermesa, włączony Komputer Jarva,\n",
                "restart po awarii, logi i stan dla `jarvo status`.\n",
                "\n",
                "options:\n",
                "  -h, --help        show this help message and exit\n",
                "  --status          stan działającego nadzorcy (JSON)\n",
                "  --restart USLUGA  uruchom usługę ponownie (brama, panel, komputer,\n",
                "                    aktualizacje, wektory)\n",
                "  --stop            zatrzymaj nadzorcę i usługi; autostart nie uruchomi ich,\n",
                "                    aż do `jarvo up`\n",
                "  --wznow           zdejmij znacznik zatrzymania (po `jarvo down`) i uruchom\n",
                "                    nadzorcę",
            )
        );
        assert_eq!(uzycie_tekst(&glowne, 40).lines().count(), 3);
        assert_eq!(
            uzycie_tekst(&glowne, 100),
            "usage: jarvo serwis [-h] [--status | --restart USLUGA | --stop | --wznow]"
        );
    }
}
