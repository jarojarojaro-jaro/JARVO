//! Panel Jarva: rozpoznanie właściciela portu, czekanie na start i komunikat o obcym programie.

use std::path::Path;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, system};
use jarvo_logika_instalacji::cli::BladInstalatora;
use jarvo_logika_instalacji::instalator::{self, CZAS_NADZORCY, CZAS_PANELU};
use serde_json::Value;

use super::pomoc;
use super::{Moduly, Otoczenie};

/// `instalator.stan_panelu(u, ot)`: `nasz`, `brak` albo `obcy` z opisem.
pub(super) fn stan_panelu<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<(String, String), Blad> {
    let env = ot.zmienne();
    let port = instalator::port_panelu_env(Some(&env));
    let url = format!("http://127.0.0.1:{port}/api/status");
    let odp = pomoc::zapytaj_http(url.as_str(), 2.0)?;
    let Some((kod, tresc)) = odp else {
        return Ok(("brak".to_owned(), "brak odpowiedzi".to_owned()));
    };
    if kod >= 500 {
        return Ok(("brak".to_owned(), format!("HTTP {kod}")));
    }
    let poprawny = kod == 200 && tresc.as_object().is_some_and(|m| m.contains_key("version"));
    if !poprawny {
        let przyczyna = if kod != 0 {
            format!("/api/status: HTTP {kod}")
        } else {
            "odpowiedź spoza HTTP".to_owned()
        };
        return Ok((
            "obcy".to_owned(),
            format!("program, który nie odpowiada jak panel Hermesa ({przyczyna})"),
        ));
    }
    if let Some(dom) = tresc
        .get("hermes_home")
        .and_then(Value::as_str)
        .filter(|s| !system::py_strip(s).is_empty())
    {
        if instalator::ten_sam_katalog(Path::new(dom), u.dane.as_path()).map_err(pomoc::z_blad_i)? {
            return Ok(("nasz".to_owned(), String::new()));
        }
        return Ok(("obcy".to_owned(), format!("panel innego Hermesa (HERMES_HOME {dom})")));
    }
    let plik_id = u.dane.join("install_id");
    let nasz_id = match przenosne::czytaj_tekst(plik_id.as_path(), Kodowanie::Utf8, 10) {
        Ok(tekst) => system::py_strip(tekst.as_str()).to_lowercase(),
        Err(Blad::System { .. }) => String::new(),
        Err(e) => return Err(e),
    };
    let ich_id = tresc
        .get("install_id")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    if !nasz_id.is_empty() && system::py_strip(ich_id.as_str()).to_lowercase() == nasz_id {
        return Ok(("nasz".to_owned(), String::new()));
    }
    Ok((
        "obcy".to_owned(),
        "panel Hermesa, który nie podaje HERMES_HOME (np. za bramką logowania)".to_owned(),
    ))
}

/// `instalator.opis_obcego_portu(port, opis, ot)`: kto trzyma port panelu i jak go zwolnić.
pub(super) fn opis_obcego_portu<M: Moduly>(ot: &Otoczenie<M>, port: i64, opis: &str) -> Result<String, Blad> {
    let s = pomoc::sluchacz(port, &ot.zmienne())?;
    let kto = match &s {
        Some((pid, nazwa)) => format!("{nazwa} (PID {pid})"),
        None => "inny program".to_owned(),
    };
    let wsl = if s
        .as_ref()
        .is_some_and(|(_, nazwa)| nazwa.to_lowercase().contains("wslrelay"))
    {
        " To port przekazany z WSL: zwykle stara flota Jarvo z Dockerem."
    } else {
        ""
    };
    Ok(format!(
        "port {port} na 127.0.0.1 trzyma {kto}: {opis}.{wsl} Panel Jarva na nim nie wstanie. Zamknij ten program \
         albo daj Jarvu inny port: ustaw JARVO_PANEL_PORT (np. 9129) i uruchom polecenie instalacji jeszcze raz \
         (instalacja zapamięta port)."
    ))
}

fn czekaj_instalatora(sekundy: f64) -> Result<(), BladInstalatora> {
    match pomoc::czekaj(sekundy) {
        Ok(()) => Ok(()),
        Err(jarvo_logika_instalacji::cli::Przerwanie::Blad(blad)) => Err(BladInstalatora::Blad(blad)),
        Err(jarvo_logika_instalacji::cli::Przerwanie::Przerwane) => {
            Err(BladInstalatora::Instalacji("przerwano".to_owned()))
        }
    }
}

/// `instalator.czekaj_na_panel(u, ot, log, limit)`: czeka, aż odpowie panel TEJ instalacji.
pub(super) fn czekaj_na_panel<M: Moduly>(ot: &Otoczenie<M>, u: &Uklad) -> Result<String, BladInstalatora> {
    let env = ot.zmienne();
    let adres = instalator::adres_panelu_env(Some(&env));
    let start = jarvo_logika_instalacji::nadzorca::teraz_mono();
    let mut ostatni = 0i64;
    let mut bez_serwisu: Option<f64> = None;
    loop {
        let (stan, opis) = stan_panelu(ot, u).map_err(BladInstalatora::Blad)?;
        if stan == "nasz" {
            return Ok(adres);
        }
        if stan == "obcy" {
            let port = instalator::port_panelu_env(Some(&env));
            let tekst = opis_obcego_portu(ot, port, opis.as_str()).map_err(BladInstalatora::Blad)?;
            return Err(BladInstalatora::Instalacji(tekst));
        }
        let teraz = jarvo_logika_instalacji::nadzorca::teraz_mono();
        let (serwis, powod) = super::nadzorca::stan_serwisu(u).map_err(BladInstalatora::Blad)?;
        if serwis.is_none() {
            if bez_serwisu.is_none() {
                bez_serwisu = Some(teraz);
            }
            if teraz - bez_serwisu.unwrap_or(teraz) >= CZAS_NADZORCY {
                return Err(BladInstalatora::Instalacji(format!(
                    "serwis Jarva nie działa ({powod}), więc panel {adres} nie wstanie. Zobacz `jarvo logs \
                     serwis-start` i `jarvo logs nadzorca`, potem uruchom `jarvo up`."
                )));
            }
        } else {
            bez_serwisu = None;
            let panel = instalator::usluga_nadzorcy(serwis.as_ref(), "panel");
            if panel.get("stan").and_then(Value::as_str) == Some("postoj") {
                let kod = panel
                    .get("ostatni_kod")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let powod_panel = panel
                    .get("powod")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "bez powodu".to_owned());
                return Err(BladInstalatora::Instalacji(format!(
                    "nadzorca zatrzymał panel (kod {kod}: {powod_panel}). Zobacz `jarvo logs panel`, popraw \
                     przyczynę, potem `jarvo down` i `jarvo up`."
                )));
            }
        }
        let minelo = teraz - start;
        if minelo >= CZAS_PANELU {
            return Err(BladInstalatora::Instalacji(format!(
                "panel {adres} nie odpowiada po {} s ({opis}). Sprawdź `jarvo status` i `jarvo logs panel`, potem \
                 uruchom `jarvo panel` jeszcze raz.",
                CZAS_PANELU as i64
            )));
        }
        let przedzial = (minelo as i64) / 15;
        if przedzial > ostatni {
            ostatni = przedzial;
            println!("    czekam na panel… {} s", minelo as i64);
        }
        czekaj_instalatora(1.0)?;
    }
}
