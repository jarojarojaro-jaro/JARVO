//! Zamiany plików wbudowane w Jarva: obrazy, SVG, PSD, PDF, modele 3D, napisy i czcionki bez programów z zewnątrz.
//!
//! Format wejścia rozpoznaje zawartość pliku, nie końcówka. Każdy wynik jest czytany od nowa i porównywany
//! z tym, co miało powstać; gdy się nie zgadza, wychodzi błąd z powodem, nigdy pusty albo zły plik.

/// `Err(Powod::Zly)` z treścią po polsku i po angielsku.
macro_rules! zly {
    ($pl:literal, $en:literal $(, $a:expr)* $(,)?) => {
        Err($crate::Powod::Zly($crate::Tekst { pl: format!($pl $(, $a)*), en: format!($en $(, $a)*) }))
    };
}

/// `Err(Powod::Nie)` z treścią po polsku i po angielsku.
macro_rules! nie {
    ($pl:literal, $en:literal $(, $a:expr)* $(,)?) => {
        Err($crate::Powod::Nie($crate::Tekst { pl: format!($pl $(, $a)*), en: format!($en $(, $a)*) }))
    };
}

mod bryly;
mod czcionki;
mod meshopt;
mod napisy;
mod obrazy;
mod pdf;
mod psd;
mod svg;

pub use obrazy::{Skala, jpeg_rgb};

/// Komunikat dla człowieka w obu językach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tekst {
    pub pl: String,
    pub en: String,
}

/// Dlaczego nie ma wyniku.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Powod {
    /// Plik jest uszkodzony albo nie da się z niego zrobić tego wyniku: inny program też nie pomoże.
    Zly(Tekst),
    /// Plik jest dobry, ale tej odmiany nie umiemy: warto spróbować innym programem.
    Nie(Tekst),
}

impl Powod {
    pub fn tekst(self) -> Tekst {
        let (Self::Zly(t) | Self::Nie(t)) = self;
        t
    }
}

pub(crate) type Wynik<T> = Result<T, Powod>;

#[derive(Debug, Clone, Default)]
pub struct Opcje {
    pub skala: Option<Skala>,
    /// 1 do 100, domyślnie 85.
    pub jakosc: Option<u8>,
    /// Rozdzielczość stron PDF, domyślnie 150.
    pub dpi: Option<u32>,
    /// Strony PDF od 1; bez tego wszystkie.
    pub strony: Option<Vec<u32>>,
}

/// Formaty czytane i zapisywane jako obraz.
const OBRAZY_Z: &[&str] = &[
    "jpg", "png", "webp", "gif", "bmp", "tiff", "ico", "tga", "ppm", "qoi", "psd", "svg",
];
const OBRAZY_NA: &[&str] = &[
    "jpg", "png", "webp", "gif", "bmp", "tiff", "ico", "tga", "ppm", "qoi", "pdf",
];
const NAPISY: &[&str] = &["srt", "vtt", "ass"];
const CZCIONKI: &[(&str, &str)] = &[
    ("ttf", "woff2"),
    ("otf", "woff2"),
    ("woff", "woff2"),
    ("woff", "ttf"),
    ("woff", "otf"),
    ("woff2", "ttf"),
    ("woff2", "otf"),
];

/// Pary (z, na), które ten moduł robi sam.
pub fn pary() -> impl Iterator<Item = (&'static str, &'static str)> {
    let mnoz = |a: &'static [&'static str], b: &'static [&'static str]| {
        a.iter().flat_map(move |x| b.iter().map(move |y| (*x, *y)))
    };
    mnoz(OBRAZY_Z, OBRAZY_NA)
        .chain(mnoz(NAPISY, NAPISY).filter(|(a, b)| a != b))
        .chain(mnoz(&["glb"], &["stl", "obj"]))
        .chain(mnoz(&["pdf"], &["png", "jpg"]))
        .chain(CZCIONKI.iter().copied())
}

/// Zamienia plik `d` (format z końcówki: `z`) na `na`; strony PDF daje [`strony_pdf`].
pub fn zamien(d: &[u8], z: &str, na: &str, opt: &Opcje) -> Result<Vec<u8>, Powod> {
    if d.is_empty() {
        return zly!("plik jest pusty", "the file is empty");
    }
    if NAPISY.contains(&na) {
        return napisy::zamien(d, na);
    }
    if CZCIONKI.iter().any(|(_, b)| *b == na) {
        return czcionki::zamien(d, na);
    }
    if d.starts_with(b"glTF") || z == "glb" {
        return bryly::zamien(d, na);
    }
    let ob = obrazy::czytaj(d, z, opt.skala)?;
    if na == "pdf" {
        return pdf::z_obrazow(&[(d, ob)], opt);
    }
    obrazy::zapisz(&ob, na, opt.jakosc.unwrap_or(85))
}

/// Liczba stron PDF.
pub fn stron_pdf(d: &[u8]) -> Result<u32, Powod> {
    pdf::stron(d)
}

/// Strony PDF jako obrazy PNG albo JPG: (numer strony, plik).
pub fn strony_pdf(d: &[u8], na: &str, opt: &Opcje) -> Result<Vec<(u32, Vec<u8>)>, Powod> {
    pdf::na_obrazy(d, na, opt)
}

/// Obrazy jako kolejne strony jednego PDF: (zawartość, format z końcówki).
pub fn obrazy_do_pdf(pliki: &[(Vec<u8>, String)], opt: &Opcje) -> Result<Vec<u8>, Powod> {
    let mut v = Vec::with_capacity(pliki.len());
    for (d, z) in pliki {
        v.push((d.as_slice(), obrazy::czytaj(d, z, opt.skala)?));
    }
    pdf::z_obrazow(&v, opt)
}
