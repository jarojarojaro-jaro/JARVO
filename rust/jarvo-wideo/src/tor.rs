//! Styki koloru dla przeniesionych obliczeń (edytor::kolor_*).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_rdzen::blad::Blad;

use crate::edytor::{self, Kontekst};
use crate::util;

fn kontekst(plugin_dir: &Path) -> Kontekst {
    let plik = plugin_dir.join("edytor.py");
    if plugin_dir.as_os_str().is_empty() {
        util::kontekst_edytora()
    } else {
        Kontekst::nowy(plugin_dir.to_path_buf(), plik)
    }
}

pub(crate) fn kolor_norm(raw: &Value) -> Option<Map<String, Value>> {
    let dane = edytor::dane_z_json(raw);
    let wynik = edytor::kolor_norm(Some(&dane))?;
    let v = edytor::json_z_dane(&wynik);
    v.as_object().cloned()
}

pub(crate) fn kolor_lut(raw: &Value, n: usize, plugin_dir: &Path) -> Option<edytor::Lut3D> {
    let dane = edytor::dane_z_json(raw);
    let ctx = kontekst(plugin_dir);
    edytor::kolor_lut(Some(&dane), n, &ctx)
}

pub(crate) fn kolor_lancuch(
    raw: &Value,
    sdr: &str,
    bok: i64,
    etykieta: &str,
    plugin_dir: &Path,
) -> Result<String, Blad> {
    let dane = edytor::dane_z_json(raw);
    let ctx = kontekst(plugin_dir);
    edytor::kolor_lancuch(Some(&dane), sdr, bok, etykieta, &ctx)
}

pub(crate) fn kolor_cube_tekst(lut: &[(f64, f64, f64)], n: usize, tytul: &str) -> String {
    edytor::kolor_cube_tekst(lut, n, tytul)
}

pub(crate) fn kolor_look_plik(nazwa: &str, plugin_dir: &Path) -> Option<PathBuf> {
    let ctx = kontekst(plugin_dir);
    edytor::kolor_look_plik(nazwa, &ctx)
}

pub(crate) fn kolor_look_domyslne(nazwa: &str, plugin_dir: &Path) -> Map<String, Value> {
    let ctx = kontekst(plugin_dir);
    let wynik = edytor::kolor_look_domyslne(nazwa, &ctx);
    edytor::json_z_dane(&wynik)
        .as_object()
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn kolor_z_lookiem(
    grade: &Map<String, Value>,
    nazwa: &str,
    sila: Option<f64>,
    plugin_dir: &Path,
) -> Map<String, Value> {
    let raw = Value::Object(grade.clone());
    let dane = edytor::dane_z_json(&raw);
    let ctx = kontekst(plugin_dir);
    let wynik = edytor::kolor_z_lookiem(Some(&dane), nazwa, sila, &ctx);
    edytor::json_z_dane(&wynik)
        .as_object()
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn kolor_lut_png(grade: &Map<String, Value>, n: usize, plugin_dir: &Path) -> Vec<u8> {
    let raw = Value::Object(grade.clone());
    let dane = edytor::dane_z_json(&raw);
    let ctx = kontekst(plugin_dir);
    edytor::kolor_lut_png(Some(&dane), n, &ctx)
}

pub(crate) fn kolor_scopes_vf(
    grade: &Map<String, Value>,
    sdr: &str,
    plugin_dir: &Path,
) -> Result<String, Blad> {
    let raw = Value::Object(grade.clone());
    let dane = edytor::dane_z_json(&raw);
    let ctx = kontekst(plugin_dir);
    edytor::kolor_scopes_vf(Some(&dane), sdr, &ctx)
}
