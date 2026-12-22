//! Pomocnicze odpowiedniki funkcji Pythona używane przez przeniesione obliczenia koloru.

use std::path::Path;

pub(crate) fn max_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return b;
    }
    if b.is_nan() || a >= b {
        a
    } else {
        b
    }
}

pub(crate) fn min_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return b;
    }
    if b.is_nan() || a <= b {
        a
    } else {
        b
    }
}

pub(crate) fn round_f64(x: f64, n: usize) -> f64 {
    crate::edytor::zaokraglij(x, n)
}

pub(crate) fn round_int(x: f64) -> Option<i64> {
    if !x.is_finite() {
        return None;
    }
    Some(crate::edytor::zaokraglij_do_int(x))
}

pub(crate) fn str_sciezki(p: &Path) -> String {
    crate::edytor::tekst_sciezki(p)
}

pub(crate) fn nazwa_pliku(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(crate) fn stem_pythona(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
