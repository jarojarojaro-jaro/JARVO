//! Serwer kanałów usługi Komputera Jarva (`komputer/kanal.py`: `Serwer`, wiązanie Pythona w
//! `rust/jarvo-py/src/komputer_kanal.rs`): POSIX gniazdo 0600 w katalogu 0700 i Windows potok nazwany z DACL
//! bieżącego użytkownika. Nasłuch i obsługa klienta opierają się na `jarvo_rdzen::komputer_kanal`.
//!
//! Każde połączenie trafia do `obsluga(strumien)` w osobnym wątku, z nazwą `kanal-<nazwa>-klient`. Błąd obsługi
//! (także panika) kończy tylko ten wątek i zamyka strumień przez `Drop`. `zamknij` zatrzymuje nasłuch, czeka do 3 s
//! na wątek pętli, zamyka gniazdo i usuwa plik gniazda (POSIX) albo zwalnia DACL (Windows).

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jarvo_rdzen::komputer_kanal as rdzen;
use jarvo_rdzen::komputer_kanal::Strumien;
use jarvo_rdzen::Blad;

/// Słuchacz kanału: każde połączenie trafia do `obsluga` w osobnym wątku.
pub(crate) struct Serwer {
    adres: String,
    nazwa: String,
    obsluga: Arc<dyn Fn(Strumien) + Send + Sync>,
    stop: Arc<AtomicBool>,
    watek: Mutex<Option<JoinHandle<()>>>,
    dacl: AtomicBool,
    #[cfg(unix)]
    gniazdo: Mutex<Option<Arc<rdzen::Gniazdo>>>,
    #[cfg(unix)]
    gniazdo_utworzone: AtomicBool,
    #[cfg(windows)]
    dacl_rdzen: Mutex<Option<Arc<rdzen::Dacl>>>,
}

impl std::fmt::Debug for Serwer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Serwer")
            .field("adres", &self.adres)
            .field("nazwa", &self.nazwa)
            .field("dacl", &self.dacl)
            .finish()
    }
}

impl Serwer {
    /// Tworzy opis kanału; gniazdo albo pierwsza instancja potoku powstaje w `start`.
    pub(crate) fn nowy(
        adres: String,
        obsluga: Arc<dyn Fn(Strumien) + Send + Sync>,
        nazwa: impl Into<String>,
    ) -> Arc<Self> {
        Arc::new(Serwer {
            adres,
            nazwa: nazwa.into(),
            obsluga,
            stop: Arc::new(AtomicBool::new(false)),
            watek: Mutex::new(None),
            dacl: AtomicBool::new(true),
            #[cfg(unix)]
            gniazdo: Mutex::new(None),
            #[cfg(unix)]
            gniazdo_utworzone: AtomicBool::new(false),
            #[cfg(windows)]
            dacl_rdzen: Mutex::new(None),
        })
    }

    pub(crate) fn adres(&self) -> &str {
        &self.adres
    }

    /// Otwiera kanał i uruchamia wątek nasłuchu. Błąd otwarcia (zajęty potok, złe gniazdo) wraca jako `Blad`.
    pub(crate) fn start(self: &Arc<Self>) -> Result<(), Blad> {
        if self
            .watek
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            return Ok(());
        }
        #[cfg(unix)]
        {
            let gniazdo = Arc::new(rdzen::Gniazdo::utworz(&self.adres)?);
            {
                let mut g = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                *g = Some(Arc::clone(&gniazdo));
            }
            self.gniazdo_utworzone.store(true, Ordering::SeqCst);
            let stop = Arc::clone(&self.stop);
            let obsluga = Arc::clone(&self.obsluga);
            let nazwa = self.nazwa.clone();
            let nazwa_watku = format!("kanal-{nazwa}");
            match thread::Builder::new()
                .name(nazwa_watku)
                .spawn(move || petla_posix(gniazdo, stop, obsluga, nazwa))
            {
                Ok(watek) => {
                    let mut w = self.watek.lock().unwrap_or_else(|e| e.into_inner());
                    *w = Some(watek);
                    Ok(())
                }
                Err(e) => {
                    {
                        let mut g = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                        *g = None;
                    }
                    if self.gniazdo_utworzone.swap(false, Ordering::SeqCst) {
                        rdzen::usun_gniazdo(&self.adres);
                    }
                    Err(Blad::bez_sciezki(e))
                }
            }
        }
        #[cfg(windows)]
        {
            let dacl = rdzen::sid_uzytkownika().and_then(|sid| rdzen::Dacl::utworz(&sid));
            if dacl.is_none() {
                self.dacl.store(false, Ordering::SeqCst);
            }
            let dacl = dacl.map(Arc::new);
            {
                let mut d = self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner());
                *d = dacl.clone();
            }
            let pierwszy = rdzen::nowa_instancja(&self.adres, true, dacl.as_deref())?;
            let adres = self.adres.clone();
            let stop = Arc::clone(&self.stop);
            let obsluga = Arc::clone(&self.obsluga);
            let nazwa = self.nazwa.clone();
            let nazwa_watku = format!("kanal-{nazwa}");
            match thread::Builder::new()
                .name(nazwa_watku)
                .spawn(move || petla_windows(adres, dacl, stop, obsluga, nazwa, pierwszy))
            {
                Ok(watek) => {
                    let mut w = self.watek.lock().unwrap_or_else(|e| e.into_inner());
                    *w = Some(watek);
                    Ok(())
                }
                Err(e) => {
                    rdzen::zamknij_uchwyt(pierwszy);
                    let mut d = self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner());
                    *d = None;
                    Err(Blad::bez_sciezki(e))
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = &self.obsluga;
            let _ = &self.stop;
            let _ = &self.watek;
            Err(Blad::komunikat(
                jarvo_rdzen::Rodzaj::Kanalu,
                "kanał usługi nie jest wspierany na tej platformie",
            ))
        }
    }

    /// Zatrzymuje nasłuch, czeka do 3 s na wątek pętli, zamyka gniazdo i usuwa jego plik (POSIX) albo zwalnia DACL.
    pub(crate) fn zamknij(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let watek = self
            .watek
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(watek) = watek {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !watek.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            if watek.is_finished() {
                let _ = watek.join();
            }
        }
        #[cfg(unix)]
        {
            let gniazdo = self
                .gniazdo
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            drop(gniazdo);
            if self.gniazdo_utworzone.swap(false, Ordering::SeqCst) {
                rdzen::usun_gniazdo(&self.adres);
            }
        }
        #[cfg(windows)]
        {
            let dacl = self
                .dacl_rdzen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            drop(dacl);
        }
    }
}

impl Drop for Serwer {
    fn drop(&mut self) {
        self.zamknij();
    }
}

#[cfg(unix)]
fn petla_posix(
    gniazdo: Arc<rdzen::Gniazdo>,
    stop: Arc<AtomicBool>,
    obsluga: Arc<dyn Fn(Strumien) + Send + Sync>,
    nazwa: String,
) {
    while !stop.load(Ordering::SeqCst) {
        let mut przerwanie = || -> io::Result<()> {
            if stop.load(Ordering::SeqCst) {
                Err(io::Error::new(io::ErrorKind::Interrupted, "stop"))
            } else {
                Ok(())
            }
        };
        match gniazdo.przyjmij(&mut przerwanie) {
            Ok(Some(strumien)) => {
                let obsluga = Arc::clone(&obsluga);
                let nazwa_klienta = format!("kanal-{nazwa}-klient");
                let _ = thread::Builder::new()
                    .name(nazwa_klienta)
                    .spawn(move || {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            obsluga(strumien);
                        }));
                    });
            }
            Ok(None) => continue,
            Err(_) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                // Jak `_petla_posix` w wiązaniu: krótka przerwa po błędzie przyjęcia, żeby nie kręcić pętlą.
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(windows)]
fn petla_windows(
    adres: String,
    dacl: Option<Arc<rdzen::Dacl>>,
    stop: Arc<AtomicBool>,
    obsluga: Arc<dyn Fn(Strumien) + Send + Sync>,
    nazwa: String,
    pierwszy: isize,
) {
    let mut biezacy = Some(pierwszy);
    while let Some(uchwyt) = biezacy {
        if stop.load(Ordering::SeqCst) {
            biezacy = Some(uchwyt);
            break;
        }
        let mut przerwanie = || -> io::Result<()> {
            if stop.load(Ordering::SeqCst) {
                Err(io::Error::new(io::ErrorKind::Interrupted, "stop"))
            } else {
                Ok(())
            }
        };
        let polaczony = rdzen::czekaj_na_klienta(uchwyt, &stop, &mut przerwanie)
            .ok()
            .flatten();
        match polaczony {
            None => {
                biezacy = Some(uchwyt);
                break;
            }
            Some(false) => {
                rdzen::zamknij_uchwyt(uchwyt);
                biezacy = rdzen::instancja_z_ponowieniem(&adres, dacl.as_deref(), &stop, &mut przerwanie);
            }
            Some(true) => {
                let nastepny = rdzen::instancja_z_ponowieniem(&adres, dacl.as_deref(), &stop, &mut przerwanie);
                let strumien = Strumien::z_potoku(uchwyt, None);
                let obsluga = Arc::clone(&obsluga);
                let nazwa_klienta = format!("kanal-{nazwa}-klient");
                let _ = thread::Builder::new()
                    .name(nazwa_klienta)
                    .spawn(move || {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            obsluga(strumien);
                        }));
                    });
                biezacy = nastepny;
            }
        }
    }
    if let Some(uchwyt) = biezacy {
        rdzen::zamknij_uchwyt(uchwyt);
    }
}

/// PID procesu po drugiej stronie połączenia przyjętego przez `Serwer` (do dziennika; `None`, gdy nie wiadomo).
pub(crate) fn pid_klienta(strumien: &Strumien) -> Option<i32> {
    strumien.pid_drugiej_strony(false)
}
