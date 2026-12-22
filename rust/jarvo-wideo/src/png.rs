//! Zapis PNG bajtowo jak Pillow 13 (`Image.save` bez opcji): filtry 0/1/2/4 wybierane najmniejszą sumą
//! wartości bezwzględnych bajtów (znakowo), zlib poziom 6, chunk IHDR/IDAT/IEND.

use std::io::Write as _;
use std::path::Path;

use crate::bledy::BladSkryptu;
use crate::edytor;

fn chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + dane.len());
    out.extend_from_slice(&(dane.len() as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(dane);
    let mut do_crc = Vec::with_capacity(4 + dane.len());
    do_crc.extend_from_slice(typ);
    do_crc.extend_from_slice(dane);
    out.extend_from_slice(&edytor::crc32(&do_crc).to_be_bytes());
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Zapis PNG 8-bit RGB (`channels == 3`) albo RGBA (`channels == 4`) tak jak `PIL.Image.save(path)`.
pub fn zapisz_pil(path: &Path, w: usize, h: usize, channels: usize, dane: &[u8]) -> Result<(), BladSkryptu> {
    let bpp = channels;
    let stride = w * bpp;
    let mut surowe = Vec::with_capacity(h * (stride + 1));
    let mut poprzedni = vec![0u8; stride];
    let mut biezacy = vec![0u8; stride];
    for y in 0..h {
        let start = y * stride;
        if start + stride > dane.len() {
            break;
        }
        biezacy.copy_from_slice(&dane[start..start + stride]);
        let mut najlepszy: Option<(u64, u8, Vec<u8>)> = None;
        for ft in [0u8, 1, 2, 4] {
            let mut out = vec![0u8; stride];
            let mut suma = 0u64;
            for i in 0..stride {
                let x = biezacy[i];
                let a = if i >= bpp { biezacy[i - bpp] } else { 0 };
                let b = poprzedni[i];
                let c = if i >= bpp { poprzedni[i - bpp] } else { 0 };
                let v = match ft {
                    0 => x,
                    1 => x.wrapping_sub(a),
                    2 => x.wrapping_sub(b),
                    _ => x.wrapping_sub(paeth(a, b, c)),
                };
                out[i] = v;
                let vb = u64::from(v);
                suma += if vb < 128 { vb } else { 256 - vb };
            }
            if najlepszy.as_ref().is_none_or(|(s, _, _)| suma < *s) {
                najlepszy = Some((suma, ft, out));
            }
        }
        let (_, ft, out) = najlepszy.unwrap();
        surowe.push(ft);
        surowe.extend_from_slice(&out);
        std::mem::swap(&mut poprzedni, &mut biezacy);
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(&surowe)
        .map_err(|e| BladSkryptu::from(jarvo_rdzen::Blad::bez_sciezki(e)))?;
    let idat = enc
        .finish()
        .map_err(|e| BladSkryptu::from(jarvo_rdzen::Blad::bez_sciezki(e)))?;
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.push(8);
    ihdr.push(if channels == 4 { 6 } else { 2 });
    ihdr.extend_from_slice(&[0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&chunk(b"IDAT", &idat));
    png.extend_from_slice(&chunk(b"IEND", b""));
    std::fs::write(path, png).map_err(|e| BladSkryptu::from(jarvo_rdzen::Blad::systemu(e, path)))
}
