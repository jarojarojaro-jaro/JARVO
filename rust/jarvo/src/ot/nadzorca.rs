//! Nadzorca i usługa: kanał (`jarvo-kanal`), znacznik zatrzymania, start w tle i zatrzymanie.
//! Usługę uruchamia ten sam natywny program `jarvo`.

use std::collections::HashMap;

use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj, system};
use jarvo_logika_instalacji::cli::{BladInstalatora, Przerwanie};
use jarvo_logika_instalacji::instalator::{self, CZAS_NADZORCY, CZAS_STOPU, LOG_STARTU, MAKS_LOGU_STARTU};
use jarvo_logika_instalacji::nadzorca as rdzen_nadzorca;
use serde_json::{Map, Value};

use super::pomoc::{self, oserror_strerror};
use super::{Moduly, Otoczenie};

/// `instalator.stan_serwisu(u, ot)`: stan z kanału nadzorcy albo `(None, powód)`.
pub(super) fn stan_serwisu(u: &Uklad) -> Result<(Option<Value>, String), Blad> {
    if !u.stan.is_dir() {
        return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
    }
    match jarvo_kanal::status(u) {
        Ok(stan) => {
            let stan = if stan.is_object() {
                stan
            } else {
                let mut mapa = Map::new();
                mapa.insert("stan".to_owned(), stan);
                Value::Object(mapa)
            };
            Ok((Some(stan), String::new()))
        }
        Err(e) => {
            let tekst = e.to_string();
            let skrot: String = system::py_strip(tekst.as_str()).chars().take(160).collect();
            let opis = if skrot.is_empty() {
                instalator::nazwa_wyjatku_rdzenia(&e)
            } else {
                skrot
            };
            Ok((None, opis))
        }
    }
}

/// `nadzorca.stan_z_pliku(u)` dla statusu: pusty słownik przy braku albo uszkodzonym pliku.
pub(super) fn stan_z_pliku(u: &Uklad) -> Result<Value, Blad> {
    match jarvo_kanal::stan_z_pliku(u) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) => Ok(Value::Object(Map::new())),
        Err(_) => Ok(Value::Object(Map::new())),
    }
}

fn czy_oserror(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            *rodzaj,
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
        ),
        _ => false,
    }
}

/// `instalator.zdejmij_zatrzymanie(u, ot)`: usuwa `<stan>/zatrzymany.json`.
pub(super) fn zdejmij_zatrzymanie(u: &Uklad) -> Result<(), BladInstalatora> {
    let przerwanie = rdzen_nadzorca::BezPrzerwania;
    match rdzen_nadzorca::zdejmij_zatrzymanie(u, &przerwanie) {
        Ok(_) => Ok(()),
        Err(e) if czy_oserror(&e) => {
            let sciezka = rdzen_nadzorca::plik_zatrzymania(u);
            Err(BladInstalatora::Instalacji(format!(
                "nie zdjąłem znacznika zatrzymania {} ({}), a przy nim serwis od razu się kończy. Usuń ten plik i uruchom `jarvo up`.",
                pomoc::tekst(sciezka.as_path()),
                oserror_strerror(&e)
            )))
        }
        Err(e) => Err(BladInstalatora::Blad(e)),
    }
}

/// `instalator.oznacz_zatrzymanie(u, ot, powod)`: zapisuje znacznik trwałego zatrzymania.
pub(super) fn oznacz_zatrzymanie(u: &Uklad, powod: &str) -> Result<Option<bool>, BladInstalatora> {
    match rdzen_nadzorca::oznacz_zatrzymanie(u, powod) {
        Ok(()) => Ok(Some(true)),
        Err(e) if czy_oserror(&e) => {
            let sciezka = rdzen_nadzorca::plik_zatrzymania(u);
            Err(BladInstalatora::Instalacji(format!(
                "nie zapisałem znacznika zatrzymania {} ({}): autostart może uruchomić serwis znowu",
                pomoc::tekst(sciezka.as_path()),
                oserror_strerror(&e)
            )))
        }
        Err(e) => Err(BladInstalatora::Blad(e)),
    }
}

fn czekaj_jak_w_instalatorze(sekundy: f64) -> Result<(), BladInstalatora> {
    match pomoc::czekaj(sekundy) {
        Ok(()) => Ok(()),
        Err(Przerwanie::Blad(blad)) => Err(BladInstalatora::Blad(blad)),
        Err(Przerwanie::Przerwane) => Err(BladInstalatora::Instalacji("przerwano".to_owned())),
    }
}

/// `instalator.zatrzymaj_serwis(u, ot, powod, limit)`: stop kanałem i czekanie na koniec procesu nadzorcy.
pub(super) fn zatrzymaj_serwis(u: &Uklad, powod: &str) -> Result<bool, BladInstalatora> {
    if stan_serwisu(u).map_err(BladInstalatora::Blad)?.0.is_none() {
        return Ok(false);
    }
    let limit = CZAS_STOPU.max(rdzen_nadzorca::CZAS_ZATRZYMANIA + 10.0);
    let koniec = rdzen_nadzorca::teraz_mono() + limit;
    let powod_stop = if powod.is_empty() {
        "zatrzymanie z polecenia jarvo"
    } else {
        powod
    };
    let _ = jarvo_kanal::stop(u, limit, powod_stop);
    loop {
        let stan = stan_serwisu(u).map_err(BladInstalatora::Blad)?.0;
        let zyje = if stan.is_none() {
            match jarvo_kanal::stan_z_pliku(u) {
                Ok(v) => v.get("dziala").is_some_and(prawdziwa),
                Err(_) => false,
            }
        } else {
            true
        };
        if !zyje {
            return Ok(true);
        }
        if rdzen_nadzorca::teraz_mono() >= koniec {
            return Err(BladInstalatora::Instalacji(format!(
                "serwis nie zatrzymał się w {} s; zobacz `jarvo logs nadzorca` i spróbuj jeszcze raz.",
                limit as i64
            )));
        }
        czekaj_jak_w_instalatorze(1.0)?;
    }
}

fn env_floty(env: &HashMap<String, String>) -> HashMap<String, String> {
    env.iter()
        .filter(|(klucz, _)| jarvo_logika_instalacji::srodowisko::przechodzi(klucz.as_str()))
        .map(|(klucz, wartosc)| (klucz.clone(), wartosc.clone()))
        .collect()
}

/// `instalator.uruchom_serwis(u, ot)`: start przez autostart, gdy jest włączony i nasz, inaczej proces w tle.
pub(super) fn uruchom_serwis<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<String, BladInstalatora> {
    zdejmij_zatrzymanie(u)?;
    let argv = ot.argv_serwisu(u).map_err(BladInstalatora::Blad)?;
    let st = super::autostart::stan_autostartu(ot, u);
    let wlaczony = st.get("wlaczony").is_some_and(prawdziwa);
    let nasz = st.get("nasz").is_some_and(prawdziwa);
    let mechanizm = st
        .get("mechanizm")
        .and_then(Value::as_str)
        .is_some_and(|m| instalator::MECHANIZMY_STARTU.contains(&m));
    let autostart = wlaczony && nasz && mechanizm;
    if autostart {
        let env = ot.zmienne();
        let (ruszyl, mut powod) = super::autostart::wlacz_serwis(u, &argv, &env);
        if ruszyl {
            let koniec = rdzen_nadzorca::teraz_mono() + CZAS_NADZORCY;
            loop {
                if stan_serwisu_ok(u) {
                    return Ok("przez autostart".to_owned());
                }
                if rdzen_nadzorca::teraz_mono() >= koniec {
                    break;
                }
                czekaj_jak_w_instalatorze(1.0)?;
            }
            powod = format!("nadzorca nie otworzył kanału w {} s", CZAS_NADZORCY as i64);
        }
        let opis = if powod.is_empty() { "bez powodu" } else { powod.as_str() };
        println!("autostart nie uruchomił serwisu ({opis}): uruchamiam go w tle");
    }
    let log = u.logi.join(LOG_STARTU);
    instalator::przytnij_log(log.as_path(), MAKS_LOGU_STARTU);
    let env = env_floty(&ot.zmienne());
    let pid = pomoc::uruchom_w_tle(&argv, &env, log.as_path()).map_err(BladInstalatora::Blad)?;
    Ok(format!("w tle (PID {pid})"))
}

fn stan_serwisu_ok(u: &Uklad) -> bool {
    match stan_serwisu(u) {
        Ok((stan, _)) => stan.is_some(),
        Err(_) => false,
    }
}
