//! Styk eksportu z torem koloru `jarvo_wideo::edytor`: katalogi looków panelu i komunikaty błędów.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use jarvo_fundament::blad::Blad;
use jarvo_wideo::edytor::{self, Kontekst, dane_z_json};
use regex::Regex;
use serde_json::Value;

use super::util::tekst_sciezki;

static KATALOG_WTYCZKI: OnceLock<PathBuf> = OnceLock::new();

/// Katalog wtyczki z `router(home)` (do biblioteki looków).
pub fn ustaw_katalog_wtyczki(p: PathBuf) {
    let _ = KATALOG_WTYCZKI.set(p);
}

pub fn kontekst() -> Kontekst {
    Kontekst::nowy(KATALOG_WTYCZKI.get().expect("katalog wtyczki z routera"))
}

/// `_kolor_looki_wideografa` z `plugin_api.py`: dopisz katalog `looki` profilu Wideografa do `JARVO_LOOKI`.
pub fn kolor_looki_wideografa(home: &Path, plugin_dir: &Path) {
    let Some(looki) = crate::jarvo_bin::katalog_lookow_wideografa(home, plugin_dir) else {
        return;
    };
    let sep = if cfg!(windows) { ';' } else { ':' };
    let obecne = std::env::var("JARVO_LOOKI").unwrap_or_default();
    let mut lista: Vec<String> = Vec::new();
    for p in obecne.split(sep) {
        if !p.is_empty() && !lista.iter().any(|x| x == p) {
            lista.push(p.to_owned());
        }
    }
    let nowy = tekst_sciezki(&looki);
    if !lista.contains(&nowy) {
        lista.push(nowy);
    }
    let sep_tekst = if cfg!(windows) { ";" } else { ":" };
    let wynik = lista.join(sep_tekst);
    if std::env::var("JARVO_LOOKI").ok().as_deref() != Some(wynik.as_str()) {
        // SAFETY: wywoływane raz przy tworzeniu routera, przed wątkami roboczymi; w Pythonie ta sama zmiana przy imporcie.
        unsafe {
            std::env::set_var("JARVO_LOOKI", wynik.as_str());
        }
    }
}

static HEX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9A-Fa-f]{6}(?:\n)?\z").expect("wzorzec HEX"));

pub fn hex_match(s: &str) -> bool {
    HEX_RE.is_match(s)
}

/// Nieudany zapis LUT ma w eksporcie własny komunikat, reszta to błędy samego grade'u.
fn blad_koloru(e: Blad) -> String {
    match e {
        Blad::System { zrodlo, .. } => {
            format!("Nie udało się zapisać kolorów filmu: {zrodlo} / Could not save the film colors: {zrodlo}")
        }
        inny => inny.to_string(),
    }
}

pub fn kolor_norm(raw: &Value) -> Option<Value> {
    jarvo_wideo::tor::kolor_norm(raw).map(Value::Object)
}

pub fn kolor_lut_plik(raw: &Value) -> Result<Option<PathBuf>, String> {
    edytor::kolor_lut_plik(Some(&dane_z_json(raw)), None, &kontekst()).map_err(blad_koloru)
}

pub fn kolor_lancuch(raw: Option<&Value>, sdr: &str, bok: i64, etykieta: &str) -> Result<String, String> {
    edytor::kolor_lancuch(raw.map(dane_z_json).as_ref(), sdr, bok, etykieta, &kontekst()).map_err(blad_koloru)
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn nieudany_zapis_lut_to_blad() {
        let t = tempfile::tempdir().unwrap();
        let ctx = Kontekst::nowy(t.path());
        // Plik w miejscu katalogu: zapisać się nie da na żadnym systemie i z żadnymi prawami.
        let zajete = t.path().join("zajete");
        std::fs::write(&zajete, "").unwrap();
        let kolor = dane_z_json(&json!({"ekspozycja": 0.5}));
        let blad = blad_koloru(edytor::kolor_lut_plik(Some(&kolor), Some(&zajete), &ctx).unwrap_err());
        assert!(blad.contains("Nie udało się") && blad.contains("Could not"), "{blad}");
        assert!(!blad.contains("zajete"), "{blad}");
    }
}
