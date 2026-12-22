use super::*;

use std::io::{Read, Write};

use crc32fast::Hasher;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

fn chunk_png(typ: &[u8], tresc: &[u8]) -> Vec<u8> {
    let mut wynik = Vec::with_capacity(12 + tresc.len());
    wynik.extend_from_slice(&(tresc.len() as u32).to_be_bytes());
    wynik.extend_from_slice(typ);
    wynik.extend_from_slice(tresc);
    let mut hasher = Hasher::new();
    hasher.update(typ);
    hasher.update(tresc);
    wynik.extend_from_slice(&hasher.finalize().to_be_bytes());
    wynik
}

pub(crate) fn zamaz_prostokaty_png(
    dane: &[u8],
    prostokaty: &[(i64, i64, i64, i64)],
) -> Option<Vec<u8>> {
    zamaz_prostokaty_png_kolor(dane, prostokaty, KOLOR_MASKI_HASLA)
}

fn zamaz_prostokaty_png_kolor(
    dane: &[u8],
    prostokaty: &[(i64, i64, i64, i64)],
    kolor: (u8, u8, u8),
) -> Option<Vec<u8>> {
    if dane.len() < 8 || !dane.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut ihdr: Option<&[u8]> = None;
    let mut idaty: Vec<&[u8]> = Vec::new();
    let mut pos = 8usize;
    let dl_calosci = dane.len();
    while pos + 12 <= dl_calosci {
        let dl = u32::from_be_bytes([dane[pos], dane[pos + 1], dane[pos + 2], dane[pos + 3]]) as usize;
        let typ = &dane[pos + 4..pos + 8];
        let koniec = pos + 8 + dl;
        if koniec + 4 > dl_calosci {
            return None;
        }
        let tresc = &dane[pos + 8..koniec];
        pos = koniec + 4;
        if typ == &b"IHDR"[..] {
            ihdr = Some(tresc);
        } else if typ == &b"IDAT"[..] {
            idaty.push(tresc);
        } else if typ == &b"IEND"[..] {
            break;
        }
    }
    let ihdr = ihdr?;
    if ihdr.len() != 13 || idaty.is_empty() {
        return None;
    }
    let szer = u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]);
    let wys = u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]);
    let glebia = ihdr[8];
    let typ_koloru = ihdr[9];
    let kompresja = ihdr[10];
    let filtr = ihdr[11];
    let przeplot = ihdr[12];
    if szer == 0
        || wys == 0
        || glebia != 8
        || (typ_koloru != 2 && typ_koloru != 6)
        || kompresja != 0
        || filtr != 0
        || przeplot != 0
    {
        return None;
    }
    let mut przyciete: Vec<(usize, usize, usize, usize)> = Vec::new();
    for &(x, y, w, h) in prostokaty {
        let x0 = i128::from(x).max(0);
        let y0 = i128::from(y).max(0);
        let x1 = (i128::from(x) + i128::from(w)).min(i128::from(szer));
        let y1 = (i128::from(y) + i128::from(h)).min(i128::from(wys));
        if x1 > x0 && y1 > y0 {
            przyciete.push((x0 as usize, y0 as usize, x1 as usize, y1 as usize));
        }
    }
    if przyciete.is_empty() {
        return Some(dane.to_vec());
    }
    let bpp = if typ_koloru == 2 { 3usize } else { 4usize };
    let krok = (szer as usize).checked_mul(bpp)?;
    let wiersz_dl = 1usize.checked_add(krok)?;
    let oczekiwane = (wys as usize).checked_mul(wiersz_dl)?;
    let mut polaczone: Vec<u8> = Vec::new();
    for czesc in &idaty {
        polaczone.extend_from_slice(czesc);
    }
    let mut dekoder = ZlibDecoder::new(&polaczone[..]);
    let mut surowe: Vec<u8> = Vec::new();
    if dekoder.read_to_end(&mut surowe).is_err() {
        return None;
    }
    if surowe.len() != oczekiwane {
        return None;
    }
    let zero = vec![0u8; krok];
    let mut wiersze: Vec<Vec<u8>> = Vec::with_capacity(wys as usize);
    for y in 0..wys as usize {
        let start_w = y * wiersz_dl;
        let ft = surowe[start_w];
        let mut wiersz = surowe[start_w + 1..start_w + 1 + krok].to_vec();
        let poprz: &[u8] = if y == 0 { &zero } else { &wiersze[y - 1] };
        match ft {
            0 => {}
            1 => {
                for i in bpp..krok {
                    wiersz[i] = wiersz[i].wrapping_add(wiersz[i - bpp]);
                }
            }
            2 => {
                for i in 0..krok {
                    wiersz[i] = wiersz[i].wrapping_add(poprz[i]);
                }
            }
            3 => {
                for i in 0..bpp {
                    wiersz[i] = wiersz[i].wrapping_add(poprz[i] >> 1);
                }
                for i in bpp..krok {
                    let srednia =
                        (u16::from(wiersz[i - bpp]) + u16::from(poprz[i])) >> 1;
                    wiersz[i] = wiersz[i].wrapping_add(srednia as u8);
                }
            }
            4 => {
                for i in 0..bpp {
                    wiersz[i] = wiersz[i].wrapping_add(poprz[i]);
                }
                for i in bpp..krok {
                    let a = wiersz[i - bpp];
                    let b = poprz[i];
                    let c = poprz[i - bpp];
                    let p = i32::from(a) + i32::from(b) - i32::from(c);
                    let pa = (p - i32::from(a)).abs();
                    let pb = (p - i32::from(b)).abs();
                    let pc = (p - i32::from(c)).abs();
                    let pred = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    wiersz[i] = wiersz[i].wrapping_add(pred);
                }
            }
            _ => return None,
        }
        wiersze.push(wiersz);
    }
    let piksel: Vec<u8> = if bpp == 3 {
        vec![kolor.0, kolor.1, kolor.2]
    } else {
        vec![kolor.0, kolor.1, kolor.2, 255]
    };
    for (x0, y0, x1, y1) in przyciete {
        let pas = piksel.repeat(x1 - x0);
        let od_b = x0 * bpp;
        let do_b = x1 * bpp;
        for yy in y0..y1 {
            wiersze[yy][od_b..do_b].copy_from_slice(&pas);
        }
    }
    let mut blok: Vec<u8> = Vec::with_capacity(oczekiwane);
    for wiersz in &wiersze {
        blok.push(0);
        blok.extend_from_slice(wiersz);
    }
    let mut koder = ZlibEncoder::new(Vec::new(), Compression::new(1));
    if koder.write_all(&blok).is_err() {
        return None;
    }
    let skompresowane = koder.finish().ok()?;
    let mut wynik = Vec::new();
    wynik.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    wynik.extend_from_slice(&chunk_png(b"IHDR", ihdr));
    wynik.extend_from_slice(&chunk_png(b"IDAT", &skompresowane));
    wynik.extend_from_slice(&chunk_png(b"IEND", b""));
    Some(wynik)
}

pub(crate) fn rozmiar_png(dane: &[u8]) -> (i64, i64) {
    if dane.len() >= 24 && dane.starts_with(b"\x89PNG\r\n\x1a\n") {
        let szer = u32::from_be_bytes([dane[16], dane[17], dane[18], dane[19]]);
        let wys = u32::from_be_bytes([dane[20], dane[21], dane[22], dane[23]]);
        return (i64::from(szer), i64::from(wys));
    }
    (0, 0)
}
