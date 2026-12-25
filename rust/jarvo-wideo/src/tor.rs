//! Tor koloru (`edytor::kolor_*`) dla wołających, którzy trzymają grade jako JSON.

use serde_json::{Map, Value};

use jarvo_fundament::blad::Blad;

use crate::edytor::{self, Kontekst, dane_z_json};

fn mapa(dane: &edytor::Dane) -> Option<Map<String, Value>> {
    match edytor::json_z_dane(dane) {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

pub fn kolor_norm(raw: &Value) -> Option<Map<String, Value>> {
    mapa(&edytor::kolor_norm(Some(&dane_z_json(raw)))?)
}

pub fn kolor_klucz(raw: &Value, ctx: &Kontekst) -> Option<String> {
    edytor::kolor_klucz(Some(&dane_z_json(raw)), ctx)
}

pub fn kolor_wejscie(raw: &Value, sdr: &str) -> String {
    edytor::kolor_wejscie(Some(&dane_z_json(raw)), sdr)
}

pub fn kolor_lut(raw: &Value, n: usize, ctx: &Kontekst) -> Option<edytor::Lut3D> {
    edytor::kolor_lut(Some(&dane_z_json(raw)), n, ctx)
}

pub fn kolor_lancuch(raw: &Value, sdr: &str, bok: i64, etykieta: &str, ctx: &Kontekst) -> Result<String, Blad> {
    edytor::kolor_lancuch(Some(&dane_z_json(raw)), sdr, bok, etykieta, ctx)
}

pub fn kolor_look_domyslne(nazwa: &str, ctx: &Kontekst) -> Map<String, Value> {
    mapa(&edytor::kolor_look_domyslne(nazwa, ctx)).unwrap_or_default()
}

pub(crate) fn kolor_z_lookiem(
    grade: &Map<String, Value>,
    nazwa: &str,
    sila: Option<f64>,
    ctx: &Kontekst,
) -> Map<String, Value> {
    let dane = dane_z_json(&Value::Object(grade.clone()));
    mapa(&edytor::kolor_z_lookiem(Some(&dane), nazwa, sila, ctx)).unwrap_or_default()
}

pub(crate) fn kolor_lut_png(grade: &Map<String, Value>, n: usize, ctx: &Kontekst) -> Vec<u8> {
    edytor::kolor_lut_png(Some(&dane_z_json(&Value::Object(grade.clone()))), n, ctx)
}

pub fn kolor_scopes_vf(raw: &Value, sdr: &str, ctx: &Kontekst) -> Result<String, Blad> {
    edytor::kolor_scopes_vf(Some(&dane_z_json(raw)), sdr, ctx)
}
