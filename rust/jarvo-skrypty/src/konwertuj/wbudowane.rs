//! Zamiany wbudowane w program (skrzynia `jarvo-konwerter`): działają od razu, bez programów i bibliotek z zewnątrz.

use std::fs;
use std::path::{Path, PathBuf};

use jarvo_konwerter::{Powod, Skala};

use super::formaty::{MAX_STRON, Opcje, Rozmiar, parse_rozmiar, strony_lista};
use super::narzedzia::{Blad, dolacz, zapisz_dane};
use super::pdf::strony_z_numerami;

pub const SILNIK: &str = "wbudowany";

/// Tańsze niż każdy program z zewnątrz, więc ta sama zamiana idzie najpierw tędy.
pub fn krawedzie() -> Vec<(String, String, f64)> {
    jarvo_konwerter::pary().map(|(a, b)| (a.to_owned(), b.to_owned(), 0.8)).collect()
}

fn opcje(opt: &Opcje, strony: Option<Vec<u32>>) -> Result<jarvo_konwerter::Opcje, Powod> {
    let skala = match parse_rozmiar(opt.rozmiar.as_deref()).map_err(|e| Powod::Zly(e.0))? {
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
    fs::read(p).map_err(|e| Powod::Zly(format!("nie mogę odczytać {}: {e}", p.to_string_lossy())))
}

/// `Powod::Nie` znaczy: plik jest dobry, ale tej odmiany nie umiemy, więc niech spróbuje inny silnik.
pub fn zamien(src: &Path, dst: &Path, z: &str, na: &str, opt: &Opcje, tmp: &Path) -> Result<Vec<PathBuf>, Powod> {
    let d = czytaj(src)?;
    let zly = |e: Blad| Powod::Zly(e.0);
    if z != "pdf" {
        let o = jarvo_konwerter::zamien(&d, z, na, &opcje(opt, None)?)?;
        zapisz_dane(dst, &o).map_err(zly)?;
        return Ok(vec![dst.to_path_buf()]);
    }
    let liczba = i64::from(jarvo_konwerter::stron_pdf(&d)?);
    let lista = strony_lista(opt.strony.as_deref(), Some(liczba)).map_err(zly)?;
    if lista.is_none() && liczba > MAX_STRON {
        return Err(Powod::Zly(format!("PDF ma {liczba} stron: wybierz strony (--strony 1-20).")));
    }
    let strony = lista.map(|l| l.into_iter().filter_map(|n| u32::try_from(n).ok()).collect());
    let mut pary = Vec::new();
    for (nr, dane) in jarvo_konwerter::strony_pdf(&d, na, &opcje(opt, strony)?)? {
        let p = dolacz(tmp, &format!("wbudowany-{nr:05}.{na}"));
        zapisz_dane(&p, &dane).map_err(zly)?;
        pary.push((i64::from(nr), p));
    }
    strony_z_numerami(pary, dst).map_err(zly)
}

/// Obrazy (ścieżka, format) jako strony jednego PDF.
pub fn obrazy_do_pdf(srcs: &[(PathBuf, String)], dst: &Path, opt: &Opcje) -> Result<(), Powod> {
    let mut pliki = Vec::with_capacity(srcs.len());
    for (p, z) in srcs {
        pliki.push((czytaj(p)?, z.clone()));
    }
    let o = jarvo_konwerter::obrazy_do_pdf(&pliki, &opcje(opt, None)?)?;
    zapisz_dane(dst, &o).map_err(|e| Powod::Zly(e.0))
}

pub fn otwiera_obraz(fmt: &str) -> bool {
    jarvo_konwerter::pary().any(|(a, b)| a == fmt && a != "pdf" && b == "pdf")
}
