//! Wykonanie `jarvo_logika_instalacji::cli::Zaplecze` natywnie: strumienie, procesy, SQLite, instalator, dodatki, panel sieci,
//! programy floty i kontrola zgód. Logika poleceń zostaje w skrzyniach logiki; tutaj nie ma Pythona dla Jarva.
//!
//! `Zaplecze.app` to katalog kodu Jarva (jak `instalator.APP` w oryginale): fallback dla `katalog_aplikacji` i punkt
//! wyjścia do `current.json` przy odczycie interpretera Hermesa dla doctora.

mod python;
mod yaml;
mod zgody_cli;

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{MACOS, Uklad, WINDOWS};
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_instalacja::SwiatNatywny;
use jarvo_logika_instalacji::cli::{
    ArgumentyCli, OtoczenieCli, Uruchomienie, WynikFunkcji, WynikParsowania, WynikPomocy,
};
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::{panel_siec, programy_floty};

/// Wykonanie zaplecza CLI dla jednej binarki `jarvo`.
#[derive(Debug, Clone)]
pub struct Zaplecze {
    /// Katalog kodu Jarva (`jarvo/start.py`, `vendor/`), jak `instalator.APP`.
    pub app: PathBuf,
}

/// Zamiana błędu instalatora na błąd rdzenia CLI z zachowaniem komunikatu.
pub(crate) fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) => Blad::komunikat(Rodzaj::System, t),
        BladI::Autostart(t) => Blad::komunikat(Rodzaj::Autostart, t),
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            let tekst = if tekst.is_empty() { typ } else { tekst };
            Blad::komunikat(rodzaj, tekst)
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

fn env_mapa(v: &Value) -> Result<HashMap<String, String>, Blad> {
    let Value::Object(mapa) = v else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(v)),
        ));
    };
    let mut wynik = HashMap::with_capacity(mapa.len());
    for (klucz, wartosc) in mapa {
        let tekst = if prawdziwa(wartosc) {
            tekst_pythona(wartosc)
        } else {
            String::new()
        };
        wynik.insert(klucz.clone(), tekst);
    }
    Ok(wynik)
}

fn env_pary(v: &Value) -> Result<Vec<(String, String)>, Blad> {
    let Value::Object(mapa) = v else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(v)),
        ));
    };
    let mut wynik = Vec::with_capacity(mapa.len());
    for (klucz, wartosc) in mapa {
        match wartosc {
            Value::String(s) => wynik.push((klucz.clone(), s.clone())),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("environment can only contain strings, not {}", typ_pythona(inne)),
                ));
            }
        }
    }
    Ok(wynik)
}

// ---------------------------------------------------------------- strumienie i log bez konsoli

#[derive(Debug)]
struct LogBezKonsoli {
    sciezka: PathBuf,
    argv: Vec<String>,
    plik: Option<File>,
    stdout_do_logu: bool,
    stderr_do_logu: bool,
}

static LOG_BEZ_KONSOLI: LazyLock<Mutex<Option<LogBezKonsoli>>> = LazyLock::new(|| Mutex::new(None));

fn log_komorka() -> &'static Mutex<Option<LogBezKonsoli>> {
    &LOG_BEZ_KONSOLI
}

fn lokalny_czas(format: &str) -> String {
    chrono::Local::now().format(format).to_string()
}

fn log_routing() -> (bool, bool, bool) {
    let komorka = log_komorka();
    let guard = match komorka.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    match guard.as_ref() {
        Some(log) => (true, log.stdout_do_logu, log.stderr_do_logu),
        None => (false, false, false),
    }
}

fn log_zapisz(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let komorka = log_komorka();
    let mut guard = match komorka.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let Some(log) = guard.as_mut() else {
        return;
    };
    if log.plik.is_none() {
        if let Some(rodzic) = log.sciezka.parent()
            && !rodzic.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(rodzic);
        }
        instalator::przytnij_log(&log.sciezka, instalator::MAKS_LOGU_STARTU);
        match OpenOptions::new().create(true).append(true).open(&log.sciezka) {
            Ok(mut plik) => {
                let naglowek = format!(
                    "=== {} jarvo {} (PID {}, bez konsoli)\n",
                    lokalny_czas("%Y-%m-%d %H:%M:%S"),
                    log.argv.join(" "),
                    std::process::id()
                );
                let _ = plik.write_all(naglowek.as_bytes());
                log.plik = Some(plik);
            }
            Err(_) => return,
        }
    }
    if let Some(plik) = log.plik.as_mut() {
        let _ = plik.write_all(tekst.as_bytes());
    }
}

fn log_flush() {
    let komorka = log_komorka();
    let mut guard = match komorka.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if let Some(log) = guard.as_mut()
        && let Some(plik) = log.plik.as_mut()
    {
        let _ = plik.flush();
    }
}

#[cfg(unix)]
fn deskryptor_brak(fd: libc::c_int) -> bool {
    // SAFETY: fcntl(F_GETFD) tylko sprawdza poprawność deskryptora, nie modyfikuje pamięci.
    unsafe { libc::fcntl(fd, libc::F_GETFD) == -1 }
}

#[cfg(unix)]
fn stdout_brak() -> bool {
    deskryptor_brak(1)
}

#[cfg(unix)]
fn stderr_brak() -> bool {
    deskryptor_brak(2)
}

#[cfg(windows)]
fn uchwyt_brak(id: u32) -> bool {
    // SAFETY: GetStdHandle zwraca uchwyt strumienia albo NULL/INVALID_HANDLE_VALUE.
    let uchwyt = unsafe { windows_sys::Win32::System::Console::GetStdHandle(id) };
    uchwyt.is_null() || uchwyt == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE
}

#[cfg(windows)]
fn stdout_brak() -> bool {
    uchwyt_brak(windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE)
}

#[cfg(windows)]
fn stderr_brak() -> bool {
    uchwyt_brak(windows_sys::Win32::System::Console::STD_ERROR_HANDLE)
}

#[cfg(not(any(unix, windows)))]
fn stdout_brak() -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
fn stderr_brak() -> bool {
    false
}

fn katalog_zapisywalny(katalog: &Path) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let n = LICZNIK.fetch_add(1, Ordering::Relaxed);
    let proba = katalog.join(format!(".jarvo-tmp-{}-{n}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&proba) {
        Ok(_) => {
            let _ = fs::remove_file(&proba);
            true
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
static STARY_SIGINT: Mutex<Option<libc::sighandler_t>> = Mutex::new(None);

#[cfg(windows)]
static STARY_SIGINT: Mutex<bool> = Mutex::new(false);

#[cfg(unix)]
fn execvpe_platform(argv: &[String], pary: &[(String, String)]) -> Result<(), Blad> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let argumenty: Vec<CString> = argv
        .iter()
        .map(|a| CString::new(a.as_bytes()).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte")))
        .collect::<Result<Vec<_>, _>>()?;
    let srodowisko: Vec<CString> = pary
        .iter()
        .map(|(k, v)| {
            CString::new(format!("{k}={v}")).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut argv_wsk: Vec<*const libc::c_char> = argumenty.iter().map(|s| s.as_ptr()).collect();
    argv_wsk.push(std::ptr::null());
    let mut env_wsk: Vec<*const libc::c_char> = srodowisko.iter().map(|s| s.as_ptr()).collect();
    env_wsk.push(std::ptr::null());
    let program = &argv[0];
    let sciezki: Vec<PathBuf> = if program.contains('/') {
        vec![PathBuf::from(program)]
    } else {
        let lista = pary
            .iter()
            .find(|(k, _)| k.as_str() == "PATH")
            .map(|(_, v)| v.as_str())
            .unwrap_or("/bin:/usr/bin");
        if lista.is_empty() {
            vec![PathBuf::from(".")]
        } else {
            lista
                .split(':')
                .map(|d| {
                    if d.is_empty() {
                        PathBuf::from(".")
                    } else {
                        PathBuf::from(d)
                    }
                })
                .collect()
        }
    };
    let mut ostatni = libc::ENOENT;
    for katalog in sciezki {
        let kandydat = if program.contains('/') {
            katalog
        } else {
            katalog.join(program)
        };
        let c = CString::new(kandydat.as_os_str().as_bytes())
            .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"))?;
        // SAFETY: wskaźniki argv i env wskazują na żywe CString zakończone NULL; przy sukcesie execve zastępuje proces.
        unsafe {
            libc::execve(c.as_ptr(), argv_wsk.as_ptr(), env_wsk.as_ptr());
        }
        let blad = io::Error::last_os_error();
        ostatni = blad.raw_os_error().unwrap_or(libc::ENOENT);
        if !matches!(ostatni, libc::ENOENT | libc::ENOTDIR | libc::EACCES | libc::ELOOP) {
            break;
        }
    }
    Err(Blad::systemu(io::Error::from_raw_os_error(ostatni), Path::new(program)))
}

#[cfg(windows)]
fn execvpe_platform(argv: &[String], pary: &[(String, String)]) -> Result<(), Blad> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.env_clear();
    cmd.envs(pary.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let status = cmd.status().map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
    std::process::exit(proces::kod(status))
}

#[cfg(not(any(unix, windows)))]
fn execvpe_platform(_argv: &[String], _pary: &[(String, String)]) -> Result<(), Blad> {
    Err(Blad::komunikat(
        Rodzaj::Nieosiagalne,
        "execvpe niedostępne na tej platformie",
    ))
}

fn wersja_sqlite() -> (String, (i64, i64, i64)) {
    let tekst = rusqlite::version().to_owned();
    let mut wynik = [0i64; 3];
    for (i, czesc) in tekst.split('.').take(3).enumerate() {
        wynik[i] = czesc.trim().parse().unwrap_or(0);
    }
    (tekst, (wynik[0], wynik[1], wynik[2]))
}

fn fts5_dziala() -> bool {
    let con = match rusqlite::Connection::open_in_memory() {
        Ok(c) => c,
        Err(_) => return false,
    };
    let wynik = (|| -> rusqlite::Result<bool> {
        con.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(x, tokenize='unicode61 remove_diacritics 2');\
             INSERT INTO t VALUES ('Gęś');",
        )?;
        let n: i64 = con.query_row("SELECT count(*) FROM t WHERE t MATCH 'ges'", [], |r| r.get(0))?;
        Ok(n == 1)
    })();
    if con.close().is_err() {
        return false;
    }
    wynik.unwrap_or(false)
}

fn sciezka_binarki() -> Result<PathBuf, Blad> {
    let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;
    #[cfg(windows)]
    {
        let tekst = exe.to_string_lossy().into_owned();
        if let Some(reszta) = tekst.strip_prefix("\\\\?\\")
            && reszta.as_bytes().get(1) == Some(&b':')
        {
            return Ok(PathBuf::from(reszta));
        }
    }
    Ok(exe)
}

fn sqlite_doctor_wynik() -> Result<Value, Blad> {
    let (wersja, (a, b, c)) = wersja_sqlite();
    let binarka = tekst_sciezki(&sciezka_binarki()?);
    let minimum = jarvo_logika_instalacji::cli::SQLITE_MIN
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(".");
    if !jarvo_logika_instalacji::cli::sqlite_ok(&[a, b, c]) {
        return Ok(jarvo_logika_instalacji::cli::wynik(
            "SQLite",
            "blad",
            &format!("{wersja} w {binarka}: ma błąd WAL-reset (potrzebne {minimum}+)"),
            &format!(
                "Binarka jarvo ma wbudowany SQLite {wersja} (rusqlite) bez poprawki WAL-reset: zaktualizuj Jarvo (jarvo update) do wydania z SQLite {minimum}+ albo zainstaluj nową binarkę."
            ),
        ));
    }
    if !fts5_dziala() {
        return Ok(jarvo_logika_instalacji::cli::wynik(
            "SQLite",
            "blad",
            &format!("{wersja} w {binarka}: brak FTS5 z remove_diacritics"),
            &format!(
                "Binarka jarvo ma wbudowany SQLite {wersja} (rusqlite) bez FTS5 z remove_diacritics: zaktualizuj Jarvo (jarvo update) do wydania z FTS5 albo zainstaluj nową binarkę."
            ),
        ));
    }
    Ok(jarvo_logika_instalacji::cli::wynik(
        "SQLite",
        "ok",
        &format!("{wersja} w {binarka} z FTS5 (remove_diacritics)"),
        "",
    ))
}

impl jarvo_logika_instalacji::cli::Zaplecze for Zaplecze {
    fn wypisz(&self, tekst: &str) -> Result<(), Blad> {
        let (aktywny, do_logu, _) = log_routing();
        if aktywny && do_logu {
            log_zapisz(&format!("{tekst}\n"));
            return Ok(());
        }
        let mut out = io::stdout().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.write_all(b"\n").map_err(Blad::bez_sciezki)
    }

    fn wypisz_flush(&self, tekst: &str) -> Result<(), Blad> {
        let (aktywny, do_logu, _) = log_routing();
        if aktywny && do_logu {
            log_zapisz(&format!("{tekst}\n"));
            log_flush();
            return Ok(());
        }
        let mut out = io::stdout().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.write_all(b"\n").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)
    }

    fn wypisz_blad(&self, tekst: &str) -> Result<(), Blad> {
        let (aktywny, _, do_logu) = log_routing();
        if aktywny && do_logu {
            log_zapisz(&format!("{tekst}\n"));
            return Ok(());
        }
        let mut err = io::stderr().lock();
        err.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        err.write_all(b"\n").map_err(Blad::bez_sciezki)
    }

    fn flush_wyjscia(&self) -> Result<(), Blad> {
        let (aktywny, stdout_do_logu, stderr_do_logu) = log_routing();
        if aktywny {
            log_flush();
        }
        if !(aktywny && stdout_do_logu) {
            let mut out = io::stdout();
            out.flush().map_err(Blad::bez_sciezki)?;
        }
        if !(aktywny && stderr_do_logu) {
            let mut err = io::stderr();
            err.flush().map_err(Blad::bez_sciezki)?;
        }
        Ok(())
    }

    fn bezpieczne_wyjscie(&self) -> Result<(), Blad> {
        // Rust wypisuje bajty UTF-8 bezpośrednio; nie ma strony kodowej do przełączenia na errors=replace.
        Ok(())
    }

    fn argv_procesu(&self) -> Result<Vec<String>, Blad> {
        Ok(std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect())
    }

    fn brak_konsoli(&self) -> Result<bool, Blad> {
        Ok(stdout_brak() || stderr_brak())
    }

    fn zaloz_log_bez_konsoli(&self, sciezka: &Path, argv: &[String]) -> Result<(), Blad> {
        let komorka = log_komorka();
        let mut guard = match komorka.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        *guard = Some(LogBezKonsoli {
            sciezka: sciezka.to_path_buf(),
            argv: argv.to_vec(),
            plik: None,
            stdout_do_logu: stdout_brak(),
            stderr_do_logu: stderr_brak(),
        });
        Ok(())
    }

    fn getcwd(&self) -> Result<String, Blad> {
        let p = std::env::current_dir().map_err(Blad::bez_sciezki)?;
        Ok(p.to_string_lossy().into_owned())
    }

    fn ustaw_os_env(&self, nazwa: &str, wartosc: &str) -> Result<(), Blad> {
        if nazwa.is_empty() || nazwa.contains('=') || nazwa.contains('\0') {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "illegal environment variable name"));
        }
        if wartosc.contains('\0') {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"));
        }
        // SAFETY: proces CLI jest jednowątkowy; odpowiednik `os.environ[nazwa] = wartosc` z oryginału.
        unsafe {
            std::env::set_var(nazwa, wartosc);
        }
        Ok(())
    }

    fn tempdir(&self) -> Result<PathBuf, Blad> {
        let mut kandydaci: Vec<PathBuf> = Vec::new();
        for nazwa in ["TMPDIR", "TEMP", "TMP"] {
            if let Some(wartosc) = std::env::var_os(nazwa)
                && !wartosc.is_empty()
            {
                kandydaci.push(PathBuf::from(wartosc));
            }
        }
        #[cfg(windows)]
        {
            for p in [r"c:\temp", r"c:\tmp", r"\temp", r"\tmp"] {
                kandydaci.push(PathBuf::from(p));
            }
            let system_root = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            kandydaci.push(system_root.join("Temp"));
            kandydaci.push(system_root.join("Tmp"));
        }
        #[cfg(not(windows))]
        {
            for p in ["/tmp", "/var/tmp", "/usr/tmp"] {
                kandydaci.push(PathBuf::from(p));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            kandydaci.push(cwd);
        }
        for katalog in &kandydaci {
            if katalog.is_dir() && katalog_zapisywalny(katalog) {
                return Ok(katalog.clone());
            }
        }
        let lista = kandydaci
            .iter()
            .map(|p| tekst_sciezki(p))
            .collect::<Vec<_>>()
            .join(", ");
        Err(Blad::komunikat(
            Rodzaj::BrakPliku,
            format!("No usable temporary directory found in [{lista}]"),
        ))
    }

    fn strftime(&self, format: &str) -> Result<String, Blad> {
        Ok(lokalny_czas(format))
    }

    fn log_startu(&self) -> Result<String, Blad> {
        Ok(instalator::LOG_STARTU.to_owned())
    }

    fn odswiez_path_ps(&self) -> Result<String, Blad> {
        Ok(instalator::ODSWIEZ_PATH_PS.to_owned())
    }

    fn sys_version_info(&self) -> Result<(i64, i64, i64), Blad> {
        Ok(python::sys_version_info(&self.app))
    }

    fn sys_executable(&self) -> Result<String, Blad> {
        Ok(python::sys_executable(&self.app))
    }

    fn sqlite_wersja(&self) -> Result<String, Blad> {
        Ok(wersja_sqlite().0)
    }

    fn sqlite_wersja_info(&self) -> Result<(i64, i64, i64), Blad> {
        Ok(wersja_sqlite().1)
    }

    fn fts5_ok(&self) -> Result<bool, Blad> {
        Ok(fts5_dziala())
    }

    fn python_doctor(&self, u: &Uklad) -> Result<Option<Value>, Blad> {
        Ok(Some(python::diagnostyka(u)))
    }

    fn sqlite_doctor(&self, _u: &Uklad) -> Result<Option<Value>, Blad> {
        Ok(Some(sqlite_doctor_wynik()?))
    }

    fn uruchom_argv(&self, argv: &[String]) -> Result<Uruchomienie, Blad> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        match instalator::uruchom_polecenie(argv, 20.0, &mut przerwanie) {
            Ok(wynik) => Ok(Uruchomienie::Stdout(wynik.stdout)),
            Err(e) if e.czy_oserror() => Ok(Uruchomienie::BladSubprocess(e.tekst())),
            Err(e) => Err(blad_z_blad_i(e)),
        }
    }

    fn parsuj(&self, argv: &[String]) -> Result<WynikParsowania, Blad> {
        jarvo_argumenty::parsuj(argv)
    }

    fn blad_argumentow(&self, tekst: &str) -> Result<i32, Blad> {
        jarvo_argumenty::blad_argumentow(tekst)
    }

    fn pomoc(&self, temat: Option<&str>) -> Result<WynikPomocy, Blad> {
        jarvo_argumenty::pomoc(temat)
    }

    fn uruchom_funkcje(
        &self,
        a: &dyn ArgumentyCli,
        u: &Uklad,
        reszta: &[String],
        ot: &dyn OtoczenieCli,
    ) -> Result<WynikFunkcji, Blad> {
        crate::wykonaj(self, a, u, reszta, ot)
    }

    fn ignoruj_sigint(&self) -> Result<(), Blad> {
        #[cfg(unix)]
        {
            // SAFETY: signal(SIGINT, SIG_IGN) ignoruje Ctrl+C w procesie i zwraca poprzedni handler.
            let stary = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
            if stary == libc::SIG_ERR {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            let mut guard = STARY_SIGINT
                .lock()
                .map_err(|_| Blad::komunikat(Rodzaj::Nieosiagalne, "zablokowany muteks sygnału"))?;
            *guard = Some(stary);
            Ok(())
        }
        #[cfg(windows)]
        {
            // SAFETY: SetConsoleCtrlHandler(NULL, TRUE) ignoruje Ctrl+C w konsoli tego procesu.
            let ok = unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1) };
            if ok == 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
            let mut guard = STARY_SIGINT
                .lock()
                .map_err(|_| Blad::komunikat(Rodzaj::Nieosiagalne, "zablokowany muteks sygnału"))?;
            *guard = true;
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(())
        }
    }

    fn przywroc_sigint(&self) -> Result<(), Blad> {
        #[cfg(unix)]
        {
            let stary = {
                let mut guard = STARY_SIGINT
                    .lock()
                    .map_err(|_| Blad::komunikat(Rodzaj::Nieosiagalne, "zablokowany muteks sygnału"))?;
                guard.take()
            };
            if let Some(stary) = stary {
                // SAFETY: przywracamy handler zapisany przez ignoruj_sigint.
                let wynik = unsafe { libc::signal(libc::SIGINT, stary) };
                if wynik == libc::SIG_ERR {
                    return Err(Blad::bez_sciezki(io::Error::last_os_error()));
                }
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            let byl = {
                let mut guard = STARY_SIGINT
                    .lock()
                    .map_err(|_| Blad::komunikat(Rodzaj::Nieosiagalne, "zablokowany muteks sygnału"))?;
                std::mem::replace(&mut *guard, false)
            };
            if byl {
                // SAFETY: przywracamy domyślną obsługę Ctrl+C (FALSE) po ignoruj_sigint.
                let ok = unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
                if ok == 0 {
                    return Err(Blad::bez_sciezki(io::Error::last_os_error()));
                }
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(())
        }
    }

    fn popen_wait(&self, argv: &[String], env: &Value) -> Result<i32, Blad> {
        if argv.is_empty() {
            return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
        }
        let pary = env_pary(env)?;
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        cmd.env_clear();
        cmd.envs(pary.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
        loop {
            match dziecko.try_wait() {
                Ok(Some(status)) => return Ok(proces::kod(status)),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(Blad::bez_sciezki(e)),
            }
        }
    }

    fn execvpe(&self, argv: &[String], env: &Value) -> Result<(), Blad> {
        if argv.is_empty() {
            return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
        }
        let pary = env_pary(env)?;
        execvpe_platform(argv, &pary)
    }

    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        let sw = SwiatNatywny::nowy(self.app.clone());
        instalator::katalog_aplikacji_z(u, &sw).map_err(blad_z_blad_i)
    }

    fn wersja_aplikacji(&self, app: &Path) -> Result<String, Blad> {
        instalator::wersja_aplikacji(app).map_err(blad_z_blad_i)
    }

    fn ustawienia(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        instalator::ustawienia(u).map_err(blad_z_blad_i)
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        let sw = SwiatNatywny::nowy(self.app.clone()).z_pythonem_biezacym(python::hermes_python_dla_app(&self.app));
        instalator::python_jarva(u, true, WINDOWS, &sw).map_err(blad_z_blad_i)
    }

    fn head_gita(&self, katalog: &Path) -> Result<Option<String>, Blad> {
        instalator::head_gita(katalog).map_err(blad_z_blad_i)
    }

    fn katalog_aliasow(&self, env: &Value) -> Result<Option<PathBuf>, Blad> {
        let mapa = env_mapa(env)?;
        instalator::katalog_aliasow(&mapa, WINDOWS).map_err(blad_z_blad_i)
    }

    fn czytaj_env(&self, plik: &Path) -> Result<Value, Blad> {
        let mapa = instalator::czytaj_env(plik).map_err(blad_z_blad_i)?;
        Ok(Value::Object(mapa))
    }

    fn klucz_api_dobry(&self, klucz: &Value) -> Result<bool, Blad> {
        let tekst = if prawdziwa(klucz) {
            tekst_pythona(klucz)
        } else {
            String::new()
        };
        Ok(instalator::klucz_api_dobry(&tekst))
    }

    fn port_api(&self, u: &Uklad, env: &Value) -> Result<i64, Blad> {
        let mapa = env_mapa(env)?;
        instalator::port_api(u, Some(&mapa)).map_err(blad_z_blad_i)
    }

    fn port_panelu(&self, env: &Value) -> Result<i64, Blad> {
        let mapa = env_mapa(env)?;
        Ok(instalator::port_panelu_env(Some(&mapa)))
    }

    fn adres_panelu(&self, env: &Value) -> Result<String, Blad> {
        let mapa = env_mapa(env)?;
        Ok(instalator::adres_panelu_env(Some(&mapa)))
    }

    fn port_zajety(&self, port: i64) -> Result<bool, Blad> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        instalator::port_zajety(port, 0.3, &mut przerwanie).map_err(blad_z_blad_i)
    }

    fn sprawdz_miejsce(&self, u: &Uklad) -> Result<Value, Blad> {
        let sw = SwiatNatywny::nowy(self.app.clone());
        let mut przerwanie = || Ok::<(), io::Error>(());
        instalator::sprawdz_miejsce(u, &sw, &mut przerwanie).map_err(blad_z_blad_i)
    }

    fn zatrzymanie(&self, u: &Uklad) -> Result<Option<Value>, Blad> {
        Ok(instalator::zatrzymanie(u))
    }

    fn rada_autostartu(&self, start: bool) -> Result<String, Blad> {
        Ok(instalator::rada_autostartu(start, WINDOWS, MACOS))
    }

    fn dodatki_stan(&self, u: &Uklad) -> Result<Value, Blad> {
        jarvo_dodatki::stan(u)
    }

    fn dodatki_opis(&self, profil: &Value) -> Result<String, Blad> {
        jarvo_logika_instalacji::dodatki::opis(profil)
    }

    fn dodatki_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad> {
        jarvo_dodatki::sprawdzenie(u)
    }

    fn panel_siec_opis_do_statusu(&self, r: Option<&Value>) -> Result<Option<String>, Blad> {
        Ok(panel_siec::opis_do_statusu(r))
    }

    fn bin_floty_sprawdz(&self, u: &Uklad) -> Result<Value, Blad> {
        let lista = programy_floty::sprawdz(u)?;
        let mut mapa = Map::new();
        for (nazwa, jest) in lista {
            mapa.insert(nazwa, Value::Bool(jest));
        }
        Ok(Value::Object(mapa))
    }

    fn bin_floty_na_zywo(&self) -> Result<Vec<String>, Blad> {
        Ok(programy_floty::NA_ZYWO.iter().map(|n| (*n).to_owned()).collect())
    }

    fn zgody_cli_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad> {
        zgody_cli::sprawdzenie(u)
    }

    fn zgody_cli_sprawdzenie_ladowania(&self, u: &Uklad) -> Result<Value, Blad> {
        Ok(zgody_cli::sprawdzenie_ladowania(u))
    }
}
