//! Katalogi looków panelu dla toru koloru z `jarvo_wideo::edytor`.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use jarvo_wideo::edytor::Kontekst;
use regex::Regex;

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
