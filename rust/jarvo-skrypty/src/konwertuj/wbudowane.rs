//! Zamiany wbudowane w program (skrzynia `jarvo-konwerter`): działają od razu, bez programów i bibliotek z zewnątrz.

use std::fs;
use std::path::{Path, PathBuf};

use jarvo_konwerter::Skala;

use super::formaty::{MAX_STRON, Opcje, Rozmiar, parse_rozmiar, strony_lista};
use super::narzedzia::{Blad, angielski, dolacz, zapisz_dane};
use super::pdf::strony_z_numerami;

pub(crate) const SILNIK: &str = "wbudowany";

/// [`jarvo_konwerter::Powod`] w języku właściciela.
pub(crate) enum Powod {
    Zly(String),
    Nie(String),
}

impl From<jarvo_konwerter::Powod> for Powod {
    fn from(p: jarvo_konwerter::Powod) -> Self {
        let rodzaj = if matches!(p, jarvo_konwerter::Powod::Zly(_)) { Self::Zly } else { Self::Nie };
        let t = p.tekst();
        rodzaj(if angielski() { t.en } else { t.pl })
    }
}

impl From<Blad> for Powod {
    fn from(b: Blad) -> Self {
        Self::Zly(b.0)
    }
}

/// Tańsze niż każdy program z zewnątrz, więc ta sama zamiana idzie najpierw tędy.
pub(crate) fn krawedzie() -> Vec<(String, String, f64)> {
    jarvo_konwerter::pary().map(|(a, b)| (a.to_owned(), b.to_owned(), 0.8)).collect()
}

fn opcje(opt: &Opcje, strony: Option<Vec<u32>>) -> Result<jarvo_konwerter::Opcje, Powod> {
    let skala = match parse_rozmiar(opt.rozmiar.as_deref())? {
        None => None,
        Some(Rozmiar::Dluzszy(n)) => Some(Skala::Dluzszy(n as u32)),
        Some(Rozmiar::Krotszy(n)) => Some(Skala::Krotszy(n as u32)),
        Some(Rozmiar::Proc(p)) => Some(Skala::Procent(p)),
        Some(Rozmiar::Pole(w, h)) => Some(Skala::Pole(w as u32, h as u32)),
    };
    Ok(jarvo_konwerter::Opcje {
        skala,
        jakosc: opt.jakosc.map(|j| j as u8),
        dpi: u32::try_from(opt.dpi).ok(),
        strony,
    })
}

fn czytaj(p: &Path) -> Result<Vec<u8>, Powod> {
    fs::read(p).map_err(|e| Powod::Zly(dw!("nie mogę odczytać {}: {e}", "cannot read {}: {e}", p.to_string_lossy())))
}

/// `Powod::Nie` znaczy: plik jest dobry, ale tej odmiany nie umiemy, więc niech spróbuje inny silnik.
pub(crate) fn zamien(src: &Path, dst: &Path, z: &str, na: &str, opt: &Opcje, tmp: &Path) -> Result<Vec<PathBuf>, Powod> {
    let d = czytaj(src)?;
    if z != "pdf" {
        let o = jarvo_konwerter::zamien(&d, z, na, &opcje(opt, None)?)?;
        zapisz_dane(dst, &o)?;
        return Ok(vec![dst.to_path_buf()]);
    }
    let liczba = i64::from(jarvo_konwerter::stron_pdf(&d)?);
    let lista = strony_lista(opt.strony.as_deref(), Some(liczba))?;
    if lista.is_none() && liczba > MAX_STRON {
        return Err(Powod::Zly(dw!("PDF ma {liczba} stron: wybierz strony (--strony 1-20).", "The PDF has {liczba} pages: choose pages (--strony 1-20).")));
    }
    let strony = lista.map(|l| l.into_iter().filter_map(|n| u32::try_from(n).ok()).collect());
    let mut pary = Vec::new();
    for (nr, dane) in jarvo_konwerter::strony_pdf(&d, na, &opcje(opt, strony)?)? {
        let p = dolacz(tmp, &format!("wbudowany-{nr:05}.{na}"));
        zapisz_dane(&p, &dane)?;
        pary.push((i64::from(nr), p));
    }
    Ok(strony_z_numerami(pary, dst)?)
}

/// Obrazy (ścieżka, format) jako strony jednego PDF.
pub(crate) fn obrazy_do_pdf(srcs: &[(PathBuf, String)], dst: &Path, opt: &Opcje) -> Result<(), Powod> {
    let mut pliki = Vec::with_capacity(srcs.len());
    for (p, z) in srcs {
        pliki.push((czytaj(p)?, z.clone()));
    }
    let o = jarvo_konwerter::obrazy_do_pdf(&pliki, &opcje(opt, None)?)?;
    Ok(zapisz_dane(dst, &o)?)
}

pub(crate) fn otwiera_obraz(fmt: &str) -> bool {
    jarvo_konwerter::pary().any(|(a, b)| a == fmt && a != "pdf" && b == "pdf")
}
