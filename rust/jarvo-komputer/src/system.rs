//! Adaptery systemowe polecenia `jarvo komputer`: środowisko procesu, katalog kodu, Python Jarva, zegar, procesy
//! w tle, wejście terminala, kanał usługi Komputera i kanał nadzorcy (`jarvo-kanal`).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::system;
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::nadzorca::{self, BezPrzerwania};
use jarvo_logika_instalacji::srodowisko;
use jarvo_logika_komputera::komputer::Zaleznosci as Cechy;

use crate::kanal;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Zaleznosci;

fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(blad) => blad,
        BladI::Instalator(tekst)
        | BladI::BrakMiejsca(tekst)
        | BladI::DyskBezOchrony(tekst)
        | BladI::Autostart(tekst) => Blad::komunikat(Rodzaj::System, tekst),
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
            Blad::komunikat(rodzaj, if tekst.is_empty() { typ } else { tekst })
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

fn katalog_z_kodem(katalog: &Path) -> bool {
    katalog.join("jarvo").join("start.py").is_file()
        || katalog.join("vendor").join("natywne.lock.json").is_file()
        || jarvo_logika_instalacji::wywolania::komputer_bramka_dostepna(katalog)
}

fn katalog_kodu() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(argv0.as_os_str(), None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(p.as_os_str()).ok())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();
    if let Some(katalog) = program.ancestors().skip(1).find(|katalog| katalog_z_kodem(katalog)) {
        return katalog.to_path_buf();
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(katalog) = cwd.ancestors().find(|katalog| katalog_z_kodem(katalog))
    {
        return katalog.to_path_buf();
    }
    program.parent().map(Path::to_path_buf).unwrap_or_default()
}

#[cfg(unix)]
fn getpass_tty(napis: &str) -> String {
    use std::fs;
    use std::os::unix::io::AsRawFd;

    let tty = fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok();
    let fd = match &tty {
        Some(plik) => plik.as_raw_fd(),
        None => io::stdin().as_raw_fd(),
    };
    // SAFETY: tcgetattr wypełnia strukturę termios dla otwartego deskryptora.
    let mut stary: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę termios i poprawny deskryptor.
    let ma_termios = unsafe { libc::tcgetattr(fd, &mut stary) } == 0;
    if ma_termios {
        let mut nowy = stary;
        nowy.c_lflag &= !libc::ECHO;
        // SAFETY: nowy termios opisuje ten sam terminal, deskryptor jest otwarty.
        unsafe {
            libc::tcsetattr(fd, libc::TCSAFLUSH, &nowy);
        }
    }
    if let Some(plik) = &tty {
        let mut plik = plik;
        let _ = plik.write_all(napis.as_bytes());
        let _ = plik.flush();
    } else {
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(napis.as_bytes());
        let _ = blad.flush();
    }
    let mut linia = String::new();
    if let Some(plik) = &tty {
        let mut czytnik = io::BufReader::new(plik);
        let _ = czytnik.read_line(&mut linia);
        let mut plik = plik;
        let _ = plik.write_all(b"\n");
        let _ = plik.flush();
    } else {
        let _ = io::stdin().lock().read_line(&mut linia);
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(b"\n");
        let _ = blad.flush();
    }
    if ma_termios {
        // SAFETY: przywracamy zapisany termios tego samego deskryptora.
        unsafe {
            libc::tcsetattr(fd, libc::TCSAFLUSH, &stary);
        }
    }
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

#[cfg(windows)]
mod konsola {
    use std::ffi::c_void;

    pub const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    pub const ENABLE_ECHO_INPUT: u32 = 0x0004;

    // SAFETY: deklaracje funkcji konsoli z poprawnymi sygnaturami typów C.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetStdHandle(kind: u32) -> *mut c_void;
        pub fn GetConsoleMode(handle: *mut c_void, mode: *mut u32) -> i32;
        pub fn SetConsoleMode(handle: *mut c_void, mode: u32) -> i32;
    }
}

#[cfg(windows)]
fn getpass_tty(napis: &str) -> String {
    let mut blad = io::stderr().lock();
    let _ = blad.write_all(napis.as_bytes());
    let _ = blad.flush();
    drop(blad);
    // SAFETY: uchwyt standardowego wejścia konsoli.
    let uchwyt = unsafe { konsola::GetStdHandle(konsola::STD_INPUT_HANDLE) };
    let mut tryb = 0u32;
    // SAFETY: odczyt trybu dla uchwytu konsoli.
    let ma_tryb = !uchwyt.is_null() && unsafe { konsola::GetConsoleMode(uchwyt, &mut tryb) } != 0;
    if ma_tryb {
        // SAFETY: wyłączenie echa na tym samym uchwycie konsoli.
        unsafe {
            konsola::SetConsoleMode(uchwyt, tryb & !konsola::ENABLE_ECHO_INPUT);
        }
    }
    let mut linia = String::new();
    let _ = io::stdin().lock().read_line(&mut linia);
    if ma_tryb {
        // SAFETY: przywrócenie zapisanego trybu konsoli.
        unsafe {
            konsola::SetConsoleMode(uchwyt, tryb);
        }
    }
    let mut blad = io::stderr().lock();
    let _ = blad.write_all(b"\n");
    let _ = blad.flush();
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

#[cfg(not(any(unix, windows)))]
fn getpass_tty(_napis: &str) -> String {
    let mut linia = String::new();
    let _ = io::stdin().lock().read_line(&mut linia);
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

impl Cechy for Zaleznosci {
    fn env(&self) -> HashMap<String, String> {
        std::env::vars_os()
            .map(|(klucz, wartosc)| {
                (
                    klucz.to_string_lossy().into_owned(),
                    wartosc.to_string_lossy().into_owned(),
                )
            })
            .collect()
    }

    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        let biez = srodowisko::biezace(u);
        if let Some(Value::String(app)) = biez.get("app")
            && !app.is_empty()
        {
            let p = system::pathlib(OsStr::new(app.as_str()));
            if p.join("jarvo").join("start.py").is_file() {
                return Ok(p);
            }
        }
        Ok(katalog_kodu())
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        jarvo_logika_instalacji::wywolania::python_instalacji(u)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakPliku, "brak Pythona instalacji (python313 albo Hermes)"))
    }

    fn zegar(&self) -> f64 {
        nadzorca::teraz_mono()
    }

    fn czekaj(&self, sekundy: f64) -> Result<(), Blad> {
        if sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    }

    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, Blad> {
        instalator::uruchom_w_tle_core(argv, env, log, sciezki::WINDOWS).map_err(blad_z_blad_i)
    }

    fn zyje(&self, pid: Option<i64>) -> bool {
        let Some(pid) = pid.filter(|p| *p != 0) else {
            return false;
        };
        #[cfg(unix)]
        {
            // SAFETY: kill z sygnałem 0 sprawdza istnienie procesu i nie wysyła sygnału.
            let wynik = unsafe { libc::kill(pid as libc::pid_t, 0) };
            if wynik == 0 {
                return true;
            }
            io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
        #[cfg(windows)]
        {
            nadzorca::odcisk_procesu(Some(pid)).is_some()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = pid;
            false
        }
    }

    fn wypisz(&self, tekst: &str) {
        let mut wyjscie = io::stdout().lock();
        let _ = wyjscie.write_all(tekst.as_bytes());
        let _ = wyjscie.write_all(b"\n");
        let _ = wyjscie.flush();
    }

    fn wypisz_blad(&self, tekst: &str) {
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(tekst.as_bytes());
        let _ = blad.write_all(b"\n");
        let _ = blad.flush();
    }

    fn czy_tty(&self) -> bool {
        io::stdin().is_terminal()
    }

    fn czytaj_linie(&self) -> String {
        let mut linia = String::new();
        let _ = io::stdin().lock().read_line(&mut linia);
        linia
    }

    fn getpass(&self, napis: &str) -> String {
        if !self.czy_tty() {
            return system::py_strip(&self.czytaj_linie()).to_owned();
        }
        getpass_tty(napis)
    }

    fn input(&self, napis: &str) -> String {
        let mut wyjscie = io::stdout().lock();
        let _ = wyjscie.write_all(napis.as_bytes());
        let _ = wyjscie.flush();
        drop(wyjscie);
        let linia = self.czytaj_linie();
        linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
    }

    fn kanal_pid_uslugi(&self, u: &Uklad) -> Option<i64> {
        kanal::pid_uslugi(&u.root)
    }

    fn kanal_zapytaj(&self, u: &Uklad, polecenie: &Value, czas: f64) -> Result<Value, String> {
        kanal::zapytaj(&u.root, polecenie, czas)
    }

    fn nadzorca_usluga(&self, u: &Uklad) -> Option<Value> {
        let klient = nadzorca::polacz_klient(u.clone(), 5.0).ok()?;
        let z = jarvo_kanal::Zaleznosci::nowy();
        let stan = klient.status(&z, &BezPrzerwania).ok()?;
        let us = stan.get("uslugi")?.get("komputer")?;
        us.is_object().then(|| us.clone())
    }

    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), String> {
        let klient = nadzorca::polacz_klient(u.clone(), 5.0).map_err(|blad| nadzorca::blad_py_string(&blad))?;
        let z = jarvo_kanal::Zaleznosci::nowy();
        klient
            .restart(nazwa, &z, &BezPrzerwania)
            .map(|_| ())
            .map_err(|blad| nadzorca::blad_py_string(&blad))
    }
}
