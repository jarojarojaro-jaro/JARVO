//! Styki koloru dla przeniesionych obliczeń (edytor::kolor_*).

use std::path::Path;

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

pub fn kolor_norm(raw: &Value) -> Option<Map<String, Value>> {
    let dane = edytor::dane_z_json(raw);
    let wynik = edytor::kolor_norm(Some(&dane))?;
    let v = edytor::json_z_dane(&wynik);
    v.as_object().cloned()
}

pub fn kolor_lut(raw: &Value, n: usize, plugin_dir: &Path) -> Result<Option<Vec<(f64, f64, f64)>>, Blad> {
    let dane = edytor::dane_z_json(raw);
    let ctx = kontekst(plugin_dir);
    Ok(edytor::kolor_lut(Some(&dane), n, &ctx))
}

pub fn kolor_lancuch(raw: &Value, sdr: &str, bok: i64, etykieta: &str, plugin_dir: &Path) -> Result<String, Blad> {
    let dane = edytor::dane_z_json(raw);
    let ctx = kontekst(plugin_dir);
    edytor::kolor_lancuch(Some(&dane), sdr, bok, etykieta, &ctx)
}

pub fn kolor_cube_tekst(lut: &[(f64, f64, f64)], n: usize, tytul: &str) -> String {
    edytor::kolor_cube_tekst(lut, n, tytul)
}
