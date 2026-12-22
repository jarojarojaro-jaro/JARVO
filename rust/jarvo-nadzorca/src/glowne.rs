//! Zależności główne polecenia `jarvo serwis` i uruchomienie pętli nadzorcy.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::otoczenie::Proces as OtoczenieProces;
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_logika_instalacji::cli::tlumacz_argparse;
use jarvo_logika_instalacji::nadzorca::{
    self, BezPrzerwania, Dziennik, DziennikPlik, FunkcjaLogu, FunkcjaObslugi, GlowneZaleznosci, KanalZaleznosci,
    KlientApi, Konfiguracja, LogZewnetrzny, Procesy, Przerwanie, RestartZaleznosci, Sasiedzi, Usluga, WejscieNadzorcy,
};

use crate::procesy::ProcesyNadzorcy;

pub(crate) struct Zaleznosci {
    pub(crate) przerwanie: Arc<dyn Przerwanie>,
}

impl Zaleznosci {
    pub(crate) fn nowy(przerwanie: Arc<dyn Przerwanie>) -> Self {
        Zaleznosci { przerwanie }
    }
}

impl std::fmt::Debug for Zaleznosci {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Zaleznosci").finish_non_exhaustive()
    }
}

struct KlientKanal {
    klient: nadzorca::Klient,
    zaleznosci: Arc<dyn KanalZaleznosci>,
    przerwanie: Arc<dyn Przerwanie>,
}

impl KlientApi for KlientKanal {
    fn status(&self) -> Result<Value, Blad> {
        self.klient.status(self.zaleznosci.as_ref(), self.przerwanie.as_ref())
    }

    fn restart(&self, nazwa: &str) -> Result<Value, Blad> {
        self.klient
            .restart(nazwa, self.zaleznosci.as_ref(), self.przerwanie.as_ref())
    }

    fn stop(&self, czekaj: f64, powod: &str) -> Result<Value, Blad> {
        self.klient
            .stop(czekaj, powod, self.zaleznosci.as_ref(), self.przerwanie.as_ref())
    }
}

fn argv_natywny_start_py(argv: &[String], exe: &Path) -> Option<Vec<String>> {
    let idx = argv.iter().position(|arg| {
        let p = Path::new(arg);
        p.file_name().and_then(|n| n.to_str()) == Some("start.py")
            && p.parent()
                .and_then(|rodzic| rodzic.file_name())
                .and_then(|n| n.to_str())
                == Some("jarvo")
    })?;
    let mut wynik = Vec::with_capacity(argv.len() - idx);
    wynik.push(exe.to_string_lossy().into_owned());
    wynik.extend(argv[idx + 1..].iter().cloned());
    Some(wynik)
}

fn jest_blad_systemowy(blad: &Blad) -> bool {
    matches!(blad, Blad::System { .. })
        || matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            }
        )
}

impl GlowneZaleznosci for Zaleznosci {
    fn uklad(&self) -> Result<Uklad, Blad> {
        sciezki::uklad(&OtoczenieProces)
    }

    fn wypisz(&self, tekst: &str, blad: bool) {
        crate::wypisz(tekst, blad);
    }

    fn polacz(&self, u: &Uklad, limit: f64) -> Result<Box<dyn KlientApi>, Blad> {
        let klient = nadzorca::polacz_klient(u.clone(), limit)?;
        let zaleznosci = jarvo_kanal::zaleznosci();
        Ok(Box::new(KlientKanal {
            klient,
            zaleznosci,
            przerwanie: self.przerwanie.clone(),
        }) as Box<dyn KlientApi>)
    }

    fn srodowisko(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        crate::srodowisko_parzyste(u)
    }

    fn uslugi_jarva(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<Usluga>, Blad> {
        let sasiedzi: Arc<dyn Sasiedzi> = Arc::new(Zaleznosci {
            przerwanie: self.przerwanie.clone(),
        });
        let mut uslugi = nadzorca::uslugi_jarva(&sasiedzi, u, env)?;
        let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;
        for usluga in &mut uslugi {
            if let Some(argv) = argv_natywny_start_py(&usluga.argv, &exe) {
                usluga.argv = argv;
            }
        }
        Ok(uslugi)
    }

    fn uruchom_serwis(&self, u: &Uklad, env: &[(String, String)], uslugi: Vec<Usluga>) -> Result<i32, Blad> {
        let cfg = Konfiguracja {
            szanuj_zatrzymanie: true,
            ..Konfiguracja::default()
        };
        let mut stany: Vec<(Usluga, Arc<dyn Dziennik>)> = Vec::with_capacity(uslugi.len());
        for usluga in uslugi {
            let sciezka = u.logi.join(format!("{}.log", usluga.nazwa));
            let dziennik: Arc<dyn Dziennik> = Arc::new(DziennikPlik::nowy(&sciezka, cfg.log_max, cfg.log_kopie));
            stany.push((usluga, dziennik));
        }
        let dziennik: Arc<dyn Dziennik> = Arc::new(DziennikPlik::nowy(
            &u.logi.join("nadzorca.log"),
            cfg.log_max,
            cfg.log_kopie,
        ));
        let sasiedzi: Arc<dyn Sasiedzi> = Arc::new(Zaleznosci {
            przerwanie: self.przerwanie.clone(),
        });
        let procesy: Arc<dyn Procesy> = Arc::new(ProcesyNadzorcy);
        let kanal_zaleznosci: Arc<dyn KanalZaleznosci> = jarvo_kanal::zaleznosci();
        let log_f: FunkcjaLogu = Arc::new(|tekst: &str| crate::wypisz(tekst, false));
        let log_zewn: LogZewnetrzny = Some(log_f);
        let slot: Arc<Mutex<Option<Weak<nadzorca::Nadzorca>>>> = Arc::new(Mutex::new(None));
        let slot_obsluz = slot.clone();
        let obsluz: FunkcjaObslugi = Arc::new(move |zadanie: Value| -> Result<Value, Blad> {
            let nadzorca = slot_obsluz
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .and_then(|w| w.upgrade())
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nadzorca, "nadzorca nie jest gotowy"))?;
            nadzorca.obsluz(zadanie)
        });
        let wejscie = WejscieNadzorcy {
            u: u.clone(),
            stany,
            dziennik,
            env: env.to_vec(),
            cfg,
            log_zewn,
            sasiedzi,
            procesy,
            kanal_zaleznosci,
            obsluz,
        };
        let nadzorca = nadzorca::nadzorca_nowy(wejscie)?;
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(&nadzorca));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_watcher = stop.clone();
        let nadzorca_watcher = nadzorca.clone();
        let watcher = thread::spawn(move || {
            while !stop_watcher.load(Ordering::Acquire) {
                if crate::sygnaly::przerwano() {
                    nadzorca_watcher.zatrzymaj();
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let bez_przerwania = BezPrzerwania;
        let wynik = nadzorca.uruchom(&bez_przerwania);
        stop.store(true, Ordering::Release);
        let _ = watcher.join();
        match wynik {
            Ok(()) => Ok(0),
            Err(e)
                if matches!(
                    &e,
                    Blad::Komunikat {
                        rodzaj: Rodzaj::NadzorcaZatrzymany,
                        ..
                    }
                ) =>
            {
                crate::wypisz(&nadzorca::tekst_bledu(&e), false);
                Ok(0)
            }
            Err(e) if nadzorca::czy_blad_nadzorcy(&e) => {
                crate::wypisz(&nadzorca::tekst_bledu(&e), true);
                Ok(1)
            }
            Err(e) if jest_blad_systemowy(&e) => {
                crate::wypisz(
                    &format!("Nadzorca Jarva nie wystartował: {}", nadzorca::tekst_bledu(&e)),
                    true,
                );
                Ok(1)
            }
            Err(e) => Err(e),
        }
    }

    fn szerokosc_terminala(&self) -> usize {
        std::env::var("COLUMNS")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(80)
    }

    fn tlumacz(&self, tekst: &str) -> String {
        tlumacz_argparse(tekst)
    }
}

impl RestartZaleznosci for Zaleznosci {
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        crate::sasiedzi::stan_serwisu_impl(u)
    }

    fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
        Ok(jarvo_logika_instalacji::instalator::usluga_nadzorcy(Some(stan), nazwa))
    }

    fn czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad> {
        crate::sasiedzi::czekaj_na_tury_impl(u)
    }

    fn polacz_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), Blad> {
        jarvo_kanal::restart(u, nazwa)
    }

    fn brama_gotowa(&self, dane: &Path) -> Result<bool, Blad> {
        Ok(nadzorca::brama_gotowa(dane))
    }
}
