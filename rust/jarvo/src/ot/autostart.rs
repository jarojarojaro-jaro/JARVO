//! Autostart nadzorcy natywnie: rdzeń `jarvo_logika_instalacji::autostart` i prawdziwe procesy systemu
//! (`zmiany_hosta::uruchom_domyslnie`, rejestr Windows przez `zmiany_hosta::rejestr_*`).

use std::collections::HashMap;
use std::io;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::autostart as rdzen_autostart;
use jarvo_logika_instalacji::cli::{WynikAutostartu, WynikModulu};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_logika_instalacji::zmiany_hosta::{self, Rejestr};
use serde_json::{Map, Value};

use super::pomoc;
use super::{Moduly, Otoczenie};

type WykonajAutostart = fn(&[String]) -> Result<(i32, String), Blad>;
type LogWywolania<'a> = Option<&'a mut rdzen_autostart::Log<'a, Blad>>;

/// Rejestr HKCU dla Windows: cienki adapter na funkcje `zmiany_hosta::rejestr_*`.
#[derive(Debug, Clone, Copy)]
struct RejestrNatywny;

impl Rejestr<Blad> for RejestrNatywny {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, Blad> {
        zmiany_hosta::rejestr_czytaj(klucz, nazwa)
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), Blad> {
        zmiany_hosta::rejestr_zapisz(klucz, nazwa, wartosc, typ)
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), Blad> {
        zmiany_hosta::rejestr_usun(klucz, nazwa)
    }

    fn oglos(&self) -> Result<(), Blad> {
        zmiany_hosta::oglos_srodowisko()
    }
}

fn wykonaj(argv: &[String]) -> Result<(i32, String), Blad> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie)
}

fn system_biezacy() -> Result<String, Blad> {
    rdzen_autostart::system_wybierz(None)
}

fn kto_windows(system: &str) -> Result<String, Blad> {
    if system == "windows" {
        rdzen_autostart::uzytkownik_windows()
    } else {
        Ok(String::new())
    }
}

fn kto_posix(system: &str) -> Result<String, Blad> {
    if system == "linux" {
        rdzen_autostart::uzytkownik_posix()
    } else {
        Ok(String::new())
    }
}

fn uid_dla(system: &str) -> i64 {
    if system == "macos" { rdzen_autostart::uid() } else { 0 }
}

fn rejestr_dla<'a>(system: &str, rejestr: &'a RejestrNatywny) -> Option<&'a dyn Rejestr<Blad>> {
    if system == "windows" {
        Some(rejestr as &'a dyn Rejestr<Blad>)
    } else {
        None
    }
}

/// `autostart.wlacz(u, argv, start=..., env=..., log=print albo None)` natywnie.
pub(super) fn wlacz(
    u: &Uklad,
    argv: &[String],
    env: &HashMap<String, String>,
    start: bool,
    z_logiem: bool,
) -> Result<Value, Blad> {
    let system = system_biezacy()?;
    let kto_windows = kto_windows(system.as_str())?;
    let uid = uid_dla(system.as_str());
    let env_os = pomoc::env_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_op = rejestr_dla(system.as_str(), &rejestr);
    let mut wykonaj_cb: WykonajAutostart = wykonaj;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut log_cb = |tekst: &str| -> Result<(), Blad> {
        println!("{tekst}");
        Ok(())
    };
    let log_op: LogWywolania<'_> = if z_logiem {
        Some(&mut log_cb as &mut rdzen_autostart::Log<'_, Blad>)
    } else {
        None
    };
    rdzen_autostart::wlacz(
        u,
        argv,
        &mut wykonaj_cb,
        start,
        Some(system.as_str()),
        None,
        rejestr_op,
        &env_os,
        log_op,
        kto_windows.as_str(),
        uid,
        rdzen_autostart::PRZERWA_LAUNCHCTL,
        &mut przerwanie,
    )
}

/// `autostart.wylacz(u, env=..., log=print albo None)` natywnie.
pub(super) fn wylacz(u: &Uklad, env: &HashMap<String, String>, z_logiem: bool) -> Result<Value, Blad> {
    let system = system_biezacy()?;
    let kto_windows = kto_windows(system.as_str())?;
    let uid = uid_dla(system.as_str());
    let env_os = pomoc::env_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_op = rejestr_dla(system.as_str(), &rejestr);
    let mut wykonaj_cb: WykonajAutostart = wykonaj;
    let mut log_cb = |tekst: &str| -> Result<(), Blad> {
        println!("{tekst}");
        Ok(())
    };
    let log_op: LogWywolania<'_> = if z_logiem {
        Some(&mut log_cb as &mut rdzen_autostart::Log<'_, Blad>)
    } else {
        None
    };
    rdzen_autostart::wylacz(
        u,
        &mut wykonaj_cb,
        Some(system.as_str()),
        None,
        rejestr_op,
        &env_os,
        log_op,
        kto_windows.as_str(),
        uid,
    )
}

/// `autostart.stan(u, env=...)` natywnie (bez logu).
pub(super) fn stan(u: &Uklad, env: &HashMap<String, String>) -> Result<Value, Blad> {
    let system = system_biezacy()?;
    let kto_windows = kto_windows(system.as_str())?;
    let kto_posix = kto_posix(system.as_str())?;
    let uid = uid_dla(system.as_str());
    let env_os = pomoc::env_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_op = rejestr_dla(system.as_str(), &rejestr);
    let mut wykonaj_cb: WykonajAutostart = wykonaj;
    rdzen_autostart::stan(
        u,
        &mut wykonaj_cb,
        Some(system.as_str()),
        None,
        rejestr_op,
        &env_os,
        kto_windows.as_str(),
        kto_posix.as_str(),
        uid,
    )
}

/// `instalator.stan_autostartu(u, ot)`: stan albo `{"sprawdzony": false, "powod": ...}`.
pub(super) fn stan_autostartu<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Value {
    if !u.stan.is_dir() {
        let mut mapa = Map::new();
        mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
        mapa.insert("powod".to_owned(), Value::String("brak instalacji".to_owned()));
        return Value::Object(mapa);
    }
    match stan(u, &ot.zmienne()) {
        Ok(Value::Object(mapa)) => Value::Object(mapa),
        Ok(_) => Value::Object(Map::new()),
        Err(e) => {
            let mut mapa = Map::new();
            mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
            let typ = nazwa_wyjatku_rdzenia(&e);
            let skrot: String = e.to_string().chars().take(120).collect();
            mapa.insert("powod".to_owned(), Value::String(format!("{typ}: {skrot}")));
            Value::Object(mapa)
        }
    }
}

fn lapany_autostart(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } | Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            *rodzaj,
            Rodzaj::Autostart
                | Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
                | Rodzaj::ZlaWartosc
        ),
    }
}

fn tekst_autostartu(blad: &Blad) -> String {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Autostart,
            tekst,
        } => tekst.as_str().to_owned(),
        _ => blad.to_string(),
    }
}

/// `OtoczenieCli::autostart_wlacz`: argv natywnego `jarvo serwis` i `autostart.wlacz` z logiem.
pub(super) fn wlacz_klient<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<WynikAutostartu, Blad> {
    let argv = match ot.argv_serwisu(u) {
        Ok(argv) => argv,
        Err(e) if lapany_autostart(&e) => {
            return Ok(WynikAutostartu::BladAutostartu(tekst_autostartu(&e)));
        }
        Err(e) => return Err(e),
    };
    let env = ot.zmienne();
    match wlacz(u, &argv, &env, true, true) {
        Ok(_) => Ok(WynikAutostartu::Ok),
        Err(e) if lapany_autostart(&e) => Ok(WynikAutostartu::BladAutostartu(tekst_autostartu(&e))),
        Err(e) => Err(e),
    }
}

/// `OtoczenieCli::autostart_wylacz`: `autostart.wylacz` z logiem.
pub(super) fn wylacz_klient<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<WynikAutostartu, Blad> {
    let env = ot.zmienne();
    match wylacz(u, &env, true) {
        Ok(_) => Ok(WynikAutostartu::Ok),
        Err(e) if lapany_autostart(&e) => Ok(WynikAutostartu::BladAutostartu(tekst_autostartu(&e))),
        Err(e) => Err(e),
    }
}

/// `OtoczenieCli::autostart_status`: stan jako `WynikModulu::Wynik` (moduł jest natywny).
pub(super) fn status_klient<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<WynikModulu<Value>, Blad> {
    Ok(WynikModulu::Wynik(stan_autostartu(ot, u)))
}

/// Start serwisu przez autostart dla `uruchom_serwis`: `(uruchomiony, powód)`.
pub(super) fn wlacz_serwis(u: &Uklad, argv: &[String], env: &HashMap<String, String>) -> (bool, String) {
    match wlacz(u, argv, env, true, false) {
        Ok(wynik) => {
            let ruszyl = wynik.get("uruchomiony").is_some_and(prawdziwa);
            let powod = match wynik.get("uwagi") {
                Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect::<Vec<_>>().join("; "),
                Some(Value::String(s)) => s.chars().map(|z| z.to_string()).collect::<Vec<_>>().join("; "),
                _ => String::new(),
            };
            (ruszyl, powod)
        }
        Err(e) => {
            let typ = nazwa_wyjatku_rdzenia(&e);
            let skrot: String = e.to_string().chars().take(160).collect();
            (false, format!("{typ}: {skrot}"))
        }
    }
}
