//! PSD i PSB: gotowy obraz spłaszczony przez Photoshopa.

use std::io::Read;

use crate::Wynik;
use crate::obrazy::{Obraz, sprawdz_wymiary};

struct Czytnik<'a>(&'a [u8]);

impl<'a> Czytnik<'a> {
    fn wez(&mut self, n: usize) -> Wynik<&'a [u8]> {
        let Some((a, b)) = self.0.split_at_checked(n) else {
            return zly!("PSD jest ucięty", "the PSD is truncated");
        };
        self.0 = b;
        Ok(a)
    }
    fn u16(&mut self) -> Wynik<usize> {
        self.wez(2).map(|b| usize::from(b[0]) << 8 | usize::from(b[1]))
    }
    fn u32(&mut self) -> Wynik<usize> {
        Ok(self.u16()? << 16 | self.u16()?)
    }
}

pub(crate) fn czytaj(d: &[u8]) -> Wynik<Obraz> {
    let mut r = Czytnik(d);
    r.wez(4)?;
    let duzy = match r.u16()? {
        1 => false,
        2 => true,
        _ => return zly!("nieznana wersja pliku PSD", "unknown PSD file version"),
    };
    r.wez(6)?;
    let (kan, h, w, gl, tryb) = (r.u16()?, r.u32()?, r.u32()?, r.u16()?, r.u16()?);
    sprawdz_wymiary(w as u64, h as u64)?;
    let (nazwa, name, potrzeba) = match tryb {
        0 => ("bitmapa", "Bitmap", 1),
        1 => ("szarość", "Grayscale", 1),
        2 => ("paleta", "Indexed Color", 1),
        3 => ("RGB", "RGB", 3),
        4 => ("CMYK", "CMYK", 4),
        8 => ("duotone", "Duotone", 1),
        9 => ("Lab", "Lab", 0),
        _ => ("wielokanałowy", "Multichannel", 0),
    };
    if potrzeba == 0 {
        return zly!(
            "PSD w trybie {nazwa} nie jest obsługiwany: zmień tryb obrazu na RGB i zapisz jeszcze raz",
            "PSD in {name} mode is not supported: change the image mode to RGB and save it again"
        );
    }
    if kan < potrzeba || kan > 56 || (gl == 1) != (tryb == 0) || !matches!(gl, 1 | 8 | 16) {
        return zly!(
            "PSD {nazwa} z {gl} bitami na kanał nie jest obsługiwany",
            "{name} PSD with {gl} bits per channel is not supported"
        );
    }
    let n = r.u32()?;
    let pal = r.wez(n)?;
    if tryb == 2 && pal.len() < 768 {
        return zly!("PSD jest uszkodzony (paleta)", "the PSD is damaged (palette)");
    }
    // zasoby: profil kolorów i znacznik, czy spłaszczony obraz w ogóle jest w pliku
    let n = r.u32()?;
    let mut z = Czytnik(r.wez(n)?);
    let mut icc = None;
    while z.0.len() >= 12 {
        z.wez(4)?;
        let nr = z.u16()?;
        let dl = usize::from(z.wez(1)?[0]);
        z.wez(dl + (dl + 1) % 2)?;
        let ile = z.u32()?;
        let c = z.wez(ile)?;
        z.wez((ile % 2).min(z.0.len()))?;
        if nr == 1057 && c.get(4) == Some(&0) {
            return zly!(
                "PSD zapisano bez spłaszczonego obrazu: w Photoshopie włącz „Maksymalizuj zgodność” i zapisz jeszcze raz",
                "the PSD was saved without a flattened image: turn on “Maximize Compatibility” in Photoshop and save it again"
            );
        }
        if nr == 1039 && tryb == 3 {
            icc = Some(c.to_vec());
        }
    }
    let mut n = r.u32()?;
    if duzy {
        n = n << 32 | r.u32()?;
    }
    let war = r.wez(n)?;
    // ujemna liczba warstw: pierwszy dodatkowy kanał to przezroczystość całości
    let q = if duzy { 8 } else { 4 };
    let alfa = kan > potrzeba && war.len() >= q + 2 && war[..q].iter().any(|x| *x != 0) && war[q] >= 128;
    let czyt = potrzeba + usize::from(alfa);
    let wiersz = (w * gl).div_ceil(8);
    let plan = wiersz * h;
    let s = match r.u16()? {
        0 => r.wez(plan * czyt)?.to_vec(),
        1 => {
            let mut tab = Czytnik(r.wez(h * kan * if duzy { 4 } else { 2 })?);
            let mut s = Vec::with_capacity(plan * czyt);
            for _ in 0..h * czyt {
                let ile = if duzy { tab.u32()? } else { tab.u16()? };
                packbits(r.wez(ile)?, wiersz, &mut s)?;
            }
            s
        }
        k @ (2 | 3) => {
            let mut s = Vec::new();
            let odczyt = flate2::read::ZlibDecoder::new(r.0)
                .take((plan * czyt) as u64)
                .read_to_end(&mut s);
            if odczyt.is_err() || s.len() < plan * czyt {
                return zly!(
                    "PSD jest uszkodzony (dane skompresowane)",
                    "the PSD is damaged (compressed data)"
                );
            }
            if k == 3 {
                odroznicuj(&mut s, wiersz, gl);
            }
            s
        }
        _ => return zly!("PSD jest uszkodzony (kompresja)", "the PSD is damaged (compression)"),
    };
    let probka = |k: usize, i: usize| -> u32 {
        if gl == 16 {
            let p = k * plan + i * 2;
            (u32::from(u16::from_be_bytes([s[p], s[p + 1]])) * 255 + 32895) >> 16
        } else {
            u32::from(s[k * plan + i])
        }
    };
    let mut px = Vec::with_capacity(w * h * 4);
    for i in 0..w * h {
        let mut c = match tryb {
            0 => {
                [if s[(i / w) * wiersz + i % w / 8] >> (7 - i % w % 8) & 1 == 1 {
                    0
                } else {
                    255
                }; 3]
            }
            1 | 8 => [probka(0, i); 3],
            2 => [0, 256, 512].map(|o| u32::from(pal[usize::from(s[i]) + o])),
            3 => [0, 1, 2].map(|k| probka(k, i)),
            // w PSD 255 znaczy „bez farby”
            _ => [0, 1, 2].map(|k| (probka(k, i) * probka(3, i) + 127) / 255),
        };
        let a = if alfa { probka(potrzeba, i) } else { 255 };
        if a > 0 && a < 255 {
            // Photoshop zapisuje spłaszczony obraz na białym tle: zdejmujemy to tło
            c = c.map(|x| ((x as i32 - 255) * 255 / a as i32 + 255).clamp(0, 255) as u32);
        }
        px.extend_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, a as u8]);
    }
    Obraz::z_rgba(w as u32, h as u32, px, icc)
}

fn odroznicuj(s: &mut [u8], wiersz: usize, gl: usize) {
    for l in s.chunks_mut(wiersz) {
        if gl == 16 {
            let mut p = 0u16;
            for x in l.as_chunks_mut::<2>().0 {
                p = p.wrapping_add(u16::from_be_bytes(*x));
                *x = p.to_be_bytes();
            }
        } else {
            for i in 1..l.len() {
                l[i] = l[i].wrapping_add(l[i - 1]);
            }
        }
    }
}

fn packbits(mut d: &[u8], ile: usize, o: &mut Vec<u8>) -> Wynik<()> {
    let kon = o.len() + ile;
    while o.len() < kon {
        let dobrze = match d {
            [n @ 0..128, r @ ..] if r.len() > usize::from(*n) && o.len() + usize::from(*n) < kon => {
                let (a, b) = r.split_at(usize::from(*n) + 1);
                o.extend_from_slice(a);
                d = b;
                true
            }
            [128, r @ ..] => {
                d = r;
                true
            }
            [n @ 129..=255, v, r @ ..] if o.len() + 257 - usize::from(*n) <= kon => {
                o.resize(o.len() + 257 - usize::from(*n), *v);
                d = r;
                true
            }
            _ => false,
        };
        if !dobrze {
            return zly!("PSD jest uszkodzony (wiersz obrazu)", "the PSD is damaged (image row)");
        }
    }
    Ok(())
}
