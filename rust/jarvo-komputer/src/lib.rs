//! Polecenie `jarvo komputer` natywnie: przeglądarka Jarva, karta płatnicza w sejfie konfiguracji, hasła kont,
//! ustawienia, stan i sterowanie usługą Komputera. Logika jest w `jarvo_logika_komputera::komputer`; ta skrzynia parsuje
//! argumenty parserem `jarvo_argumenty::delegowane::parsuj_komputer` i daje adaptery systemowe (kanał usługi,
//! nadzorca przez `jarvo-kanal`, procesy, terminal, zegar).

mod kanal;
mod system;

use serde_json::Value;

use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::cli::WynikParsowania;

use crate::system::Zaleznosci;

/// Polecenie `jarvo komputer`: argumenty po nazwie `komputer`.
pub fn polecenie(u: &Uklad, argv: &[String]) -> Result<i32, Blad> {
    let mut pelne = Vec::with_capacity(argv.len() + 1);
    pelne.push("komputer".to_owned());
    pelne.extend(argv.iter().cloned());
    let (argumenty, reszta) = match jarvo_argumenty::delegowane::parsuj_komputer(argv)? {
        WynikParsowania::SystemExit(kod) => return Ok(kod.unwrap_or(2)),
        WynikParsowania::Ok { argumenty, reszta } => (argumenty, reszta),
    };
    if !reszta.is_empty() {
        if let Some(kod) = jarvo_argumenty::delegowane::pomoc(&pelne) {
            return Ok(kod);
        }
        return Ok(2);
    }
    let pola = match argumenty.jako_any().downcast_ref::<jarvo_argumenty::Argumenty>() {
        Some(argumenty) => argumenty.pola.clone(),
        None => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "parser komputera zwrócił nieznany typ argumentów",
            ));
        }
    };
    if pola.get("akcja").and_then(Value::as_str).is_none() {
        if let Some(kod) = jarvo_argumenty::delegowane::pomoc(&pelne) {
            return Ok(kod);
        }
        return Ok(2);
    }
    jarvo_logika_komputera::komputer::polecenie(u, &pola, &Zaleznosci)
}
