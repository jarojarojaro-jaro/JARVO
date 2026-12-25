//! Autostart nadzorcy dla poleceń `jarvo`: `autostart_systemu` i prawdziwe procesy systemu.

use std::collections::HashMap;
use std::io;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::autostart_systemu;
use jarvo_logika_instalacji::cli::{WynikAutostartu, WynikModulu};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_logika_instalacji::zmiany_hosta;
use serde_json::{Map, Value};

use super::{Moduly, Otoczenie};

fn wykonaj(argv: &[String]) -> Result<(i32, String), Blad> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie)
}

fn wypisz(tekst: &str) -> Result<(), Blad> {
    println!("{tekst}");
    Ok(())
}

/// `instalator.stan_autostartu(u, ot)`: stan albo `{"sprawdzony": false, "powod": ...}`.
pub(super) fn stan_autostartu<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Value {
    if !u.stan.is_dir() {
        let mut mapa = Map::new();
        mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
        mapa.insert("powod".to_owned(), Value::String("brak instalacji".to_owned()));
        return Value::Object(mapa);
    }
    match autostart_systemu::stan(u, &ot.zmienne(), &mut wykonaj) {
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
    match autostart_systemu::wlacz(u, &argv, true, &env, Some(&mut wypisz), &mut wykonaj, &mut || Ok(())) {
        Ok(_) => Ok(WynikAutostartu::Ok),
        Err(e) if lapany_autostart(&e) => Ok(WynikAutostartu::BladAutostartu(tekst_autostartu(&e))),
        Err(e) => Err(e),
    }
}

/// `OtoczenieCli::autostart_wylacz`: `autostart.wylacz` z logiem.
pub(super) fn wylacz_klient<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<WynikAutostartu, Blad> {
    let env = ot.zmienne();
    match autostart_systemu::wylacz(u, &env, Some(&mut wypisz), &mut wykonaj) {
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
    match autostart_systemu::wlacz(u, argv, true, env, None, &mut wykonaj, &mut || Ok(())) {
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
