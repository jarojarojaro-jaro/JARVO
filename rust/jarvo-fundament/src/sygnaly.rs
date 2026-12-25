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
