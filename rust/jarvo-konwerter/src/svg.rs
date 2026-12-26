//! SVG na obraz (resvg) z czcionkami systemu, bez plików i adresów spoza SVG.

use std::sync::atomic::{AtomicBool, Ordering};

use resvg::{tiny_skia, usvg};
use usvg::{Font, FontData, FontKey, FontResolver};

use crate::Wynik;
use crate::obrazy::{MAKS_PIKSELI, Obraz, Skala};

/// Czcionki systemu; pamięta, czy jakiegoś znaku nie było czym narysować.
struct Czcionki {
    system: usvg::FontdbResolver,
    brak: AtomicBool,
}

impl FontResolver for Czcionki {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        let k = self.system.select_font(font);
        self.brak.fetch_or(k.is_none(), Ordering::Relaxed);
        k
    }
    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        let k = self.system.select_fallback(c, font, used);
        self.brak.fetch_or(
            k.is_none_or(|k| used.contains(&k)) && !c.is_control(),
            Ordering::Relaxed,
        );
        k
    }
    fn load(&self, key: FontKey) -> Option<FontData> {
        self.system.load(key)
    }
}

pub(crate) fn czytaj(d: &[u8], skala: Option<Skala>) -> Wynik<Obraz> {
    let czcionki = Czcionki {
        system: usvg::FontdbResolver::system(),
        brak: AtomicBool::new(false),
    };
    let obcy = AtomicBool::new(false);
    let mut resolvers = usvg::Resolvers {
        font: &czcionki,
        ..Default::default()
    };
    resolvers.image_href.resolve_string = Box::new(|_, _, _| {
        obcy.store(true, Ordering::Relaxed);
        None
    });
    let opt = usvg::Options {
        font_family: "sans-serif".to_owned(),
        ..Default::default()
    };
    if d.windows(14).any(|x| x == b"<foreignObject") {
        return nie!(
            "SVG ma w środku kawałek strony HTML (foreignObject), którego nie narysuję",
            "the SVG contains a piece of an HTML page (foreignObject), which cannot be drawn"
        );
    }
    let drzewo = match usvg::Tree::from_data(d, &opt, &resolvers) {
        Ok(t) => t,
        Err(e) => return zly!("SVG jest uszkodzony: {e}", "the SVG is damaged: {e}"),
    };
    drop(resolvers);
    if czcionki.brak.into_inner() {
        return zly!(
            "SVG ma tekst, do którego na tym komputerze nie ma czcionki",
            "the SVG has text for which this computer has no font"
        );
    }
    if obcy.into_inner() {
        return zly!(
            "SVG pokazuje obrazek z innego pliku albo z internetu: wstaw go do środka SVG",
            "the SVG shows an image from another file or the internet: embed it in the SVG"
        );
    }
    let (w0, h0) = (f64::from(drzewo.size().width()), f64::from(drzewo.size().height()));
    let (mut w, mut h) = (w0.round().max(1.0), h0.round().max(1.0));
    if let Some(s) = skala {
        let (a, b) = s.wymiary(w as u32, h as u32);
        (w, h) = (f64::from(a), f64::from(b));
    }
    // ogromne rysunki (plakaty) mieszczą się w limicie zamiast odmowy
    let k = (16384.0 / w.max(h))
        .min((MAKS_PIKSELI as f64 / (w * h)).sqrt())
        .min(1.0);
    (w, h) = ((w * k).floor().max(1.0), (h * k).floor().max(1.0));
    let Some(mut p) = tiny_skia::Pixmap::new(w as u32, h as u32) else {
        return zly!("SVG ma złe wymiary", "the SVG has wrong dimensions");
    };
    resvg::render(
        &drzewo,
        tiny_skia::Transform::from_scale((w / w0) as f32, (h / h0) as f32),
        &mut p.as_mut(),
    );
    if p.pixels().iter().all(|x| x.alpha() == 0) {
        return zly!("z SVG wyszedł pusty obraz", "the SVG produced an empty image");
    }
    let px = p.pixels().iter().flat_map(|x| {
        let c = x.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    Obraz::z_rgba(w as u32, h as u32, px.collect(), None)
}
