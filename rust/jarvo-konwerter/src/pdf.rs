//! PDF: strony na obrazy (hayro) i obrazy na strony (pdf-writer).

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{self, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use pdf_writer::{Content, Filter, Finish, Name, Rect, Ref};

use crate::obrazy::{self, Obraz};
use crate::{Opcje, Wynik};

fn otworz(d: Vec<u8>) -> Wynik<Pdf> {
    // biblioteka umie odtworzyć spis uciętego pliku, ale stronom brakuje wtedy zdjęć albo tekstu
    let koniec = &d[d.len().saturating_sub(4096)..];
    if d.starts_with(b"%PDF") && !koniec.windows(9).any(|x| x == b"startxref") {
        return zly!(
            "PDF jest ucięty: brakuje końca pliku",
            "the PDF is truncated: the end of the file is missing"
        );
    }
    match Pdf::new(d) {
        Ok(p) if p.pages().is_empty() => zly!("PDF nie ma ani jednej strony", "the PDF has no pages"),
        Ok(p) => Ok(p),
        Err(LoadPdfError::Decryption(_)) => zly!(
            "PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie i spróbuj jeszcze raz",
            "the PDF is password-protected: remove the protection and try again"
        ),
        Err(LoadPdfError::Invalid) => zly!("PDF jest uszkodzony albo ucięty", "the PDF is damaged or truncated"),
    }
}

pub(crate) fn stron(d: &[u8]) -> Wynik<u32> {
    Ok(otworz(d.to_vec())?.pages().len() as u32)
}

pub(crate) fn na_obrazy(d: &[u8], na: &str, opt: &Opcje) -> Wynik<Vec<(u32, Vec<u8>)>> {
    if na != "png" && na != "jpg" {
        return nie!("stron PDF nie zapisuję jako {na}", "cannot save PDF pages as {na}");
    }
    let pdf = otworz(d.to_vec())?;
    let brak = Arc::new(AtomicBool::new(false));
    let b = Arc::clone(&brak);
    let ust = InterpreterSettings {
        warning_sink: Arc::new(move |_| b.store(true, Ordering::Relaxed)),
        ..Default::default()
    };
    let skala = opt.dpi.unwrap_or(150).clamp(36, 600) as f32 / 72.0;
    let (cache, rs) = (RenderCache::new(), RenderSettings::default());
    let mut o = Vec::new();
    for (i, s) in pdf.pages().iter().enumerate() {
        let nr = i as u32 + 1;
        if opt.strony.as_ref().is_some_and(|v| !v.contains(&nr)) {
            continue;
        }
        let b = s.intersected_crop_box();
        let (w, h) = s.render_dimensions();
        if !(b.width() > 0.0 && b.height() > 0.0 && w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
            return zly!(
                "strona {nr} w PDF ma błędny rozmiar",
                "page {nr} in the PDF has an invalid size"
            );
        }
        let (pw, ph) = ((w * skala).round().max(1.0), (h * skala).round().max(1.0));
        obrazy::sprawdz_wymiary(pw as u64, ph as u64)?;
        if pw > 65000.0 || ph > 65000.0 {
            return zly!(
                "strona PDF jest za duża na obraz: zmniejsz --dpi",
                "the PDF page is too large for an image: lower --dpi"
            );
        }
        // biblioteka obcina ułamek piksela, więc skala z małym zapasem daje dokładnie pw × ph
        let p = render(
            s,
            &cache,
            &ust,
            &rs,
            &PixmapSettings {
                x_scale: (pw + 0.01) / w,
                y_scale: (ph + 0.01) / h,
                bg_color: WHITE,
            },
        );
        if brak.load(Ordering::Relaxed) {
            return nie!(
                "strona {nr} ma czcionkę albo obraz, którego nie umiem narysować",
                "page {nr} has a font or an image that cannot be drawn"
            );
        }
        let (w, h) = (u32::from(p.width()), u32::from(p.height()));
        // tło jest białe i kryjące, więc kolory są nieprzemnożone
        let px = p.data_as_u8_slice().to_vec();
        let mut ob = Obraz::z_rgba(w, h, px, None)?;
        ob.zmniejsz(opt.skala)?;
        o.push((nr, obrazy::zapisz(&ob, na, opt.jakosc.unwrap_or(90))?));
    }
    if o.is_empty() {
        return zly!("PDF nie ma wybranych stron", "the PDF does not have the selected pages");
    }
    Ok(o)
}

fn spakuj(d: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(d);
    e.finish().unwrap_or_default()
}

/// Dane obrazu na stronę i czy to JPEG: zrzut albo rysunek bez strat, a zdjęcie, które bez strat byłoby ponad cztery razy
/// większe, jako JPEG.
fn na_strone(ob: &Obraz) -> Wynik<(Vec<u8>, bool)> {
    let bez_strat = spakuj(ob.na_bialym().as_raw());
    if bez_strat.len() > 200_000 {
        let bez_profilu = Obraz {
            ob: ob.na_bialym().into(),
            icc: None,
            surowy_jpg: None,
        };
        if let Ok(jpg) = obrazy::zapisz(&bez_profilu, "jpg", 92)
            && bez_strat.len() / 4 > jpg.len()
        {
            return Ok((jpg, true));
        }
    }
    Ok((bez_strat, false))
}

/// Ustawienie obrazu na stronie pw × ph tak, jak każe obrót z EXIF.
fn macierz(obrot: u8, pw: f32, ph: f32) -> [f32; 6] {
    // miejsce piksela na stronie: x = x0 + xu·u + xv·v, y tak samo; u i v to położenie w obrazie od lewej i od góry
    let [x0, xu, xv, y0, yu, yv] = match obrot {
        2 => [1.0, -1.0, 0.0, 0.0, 0.0, 1.0],
        3 => [1.0, -1.0, 0.0, 1.0, 0.0, -1.0],
        4 => [0.0, 1.0, 0.0, 1.0, 0.0, -1.0],
        5 => [0.0, 0.0, 1.0, 0.0, 1.0, 0.0],
        6 => [1.0, 0.0, -1.0, 0.0, 1.0, 0.0],
        7 => [1.0, 0.0, -1.0, 1.0, -1.0, 0.0],
        8 => [0.0, 0.0, 1.0, 1.0, -1.0, 0.0],
        _ => [0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };
    // PDF liczy od dołu strony i od dołu obrazu
    [
        xu * pw,
        -yu * ph,
        -xv * pw,
        yv * ph,
        (x0 + xv) * pw,
        (1.0 - y0 - yv) * ph,
    ]
}

/// Jedna strona na obraz, w wymiarach obrazu przy `dpi`. JPEG bez zmian wchodzi do środka bajt w bajt.
pub(crate) fn z_obrazow(v: &[(&[u8], Obraz)], opt: &Opcje) -> Wynik<Vec<u8>> {
    let pkt = 72.0 / opt.dpi.unwrap_or(150).max(1) as f32;
    let mut pdf = pdf_writer::Pdf::new();
    let (kat, drzewo) = (Ref::new(1), Ref::new(2));
    let id = |i: usize, k: i32| Ref::new(3 + i as i32 * 4 + k);
    pdf.catalog(kat).pages(drzewo);
    pdf.pages(drzewo)
        .kids((0..v.len()).map(|i| id(i, 0)))
        .count(v.len() as i32);
    let mut wlozone = Vec::with_capacity(v.len());
    for (i, (d, ob)) in v.iter().enumerate() {
        let (w, h) = (ob.ob.width(), ob.ob.height());
        let (pw, ph) = (w as f32 * pkt, h as f32 * pkt);
        let mut s = pdf.page(id(i, 0));
        s.media_box(Rect::new(0.0, 0.0, pw, ph))
            .parent(drzewo)
            .contents(id(i, 1));
        s.resources().x_objects().pair(Name(b"O"), id(i, 2));
        s.finish();
        // JPEG w skali szarości ma jeden kanał: bezpieczniej zapisać go od nowa
        let surowy = ob.surowy_jpg.filter(|_| kanaly_jpg(d) == Some(3));
        let (dane, jpg) = match surowy {
            Some(_) => (bez_metadanych(d), true),
            None => na_strone(ob)?,
        };
        let obrot = surowy.unwrap_or(1);
        let mut c = Content::new();
        c.transform(macierz(obrot, pw, ph)).x_object(Name(b"O"));
        pdf.stream(id(i, 1), &c.finish());
        // w środku leży obraz sprzed obrotu
        let (w, h) = if obrot >= 5 { (h, w) } else { (w, h) };
        if let Some(p) = &ob.icc {
            let p = spakuj(p);
            pdf.icc_profile(id(i, 3), &p).n(3).filter(Filter::FlateDecode);
        }
        let mut x = pdf.image_xobject(id(i, 2), &dane);
        x.filter(if jpg { Filter::DctDecode } else { Filter::FlateDecode });
        x.width(w as i32).height(h as i32).bits_per_component(8);
        if ob.icc.is_some() {
            x.color_space().icc_based(id(i, 3));
        } else {
            x.color_space().device_rgb();
        }
        x.finish();
        wlozone.push((dane, w, h));
    }
    let o = pdf.finish();
    sprawdz(&o, &wlozone)?;
    Ok(o)
}

/// PDF czytany od nowa: tyle stron, ile obrazów, a na każdej ten sam obraz bajt w bajt.
fn sprawdz(o: &[u8], wlozone: &[(Vec<u8>, u32, u32)]) -> Wynik<()> {
    let n = otworz(o.to_vec())?;
    if n.pages().len() != wlozone.len() {
        return zly!(
            "kontrola: PDF ma inną liczbę stron niż obrazów",
            "check: the PDF has a different number of pages than images"
        );
    }
    for (s, (dane, w, h)) in n.pages().iter().zip(wlozone) {
        let x = hayro_syntax::object::Name::new(b"O").and_then(|k| s.resources().get_x_object(&k));
        let dobrze = x.is_some_and(|x| {
            let wym = |k: &[u8]| x.dict().get::<u32>(k);
            x.raw_data().as_ref() == dane && wym(b"Width") == Some(*w) && wym(b"Height") == Some(*h)
        });
        if !dobrze {
            return zly!(
                "kontrola: PDF ma inny obraz niż źródło",
                "check: the PDF has a different image than the source"
            );
        }
    }
    Ok(())
}

/// Segmenty nagłówka JPEG aż do danych obrazu: (znacznik, początek, koniec).
fn segmenty(d: &[u8]) -> impl Iterator<Item = (u8, usize, usize)> {
    let mut p = 2;
    std::iter::from_fn(move || {
        while d.get(p) == Some(&0xFF) && d.get(p + 1) == Some(&0xFF) {
            p += 1;
        }
        let (z, a, b) = (*d.get(p + 1)?, *d.get(p + 2)?, *d.get(p + 3)?);
        let k = p + 2 + (usize::from(a) << 8 | usize::from(b));
        if d[p] != 0xFF || z == 0xDA || k > d.len() {
            return None;
        }
        let od = p;
        p = k;
        Some((z, od, k))
    })
}

fn kanaly_jpg(d: &[u8]) -> Option<u8> {
    segmenty(d)
        .find(|(z, _, _)| matches!(z, 0xC0..=0xC2))
        .and_then(|(_, od, _)| d.get(od + 9).copied())
}

/// JPEG bez EXIF (miejsce, telefon), opisów i miniatur; obraz bajt w bajt.
fn bez_metadanych(d: &[u8]) -> Vec<u8> {
    let mut o = d[..2].to_vec();
    let mut kon = 2;
    for (z, od, k) in segmenty(d) {
        // APP0 (JFIF) i APP14 (Adobe) mówią, jak czytać kolory
        if !matches!(z, 0xE1..=0xED | 0xEF | 0xFE) {
            o.extend_from_slice(&d[od..k]);
        }
        kon = k;
    }
    o.extend_from_slice(&d[kon..]);
    o
}
