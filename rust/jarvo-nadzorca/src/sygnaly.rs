//! Obsługa sygnałów przerwania dla nadzorcy: SIGINT, SIGTERM i SIGHUP (na Windows zdarzenia konsoli).
//!
//! Handler tylko ustawia atomową flagę (bezpieczne w sygnale); `Przerwanie::sprawdz` zgłasza przerwanie, a pętla
//! nadzorcy reaguje na nie łagodnym zatrzymaniem usług.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use jarvo_rdzen::nadzorca::Przerwanie;

static PRZERWANIE: AtomicBool = AtomicBool::new(false);

/// Czy przyszedł sygnał przerwania od ostatniego `Sygnaly::nowy`.
pub(crate) fn przerwano() -> bool {
    PRZERWANIE.load(Ordering::SeqCst)
}

#[derive(Debug)]
pub(crate) struct Sygnaly {
    #[cfg(unix)]
    poprzednie: Vec<(i32, libc::sighandler_t)>,
}

#[cfg(unix)]
extern "C" fn obsluz(_sygnal: libc::c_int) {
    PRZERWANIE.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
mod win {
    use super::PRZERWANIE;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    pub(super) unsafe extern "system" fn obsluz(_typ: u32) -> BOOL {
        PRZERWANIE.store(true, Ordering::SeqCst);
        1
    }

    pub(super) fn zainstaluj() {
        // SAFETY: `obsluz` ma sygnaturę procedury obsługi zdarzeń konsoli i nie dotyka pamięci współdzielonej.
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

impl Sygnaly {
    pub(crate) fn nowy() -> Self {
        PRZERWANIE.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        {
            let mut poprzednie = Vec::new();
            for sygnal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                // SAFETY: handler `obsluz` tylko zapisuje flagę atomową, co jest bezpieczne w obsłudze sygnału.
                let stary = unsafe { libc::signal(sygnal, obsluz as *const () as libc::sighandler_t) };
                if stary != libc::SIG_ERR {
                    poprzednie.push((sygnal, stary));
                }
            }
            Sygnaly { poprzednie }
        }
        #[cfg(windows)]
        {
            win::zainstaluj();
            Sygnaly {}
        }
        #[cfg(not(any(unix, windows)))]
        {
            Sygnaly {}
        }
    }
}

impl Drop for Sygnaly {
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

impl Przerwanie for Sygnaly {
    fn sprawdz(&self) -> io::Result<()> {
        if przerwano() {
            Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
        } else {
            Ok(())
        }
    }
}
