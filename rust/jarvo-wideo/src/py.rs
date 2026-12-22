//! Pomocnicze odpowiedniki funkcji Pythona używane przez przeniesione obliczenia koloru.

use std::path::Path;

pub fn max_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        b
    } else if b.is_nan() {
        a
    } else if a >= b {
        a
    } else {
        b
    }
}

pub fn min_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        b
    } else if b.is_nan() {
        a
    } else if a <= b {
        a
    } else {
        b
    }
}

pub fn round_f64(x: f64, n: usize) -> f64 {
    crate::edytor::zaokraglij(x, n)
}

pub fn round_int(x: f64) -> Option<i64> {
    if !x.is_finite() {
        return None;
    }
    Some(crate::edytor::zaokraglij_do_int(x))
}

pub fn str_sciezki(p: &Path) -> String {
    crate::edytor::tekst_sciezki(p)
}

pub fn nazwa_pliku(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn stem_pythona(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn parsuj_json_tekst(tekst: &str) -> Option<serde_json::Value> {
    jarvo_rdzen::profiles_eksperyment::parsuj_json(tekst).ok()
}
