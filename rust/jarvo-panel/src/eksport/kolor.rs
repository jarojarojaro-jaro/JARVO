//! Katalog looków Wideografa w `JARVO_LOOKI`.

use std::path::Path;

use jarvo_fundament::sciezka::tekst_sciezki;

/// `_kolor_looki_wideografa` z `plugin_api.py`: dopisz katalog `looki` profilu Wideografa do `JARVO_LOOKI`.
pub(crate) fn kolor_looki_wideografa(home: &Path, plugin_dir: &Path) {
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
