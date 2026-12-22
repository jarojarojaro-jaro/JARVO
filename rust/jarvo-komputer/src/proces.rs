//! Proces usługi Komputera Jarva: wiersz dziennika, token właściciela, czas UTC, sygnały zakończenia i
//! przeglądarka CDP (`komputer/cdp.py` jest cienkim re-eksportem `jarvo_rdzen::komputer_cdp`).
//!
//! `Przegladarka` trzyma to, co w Pythonie konstruktor `cdp.Przegladarka` (program, argumenty z
//! `--remote-debugging-pipe`, otoczenie, dziennik, opakowanie) i dokłada sprzątanie procesu w `Drop`, żeby błąd
//! startu sterownika albo przerwanie nie zostawiały uruchomionej przeglądarki.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;

use jarvo_rdzen::komputer_cdp::{BladCdp, Przegladarka as RdzenPrzegladarka};
use serde_json::{json, Value};

/// Wiersz dziennika usługi na stderr: `[RRRR-MM-DD GG:MM:SS] [komputer] ...` (czas lokalny, jak `datetime.now()`).
pub(crate) fn log(tekst: impl AsRef<str>) {
    let znacznik = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let mut wyjscie = io::stderr().lock();
    let _ = writeln!(wyjscie, "[{znacznik}] [komputer] {}", tekst.as_ref());
    let _ = wyjscie.flush();
}

/// Czas UTC w formacie `datetime.now(timezone.utc).isoformat(timespec="seconds")`.
pub(crate) fn czas_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// `secrets.token_urlsafe(dlugosc_bajtow)`: bajty z `getrandom` w base64 URL bez paddingu.
pub(crate) fn token_urlsafe(dlugosc_bajtow: usize) -> Result<String, String> {
    let mut bajty = vec![0u8; dlugosc_bajtow];
    getrandom::getrandom(&mut bajty).map_err(|e| format!("brak losowości: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bajty))
}

/// `f"{x:g}"` dla wartości z dziennika (całkowite w naszym użyciu: 2, 4, ..., 60).
pub(crate) fn format_g(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 1_000_000.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Tekst błędu CDP jak `BladCDP.tekst` w Pythonie.
pub(crate) fn tekst_cdp(e: &BladCdp) -> String {
    match e {
        BladCdp::Blad { tekst, .. }
        | BladCdp::KoniecPrzegladarki { tekst, .. }
        | BladCdp::KoniecCelu { tekst, .. } => tekst.clone(),
        BladCdp::Przerwane(e) | BladCdp::System(e) => e.to_string(),
        BladCdp::ZlyStatus(s) => format!("invalid wait status: {s}"),
    }
}

/// Przeglądarka uruchomiona przez usługę: parametry startu, `wyslij`/`zamknij`/`dziala`/`pid` i sprzątanie w `Drop`.
#[derive(Debug)]
pub(crate) struct Przegladarka {
    rdzen: Arc<RdzenPrzegladarka>,
    program: String,
    argumenty: Vec<String>,
    opakowanie: Vec<String>,
    env: Vec<(String, String)>,
    log: Option<PathBuf>,
    zamknieta: AtomicBool,
}

impl Przegladarka {
    /// Jak `cdp.Przegladarka(program, argumenty, env=..., log=..., opakowanie=...)`: dokłada `--remote-debugging-pipe`.
    pub(crate) fn nowy(
        program: String,
        argumenty: Vec<String>,
        env: Vec<(String, String)>,
        log: Option<PathBuf>,
        opakowanie: Vec<String>,
    ) -> Arc<Self> {
        let mut pelne = Vec::with_capacity(argumenty.len() + 1);
        pelne.push("--remote-debugging-pipe".to_owned());
        pelne.extend(argumenty);
        Arc::new(Przegladarka {
            rdzen: Arc::new(RdzenPrzegladarka::new()),
            program,
            argumenty: pelne,
            opakowanie,
            env,
            log,
            zamknieta: AtomicBool::new(false),
        })
    }

    pub(crate) fn rdzen(&self) -> Arc<RdzenPrzegladarka> {
        Arc::clone(&self.rdzen)
    }

    pub(crate) fn argumenty(&self) -> &[String] {
        &self.argumenty
    }

    /// Uruchamia przeglądarkę; błąd systemu wraca jako `io::Error` (OSError w Pythonie).
    pub(crate) fn start(&self) -> Result<(), io::Error> {
        self.rdzen.start(
            &self.program,
            &self.argumenty,
            &self.opakowanie,
            &self.env,
            self.log.as_deref(),
            &mut || Ok(()),
        )?;
        self.zamknieta.store(false, Ordering::SeqCst);
        Ok(())
    }

    pub(crate) fn dziala(&self) -> bool {
        self.rdzen.dziala().unwrap_or(false)
    }

    pub(crate) fn pid(&self) -> Option<i32> {
        self.rdzen.pid()
    }

    pub(crate) fn proces(&self) -> Option<Arc<jarvo_rdzen::komputer_cdp::Proces>> {
        self.rdzen.proces()
    }

    /// `b.wyslij(metoda, params, sesja, czas)`: `czas=None` to `czas_polecenia=30.0`, NaN jak 0.0.
    pub(crate) fn wyslij(
        &self,
        metoda: &str,
        params: Value,
        sesja: Option<&str>,
        czas: Option<f64>,
    ) -> Result<Value, BladCdp> {
        let params = if jarvo_rdzen::fundament::json::prawdziwa(&params) {
            params
        } else {
            json!({})
        };
        let sesja = sesja
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_owned()));
        let czas = match czas {
            Some(c) => {
                if c.is_nan() {
                    0.0
                } else {
                    c
                }
            }
            None => 30.0,
        };
        self.rdzen
            .wyslij(metoda, params, sesja, Some(czas), &mut || Ok(()))
    }

    /// `b.zamknij(czas)`: `Browser.close`, czekanie, zabicie, dobicie grupy i zamknięcie potoków.
    pub(crate) fn zamknij(&self, czas: f64) -> Result<Option<i32>, BladCdp> {
        let wynik = self.rdzen.zamknij(czas, &mut || Ok(()));
        if wynik.is_ok() {
            self.zamknieta.store(true, Ordering::SeqCst);
        }
        wynik
    }
}

impl Drop for Przegladarka {
    fn drop(&mut self) {
        if !self.zamknieta.load(Ordering::SeqCst) && self.rdzen.pid().is_some() {
            let _ = self.rdzen.zamknij(5.0, &mut || Ok(()));
            self.zamknieta.store(true, Ordering::SeqCst);
        }
    }
}

/// Flaga stopu ustawiana z handlerów sygnałów (wskaźnik na żywą `AtomicBool` z `Sygnaly`).
static STOP_SYGNAL: AtomicPtr<AtomicBool> = AtomicPtr::new(std::ptr::null_mut());

fn ustaw_stop() {
    let wskaznik = STOP_SYGNAL.load(Ordering::SeqCst);
    if !wskaznik.is_null() {
        // SAFETY: `Sygnaly` trzyma `Arc<AtomicBool>` i przywraca poprzednie handlery, zanim go zwolni.
        unsafe {
            (*wskaznik).store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(unix)]
extern "C" fn obsluz_sygnal(_sygnal: libc::c_int) {
    ustaw_stop();
}

#[cfg(windows)]
unsafe extern "system" fn obsluz_ctrl(_typ: u32) -> i32 {
    ustaw_stop();
    1
}

/// Zainstalowane handlery SIGTERM/SIGINT (POSIX) albo Ctrl+C/Ctrl+Break/zamknięcie konsoli (Windows); `Drop`
/// przywraca poprzednie handlery i czyści wskaźnik flagi.
#[derive(Debug)]
pub(crate) struct Sygnaly {
    _stop: Arc<AtomicBool>,
    #[cfg(unix)]
    stare: Vec<(libc::c_int, libc::sighandler_t)>,
    #[cfg(windows)]
    zainstalowane: bool,
}

impl Sygnaly {
    pub(crate) fn zainstaluj(stop: Arc<AtomicBool>) -> Self {
        STOP_SYGNAL.store(Arc::as_ptr(&stop) as *mut AtomicBool, Ordering::SeqCst);
        #[cfg(unix)]
        {
            let mut stare = Vec::new();
            for sygnal in [libc::SIGTERM, libc::SIGINT] {
                // SAFETY: `obsluz_sygnal` tylko ustawia atomową flagę stopu, więc nadaje się do obsługi sygnału.
                let poprzedni = unsafe {
                    libc::signal(sygnal, obsluz_sygnal as *const () as libc::sighandler_t)
                };
                stare.push((sygnal, poprzedni));
            }
            return Sygnaly { _stop: stop, stare };
        }
        #[cfg(windows)]
        {
            // SAFETY: `obsluz_ctrl` tylko ustawia atomową flagę stopu i zwraca TRUE.
            let ok = unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(obsluz_ctrl), 1)
            };
            return Sygnaly {
                _stop: stop,
                zainstalowane: ok != 0,
            };
        }
        #[cfg(not(any(unix, windows)))]
        {
            Sygnaly { _stop: stop }
        }
    }
}

impl Drop for Sygnaly {
    fn drop(&mut self) {
        #[cfg(unix)]
        for (sygnal, poprzedni) in self.stare.drain(..) {
            // SAFETY: przywracamy poprzednią obsługę sygnału.
            unsafe {
                libc::signal(sygnal, poprzedni);
            }
        }
        #[cfg(windows)]
        if self.zainstalowane {
            // SAFETY: usuwamy nasz handler zdarzeń konsoli.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(obsluz_ctrl), 0);
            }
        }
        STOP_SYGNAL.store(std::ptr::null_mut(), Ordering::SeqCst);
    }
}
