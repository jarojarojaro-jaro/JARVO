//! Odczyt i zapis ZIP (pakiety Office/ODF) oraz mały parser XML do właściwości dokumentów.

use std::fs;
use std::path::Path;

const EOCD: u32 = 0x0605_4b50;
const CD: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const ZIP64_EOCD: u32 = 0x0606_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;

#[derive(Debug, Clone)]
pub(crate) struct WpisZip {
    pub nazwa: String,
    pub kompresja: u16,
    pub crc: u32,
    pub skompresowany: u32,
    pub rozmiar: u64,
    pub external_attr: u32,
    pub offset: u64,
}

#[derive(Debug)]
pub(crate) struct ArchiwumZip {
    dane: Vec<u8>,
    pub wpisy: Vec<WpisZip>,
    pub komentarz: Vec<u8>,
}

fn le16(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?]))
}

fn le32(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *d.get(i)?,
        *d.get(i + 1)?,
        *d.get(i + 2)?,
        *d.get(i + 3)?,
    ]))
}

fn le64(d: &[u8], i: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    for (k, x) in b.iter_mut().enumerate() {
        *x = *d.get(i + k)?;
    }
    Some(u64::from_le_bytes(b))
}

/// Znaki o kodach od 128 do 255.
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

fn cp437(b: &[u8]) -> String {
    let znaki: Vec<char> = CP437.chars().collect();
    b.iter()
        .map(|&x| {
            if x < 128 {
                char::from(x)
            } else {
                znaki[usize::from(x) - 128]
            }
        })
        .collect()
}

fn dekoduj_nazwe(b: &[u8], flagi: u16) -> String {
    if flagi & 0x800 != 0 {
        String::from_utf8_lossy(b).into_owned()
    } else {
        cp437(b)
    }
}

impl ArchiwumZip {
    pub(crate) fn otworz(p: &Path) -> Result<Self, String> {
        let dane = fs::read(p).map_err(|e| e.to_string())?;
        Self::z_bajtow(dane)
    }

    pub(crate) fn z_bajtow(dane: Vec<u8>) -> Result<Self, String> {
        let len = dane.len();
        if len < 22 {
            return Err("File is not a zip file".to_owned());
        }
        let start = len.saturating_sub(22 + 65535);
        let mut eocd = None;
        let mut i = len - 22;
        loop {
            if le32(&dane, i) == Some(EOCD) {
                eocd = Some(i);
                break;
            }
            if i == start {
                break;
            }
            i -= 1;
        }
        let Some(eocd) = eocd else {
            return Err("File is not a zip file".to_owned());
        };
        let mut wpisy_ile = u64::from(le16(&dane, eocd + 10).unwrap_or(0));
        let mut cd_offset = u64::from(le32(&dane, eocd + 16).unwrap_or(0));
        let clen = usize::from(le16(&dane, eocd + 20).unwrap_or(0));
        let komentarz = dane
            .get(eocd + 22..eocd + 22 + clen)
            .unwrap_or(&[])
            .to_vec();
        if (wpisy_ile == 0xffff || cd_offset == 0xffff_ffff)
            && eocd >= 20 && le32(&dane, eocd - 20) == Some(ZIP64_LOCATOR)
                && let Some(z64) = le64(&dane, eocd - 20 + 8) {
                    let z64 = z64 as usize;
                    if le32(&dane, z64) == Some(ZIP64_EOCD) {
                        wpisy_ile = le64(&dane, z64 + 32).unwrap_or(wpisy_ile);
                        cd_offset = le64(&dane, z64 + 48).unwrap_or(cd_offset);
                    }
                }
        let mut wpisy = Vec::new();
        let mut pos = cd_offset as usize;
        for _ in 0..wpisy_ile {
            if le32(&dane, pos) != Some(CD) {
                return Err("File is not a zip file".to_owned());
            }
            let flagi = le16(&dane, pos + 8).unwrap_or(0);
            let kompresja = le16(&dane, pos + 10).unwrap_or(0);
            let crc = le32(&dane, pos + 16).unwrap_or(0);
            let mut skompresowany = u64::from(le32(&dane, pos + 20).unwrap_or(0));
            let mut rozmiar = u64::from(le32(&dane, pos + 24).unwrap_or(0));
            let nl = usize::from(le16(&dane, pos + 28).unwrap_or(0));
            let el = usize::from(le16(&dane, pos + 30).unwrap_or(0));
            let cl = usize::from(le16(&dane, pos + 32).unwrap_or(0));
            let external_attr = le32(&dane, pos + 38).unwrap_or(0);
            let mut offset = u64::from(le32(&dane, pos + 42).unwrap_or(0));
            let nazwa_b = dane
                .get(pos + 46..pos + 46 + nl)
                .ok_or_else(|| "File is not a zip file".to_owned())?;
            let nazwa = dekoduj_nazwe(nazwa_b, flagi);
            if (skompresowany == 0xffff_ffff || rozmiar == 0xffff_ffff || offset == 0xffff_ffff)
                && el > 0
            {
                let extra = dane
                    .get(pos + 46 + nl..pos + 46 + nl + el)
                    .unwrap_or(&[]);
                let mut e = 0usize;
                while e + 4 <= extra.len() {
                    let id = le16(extra, e).unwrap_or(0);
                    let dl = usize::from(le16(extra, e + 2).unwrap_or(0));
                    if id == 0x0001 {
                        let pole = &extra[e + 4..(e + 4 + dl).min(extra.len())];
                        let mut k = 0usize;
                        if rozmiar == 0xffff_ffff && k + 8 <= pole.len() {
                            rozmiar = le64(pole, k).unwrap_or(rozmiar);
                            k += 8;
                        }
                        if skompresowany == 0xffff_ffff && k + 8 <= pole.len() {
                            skompresowany = le64(pole, k).unwrap_or(skompresowany);
                            k += 8;
                        }
                        if offset == 0xffff_ffff && k + 8 <= pole.len() {
                            offset = le64(pole, k).unwrap_or(offset);
                        }
                        break;
                    }
                    e += 4 + dl;
                }
            }
            wpisy.push(WpisZip {
                nazwa,
                kompresja,
                crc,
                skompresowany: skompresowany.min(u64::from(u32::MAX)) as u32,
                rozmiar,
                external_attr,
                offset,
            });
            pos += 46 + nl + el + cl;
        }
        Ok(Self {
            dane,
            wpisy,
            komentarz,
        })
    }

    pub(crate) fn znajdz(&self, nazwa: &str) -> Option<&WpisZip> {
        self.wpisy.iter().rev().find(|w| w.nazwa == nazwa)
    }

    pub(crate) fn odczyt(&self, wpis: &WpisZip) -> Result<Vec<u8>, String> {
        let off = wpis.offset as usize;
        if le32(&self.dane, off) != Some(LOCAL) {
            return Err("Bad magic number for file header".to_owned());
        }
        let nl = usize::from(le16(&self.dane, off + 26).unwrap_or(0));
        let el = usize::from(le16(&self.dane, off + 28).unwrap_or(0));
        let start = off + 30 + nl + el;
        let koniec = start
            .checked_add(wpis.skompresowany as usize)
            .ok_or_else(|| "File is not a zip file".to_owned())?;
        let surowe = self
            .dane
            .get(start..koniec)
            .ok_or_else(|| "File is not a zip file".to_owned())?;
        let dane = match wpis.kompresja {
            0 => surowe.to_vec(),
            8 => inflate_raw(surowe)?,
            _ => return Err("That compression method is not supported".to_owned()),
        };
        if wpis.crc != 0 && crc32(&dane) != wpis.crc {
            return Err(format!("Bad CRC-32 for file '{}'", wpis.nazwa));
        }
        Ok(dane)
    }

}

#[derive(Debug)]
pub(crate) struct WpisDoZapisu {
    pub nazwa: String,
    pub kompresja: u16,
    pub external_attr: u32,
    pub dane: Vec<u8>,
}

pub(crate) fn crc32(dane: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in dane {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn deflate_raw(dane: &[u8]) -> Result<Vec<u8>, String> {
    let gz = jarvo_build::util::gzip_dane(dane, 6).map_err(|e| e.to_string())?;
    if gz.len() < 18 {
        return Err(dw!("błąd kompresji ZIP", "ZIP compression error"));
    }
    Ok(gz[10..gz.len() - 8].to_vec())
}

pub(crate) fn zbuduj_zip(wpisy: &[WpisDoZapisu]) -> Result<Vec<u8>, String> {
    if wpisy.len() > 0xffff {
        return Err(dw!("zbyt wiele wpisów ZIP", "too many ZIP entries"));
    }
    let mut wynik: Vec<u8> = Vec::new();
    let mut centralne: Vec<u8> = Vec::new();
    let system: u16 = if super::narzedzia::WINDOWS { 0 } else { 3 };
    for wpis in wpisy {
        let offset = wynik.len() as u32;
        let nazwa_b = wpis.nazwa.as_bytes();
        let flagi: u16 = if wpis.nazwa.is_ascii() { 0 } else { 0x800 };
        let crc = crc32(&wpis.dane);
        let dane_kompresja: Vec<u8> = match wpis.kompresja {
            0 => wpis.dane.clone(),
            8 => deflate_raw(&wpis.dane)?,
            _ => return Err("That compression method is not supported".to_owned()),
        };
        wynik.extend_from_slice(&LOCAL.to_le_bytes());
        wynik.extend_from_slice(&20u16.to_le_bytes());
        wynik.extend_from_slice(&flagi.to_le_bytes());
        wynik.extend_from_slice(&wpis.kompresja.to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(&0x0021u16.to_le_bytes());
        wynik.extend_from_slice(&crc.to_le_bytes());
        wynik.extend_from_slice(&(dane_kompresja.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(wpis.dane.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(nazwa_b.len() as u16).to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(nazwa_b);
        wynik.extend_from_slice(&dane_kompresja);

        centralne.extend_from_slice(&CD.to_le_bytes());
        centralne.extend_from_slice(&((system << 8) | 20).to_le_bytes());
        centralne.extend_from_slice(&20u16.to_le_bytes());
        centralne.extend_from_slice(&flagi.to_le_bytes());
        centralne.extend_from_slice(&wpis.kompresja.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0x0021u16.to_le_bytes());
        centralne.extend_from_slice(&crc.to_le_bytes());
        centralne.extend_from_slice(&(dane_kompresja.len() as u32).to_le_bytes());
        centralne.extend_from_slice(&(wpis.dane.len() as u32).to_le_bytes());
        centralne.extend_from_slice(&(nazwa_b.len() as u16).to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&wpis.external_attr.to_le_bytes());
        centralne.extend_from_slice(&offset.to_le_bytes());
        centralne.extend_from_slice(nazwa_b);
    }
    let cd_offset = wynik.len() as u32;
    let cd_size = centralne.len() as u32;
    wynik.extend_from_slice(&centralne);
    wynik.extend_from_slice(&EOCD.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    wynik.extend_from_slice(&(wpisy.len() as u16).to_le_bytes());
    wynik.extend_from_slice(&(wpisy.len() as u16).to_le_bytes());
    wynik.extend_from_slice(&cd_size.to_le_bytes());
    wynik.extend_from_slice(&cd_offset.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    Ok(wynik)
}

// --------------------------------------------------------------------------- inflate (RFC 1951)

struct Bity<'a> {
    dane: &'a [u8],
    poz: usize,
    bufor: u32,
    ile: u32,
}

impl<'a> Bity<'a> {
    fn nowe(dane: &'a [u8]) -> Self {
        Self {
            dane,
            poz: 0,
            bufor: 0,
            ile: 0,
        }
    }

    fn bit(&mut self) -> Result<u32, String> {
        if self.ile == 0 {
            let b = *self
                .dane
                .get(self.poz)
                .ok_or_else(|| "Error -3 while decompressing data: incomplete stream".to_owned())?;
            self.poz += 1;
            self.bufor = u32::from(b);
            self.ile = 8;
        }
        let wynik = self.bufor & 1;
        self.bufor >>= 1;
        self.ile -= 1;
        Ok(wynik)
    }

    fn bity(&mut self, n: u32) -> Result<u32, String> {
        let mut w = 0u32;
        for k in 0..n {
            w |= self.bit()? << k;
        }
        Ok(w)
    }

    fn wyrownaj(&mut self) {
        self.ile = 0;
        self.bufor = 0;
    }

    fn bajt(&mut self) -> Result<u8, String> {
        let b = *self
            .dane
            .get(self.poz)
            .ok_or_else(|| "Error -3 while decompressing data: incomplete stream".to_owned())?;
        self.poz += 1;
        Ok(b)
    }
}

struct Huffman {
    mapa: std::collections::HashMap<(u32, u32), u16>,
    max_dlugosc: u32,
}

impl Huffman {
    fn z_dlugosci(dlugosci: &[u8]) -> Result<Self, String> {
        let mut liczba = [0u32; 16];
        for &l in dlugosci {
            if l > 15 {
                return Err("Error -3 while decompressing data: invalid code lengths".to_owned());
            }
            if l > 0 {
                liczba[usize::from(l)] += 1;
            }
        }
        let mut nastepny = [0u32; 16];
        let mut kod = 0u32;
        for bits in 1..=15 {
            kod = (kod + liczba[bits - 1]) << 1;
            nastepny[bits] = kod;
        }
        let mut mapa = std::collections::HashMap::new();
        let mut max_dlugosc = 0u32;
        for (symbol, &l) in dlugosci.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let l = u32::from(l);
            let k = nastepny[l as usize];
            nastepny[l as usize] += 1;
            mapa.insert((l, k), symbol as u16);
            max_dlugosc = max_dlugosc.max(l);
        }
        Ok(Self { mapa, max_dlugosc })
    }

    fn symbol(&self, bity: &mut Bity<'_>) -> Result<u16, String> {
        let mut kod = 0u32;
        for dl in 1..=self.max_dlugosc {
            kod = (kod << 1) | bity.bit()?;
            if let Some(&s) = self.mapa.get(&(dl, kod)) {
                return Ok(s);
            }
        }
        Err("Error -3 while decompressing data: invalid code".to_owned())
    }
}

const DLUGOSCI: [(u16, u32); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0),
    (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2),
    (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4),
    (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];

const ODLEGLOSCI: [(u32, u32); 30] = [
    (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2),
    (17, 3), (25, 3), (33, 4), (49, 4), (65, 5), (97, 5), (129, 6), (193, 6),
    (257, 7), (385, 7), (513, 8), (769, 8), (1025, 9), (1537, 9), (2049, 10), (3073, 10),
    (4097, 11), (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13),
];

fn drzewo_stale() -> Result<(Huffman, Huffman), String> {
    let mut lit = vec![0u8; 288];
    for (i, x) in lit.iter_mut().enumerate() {
        *x = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let odl = vec![5u8; 32];
    Ok((Huffman::z_dlugosci(&lit)?, Huffman::z_dlugosci(&odl)?))
}

fn drzewa_dynamiczne(bity: &mut Bity<'_>) -> Result<(Huffman, Huffman), String> {
    let hlit = bity.bity(5)? as usize + 257;
    let hdist = bity.bity(5)? as usize + 1;
    let hclen = bity.bity(4)? as usize + 4;
    const KOLEJNOSC: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut kody = vec![0u8; 19];
    for &indeks in KOLEJNOSC.iter().take(hclen) {
        kody[indeks] = bity.bity(3)? as u8;
    }
    let drzewo = Huffman::z_dlugosci(&kody)?;
    let mut dlugosci = Vec::with_capacity(hlit + hdist);
    while dlugosci.len() < hlit + hdist {
        let s = drzewo.symbol(bity)?;
        match s {
            0..=15 => dlugosci.push(s as u8),
            16 => {
                let powtorz = bity.bity(2)? as usize + 3;
                let poprzednia = *dlugosci
                    .last()
                    .ok_or_else(|| "Error -3 while decompressing data: invalid repeat".to_owned())?;
                dlugosci.extend(std::iter::repeat_n(poprzednia, powtorz));
            }
            17 => {
                let powtorz = bity.bity(3)? as usize + 3;
                dlugosci.extend(std::iter::repeat_n(0u8, powtorz));
            }
            18 => {
                let powtorz = bity.bity(7)? as usize + 11;
                dlugosci.extend(std::iter::repeat_n(0u8, powtorz));
            }
            _ => return Err("Error -3 while decompressing data: invalid code".to_owned()),
        }
    }
    if dlugosci.len() > hlit + hdist {
        dlugosci.truncate(hlit + hdist);
    }
    let lit = Huffman::z_dlugosci(&dlugosci[..hlit])?;
    let odl = Huffman::z_dlugosci(&dlugosci[hlit..])?;
    Ok((lit, odl))
}

fn inflate_raw(dane: &[u8]) -> Result<Vec<u8>, String> {
    let mut bity = Bity::nowe(dane);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let finalny = bity.bit()? == 1;
        let typ = bity.bity(2)?;
        match typ {
            0 => {
                bity.wyrownaj();
                let len = u16::from_le_bytes([bity.bajt()?, bity.bajt()?]);
                let nlen = u16::from_le_bytes([bity.bajt()?, bity.bajt()?]);
                if len != !nlen {
                    return Err("Error -3 while decompressing data: invalid stored block lengths".to_owned());
                }
                for _ in 0..len {
                    out.push(bity.bajt()?);
                }
            }
            1 | 2 => {
                let (lit, odl) = if typ == 1 {
                    drzewo_stale()?
                } else {
                    drzewa_dynamiczne(&mut bity)?
                };
                loop {
                    let s = lit.symbol(&mut bity)?;
                    match s {
                        0..=255 => out.push(s as u8),
                        256 => break,
                        257..=285 => {
                            let idx = (s - 257) as usize;
                            let (baza, extra) = DLUGOSCI[idx];
                            let dlugosc = u32::from(baza) + bity.bity(extra)?;
                            let ds = odl.symbol(&mut bity)?;
                            if ds >= 30 {
                                return Err("Error -3 while decompressing data: invalid distance code".to_owned());
                            }
                            let (baza_odl, extra_odl) = ODLEGLOSCI[ds as usize];
                            let odleglosc = (baza_odl + bity.bity(extra_odl)?) as usize;
                            if odleglosc == 0 || odleglosc > out.len() {
                                return Err("Error -3 while decompressing data: invalid distance too far back".to_owned());
                            }
                            for _ in 0..dlugosc {
                                let b = out[out.len() - odleglosc];
                                out.push(b);
                            }
                        }
                        _ => return Err("Error -3 while decompressing data: invalid literal/length code".to_owned()),
                    }
                }
            }
            _ => return Err("Error -3 while decompressing data: invalid block type".to_owned()),
        }
        if finalny {
            break;
        }
    }
    Ok(out)
}

// --------------------------------------------------------------------------- XML

#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub nazwa: String,
    pub atrybuty: Vec<(String, String)>,
    pub dzieci: Vec<Element>,
    pub tekst: String,
    pub iter_tekst: String,
}

impl Element {
    pub(crate) fn atrybut(&self, nazwa: &str) -> Option<&str> {
        self.atrybuty
            .iter()
            .find(|(k, _)| k == nazwa)
            .map(|(_, v)| v.as_str())
    }
}

struct ParserXml<'a> {
    d: &'a [u8],
    i: usize,
}

impl<'a> ParserXml<'a> {
    fn nowy(tekst: &'a str) -> Self {
        let d = tekst.as_bytes();
        let i = if d.starts_with(&[0xef, 0xbb, 0xbf]) { 3 } else { 0 };
        Self { d, i }
    }

    fn na_koncu(&self) -> bool {
        self.i >= self.d.len()
    }

    fn zaczyna(&self, pat: &[u8]) -> bool {
        self.d[self.i..].starts_with(pat)
    }

    fn szukaj(&self, pat: &[u8], od: usize) -> Option<usize> {
        self.d
            .get(od..)?
            .windows(pat.len())
            .position(|w| w == pat)
            .map(|p| od + p)
    }

    fn pomalu(&mut self, pat: &[u8]) -> Result<(), String> {
        let p = self
            .szukaj(pat, self.i)
            .ok_or_else(|| dw!("brak końca znacznika XML", "unterminated XML tag"))?;
        self.i = p + pat.len();
        Ok(())
    }

    fn bialy(&self, b: u8) -> bool {
        matches!(b, b' ' | b'\t' | b'\r' | b'\n')
    }

    fn pomin_biale(&mut self) {
        while !self.na_koncu() && self.bialy(self.d[self.i]) {
            self.i += 1;
        }
    }

    fn nazwa(&mut self) -> Result<String, String> {
        let start = self.i;
        while !self.na_koncu() {
            let b = self.d[self.i];
            if self.bialy(b) || matches!(b, b'/' | b'>' | b'=') {
                break;
            }
            self.i += 1;
        }
        if start == self.i {
            return Err(dw!("brak nazwy w XML", "missing name in XML"));
        }
        let s = std::str::from_utf8(&self.d[start..self.i])
            .map_err(|_| dw!("zły UTF-8 w XML", "bad UTF-8 in XML"))?;
        Ok(s.to_owned())
    }

    fn dokument(&mut self) -> Result<Element, String> {
        loop {
            self.pomin_biale();
            if self.na_koncu() {
                return Err(dw!("pusty XML", "empty XML"));
            }
            if self.zaczyna(b"<?") {
                self.pomalu(b"?>")?;
            } else if self.zaczyna(b"<!--") {
                self.pomalu(b"-->")?;
            } else if self.zaczyna(b"<!") {
                self.pomalu(b">")?;
            } else {
                break;
            }
        }
        let root = self.element()?;
        loop {
            self.pomin_biale();
            if self.na_koncu() {
                break;
            }
            if self.zaczyna(b"<?") {
                self.pomalu(b"?>")?;
            } else if self.zaczyna(b"<!--") {
                self.pomalu(b"-->")?;
            } else {
                return Err(dw!("dodatkowa treść po korzeniu XML", "extra content after the XML root"));
            }
        }
        Ok(root)
    }

    fn element(&mut self) -> Result<Element, String> {
        if !self.zaczyna(b"<") {
            return Err(dw!("oczekiwano < w XML", "expected < in XML"));
        }
        self.i += 1;
        let nazwa_surowa = self.nazwa()?;
        let nazwa = lokalna(&nazwa_surowa);
        let mut atrybuty: Vec<(String, String)> = Vec::new();
        let mut pusty = false;
        loop {
            self.pomin_biale();
            if self.na_koncu() {
                return Err(dw!("niezamknięty znacznik XML", "unclosed XML tag"));
            }
            if self.zaczyna(b"/>") {
                self.i += 2;
                pusty = true;
                break;
            }
            if self.zaczyna(b">") {
                self.i += 1;
                break;
            }
            let anazwa = self.nazwa()?;
            self.pomin_biale();
            if !self.zaczyna(b"=") {
                return Err(dw!("brak = w atrybucie XML", "missing = in an XML attribute"));
            }
            self.i += 1;
            self.pomin_biale();
            let cudzyslow = *self
                .d
                .get(self.i)
                .ok_or_else(|| dw!("brak wartości atrybutu", "missing attribute value"))?;
            if cudzyslow != b'"' && cudzyslow != b'\'' {
                return Err(dw!("zły cudzysłów w atrybucie XML", "bad quote in an XML attribute"));
            }
            self.i += 1;
            let start = self.i;
            while !self.na_koncu() && self.d[self.i] != cudzyslow {
                self.i += 1;
            }
            if self.na_koncu() {
                return Err(dw!("niezamknięty atrybut XML", "unclosed XML attribute"));
            }
            let surowa = std::str::from_utf8(&self.d[start..self.i])
                .map_err(|_| dw!("zły UTF-8 w XML", "bad UTF-8 in XML"))?;
            let wartosc = dekoduj_encje(surowa)?;
            self.i += 1;
            if anazwa == "xmlns" || anazwa.starts_with("xmlns:") {
                continue;
            }
            atrybuty.push((lokalna(&anazwa), wartosc));
        }
        let mut el = Element {
            nazwa,
            atrybuty,
            dzieci: Vec::new(),
            tekst: String::new(),
            iter_tekst: String::new(),
        };
        if pusty {
            return Ok(el);
        }
        loop {
            if self.na_koncu() {
                return Err("niezamknięty element XML".to_owned());
            }
            if self.zaczyna(b"</") {
                self.i += 2;
                let zamk = self.nazwa()?;
                self.pomin_biale();
                if !self.zaczyna(b">") {
                    return Err(dw!("zły koniec znacznika XML", "bad end of an XML tag"));
                }
                self.i += 1;
                if lokalna(&zamk) != el.nazwa {
                    return Err(dw!("niedopasowane znaczniki XML", "mismatched XML tags"));
                }
                return Ok(el);
            }
            if self.zaczyna(b"<!--") {
                self.pomalu(b"-->")?;
                continue;
            }
            if self.zaczyna(b"<![CDATA[") {
                self.i += 9;
                let p = self
                    .szukaj(b"]]>", self.i)
                    .ok_or_else(|| dw!("niezamknięte CDATA", "unclosed CDATA"))?;
                let s = std::str::from_utf8(&self.d[self.i..p])
                    .map_err(|_| dw!("zły UTF-8 w XML", "bad UTF-8 in XML"))?
                    .to_owned();
                self.i = p + 3;
                if el.dzieci.is_empty() {
                    el.tekst.push_str(&s);
                }
                el.iter_tekst.push_str(&s);
                continue;
            }
            if self.zaczyna(b"<?") {
                self.pomalu(b"?>")?;
                continue;
            }
            if self.zaczyna(b"<!") {
                self.pomalu(b">")?;
                continue;
            }
            if self.zaczyna(b"<") {
                let dziecko = self.element()?;
                el.iter_tekst.push_str(&dziecko.iter_tekst);
                el.dzieci.push(dziecko);
                continue;
            }
            let start = self.i;
            while !self.na_koncu() && self.d[self.i] != b'<' {
                self.i += 1;
            }
            let surowa = std::str::from_utf8(&self.d[start..self.i])
                .map_err(|_| dw!("zły UTF-8 w XML", "bad UTF-8 in XML"))?;
            let wartosc = dekoduj_encje(surowa)?;
            if el.dzieci.is_empty() {
                el.tekst.push_str(&wartosc);
            }
            el.iter_tekst.push_str(&wartosc);
        }
    }
}

fn lokalna(nazwa: &str) -> String {
    match nazwa.rsplit_once(':') {
        Some((_, lokal)) => lokal.to_owned(),
        None => nazwa.to_owned(),
    }
}

fn dekoduj_encje(s: &str) -> Result<String, String> {
    if !s.contains('&') {
        return Ok(s.to_owned());
    }
    let mut out = String::with_capacity(s.len());
    let bajty = s.as_bytes();
    let mut i = 0usize;
    while i < bajty.len() {
        if bajty[i] != b'&' {
            let znak = s[i..].chars().next().unwrap_or('\u{fffd}');
            out.push(znak);
            i += znak.len_utf8();
            continue;
        }
        let koniec = s[i..]
            .find(';')
            .map(|p| i + p)
            .ok_or_else(|| dw!("zła encja XML", "bad XML entity"))?;
        let encja = &s[i + 1..koniec];
        match encja {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if encja.starts_with("#x") || encja.starts_with("#X") => {
                let v = u32::from_str_radix(&encja[2..], 16)
                    .map_err(|_| dw!("zła encja XML", "bad XML entity"))?;
                out.push(char::from_u32(v).ok_or_else(|| dw!("zła encja XML", "bad XML entity"))?);
            }
            _ if encja.starts_with('#') => {
                let v: u32 = encja[1..]
                    .parse()
                    .map_err(|_| dw!("zła encja XML", "bad XML entity"))?;
                out.push(char::from_u32(v).ok_or_else(|| dw!("zła encja XML", "bad XML entity"))?);
            }
            _ => return Err(dw!("nieznana encja XML", "unknown XML entity")),
        }
        i = koniec + 1;
    }
    Ok(out)
}

pub(crate) fn parsuj_xml(tekst: &str) -> Result<Element, String> {
    ParserXml::nowy(tekst).dokument()
}

#[cfg(test)]
mod testy {
    use super::cp437;

    #[test]
    fn nazwy_ze_starych_archiwow_sa_czytelne() {
        assert_eq!(cp437(b"menu.txt"), "menu.txt");
        assert_eq!(cp437(&[0x80, 0x88, 0xa2, 0xff]), "Çêó\u{a0}");
    }
}
