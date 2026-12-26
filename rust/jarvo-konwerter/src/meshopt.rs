//! Siatki spakowane meshoptimizerem (rozszerzenia glTF `EXT_meshopt_compression` i `KHR_meshopt_compression`).
//! Układ danych według wzorcowego dekodera z repo zeux/meshoptimizer (MIT, js/meshopt_decoder_reference.js).

/// Więcej po rozpakowaniu to już nie model, tylko plik zrobiony po to, żeby zająć pamięć.
const LIMIT: usize = 1 << 30;

/// `ile` elementów po `krok` bajtów; `None`, gdy dane są uszkodzone.
pub(crate) fn rozpakuj(d: &[u8], ile: usize, krok: usize, tryb: &str, filtr: &str) -> Option<Vec<u8>> {
    if ile.checked_mul(krok)? > LIMIT {
        return None;
    }
    match tryb {
        "ATTRIBUTES" => {
            let mut o = atrybuty(d, ile, krok)?;
            match filtr {
                "" | "NONE" => {}
                "OCTAHEDRAL" => normalne(&mut o, krok)?,
                "EXPONENTIAL" => wykladnicze(&mut o),
                // obroty i kolory: konwerter ich nie czyta
                "QUATERNION" | "COLOR" => {}
                _ => return None,
            }
            Some(o)
        }
        "TRIANGLES" => numery(&trojkaty(d, ile)?, krok),
        "INDICES" => numery(&ciag(d, ile)?, krok),
        _ => None,
    }
}

fn numery(v: &[u32], krok: usize) -> Option<Vec<u8>> {
    match krok {
        2 => Some(v.iter().flat_map(|x| (*x as u16).to_le_bytes()).collect()),
        4 => Some(v.iter().flat_map(|x| x.to_le_bytes()).collect()),
        _ => None,
    }
}

fn odzygzakuj(v: u32) -> u32 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

struct Czytnik<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Czytnik<'a> {
    fn wez(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }

    fn bajt(&mut self) -> Option<u8> {
        self.wez(1).map(|s| s[0])
    }

    fn leb(&mut self) -> Option<u32> {
        let mut n = 0;
        for i in 0..5 {
            let b = u32::from(self.bajt()?);
            n |= (b & 0x7F) << (i * 7);
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    }
}

fn atrybuty(d: &[u8], ile: usize, krok: usize) -> Option<Vec<u8>> {
    let v1 = match *d.first()? {
        0xA0 => false,
        0xA1 => true,
        _ => return None,
    };
    if krok == 0 || krok > 256 || !krok.is_multiple_of(4) {
        return None;
    }
    let blok = ((8192 / krok) & !15).min(256);
    let ogon = if v1 { krok + krok / 4 } else { krok };
    let koniec = d.len().checked_sub(ogon.max(if v1 { 24 } else { 32 }))?;
    let (pierwszy, kanaly) = d.get(d.len() - ogon..)?.split_at(krok);
    let mut stan = pierwszy.to_vec();
    let mut c = Czytnik { d: &d[..koniec], p: 1 };
    // każdy blok zajmuje co najmniej bajt na cztery kolumny: plik nie może obiecać więcej, niż ma
    if ile.div_ceil(blok).checked_mul(krok / 4)? > d.len() {
        return None;
    }
    let mut o = vec![0u8; ile * krok];
    let mut roznice = vec![0u8; blok * krok];
    for cel in o.chunks_mut(blok * krok) {
        let n = cel.len() / krok;
        let grup = n.div_ceil(16);
        let sterowanie = if v1 { c.wez(krok / 4)? } else { &[] };
        roznice.fill(0);
        for (k, kol) in roznice.chunks_exact_mut(blok).enumerate() {
            let tryb = if v1 { sterowanie[k / 4] >> (k % 4 * 2) & 3 } else { 0 };
            let bity: [u8; 4] = match (v1, tryb) {
                (_, 2) => continue,
                (_, 3) => {
                    kol[..n].copy_from_slice(c.wez(n)?);
                    continue;
                }
                (false, _) => [0, 2, 4, 8],
                (true, 0) => [0, 1, 2, 4],
                _ => [1, 2, 4, 8],
            };
            let nagl = c.wez(grup.div_ceil(4))?;
            for (g, szesnascie) in kol.as_chunks_mut::<16>().0.iter_mut().take(grup).enumerate() {
                match bity[usize::from(nagl[g / 4] >> (g % 4 * 2) & 3)] {
                    0 => {}
                    8 => szesnascie.copy_from_slice(c.wez(16)?),
                    b => {
                        let b = usize::from(b);
                        let maska = (1u8 << b) - 1;
                        let zrodlo = c.wez(2 * b)?;
                        for (m, x) in szesnascie.iter_mut().enumerate() {
                            let i = m * b % 8;
                            // jeden bit idzie od najmłodszego, dwa i cztery od najstarszych
                            let w = zrodlo[m * b / 8] >> if b == 1 { i } else { 8 - b - i } & maska;
                            *x = if w == maska { c.bajt()? } else { w };
                        }
                    }
                }
            }
        }
        for (e, el) in cel.chunks_exact_mut(krok).enumerate() {
            for (k, cztery) in stan.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let r: [u8; 4] = std::array::from_fn(|i| roznice[(k * 4 + i) * blok + e]);
                let kanal = kanaly.get(k).copied().unwrap_or(0);
                match kanal & 3 {
                    0 => {
                        for (s, r) in cztery.iter_mut().zip(r) {
                            *s = s.wrapping_add(odzygzakuj(u32::from(r)) as u8);
                        }
                    }
                    1 => {
                        for i in [0, 2] {
                            let r = odzygzakuj(u32::from(u16::from_le_bytes([r[i], r[i + 1]]))) as u16;
                            let s = u16::from_le_bytes([cztery[i], cztery[i + 1]]).wrapping_add(r);
                            cztery[i..i + 2].copy_from_slice(&s.to_le_bytes());
                        }
                    }
                    2 => {
                        let r = u32::from_le_bytes(r).rotate_right(u32::from(kanal >> 4));
                        let s = u32::from_le_bytes(*cztery) ^ r;
                        *cztery = s.to_le_bytes();
                    }
                    _ => return None,
                }
            }
            el.copy_from_slice(&stan);
        }
    }
    (c.p == koniec).then_some(o)
}

/// Ostatnio użyte numery: `N` jest potęgą dwójki.
struct Kolejka<const N: usize> {
    v: [u32; N],
    p: usize,
}

impl<const N: usize> Kolejka<N> {
    fn wez(&self, n: usize) -> u32 {
        self.v[self.p.wrapping_sub(1 + n) % N]
    }

    fn dodaj(&mut self, x: u32) {
        self.v[self.p % N] = x;
        self.p += 1;
    }
}

fn trojkaty(d: &[u8], ile: usize) -> Option<Vec<u32>> {
    let trojek = ile / 3;
    if *d.first()? != 0xE1 || !ile.is_multiple_of(3) || d.len() < 17 + trojek {
        return None;
    }
    let (kody, reszta) = d[1..].split_at(trojek);
    let (dane, slownik) = reszta.split_at(reszta.len() - 16);
    let mut c = Czytnik { d: dane, p: 0 };
    let mut o = Vec::with_capacity(ile);
    let (mut nowy, mut ostatni) = (0u32, 0u32);
    let mut boki = Kolejka::<32> { v: [0; 32], p: 0 };
    let mut punkty = Kolejka::<16> { v: [0; 16], p: 0 };
    let nast = |nowy: &mut u32| {
        let x = *nowy;
        *nowy = x.wrapping_add(1);
        x
    };
    let odczytaj = |c: &mut Czytnik, ostatni: &mut u32| {
        *ostatni = ostatni.wrapping_add(odzygzakuj(c.leb()?));
        Some(*ostatni)
    };
    for kod in kody {
        let (b0, b1) = (usize::from(kod >> 4), usize::from(kod & 15));
        if b0 < 15 {
            let (a, b) = (boki.wez(b0 * 2), boki.wez(b0 * 2 + 1));
            let e = match b1 {
                0 => nast(&mut nowy),
                1..=12 => punkty.wez(b1),
                13 | 14 => {
                    ostatni = if b1 == 13 {
                        ostatni.wrapping_sub(1)
                    } else {
                        ostatni.wrapping_add(1)
                    };
                    ostatni
                }
                _ => odczytaj(&mut c, &mut ostatni)?,
            };
            if !(1..=12).contains(&b1) {
                punkty.dodaj(e);
            }
            for x in [b, e, e, a] {
                boki.dodaj(x);
            }
            o.extend_from_slice(&[a, b, e]);
            continue;
        }
        // z i w: 0 to nowy punkt, 15 numer zapisany wprost (tylko poza słownikiem), reszta to punkt użyty przed chwilą
        let wprost = b1 >= 14;
        let para = if wprost { c.bajt()? } else { slownik[b1] };
        if wprost && para == 0 {
            nowy = 0;
        }
        let (z, w) = (usize::from(para >> 4), usize::from(para & 15));
        let a = if b1 == 15 {
            odczytaj(&mut c, &mut ostatni)?
        } else {
            nast(&mut nowy)
        };
        let mut dalej = |x: usize| match x {
            0 => Some(nast(&mut nowy)),
            15 if wprost => odczytaj(&mut c, &mut ostatni),
            _ => Some(punkty.wez(x - 1)),
        };
        let (b, e) = (dalej(z)?, dalej(w)?);
        punkty.dodaj(a);
        for (x, p) in [(z, b), (w, e)] {
            if x == 0 || (x == 15 && wprost) {
                punkty.dodaj(p);
            }
        }
        for x in [a, b, b, e, e, a] {
            boki.dodaj(x);
        }
        o.extend_from_slice(&[a, b, e]);
    }
    (c.p == dane.len()).then_some(o)
}

fn ciag(d: &[u8], ile: usize) -> Option<Vec<u32>> {
    if *d.first()? != 0xD1 || d.len() < ile + 5 {
        return None;
    }
    let mut c = Czytnik {
        d: &d[..d.len() - 4],
        p: 1,
    };
    let mut ostatnie = [0u32; 2];
    let mut o = Vec::with_capacity(ile);
    for _ in 0..ile {
        let v = c.leb()?;
        let x = &mut ostatnie[(v & 1) as usize];
        *x = x.wrapping_add(odzygzakuj(v >> 1));
        o.push(*x);
    }
    (c.p == d.len() - 4).then_some(o)
}

fn normalne(o: &mut [u8], krok: usize) -> Option<()> {
    let kierunek = |x: f32, y: f32, jeden: f32, max: f32| {
        let (x, y) = (x / jeden, y / jeden);
        let z = 1.0 - x.abs() - y.abs();
        let t = (-z).max(0.0);
        let (x, y) = (x - t.copysign(x), y - t.copysign(y));
        let h = max / (x * x + y * y + z * z).sqrt();
        [x * h, y * h, z * h].map(f32::round)
    };
    match krok {
        4 => {
            for e in o.as_chunks_mut::<4>().0 {
                let l = |i: usize| f32::from(e[i] as i8);
                let w = kierunek(l(0), l(1), l(2), 127.0);
                for (c, x) in e.iter_mut().zip(w) {
                    *c = x as i8 as u8;
                }
            }
        }
        8 => {
            for e in o.as_chunks_mut::<8>().0 {
                let l = |i: usize| f32::from(i16::from_le_bytes([e[i * 2], e[i * 2 + 1]]));
                let w = kierunek(l(0), l(1), l(2), 32767.0);
                for (c, x) in e.as_chunks_mut::<2>().0.iter_mut().zip(w) {
                    *c = (x as i16).to_le_bytes();
                }
            }
        }
        _ => return None,
    }
    Some(())
}

fn wykladnicze(o: &mut [u8]) {
    for e in o.as_chunks_mut::<4>().0 {
        let v = i32::from_le_bytes(*e);
        let x = 2f32.powi(v >> 24) * ((v << 8) >> 8) as f32;
        *e = x.to_le_bytes();
    }
}

#[cfg(test)]
mod testy {
    use super::rozpakuj;

    // wektory z testów meshoptimizera (demo/tests.cpp, MIT)
    const TROJKATY: &[u8] = &[
        0xE1, 0xF0, 0x10, 0xFE, 0x1F, 0x3D, 0x00, 0x0A, 0x00, 0x76, 0x87, 0x56, 0x67, 0x78, 0xA9, 0x86, 0x65, 0x89,
        0x68, 0x98, 0x01, 0x69, 0x00, 0x00,
    ];
    const CIAG: &[u8] = &[
        0xD1, 0x00, 0x04, 0xCD, 0x01, 0x04, 0x07, 0x98, 0x1F, 0x00, 0x00, 0x00, 0x00,
    ];
    const PUNKTY: &[u8] = &[
        0xA1, 0xEE, 0xAA, 0xEE, 0x00, 0x4B, 0x4B, 0x4B, 0x00, 0x00, 0x4B, 0x00, 0x00, 0x7D, 0x7D, 0x7D, 0x00, 0x00,
        0x7D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x62, 0x00, 0x62,
    ];

    /// `PUNKTY` w starszej odmianie: bloki po jednym nagłówku i ogon 32 bajty.
    fn punkty_v0() -> Vec<u8> {
        let mut o = vec![0xA0];
        for b in [
            &[0x01, 0x3F, 0, 0, 0, 0x58, 0x57, 0x58][..],
            &[0x01, 0x26, 0, 0, 0],
            &[0x01, 0x0C, 0, 0, 0, 0x58],
            &[0x01, 0x08, 0, 0, 0],
            &[0, 0, 0, 0],
            &[0x01, 0x3F, 0, 0, 0, 0x17, 0x18, 0x17],
            &[0x01, 0x26, 0, 0, 0],
            &[0x01, 0x0C, 0, 0, 0, 0x17],
            &[0x01, 0x08, 0, 0, 0],
        ] {
            o.extend_from_slice(b);
        }
        o.resize(o.len() + 32, 0);
        o
    }

    #[test]
    fn siatki_z_testow_meshoptimizera() {
        let numery = [0u32, 1, 2, 2, 1, 3, 0, 1, 2, 2, 1, 5, 2, 1, 4];
        assert_eq!(
            rozpakuj(TROJKATY, 15, 4, "TRIANGLES", "").unwrap(),
            numery.map(u32::to_le_bytes).concat()
        );
        assert_eq!(
            rozpakuj(TROJKATY, 15, 2, "TRIANGLES", "").unwrap(),
            numery.map(|x| (x as u16).to_le_bytes()).concat()
        );
        assert_eq!(
            rozpakuj(CIAG, 6, 4, "INDICES", "").unwrap(),
            [0u32, 1, 51, 2, 49, 1000].map(u32::to_le_bytes).concat()
        );
        let punkty: Vec<u8> = [
            [0u16; 6],
            [300, 0, 0, 0, 500, 0],
            [0, 300, 0, 0, 0, 500],
            [300, 300, 0, 0, 500, 500],
        ]
        .concat()
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
        assert_eq!(rozpakuj(PUNKTY, 4, 12, "ATTRIBUTES", "NONE").unwrap(), punkty);
        assert_eq!(rozpakuj(&punkty_v0(), 4, 12, "ATTRIBUTES", "").unwrap(), punkty);
    }

    #[test]
    fn filtry_z_testow_meshoptimizera() {
        let mut n = [0, 1, 127, 0, 0, 187, 127, 1, 255, 1, 127, 0, 14, 130, 127, 1];
        super::normalne(&mut n, 4).unwrap();
        assert_eq!(n, [0, 1, 127, 0, 0, 159, 82, 1, 255, 1, 127, 0, 1, 130, 241, 1]);
        let mut w = [0u32, 0xFF00_0003, 0x02FF_FFF7, 0xFE7F_FFFF]
            .map(u32::to_le_bytes)
            .concat();
        super::wykladnicze(&mut w);
        assert_eq!(
            w,
            [0u32, 0x3FC0_0000, 0xC210_0000, 0x49FF_FFFE]
                .map(u32::to_le_bytes)
                .concat()
        );
    }

    #[test]
    fn ucieta_albo_wydluzona_siatka_to_blad() {
        for (d, ile, krok, tryb) in [
            (TROJKATY, 15, 4, "TRIANGLES"),
            (CIAG, 6, 4, "INDICES"),
            (PUNKTY, 4, 12, "ATTRIBUTES"),
        ] {
            for n in 0..d.len() {
                assert!(rozpakuj(&d[..n], ile, krok, tryb, "").is_none(), "{tryb} {n}");
            }
            assert!(rozpakuj(&[d, &[0]].concat(), ile, krok, tryb, "").is_none(), "{tryb}");
        }
        assert!(rozpakuj(PUNKTY, 1 << 40, 12, "ATTRIBUTES", "").is_none());
    }
}
