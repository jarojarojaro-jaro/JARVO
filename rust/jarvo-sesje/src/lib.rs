#![allow(clippy::type_complexity)] // domknięcia i krotki cech silnika jednej tury: osobna nazwa typu niczego by nie wyjaśniła

//! Sesje omp, silniki jednej tury i polecenia `sesja`, `oddaj`, `przed-restartem` bez Pythona.
//!
//! Publiczne wejście to [`polecenie`] z układem katalogów, słownikiem środowiska, polami argparse i resztą argumentów.

mod limity;
mod mapa;
mod ochrona;
mod silnik;
mod swiat;
mod wiedza;

use std::collections::HashMap;

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::sesje_omp;

use crate::swiat::SwiatNatywny;

/// Wykonuje polecenie Jarva `sesja`, `oddaj` albo `przed-restartem` na podanym układzie i środowisku.
///
/// `pola` to namespace argparse (`polecenie`, `klucz`, `akcja`, `tekst`), a `reszta` to argumenty po `--`.
pub fn polecenie(
    u: &Uklad,
    env: &HashMap<String, String>,
    pola: &Value,
    reszta: &[String],
) -> Result<i32, jarvo_fundament::Blad> {
    let sw = SwiatNatywny::nowy(u.clone(), env.clone());
    let nazwa = pola.get("polecenie").and_then(Value::as_str).unwrap_or("");
    match nazwa {
        "sesja" => {
            let klucz = pola
                .get("klucz")
                .filter(|v| !v.is_null())
                .map(tekst_pythona)
                .unwrap_or_default();
            let akcja = pola.get("akcja").and_then(Value::as_str);
            sesje_polecenie_sesja(&sw, u, akcja, &klucz, reszta)
        }
        // Panel czyta wiadomość z polecenia narzędzia bash; z komórki `eval` nie dotarłaby do właściciela.
        "oddaj" if env.contains_key("PI_TOOL_BRIDGE_SESSION") => {
            eprintln!(
                "jarvo oddaj: właściciel NIE dostał tej wiadomości, bo poszła z narzędzia eval; \
                 powtórz to samo polecenie narzędziem bash"
            );
            Ok(2)
        }
        "oddaj" => {
            let tekst: Vec<String> = match pola.get("tekst") {
                Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
                Some(Value::Null) | None => Vec::new(),
                Some(v) => vec![tekst_pythona(v)],
            };
            sesje_omp::polecenie_oddaj(&sw, &tekst, reszta)
        }
        "przed-restartem" => sesje_omp::polecenie_przed_restartem(&sw, u),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie sesji: {nazwa}"),
        )),
    }
}

fn sesje_polecenie_sesja(
    sw: &SwiatNatywny,
    u: &Uklad,
    akcja: Option<&str>,
    klucz: &str,
    reszta: &[String],
) -> Result<i32, Blad> {
    sesje_omp::polecenie_sesja(sw, u, akcja, klucz, reszta)
}
