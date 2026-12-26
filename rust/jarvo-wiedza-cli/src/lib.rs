#![allow(clippy::type_complexity)] // krotki i domknięcia cechy `Operacje`: osobna nazwa typu niczego by nie wyjaśniła

//! `jarvo wiedza` i `jarvo rutyny` natywnie, bez Pythona.
//!
//! Logika poleceń i sprawdzeń jest w `jarvo_logika_wiedzy::wiedza_cli`; ta skrzynia wykonuje cechę `Operacje`
//! na wspólnym skarbcu (`jarvo_skarbiec`: skarbiec, indeks, wektory, lint, pamięć), a porządki i briefy
//! (`porzadki`, `briefy`) ma własne.

mod briefy;
mod porzadki;
mod wykonanie;
mod zapisy;

use std::collections::HashMap;

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::stan::ProgiWiedzy;
use jarvo_logika_wiedzy::wiedza_cli::{
    self, ArgumentyIndeksuj, ArgumentyKlucze, ArgumentyKompiluj, ArgumentyLint, ArgumentyPorzadki, ArgumentyRutyny,
    ArgumentyStatus,
};

use crate::wykonanie::{OtoczenieWiedzy, Wyjscie, Wykonanie};
use crate::zapisy::ZapisyWiedzy;

fn pole_str(pola: &Value, klucz: &str) -> String {
    pola.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn pole_opt_str(pola: &Value, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => Some(tekst_pythona(v)),
    }
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(prawdziwa)
}

fn pole_i64(pola: &Value, klucz: &str) -> i64 {
    match pola.get(klucz) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn pole_lista_str(pola: &Value, klucz: &str) -> Vec<String> {
    match pola.get(klucz) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// Wykonuje polecenie `wiedza ...` albo `rutyny [status|on|off]` z pól argparse.
///
/// `pola` to surowy namespace argparse (obiekt JSON): `polecenie`, `wiedza_polecenie`, `akcja`, `json` i pola
/// podpoleceń wiedzy.
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let json = pole_bool(pola, "json");
    let ot = OtoczenieWiedzy { env: env.clone() };
    let python_zastepczy = jarvo_logika_instalacji::wywolania::python_instalacji(u);
    let mut op = Wykonanie::<ZapisyWiedzy>::nowe(env.clone(), Wyjscie::Standard, ZapisyWiedzy, python_zastepczy);
    let przerwanie = || Ok::<(), Blad>(());
    let top = pole_str(pola, "polecenie");
    if top == "wiedza" || pola.get("wiedza_polecenie").is_some() {
        let wiedza = pole_str(pola, "wiedza_polecenie");
        return match wiedza.as_str() {
            "status" => wiedza_cli::polecenie_wiedza_status(u, &ArgumentyStatus { json }, &mut op),
            "doctor" => wiedza_cli::polecenie_wiedza_doctor(u, &ArgumentyStatus { json }, &ot, &mut op, &przerwanie),
            "kompiluj" => {
                let args = ArgumentyKompiluj {
                    na_sucho: pole_bool(pola, "na_sucho"),
                    limit: pole_i64(pola, "limit"),
                    json,
                    skarbiec: pole_str(pola, "skarbiec"),
                };
                wiedza_cli::polecenie_wiedza_kompiluj(u, &args, &ot, &mut op, None, &przerwanie)
            }
            "klucze" => {
                let args = ArgumentyKlucze {
                    limit: pole_i64(pola, "limit"),
                    watki: pole_i64(pola, "watki"),
                };
                wiedza_cli::polecenie_wiedza_klucze(u, &args, &ot, &mut op, None, &przerwanie)
            }
            "lint" => {
                let args = ArgumentyLint {
                    json,
                    strict: pole_bool(pola, "strict"),
                };
                wiedza_cli::polecenie_wiedza_lint(u, &args, &mut op)
            }
            "indeksuj" => {
                let args = ArgumentyIndeksuj {
                    pelny: pole_bool(pola, "pelny"),
                };
                wiedza_cli::polecenie_wiedza_indeksuj(u, &args, &mut op)
            }
            "archiwizuj" | "przenies" | "streszczenie" | "napraw-huby" | "pamiec" => {
                let mut args = ArgumentyPorzadki {
                    polecenie: wiedza.clone(),
                    sciezki: Vec::new(),
                    powod: String::new(),
                    zastapiona_przez: String::new(),
                    sciezka: String::new(),
                    folder: String::new(),
                    hub: String::new(),
                    plik: None,
                    tekst: None,
                };
                match wiedza.as_str() {
                    "archiwizuj" => {
                        args.sciezki = pole_lista_str(pola, "sciezki");
                        args.powod = pole_str(pola, "powod");
                        args.zastapiona_przez = pole_str(pola, "zastapiona_przez");
                    }
                    "przenies" => {
                        args.sciezka = pole_str(pola, "sciezka");
                        args.folder = pole_str(pola, "folder");
                    }
                    "streszczenie" => {
                        args.hub = pole_str(pola, "hub");
                        args.plik = pole_opt_str(pola, "plik");
                        if args.plik.is_none() {
                            args.tekst = pole_opt_str(pola, "tekst");
                        }
                    }
                    _ => {}
                }
                wiedza_cli::polecenie_wiedza_porzadki(u, &args, &mut op)
            }
            _ => Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieobsługiwane polecenie wiedzy: {wiedza}"),
            )),
        };
    }
    if top == "rutyny" || (top.is_empty() && pola.get("akcja").is_some()) {
        let akcja = pola.get("akcja").and_then(Value::as_str).unwrap_or("status").to_owned();
        let args = ArgumentyRutyny { akcja, json };
        return wiedza_cli::polecenie_rutyny(u, &args, &ot, &mut op, None, &przerwanie);
    }
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        "nieznane polecenie: oczekiwano wiedza albo rutyny",
    ))
}

/// Wyniki sprawdzeń dla `jarvo doctor` (`jarvo_logika_wiedzy::wiedza_cli::sprawdzenia`), bez zapisu plików.
pub fn sprawdzenia(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let env: HashMap<String, String> = std::env::vars().collect();
    let ot = OtoczenieWiedzy { env: env.clone() };
    let python_zastepczy = jarvo_logika_instalacji::wywolania::python_instalacji(u);
    let mut op = Wykonanie::<ZapisyWiedzy>::nowe(env, Wyjscie::Cisza, ZapisyWiedzy, python_zastepczy);
    let przerwanie = || Ok::<(), Blad>(());
    wiedza_cli::sprawdzenia(u, &ot, &mut op, &przerwanie)
}

/// `jarvo wiedza status` bez JSON: `(kod wyjścia, przechwycone stdout i stderr)`.
pub fn status(u: &Uklad) -> Result<(i64, String), Blad> {
    let env: HashMap<String, String> = std::env::vars().collect();
    let python_zastepczy = jarvo_logika_instalacji::wywolania::python_instalacji(u);
    let mut op = Wykonanie::<ZapisyWiedzy>::nowe(
        env,
        Wyjscie::Przechwyc { bufor: Vec::new() },
        ZapisyWiedzy,
        python_zastepczy,
    );
    let args = ArgumentyStatus { json: false };
    let kod = wiedza_cli::polecenie_wiedza_status(u, &args, &mut op)?;
    Ok((i64::from(kod), op.przechwycone()))
}

/// Progi kompilacji skarbca (`wiedza/wiedza.py`): noc, spokój i wiek najstarszego szkicu.
pub fn progi(_u: &Uklad) -> Result<ProgiWiedzy, Blad> {
    Ok(ProgiWiedzy {
        noc: jarvo_skarbiec::skarbiec::KOMPILACJA_NOC,
        spokoj_s: jarvo_skarbiec::skarbiec::SZKIC_SPOKOJ_S,
        najstarszy_s: jarvo_skarbiec::skarbiec::SZKIC_NAJSTARSZY_S,
    })
}
