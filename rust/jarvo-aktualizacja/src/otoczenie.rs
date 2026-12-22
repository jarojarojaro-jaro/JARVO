//! Otoczenie i zaplecze aktualizacji na systemie: zmienne procesu, zegar, procesy w tle, strumienie poleceń
//! i procesy systemowe przez `jarvo_logika_instalacji::odinstalowanie`.

use std::any::Any;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value};

use jarvo_fundament::Blad;
use jarvo_fundament::json::tekst_pythona;
use jarvo_logika_instalacji::aktualizacja::{BladAkt, Otoczenie, Proces, Przerwanie, WspolneRef, Wywolanie, Zaplecze};
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::odinstalowanie as rdzen_od;
use jarvo_logika_instalacji::zmiany_hosta;

use crate::sygnaly;

/// `env` jako mapa JSON (wartości są napisami, jak `dict(os.environ)`).
pub(crate) fn env_map(env: &HashMap<String, String>) -> Map<String, Value> {
    let mut mapa = Map::new();
    for (klucz, wartosc) in env {
        mapa.insert(klucz.clone(), Value::String(wartosc.clone()));
    }
    mapa
}

/// Mapa otoczenia jako pary `(nazwa, wartość)` dla `Command::env_clear` + `envs`.
pub(crate) fn env_pary(env: &Map<String, Value>) -> Vec<(String, String)> {
    env.iter()
        .filter_map(|(klucz, wartosc)| match wartosc {
            Value::Null => None,
            Value::String(s) => Some((klucz.clone(), s.clone())),
            inne => Some((klucz.clone(), tekst_pythona(inne))),
        })
        .collect()
}

/// Błąd instalatora jako błąd aktualizacji (zachowuje typ wyjątku i znaczniki OSError).
pub(crate) fn blad_i_do_akt(e: BladI) -> BladAkt {
    match e {
        BladI::Rdzen(b) => BladAkt::Blad(b),
        BladI::Obcy => BladAkt::Przerwanie,
        other => {
            let typ = other.typ_py();
            let tekst = other.tekst();
            let oserror = other.czy_oserror();
            BladAkt::Wywolanie(Wywolanie {
                typ,
                tekst,
                pobierania: false,
                oserror,
                archivum: false,
                slad: None,
            })
        }
    }
}

/// Błąd aktualizacji jako błąd zaplecza odinstalowania (dla strumienia i przechwytywania).
fn blad_akt_do_od(e: BladAkt) -> rdzen_od::BladOd {
    match e {
        BladAkt::Blad(b) => rdzen_od::BladOd::Blad(b),
        BladAkt::Przerwanie => rdzen_od::BladOd::Przerwanie,
        BladAkt::Wywolanie(w) => rdzen_od::BladOd::Wywolanie(rdzen_od::Wywolanie {
            typ: w.typ,
            tekst: w.tekst,
            import_error: false,
            blad_instalacji: false,
            blad_autostartu: false,
            oserror: w.oserror,
        }),
    }
}

/// Błąd odinstalowania jako błąd aktualizacji.
pub(crate) fn blad_od_do_akt(e: rdzen_od::BladOd) -> BladAkt {
    match e {
        rdzen_od::BladOd::Blad(b) => BladAkt::Blad(b),
        rdzen_od::BladOd::Przerwanie => BladAkt::Przerwanie,
        rdzen_od::BladOd::Odmowa(tekst) => BladAkt::akt(tekst),
        rdzen_od::BladOd::Wywolanie(w) => BladAkt::Wywolanie(Wywolanie {
            typ: w.typ,
            tekst: w.tekst,
            pobierania: false,
            oserror: w.oserror,
            archivum: false,
            slad: None,
        }),
    }
}

/// Proces z odinstalowania jako proces aktualizacji (te same pola).
fn proces_z_od(p: rdzen_od::Proces) -> Proces {
    Proces {
        pid: p.pid,
        rodzic: p.rodzic,
        program: p.program,
        polecenie: p.polecenie,
        start: p.start,
    }
}

/// Uruchomienie procesu w tle z wyjściem do pliku logu (jak `instalator.Otoczenie.uruchom_w_tle`).
pub(crate) fn uruchom_w_tle_natywne(
    argv: &[String],
    env: &Map<String, Value>,
    log: &Path,
) -> Result<Option<i32>, BladAkt> {
    let pary = env_pary(env);
    match instalator::uruchom_w_tle_core(argv, &pary, log, cfg!(windows)) {
        Ok(pid) => Ok(Some(i32::try_from(pid).unwrap_or(i32::MAX))),
        Err(e) => Err(blad_i_do_akt(e)),
    }
}

/// Otoczenie aktualizacji: migawka zmiennych procesu i zegar monotoniczny.
#[derive(Debug)]
pub(crate) struct OtoczenieNatywne {
    env: HashMap<String, String>,
    start: Instant,
}

impl OtoczenieNatywne {
    pub(crate) fn nowy(env: HashMap<String, String>) -> Self {
        OtoczenieNatywne {
            env,
            start: Instant::now(),
        }
    }
}

impl Otoczenie for OtoczenieNatywne {
    fn env(&self) -> Result<Map<String, Value>, BladAkt> {
        Ok(env_map(&self.env))
    }

    fn zegar(&mut self) -> Result<f64, BladAkt> {
        Ok(self.start.elapsed().as_secs_f64())
    }

    fn czekaj(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
        match jarvo_fundament::sen_z_przerwaniem(sekundy, przerwanie) {
            Ok(()) => Ok(()),
            Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => Err(BladAkt::Przerwanie),
            Err(e) => Err(BladAkt::Blad(e)),
        }
    }

    fn uruchom_w_tle(&mut self, argv: &[String], env: &Map<String, Value>, log: &Path) -> Result<Option<i32>, BladAkt> {
        uruchom_w_tle_natywne(argv, env, log)
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

/// Zaplecze aktualizacji: procesy systemowe, polecenia z wyjściem na bieżąco i przechwyconym.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ZapleczeNatywne;

impl Zaplecze for ZapleczeNatywne {
    fn procesy(&mut self) -> Result<Vec<Proces>, BladAkt> {
        let mut przerwanie = || sygnaly::sprawdz();
        let lista = rdzen_od::procesy_z(&mut przerwanie).map_err(blad_od_do_akt)?;
        Ok(lista.into_iter().map(proces_z_od).collect())
    }

    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladAkt> {
        let mut przerwanie = || sygnaly::sprawdz();
        zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie).map_err(BladAkt::Blad)
    }

    fn strumien(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        log: Option<&WspolneRef>,
        czas: f64,
    ) -> Result<i32, BladAkt> {
        let argv_os: Vec<OsString> = argv.iter().map(|a| rdzen_od::os_z_tekstu(a)).collect();
        let cwd_op = if cwd.as_os_str().is_empty() { None } else { Some(cwd) };
        let mut przerwanie = || sygnaly::sprawdz();
        let mut pisz = |tekst: &str| -> Result<(), rdzen_od::BladOd> {
            match log {
                Some(w) => jarvo_logika_instalacji::aktualizacja::podlog_przebiegu(w, tekst).map_err(blad_akt_do_od),
                None => {
                    let mut wyjscie = io::stdout().lock();
                    let _ = wyjscie
                        .write_all(tekst.as_bytes())
                        .and_then(|()| wyjscie.write_all(b"\n"))
                        .and_then(|()| wyjscie.flush());
                    Ok(())
                }
            }
        };
        rdzen_od::strumien_z(&argv_os, env, cwd_op, &mut pisz, Some(czas), &mut przerwanie).map_err(blad_od_do_akt)
    }

    fn przechwyc(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        czas: f64,
    ) -> Result<(i32, String), BladAkt> {
        let argv_os: Vec<OsString> = argv.iter().map(|a| rdzen_od::os_z_tekstu(a)).collect();
        let cwd_op = if cwd.as_os_str().is_empty() { None } else { Some(cwd) };
        let mut przerwanie = || sygnaly::sprawdz();
        rdzen_od::przechwyc_z(&argv_os, env, cwd_op, czas, &mut przerwanie).map_err(blad_od_do_akt)
    }

    fn sesja(&mut self, pid: i32) -> Result<Option<i64>, BladAkt> {
        Ok(rdzen_od::sesja_procesu(pid).map(i64::from))
    }

    fn pid(&mut self) -> Result<i32, BladAkt> {
        Ok(i32::try_from(std::process::id()).unwrap_or(i32::MAX))
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}
