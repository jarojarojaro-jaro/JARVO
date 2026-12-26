//! Sygnały przerwania programu, który przed końcem musi po sobie posprzątać: SIGINT, SIGTERM i SIGHUP (na Windows
//! zdarzenia konsoli). Dopóki żyje `Handlery`, sygnał nie kończy programu, tylko `sprawdz` oddaje błąd.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

static PRZERWANO: AtomicBool = AtomicBool::new(false);

/// `io::ErrorKind::Interrupted`, gdy przyszedł sygnał przerwania od ostatniego `Handlery::zainstaluj`.
pub fn sprawdz() -> io::Result<()> {
    if PRZERWANO.load(Ordering::SeqCst) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
    } else {
        Ok(())
    }
}

/// Przerwał nas SIGTERM, czyli program nad nami albo system, a nie Ctrl+C.
#[cfg(unix)]
static SIGTERM: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
pub(crate) fn po_sigterm() -> bool {
    SIGTERM.load(Ordering::SeqCst)
}

#[cfg(unix)]
extern "C" fn obsluz(sygnal: libc::c_int) {
    SIGTERM.fetch_or(sygnal == libc::SIGTERM, Ordering::SeqCst);
    PRZERWANO.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
mod win {
    use super::PRZERWANO;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::core::BOOL;

    pub(super) unsafe extern "system" fn obsluz(_typ: u32) -> BOOL {
        PRZERWANO.store(true, Ordering::SeqCst);
        1
    }

    pub(super) fn zainstaluj() {
        // SAFETY: `obsluz` ma sygnaturę procedury obsługi zdarzeń konsoli i tylko zapisuje flagę atomową.
        unsafe {
            SetConsoleCtrlHandler(Some(obsluz), 1);
        }
    }

    pub(super) fn przywroc() {
        // SAFETY: usuwamy tę samą procedurę, którą dodaliśmy w `zainstaluj`.
        unsafe {
            SetConsoleCtrlHandler(Some(obsluz), 0);
        }
    }
}

/// Obsługa sygnałów; `Drop` przywraca poprzednią.
#[derive(Debug)]
pub struct Handlery {
    #[cfg(unix)]
    poprzednie: Vec<(libc::c_int, libc::sighandler_t)>,
}

impl Handlery {
    pub fn zainstaluj() -> Self {
        PRZERWANO.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        {
            SIGTERM.store(false, Ordering::SeqCst);
            let mut poprzednie = Vec::new();
            for sygnal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                // SAFETY: `sigaction` bez nowej obsługi tylko wypełnia `obecna`.
                let ignorowany = unsafe {
                    let mut obecna: libc::sigaction = std::mem::zeroed();
                    libc::sigaction(sygnal, std::ptr::null(), &mut obecna) == 0 && obecna.sa_sigaction == libc::SIG_IGN
                };
                if ignorowany {
                    // `nohup` i polecenie w tle powłoki: sygnał dalej nic nie przerywa
                    continue;
                }
                // SAFETY: handler `obsluz` tylko zapisuje flagę atomową, co jest bezpieczne w obsłudze sygnału.
                let stary = unsafe { libc::signal(sygnal, obsluz as *const () as libc::sighandler_t) };
                if stary != libc::SIG_ERR {
                    poprzednie.push((sygnal, stary));
                }
            }
            Handlery { poprzednie }
        }
        #[cfg(windows)]
        {
            win::zainstaluj();
            Handlery {}
        }
        #[cfg(not(any(unix, windows)))]
        {
            Handlery {}
        }
    }
}

impl Drop for Handlery {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            for (sygnal, stary) in self.poprzednie.drain(..) {
                // SAFETY: przywracamy poprzedni handler zapisany przez `libc::signal` dla tego sygnału.
                unsafe {
                    libc::signal(sygnal, stary);
                }
            }
        }
        #[cfg(windows)]
        {
            win::przywroc();
        }
    }
}

#[cfg(all(test, unix))]
mod testy {
    use super::*;
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// Program, który ma po sobie posprzątać (hasło w pliku, dziennik wgrania): sygnał nie kończy go w połowie,
    /// tylko `sprawdz` oddaje błąd, a sprzątanie biegnie do końca.
    #[test]
    fn sygnal_przerywa_prace_a_sprzatanie_dobiega_konca() {
        const NAZWA: &str = "sygnaly::testy::sygnal_przerywa_prace_a_sprzatanie_dobiega_konca";
        if let Some(plik) = std::env::var_os("JARVO_PROBA_SYGNALU") {
            let ignorowany = std::env::var_os("JARVO_PROBA_NOHUP").is_some();
            for sygnal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                // SAFETY: obsługa odziedziczona jak pod `nohup` albo domyślna (testy w tle powłoki dziedziczą ignorowanie).
                unsafe { libc::signal(sygnal, if ignorowany { libc::SIG_IGN } else { libc::SIG_DFL }) };
            }
            let _handlery = Handlery::zainstaluj();
            if ignorowany {
                std::fs::write(&plik, "praca").unwrap();
                std::thread::sleep(Duration::from_millis(600));
                assert!(sprawdz().is_ok(), "sygnał ignorowany pod nohup przerwał pracę");
                std::fs::write(&plik, "skończone").unwrap();
                return;
            }
            std::fs::write(&plik, "praca").unwrap();
            let koniec = Instant::now() + Duration::from_secs(20);
            while sprawdz().is_ok() && Instant::now() < koniec {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::fs::write(&plik, "posprzątane").unwrap();
            return;
        }
        for sygnal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            let katalog = crate::testowe::Katalog::nowy();
            let plik = katalog.sciezka().join("stan");
            let mut dziecko = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAZWA, "--nocapture"])
                .env("JARVO_PROBA_SYGNALU", &plik)
                .spawn()
                .unwrap();
            let koniec = Instant::now() + Duration::from_secs(10);
            while std::fs::read_to_string(&plik).unwrap_or_default() != "praca" {
                assert!(Instant::now() < koniec, "proces próby nie ruszył");
                std::thread::sleep(Duration::from_millis(20));
            }
            // SAFETY: sygnał do własnego procesu potomnego.
            unsafe { libc::kill(dziecko.id() as libc::pid_t, sygnal) };
            assert!(
                dziecko.wait().unwrap().success(),
                "sygnał {sygnal} zabił program przed sprzątaniem"
            );
            assert_eq!(
                std::fs::read_to_string(&plik).unwrap(),
                "posprzątane",
                "sygnał {sygnal}"
            );
        }
        // pod `nohup` zerwany terminal nie przerywa wgrania w połowie
        let katalog = crate::testowe::Katalog::nowy();
        let plik = katalog.sciezka().join("stan");
        let mut dziecko = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAZWA, "--nocapture"])
            .env("JARVO_PROBA_SYGNALU", &plik)
            .env("JARVO_PROBA_NOHUP", "1")
            .spawn()
            .unwrap();
        let koniec = Instant::now() + Duration::from_secs(10);
        while std::fs::read_to_string(&plik).unwrap_or_default() != "praca" {
            assert!(Instant::now() < koniec, "proces próby nie ruszył");
            std::thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: sygnał do własnego procesu potomnego.
        unsafe { libc::kill(dziecko.id() as libc::pid_t, libc::SIGHUP) };
        assert!(dziecko.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(&plik).unwrap(), "skończone");
    }
}
