//! Polecenia lokalnego panelu i wtyczki zgód. Nie należą do protokołu MCP.
use crate::zgoda::{self, BladZgody};
use serde_json::{Value, json};
use std::io;
use std::path::Path;

fn wykonaj(p: &Value) -> Result<Value, BladZgody> {
    let napis = |pole: &str| {
        p[pole]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| BladZgody::Wartosc(format!("brak pola {pole}")))
    };
    let metoda = napis("metoda")?;
    match metoda {
        "zadanie" => {
            let zadanie = std::env::var("HERMES_KANBAN_TASK").unwrap_or_default();
            let tresc = zgoda::tresc_karty(zadanie.trim(), None);
            return Ok(json!(!zgoda::zgoda_z_tresci(tresc.as_deref()).is_empty()));
        }
        "prosba" => return Ok(json!(zgoda::prosba_platnosci(p["tekst"].as_str()))),
        "posrednik" => return Ok(json!(zgoda::posrednik(Some(napis("odbiorca")?)))),
        "decyzja" => return zgoda::parsuj_json_python(napis("tekst")?),
        _ => {}
    }
    let dane = Path::new(napis("dane")?);
    match metoda {
        "przekazanie" => Ok(json!(zgoda::zgody_do_przekazania(dane)?)),
        "zgoda" => Ok(json!(zgoda::zgoda_platnosci(dane, Some(napis("odbiorca")?), None))),
        "zrodlo" => Ok(json!(zgoda::zgoda_ze_zrodla(dane, napis("zrodlo")?)?)),
        "zapis" => {
            let ts = p["prosba_at"].as_f64().ok_or(BladZgody::NieaktualnaProsba)?;
            let odmowa = p["odmowa"]
                .as_bool()
                .ok_or_else(|| BladZgody::Wartosc("brak decyzji".into()))?;
            Ok(Value::Object(zgoda::zapisz_zgode_platnosci(
                dane,
                napis("kwota")?,
                napis("odbiorca")?,
                napis("zrodlo")?,
                None,
                Some(ts),
                napis("adresat")?,
                odmowa,
            )?))
        }
        _ => Err(BladZgody::Wartosc("nieznana metoda".into())),
    }
}

pub(crate) fn main() -> i32 {
    let Ok(p) = serde_json::from_reader(io::stdin().lock()) else {
        return 64;
    };
    match wykonaj(&p) {
        Ok(w) => {
            if serde_json::to_writer(io::stdout().lock(), &w).is_ok() {
                0
            } else {
                74
            }
        }
        Err(BladZgody::RozstrzygnietaProsba) => 10,
        Err(BladZgody::NieaktualnaProsba) => 11,
        Err(BladZgody::Wartosc(_)) => 65,
        Err(BladZgody::Io(_)) => 74,
    }
}
