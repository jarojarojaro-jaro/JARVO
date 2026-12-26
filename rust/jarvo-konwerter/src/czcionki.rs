//! Czcionki: TTF i OTF na WOFF2 (na strony) i z powrotem. Kształt liter zostaje, zmienia się opakowanie.

use brotli::enc::BrotliEncoderParams;
use brotli::enc::backward_references::BrotliEncoderMode;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::tables::glyf::Glyph;
use skrifa::raw::{FileRef, TableProvider};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::Wynik;

/// Suma wszystkich kresek czcionki: dwie czcionki z tą samą sumą rysują te same litery.
#[derive(PartialEq, Default)]
struct Kreski(u64);

impl Kreski {
    fn dodaj(&mut self, znak: u8, v: &[f32]) {
        for x in std::iter::once(u32::from(znak)).chain(v.iter().map(|x| x.to_bits())) {
            self.0 = (self.0 ^ u64::from(x)).wrapping_mul(0x0100_0000_01B3).rotate_left(5);
        }
    }
}

impl OutlinePen for Kreski {
    fn move_to(&mut self, x: f32, y: f32) {
        self.dodaj(b'M', &[x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.dodaj(b'L', &[x, y]);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.dodaj(b'Q', &[a, b, x, y]);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.dodaj(b'C', &[a, b, c, d, x, y]);
    }
    fn close(&mut self) {
        self.dodaj(b'Z', &[]);
    }
}

/// Po czym poznać, że to ta sama czcionka.
#[derive(PartialEq)]
struct Odcisk {
    liter: u32,
    /// Znak i numer jego litery.
    znaki: Vec<(u32, u32)>,
    kreski: Kreski,
}

/// Błąd, gdy czcionka jest zepsuta.
fn odcisk(d: &[u8]) -> Wynik<Odcisk> {
    let f = match FileRef::new(d) {
        Ok(FileRef::Font(_)) => FontRef::new(d),
        Ok(FileRef::Collection(_)) => {
            return zly!(
                "w tym pliku jest kilka czcionek (TTC): zapisz jedną z nich osobno",
                "this file holds several fonts (TTC): save one of them separately"
            );
        }
        Err(e) => Err(e),
    };
    let zepsuta = || {
        zly!(
            "czcionka jest uszkodzona albo ucięta",
            "the font is damaged or truncated"
        )
    };
    let Ok(f) = f else { return zepsuta() };
    for t in f.table_directory().table_records() {
        let (od, ile) = (t.offset() as usize, t.length() as usize);
        if od.checked_add(ile).is_none_or(|k| k > d.len()) {
            return zepsuta();
        }
    }
    let ile = match f.maxp() {
        Ok(m) if m.num_glyphs() > 0 && f.head().is_ok() && f.hmtx().is_ok() => u32::from(m.num_glyphs()),
        _ => return zepsuta(),
    };
    let obrysy = f.outline_glyphs();
    let mut kreski = Kreski::default();
    for nr in 0..ile {
        if let Some(g) = obrysy.get(GlyphId::new(nr))
            && g.draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut kreski,
            )
            .is_err()
        {
            return zepsuta();
        }
        kreski.dodaj(b'|', &[]);
    }
    Ok(Odcisk {
        liter: ile,
        znaki: f.charmap().mappings().map(|(z, g)| (z, g.to_u32())).collect(),
        kreski,
    })
}

/// Nazwy tabel, które WOFF2 zapisuje jednym numerem (rozdział 5.2 opisu WOFF2 w W3C).
const TABELE: &[u8; 63 * 4] = b"cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDTEBLCgasphdmxkernLTSHPCLTVDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATHCBDTCBLCCOLRCPALSVG sbixacntavarbdatblocbslncvarfdscfeatfmtxfvargvarhstyjustlcarmortmorxopbdproptrakZapfSilfGlatGlocFeatSill";

fn liczba128(o: &mut Vec<u8>, n: u32) {
    for i in (1..5).rev() {
        if n >> (7 * i) != 0 {
            o.push((n >> (7 * i)) as u8 | 0x80);
        }
    }
    o.push(n as u8 & 0x7F);
}

fn liczba255(o: &mut Vec<u8>, n: u16) {
    match n {
        0..=252 => o.push(n as u8),
        253..=505 => o.extend_from_slice(&[255, (n - 253) as u8]),
        506..=761 => o.extend_from_slice(&[254, (n - 506) as u8]),
        _ => o.extend_from_slice(&[253, (n >> 8) as u8, n as u8]),
    }
}

/// Przesunięcie punktu względem poprzedniego: bajt rodzaju i 1 do 4 bajtów wartości (tabela z rozdziału 5.2 opisu WOFF2).
fn przesuniecie(rodzaje: &mut Vec<u8>, o: &mut Vec<u8>, na_krzywej: bool, dx: i32, dy: i32) {
    let (x, y) = (dx.unsigned_abs(), dy.unsigned_abs());
    let poza = if na_krzywej { 0 } else { 128 };
    let (zx, zy) = (u32::from(dx >= 0), u32::from(dy >= 0));
    let znaki = zx + 2 * zy;
    let rodzaj = if x == 0 && y < 1280 {
        o.push(y as u8);
        ((y & 0xF00) >> 7) + zy
    } else if y == 0 && x < 1280 {
        o.push(x as u8);
        10 + ((x & 0xF00) >> 7) + zx
    } else if x < 65 && y < 65 {
        o.push((((x - 1) & 15) << 4 | (y - 1) & 15) as u8);
        20 + ((x - 1) & 0x30) + (((y - 1) & 0x30) >> 2) + znaki
    } else if x < 769 && y < 769 {
        o.extend_from_slice(&[(x - 1) as u8, (y - 1) as u8]);
        84 + 12 * (((x - 1) & 0x300) >> 8) + (((y - 1) & 0x300) >> 6) + znaki
    } else if x < 4096 && y < 4096 {
        o.extend_from_slice(&[(x >> 4) as u8, ((x & 15) << 4 | y >> 8) as u8, y as u8]);
        120 + znaki
    } else {
        o.extend_from_slice(&[(x >> 8) as u8, x as u8, (y >> 8) as u8, y as u8]);
        124 + znaki
    };
    rodzaje.push((rodzaj + poza) as u8);
}

/// Litera złożona z innych: spis części co do bajta i instrukcje, jeśli są.
fn zlozona(d: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    let u16_z = |p: usize| Some(u16::from_be_bytes([*d.get(p)?, *d.get(p + 1)?]));
    let mut p = 0;
    let mut instrukcje = false;
    loop {
        let f = u16_z(p)?;
        // bity: 0 argumenty po dwa bajty, 3 jedna skala, 6 dwie skale, 7 cała macierz, 5 jest następna część, 8 instrukcje
        p += 4
            + if f & 1 != 0 { 4 } else { 2 }
            + if f & 8 != 0 {
                2
            } else if f & 0x40 != 0 {
                4
            } else if f & 0x80 != 0 {
                8
            } else {
                0
            };
        instrukcje |= f & 0x100 != 0;
        if f & 0x20 == 0 {
            break;
        }
    }
    let ins = if instrukcje {
        Some(d.get(p + 2..p + 2 + usize::from(u16_z(p)?))?)
    } else {
        None
    };
    Some((d.get(..p)?, ins))
}

/// Tabela `glyf` rozłożona na strumienie podobnych danych: plik wychodzi mniejszy o około jedną dziesiątą.
/// `None`, gdy czcionki nie da się tak zapisać bez ryzyka.
fn rozlozone_litery(f: &FontRef) -> Option<Vec<u8>> {
    let (glyf, loca, ile) = (f.glyf().ok()?, f.loca(None).ok()?, f.maxp().ok()?.num_glyphs());
    let krotkie = f.head().ok()?.index_to_loc_format() == 0;
    // czytnik składa litery od nowa i mogą wyjść dłuższe, a krótkie `loca` kończy się na 131 070 bajtach
    if krotkie && glyf.offset_data().len() > 100_000 {
        return None;
    }
    let [
        mut kontury,
        mut punkty,
        mut rodzaje,
        mut dane,
        mut zlozone,
        mut ramki,
        mut instrukcje,
    ] = [const { Vec::<u8>::new() }; 7];
    let mut z_ramka = vec![0u8; usize::from(ile).div_ceil(32) * 4];
    let mut nakladki = vec![0u8; usize::from(ile).div_ceil(8)];
    for nr in 0..ile {
        let i = usize::from(nr);
        let bit = 0x80 >> (i % 8);
        let Some(g) = loca.get_glyf(GlyphId::new(u32::from(nr)), &glyf).ok()? else {
            kontury.extend_from_slice(&[0, 0]);
            continue;
        };
        let ramka = [g.x_min(), g.y_min(), g.x_max(), g.y_max()];
        let mut wlasna_ramka = true;
        match &g {
            Glyph::Simple(s) if s.number_of_contours() == 0 => {
                kontury.extend_from_slice(&[0, 0]);
                continue;
            }
            Glyph::Simple(s) => {
                kontury.extend_from_slice(&s.number_of_contours().to_be_bytes());
                let mut od = 0;
                for k in s.end_pts_of_contours() {
                    let koniec = k.get().checked_add(1)?;
                    liczba255(&mut punkty, koniec.checked_sub(od)?);
                    od = koniec;
                }
                let (mut x, mut y) = (0i32, 0i32);
                let mut moja = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
                for p in s.points() {
                    let (nx, ny) = (i32::from(p.x), i32::from(p.y));
                    przesuniecie(&mut rodzaje, &mut dane, p.on_curve, nx - x, ny - y);
                    (x, y) = (nx, ny);
                    moja = [moja[0].min(x), moja[1].min(y), moja[2].max(x), moja[3].max(y)];
                }
                wlasna_ramka = ramka.map(i32::from) != moja;
                liczba255(&mut dane, u16::try_from(s.instructions().len()).ok()?);
                instrukcje.extend_from_slice(s.instructions());
                if s.has_overlapping_contours() {
                    nakladki[i / 8] |= bit;
                }
            }
            Glyph::Composite(s) => {
                kontury.extend_from_slice(&[0xFF, 0xFF]);
                let (czesci, ins) = zlozona(s.component_data())?;
                zlozone.extend_from_slice(czesci);
                if let Some(ins) = ins {
                    liczba255(&mut dane, ins.len() as u16);
                    instrukcje.extend_from_slice(ins);
                }
            }
        }
        if wlasna_ramka {
            z_ramka[i / 8] |= bit;
            ramki.extend(ramka.iter().flat_map(|x| x.to_be_bytes()));
        }
    }
    z_ramka.append(&mut ramki);
    let sa_nakladki = nakladki.iter().any(|b| *b != 0);
    let mut o = vec![0, 0, 0, u8::from(sa_nakladki)];
    o.extend_from_slice(&ile.to_be_bytes());
    o.extend_from_slice(&[0, u8::from(!krotkie)]);
    let strumienie = [&kontury, &punkty, &rodzaje, &dane, &zlozone, &z_ramka, &instrukcje];
    for s in strumienie {
        o.extend_from_slice(&u32::try_from(s.len()).ok()?.to_be_bytes());
    }
    for s in strumienie {
        o.extend_from_slice(s);
    }
    if sa_nakladki {
        o.append(&mut nakladki);
    }
    Some(o)
}

/// TTF albo OTF w opakowaniu WOFF2.
fn woff2(d: &[u8]) -> Option<Vec<u8>> {
    let f = FontRef::new(d).ok()?;
    // podpis DSIG po przepakowaniu i tak byłby nieważny
    let mut tabele: Vec<([u8; 4], &[u8])> = f
        .table_directory()
        .table_records()
        .iter()
        .map(|t| {
            Some((
                t.tag().to_be_bytes(),
                d.get(t.offset() as usize..)?.get(..t.length() as usize)?,
            ))
        })
        .collect::<Option<_>>()?;
    tabele.retain(|(n, _)| n != b"DSIG");
    // `loca` ma stać zaraz za `glyf`
    tabele.sort_by_key(|(n, _)| if n == b"loca" { (*b"glyf", 1) } else { (*n, 0) });
    let (mut spis, mut tresc) = (Vec::new(), Vec::new());
    let mut calosc = 12 + 16 * tabele.len();
    let rozlozone = rozlozone_litery(&f);
    for (nazwa, t) in &tabele {
        let nr = TABELE.as_chunks::<4>().0.iter().position(|x| x == nazwa).unwrap_or(63) as u8;
        let litery = matches!(nazwa, b"glyf" | b"loca");
        spis.push(nr | if litery && rozlozone.is_none() { 3 << 6 } else { 0 });
        if nr == 63 {
            spis.extend_from_slice(nazwa);
        }
        liczba128(&mut spis, u32::try_from(t.len()).ok()?);
        calosc += t.len().next_multiple_of(4);
        if let Some(r) = rozlozone.as_ref().filter(|_| litery) {
            // `loca` czytnik liczy sam, więc jej treści nie ma
            let r: &[u8] = if nazwa == b"glyf" { r } else { &[] };
            liczba128(&mut spis, u32::try_from(r.len()).ok()?);
            tresc.extend_from_slice(r);
            continue;
        }
        let od = tresc.len();
        tresc.extend_from_slice(t);
        if nazwa == b"head" {
            // bit 11 flag: czcionka przeszła przez bezstratne przepakowanie
            *tresc.get_mut(od + 16)? |= 0x08;
        }
    }
    let opcje = BrotliEncoderParams {
        mode: BrotliEncoderMode::BROTLI_MODE_FONT,
        quality: 11,
        lgwin: 22,
        size_hint: tresc.len(),
        ..Default::default()
    };
    let mut spakowane = Vec::new();
    brotli::BrotliCompress(&mut tresc.as_slice(), &mut spakowane, &opcje).ok()?;
    let ile = u32::try_from(spakowane.len()).ok()?;
    let dlugosc = (48 + spis.len() + spakowane.len()).next_multiple_of(4);
    let mut o = Vec::with_capacity(dlugosc);
    o.extend_from_slice(b"wOF2");
    o.extend_from_slice(d.get(..4)?);
    o.extend_from_slice(&u32::try_from(dlugosc).ok()?.to_be_bytes());
    o.extend_from_slice(&u16::try_from(tabele.len()).ok()?.to_be_bytes());
    o.extend_from_slice(&[0, 0]);
    o.extend_from_slice(&u32::try_from(calosc).ok()?.to_be_bytes());
    o.extend_from_slice(&ile.to_be_bytes());
    // wersja pliku, potem pięć pól na opis i dane prywatne: nie ma ich
    o.extend_from_slice(&[0, 1, 0, 0]);
    o.resize(48, 0);
    o.append(&mut spis);
    o.append(&mut spakowane);
    o.resize(dlugosc, 0);
    Some(o)
}

pub(crate) fn zamien(d: &[u8], na: &str) -> Wynik<Vec<u8>> {
    let rozpakowana = match d.get(..4) {
        Some(b"wOF2") => wuff::decompress_woff2(d).map(Some),
        Some(b"wOFF") => wuff::decompress_woff1(d).map(Some),
        _ => Ok(None),
    };
    let Ok(rozpakowana) = rozpakowana else {
        return zly!(
            "czcionka jest uszkodzona albo ucięta",
            "the font is damaged or truncated"
        );
    };
    let d = rozpakowana.as_deref().unwrap_or(d);
    let przed = odcisk(d)?;
    if na == "woff2" {
        let Some(o) = woff2(d) else {
            return zly!(
                "tej czcionki nie da się zapisać jako WOFF2",
                "this font cannot be saved as WOFF2"
            );
        };
        return match wuff::decompress_woff2(&o) {
            Ok(z) if odcisk(&z)? == przed => Ok(o),
            _ => zly!(
                "kontrola: zapisana czcionka ma inne litery niż źródło",
                "check: the saved font has different letters than the source"
            ),
        };
    }
    // w OTF litery są w tabeli CFF, w TTF w glyf: samo przepakowanie jednego w drugie nie zamienia
    let jest = if d.starts_with(b"OTTO") { "otf" } else { "ttf" };
    if jest != na {
        return zly!(
            "w środku jest czcionka {}: zapisz ją jako {jest}",
            "the file holds a {} font: save it as {jest}",
            jest.to_uppercase()
        );
    }
    Ok(d.to_vec())
}
