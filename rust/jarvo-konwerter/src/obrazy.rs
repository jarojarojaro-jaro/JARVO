//! Obrazy: odczyt z obrotem i profilem kolorów, zmniejszanie, zapis i kontrola wyniku.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Rgb, RgbImage, RgbaImage};
use pic_scale::{ImageSize, ImageStore, ImageStoreMut, PicScaleError, Resampling, ResamplingFunction, Scaler};
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::{Wynik, psd, svg};

pub(crate) const MAKS_PIKSELI: u64 = 64_000_000;

/// Docelowy rozmiar; nigdy nie powiększa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skala {
    Dluzszy(u32),
    Krotszy(u32),
    Procent(f64),
    Pole(u32, u32),
}

impl Skala {
    pub(crate) fn wymiary(self, w: u32, h: u32) -> (u32, u32) {
        let (wf, hf) = (f64::from(w), f64::from(h));
        let k = match self {
            Self::Dluzszy(n) => f64::from(n) / wf.max(hf),
            Self::Krotszy(n) => f64::from(n) / wf.min(hf),
            Self::Procent(p) => p / 100.0,
            Self::Pole(a, b) => (f64::from(a) / wf).min(f64::from(b) / hf),
        }
        .min(1.0);
        let r = |x: f64| (x * k).round_ties_even().max(1.0) as u32;
        (r(wf), r(hf))
    }
}

/// RGB albo RGBA po 8 bitów, już obrócony; `icc` tylko, gdy opisuje kolory RGB.
pub(crate) struct Obraz {
    pub ob: DynamicImage,
    pub icc: Option<Vec<u8>>,
    /// Niezmienione zdjęcie JPEG RGB i jego obrót z EXIF (1 do 8): do PDF idzie bez ponownej kompresji.
    pub surowy_jpg: Option<u8>,
}

pub(crate) fn sprawdz_wymiary(w: u64, h: u64) -> Wynik<()> {
    if w == 0 || h == 0 {
        return zly!("obraz ma zerowy wymiar", "the image has zero size");
    }
    if w.checked_mul(h).is_none_or(|n| n > MAKS_PIKSELI) {
        return zly!(
            "obraz {w}×{h} jest za duży (limit 64 mln pikseli)",
            "the {w}×{h} image is too large (limit: 64 million pixels)"
        );
    }
    Ok(())
}

/// Profil ICC zostaje tylko dla wyniku RGB.
fn profil_rgb(icc: Option<Vec<u8>>) -> Option<Vec<u8>> {
    icc.filter(|p| p.get(16..20) == Some(b"RGB "))
}

impl Obraz {
    pub(crate) fn z_rgba(w: u32, h: u32, px: Vec<u8>, icc: Option<Vec<u8>>) -> Wynik<Self> {
        match RgbaImage::from_raw(w, h, px) {
            Some(o) => Ok(Self {
                ob: bez_alfy(o),
                icc: profil_rgb(icc),
                surowy_jpg: None,
            }),
            None => zly!("obraz ma złe wymiary", "the image has wrong dimensions"),
        }
    }

    pub(crate) fn zmniejsz(&mut self, skala: Option<Skala>) -> Wynik<()> {
        let (w, h) = (self.ob.width(), self.ob.height());
        let (nw, nh) = skala.map_or((w, h), |s| s.wymiary(w, h));
        if (nw, nh) == (w, h) {
            return Ok(());
        }
        let skaler = Scaler::new(ResamplingFunction::Lanczos3);
        let (z, na) = (
            ImageSize::new(w as usize, h as usize),
            ImageSize::new(nw as usize, nh as usize),
        );
        let nowy = match &self.ob {
            DynamicImage::ImageRgba8(o) => skaler
                .plan_rgba_resampling(z, na, true)
                .and_then(|p| przeskaluj::<4>(&*p, o, z, na))
                .map(|v| RgbaImage::from_raw(nw, nh, v).map(Into::into)),
            o => skaler
                .plan_rgb_resampling(z, na)
                .and_then(|p| przeskaluj::<3>(&*p, o.as_bytes(), z, na))
                .map(|v| RgbImage::from_raw(nw, nh, v).map(Into::into)),
        };
        let Ok(Some(nowy)) = nowy else {
            return zly!("nie udało się zmniejszyć obrazu", "could not resize the image");
        };
        self.ob = nowy;
        self.surowy_jpg = None;
        Ok(())
    }

    /// Przezroczyste miejsca na białym tle.
    pub(crate) fn na_bialym(&self) -> RgbImage {
        let DynamicImage::ImageRgba8(o) = &self.ob else {
            return self.ob.to_rgb8();
        };
        RgbImage::from_fn(o.width(), o.height(), |x, y| {
            let p = o.get_pixel(x, y).0;
            let a = u32::from(p[3]);
            let c = |v: u8| ((u32::from(v) * a + 255 * (255 - a) + 127) / 255) as u8;
            Rgb([c(p[0]), c(p[1]), c(p[2])])
        })
    }
}

/// Pełne krycie nie potrzebuje kanału przezroczystości.
fn przeskaluj<const N: usize>(
    plan: &Resampling<u8, N>,
    d: &[u8],
    z: ImageSize,
    na: ImageSize,
) -> Result<Vec<u8>, PicScaleError> {
    let mut o = vec![0; na.width * na.height * N];
    plan.resample(
        &ImageStore::borrow(d, z.width, z.height)?,
        &mut ImageStoreMut::borrow(&mut o, na.width, na.height)?,
    )?;
    Ok(o)
}

fn bez_alfy(o: RgbaImage) -> DynamicImage {
    if o.as_raw().as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        DynamicImage::ImageRgba8(o).into_rgb8().into()
    } else {
        o.into()
    }
}

fn format(z: &str) -> Option<ImageFormat> {
    Some(match z {
        "jpg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "tga" => ImageFormat::Tga,
        "ppm" => ImageFormat::Pnm,
        "qoi" => ImageFormat::Qoi,
        _ => return None,
    })
}

/// Obraz z pliku, już zmniejszony do `skala`; SVG od razu rysowany w tym rozmiarze.
pub(crate) fn czytaj(d: &[u8], z: &str, skala: Option<Skala>) -> Wynik<Obraz> {
    if z == "svg" && !d.starts_with(b"\x89PNG") {
        return svg::czytaj(d, skala);
    }
    let mut ob = rastrowy(d, z)?;
    ob.zmniejsz(skala)?;
    Ok(ob)
}

fn rastrowy(d: &[u8], z: &str) -> Wynik<Obraz> {
    if d.starts_with(b"8BPS") {
        return psd::czytaj(d);
    }
    let Some(f) = image::guess_format(d).ok().or_else(|| format(z)) else {
        return nie!("nie rozpoznaję formatu obrazu", "unknown image format");
    };
    if animowany(d, f) {
        return nie!("obraz jest animowany", "the image is animated");
    }
    if f == ImageFormat::Jpeg {
        return jpg(d);
    }
    if f == ImageFormat::Png && !caly_png(d) {
        return zly!("obraz jest ucięty", "the image is truncated");
    }
    let mut r = ImageReader::with_format(Cursor::new(d), f);
    r.no_limits(); // rozmiar pilnujemy sami, zanim powstanie bufor
    let blad = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => nie!(
            "tej odmiany obrazu nie umiem przeczytać",
            "this kind of image is not supported"
        ),
        _ => zly!(
            "obraz jest uszkodzony albo ucięty ({e})",
            "the image is damaged or truncated ({e})"
        ),
    };
    let mut dek = match r.into_decoder() {
        Ok(x) => x,
        Err(e) => return blad(e),
    };
    let (w, h) = dek.dimensions();
    sprawdz_wymiary(u64::from(w), u64::from(h))?;
    let icc = profil_rgb(dek.icc_profile().ok().flatten());
    let obrot = dek.orientation().unwrap_or(Orientation::NoTransforms);
    let mut ob = match DynamicImage::from_decoder(dek) {
        Ok(x) => x,
        Err(e) => return blad(e),
    };
    ob.apply_orientation(obrot);
    let ob = if ob.color().has_alpha() {
        bez_alfy(ob.into_rgba8())
    } else {
        ob.into_rgb8().into()
    };
    Ok(Obraz {
        ob,
        icc,
        surowy_jpg: None,
    })
}

/// JPEG z pikseli RGB (zrzut ekranu): zwykły zapis bez biblioteki systemowej.
pub fn jpeg_rgb(px: &[u8], w: u16, h: u16, jakosc: u8) -> Result<Vec<u8>, String> {
    let mut b = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut b, jakosc);
    e.set_optimized_huffman_tables(true);
    e.encode(px, w, h, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| e.to_string())?;
    Ok(b)
}

/// Ścisły odczyt JPEG: ucięty plik to błąd, a nie obraz z szarym dołem.
fn jpg(d: &[u8]) -> Wynik<Obraz> {
    let opcje = DecoderOptions::default()
        .set_strict_mode(true)
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(65535)
        .set_max_height(65535);
    let mut dek = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(d), opcje);
    let blad = |e: zune_jpeg::errors::DecodeErrors| {
        zly!(
            "obraz jest uszkodzony albo ucięty ({e})",
            "the image is damaged or truncated ({e})"
        )
    };
    if let Err(e) = dek.decode_headers() {
        return blad(e);
    }
    let (w, h) = dek.dimensions().unwrap_or_default();
    sprawdz_wymiary(w as u64, h as u64)?;
    let rgb = matches!(dek.input_colorspace(), Some(ColorSpace::YCbCr | ColorSpace::RGB));
    let obrot = dek
        .exif()
        .and_then(|e| Orientation::from_exif_chunk(e))
        .unwrap_or(Orientation::NoTransforms);
    let icc = profil_rgb(dek.icc_profile()).filter(|_| rgb);
    let px = match dek.decode() {
        Ok(p) => p,
        Err(e) => return blad(e),
    };
    let Some(o) = RgbImage::from_raw(w as u32, h as u32, px) else {
        return zly!("obraz ma nietypowe kolory", "the image has unusual colors");
    };
    let mut ob = DynamicImage::from(o);
    ob.apply_orientation(obrot);
    Ok(Obraz {
        ob,
        icc,
        surowy_jpg: rgb.then_some(obrot.to_exif()),
    })
}

/// PNG ma wszystkie części aż do IEND.
fn caly_png(d: &[u8]) -> bool {
    let mut p = 8;
    while let Some(&[a, b, c, e, ref nazwa @ ..]) = d.get(p..p + 8) {
        if nazwa == b"IEND" {
            return true;
        }
        p += 12 + u32::from_be_bytes([a, b, c, e]) as usize;
    }
    false
}

/// Więcej niż jedna klatka: taki obraz nie może po cichu stracić ruchu.
fn animowany(d: &[u8], f: ImageFormat) -> bool {
    use image::AnimationDecoder;
    match f {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(d))
            .is_ok_and(|x| x.into_frames().take(2).filter(Result::is_ok).count() > 1),
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(d)).is_ok_and(|x| x.has_animation()),
        ImageFormat::Png => {
            image::codecs::png::PngDecoder::new(Cursor::new(d)).is_ok_and(|x| x.is_apng().unwrap_or(false))
        }
        _ => false,
    }
}

pub(crate) fn zapisz(o: &Obraz, na: &str, jakosc: u8) -> Wynik<Vec<u8>> {
    match koduj(o, na, jakosc, false) {
        // stratny zapis za bardzo psuje mały, kolorowy albo zaszumiony obraz: drugi raz dokładniej
        Err(_) if na == "jpg" || na == "webp" => koduj(o, na, jakosc.max(92), true),
        w => w,
    }
}

/// `dokladnie`: JPG z pełnymi barwami, WebP bez strat.
fn koduj(o: &Obraz, na: &str, jakosc: u8, dokladnie: bool) -> Wynik<Vec<u8>> {
    let mut b = Vec::new();
    // (obraz, który ma być w pliku; największa średnia różnica przy kontroli)
    let (wzor, tolerancja) = match na {
        "jpg" => (DynamicImage::from(o.na_bialym()), 8.0),
        "webp" => (o.ob.clone(), 12.0),
        "bmp" | "ppm" => (o.na_bialym().into(), 0.0),
        "ico" => (ikona(&o.ob), 0.0),
        "gif" => (o.ob.clone(), 16.0),
        _ => (o.ob.clone(), 0.0),
    };
    let (w, h, typ) = (wzor.width(), wzor.height(), wzor.color().into());
    let px = wzor.as_bytes();
    let icc = o.icc.clone();
    let zapis = match na {
        "jpg" => {
            if w > 65500 || h > 65500 {
                return zly!(
                    "JPG nie mieści obrazu szerszego albo wyższego niż 65500 pikseli",
                    "JPG cannot hold an image wider or taller than 65500 pixels"
                );
            }
            let mut e = jpeg_encoder::Encoder::new(&mut b, jakosc);
            if dokladnie {
                e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
            }
            e.set_progressive(true);
            e.set_optimized_huffman_tables(true);
            icc.map_or(Ok(()), |p| e.add_icc_profile(&p))
                .and_then(|()| e.encode(px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb))
                .map_err(|e| e.to_string())
        }
        "webp" => {
            if w > 16383 || h > 16383 {
                return zly!(
                    "WebP nie mieści obrazu szerszego albo wyższego niż 16383 piksele",
                    "WebP cannot hold an image wider or taller than 16383 pixels"
                );
            }
            webp_z_profilem(&wzor, jakosc, dokladnie, icc.as_deref()).map(|x| b = x)
        }
        "png" => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            let mut e = PngEncoder::new_with_quality(&mut b, CompressionType::Default, FilterType::Adaptive);
            icc.map_or(Ok(()), |p| e.set_icc_profile(p).map_err(|e| e.to_string()))
                .and_then(|()| e.write_image(px, w, h, typ).map_err(|e| e.to_string()))
        }
        "tiff" => {
            let mut e = image::codecs::tiff::TiffEncoder::new(Cursor::new(&mut b));
            icc.map_or(Ok(()), |p| e.set_icc_profile(p).map_err(|e| e.to_string()))
                .and_then(|()| e.write_image(px, w, h, typ).map_err(|e| e.to_string()))
        }
        _ => match format(na) {
            Some(f) => wzor.write_to(&mut Cursor::new(&mut b), f).map_err(|e| e.to_string()),
            None => return nie!("nie zapisuję obrazu jako {na}", "cannot save an image as {na}"),
        },
    };
    if let Err(e) = zapis {
        return zly!("nie udało się zapisać obrazu ({e})", "could not save the image ({e})");
    }
    sprawdz(&wzor, &b, na, tolerancja)?;
    Ok(b)
}

fn webp_z_profilem(ob: &DynamicImage, jakosc: u8, bez_strat: bool, icc: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let uklad = if ob.color().has_alpha() {
        webp::PixelLayout::Rgba
    } else {
        webp::PixelLayout::Rgb
    };
    let w = webp::Encoder::new(ob.as_bytes(), uklad, ob.width(), ob.height())
        .encode_simple(bez_strat, f32::from(jakosc))
        .map_err(|e| format!("{e:?}"))?;
    let Some(p) = icc else {
        return Ok(w.to_vec());
    };
    // profil kolorów wymaga nagłówka rozszerzonego: RIFF, VP8X, ICCP, potem to, co dał koder
    let mut srodek: &[u8] = &w[12..];
    if srodek.starts_with(b"VP8X") {
        srodek = &srodek[18..];
    }
    let mut o = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
    o.extend_from_slice(&[0x20 | if ob.color().has_alpha() { 0x10 } else { 0 }, 0, 0, 0]);
    o.extend_from_slice(&(ob.width() - 1).to_le_bytes()[..3]);
    o.extend_from_slice(&(ob.height() - 1).to_le_bytes()[..3]);
    o.extend_from_slice(b"ICCP");
    o.extend_from_slice(&(p.len() as u32).to_le_bytes());
    o.extend_from_slice(p);
    if p.len() % 2 == 1 {
        o.push(0);
    }
    o.extend_from_slice(srodek);
    let n = (o.len() - 8) as u32;
    o[4..8].copy_from_slice(&n.to_le_bytes());
    Ok(o)
}

/// Ikona jest kwadratowa, najwyżej 256 pikseli, z przezroczystym dopełnieniem.
fn ikona(ob: &DynamicImage) -> DynamicImage {
    let mut o = Obraz {
        ob: ob.to_rgba8().into(),
        icc: None,
        surowy_jpg: None,
    };
    let _ = o.zmniejsz(Some(Skala::Dluzszy(256)));
    let bok = o.ob.width().max(o.ob.height());
    let mut k = RgbaImage::new(bok, bok);
    image::imageops::replace(
        &mut k,
        &o.ob.to_rgba8(),
        i64::from((bok - o.ob.width()) / 2),
        i64::from((bok - o.ob.height()) / 2),
    );
    k.into()
}

/// Wynik czytany od nowa: te same wymiary i te same piksele (przy formatach stratnych: mała średnia różnica).
fn sprawdz(wzor: &DynamicImage, d: &[u8], na: &str, tolerancja: f64) -> Wynik<()> {
    let Some(f) = format(na) else {
        return zly!("kontrola: nieznany format wyniku", "check: unknown result format");
    };
    let n = if f == ImageFormat::Jpeg {
        jpg(d).map(|x| x.ob).map_err(|e| e.tekst().en)
    } else {
        image::load_from_memory_with_format(d, f).map_err(|e| e.to_string())
    };
    let n = match n {
        Ok(x) => x,
        Err(e) => {
            return zly!(
                "kontrola: zapisany plik jest nieczytelny ({e})",
                "check: the saved file is unreadable ({e})"
            );
        }
    };
    if (n.width(), n.height()) != (wzor.width(), wzor.height()) {
        return zly!(
            "kontrola: zapisany obraz ma inne wymiary",
            "check: the saved image has different dimensions"
        );
    }
    let (a, b) = (wzor.to_rgba8(), n.to_rgba8());
    let mut suma = 0u64;
    for (p, q) in a.as_raw().as_chunks::<4>().0.iter().zip(b.as_raw().as_chunks::<4>().0) {
        // kolor pod pełną przezroczystością jest niewidoczny
        if p[3] == 0 && q[3] == 0 {
            continue;
        }
        suma += p.iter().zip(q).map(|(x, y)| u64::from(x.abs_diff(*y))).sum::<u64>();
    }
    let sr = suma as f64 / (a.as_raw().len() as f64);
    if sr > tolerancja {
        return zly!(
            "kontrola: zapisany obraz różni się od źródła (średnio {sr:.1} na kanał)",
            "check: the saved image differs from the source ({sr:.1} per channel on average)"
        );
    }
    Ok(())
}
