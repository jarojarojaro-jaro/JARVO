const ZNACZNIK_SURROGATU: char = '\u{fffe}';

/// Zakodowanie napisu z kodekami Pythona (także samotne surrogaty) do poprawnego UTF-8:
/// U+FFFE to znak ucieczki, U+FFFE -> U+FFFE + 'f', samotny surrogat D800..DFFF -> U+FFFE + E000..E7FF.
pub fn napis_z_kodow(kody: &[u32]) -> String {
    let mut wynik = String::new();
    for &kod in kody {
        if kod == 0xfffe {
            wynik.push(ZNACZNIK_SURROGATU);
            wynik.push('f');
        } else if (0xd800..=0xdfff).contains(&kod) {
            wynik.push(ZNACZNIK_SURROGATU);
            if let Some(z) = char::from_u32(0xe000 + (kod - 0xd800)) {
                wynik.push(z);
            }
        } else if let Some(z) = char::from_u32(kod) {
            wynik.push(z);
        }
    }
    wynik
}

/// Odwrotność `napis_z_kodow`.
pub fn kody_z_napisu(s: &str) -> Vec<u32> {
    let mut wynik = Vec::with_capacity(s.len());
    let mut znaki = s.chars();
    while let Some(z) = znaki.next() {
        if z == ZNACZNIK_SURROGATU {
            match znaki.next() {
                Some('f') => wynik.push(0xfffe),
                Some(d) if ('\u{e000}'..='\u{e7ff}').contains(&d) => {
                    wynik.push(0xd800 + (d as u32 - 0xe000));
                }
                Some(inny) => {
                    wynik.push(0xfffe);
                    wynik.push(inny as u32);
                }
                None => wynik.push(0xfffe),
            }
        } else {
            wynik.push(z as u32);
        }
    }
    wynik
}

pub fn dodaj_utf8(kod: u32, out: &mut Vec<u8>) {
    if kod <= 0x7f {
        out.push(kod as u8);
    } else if kod <= 0x7ff {
        out.push(0xc0 | (kod >> 6) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0xffff {
        out.push(0xe0 | (kod >> 12) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0x10ffff {
        out.push(0xf0 | (kod >> 18) as u8);
        out.push(0x80 | ((kod >> 12) & 0x3f) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    }
}

fn kody_z_wtf8(bajty: &[u8]) -> Vec<u32> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let b = bajty[i];
        if b < 0x80 {
            wynik.push(b as u32);
            i += 1;
            continue;
        }
        let (dlugosc, min, start) = match b {
            0xc2..=0xdf => (2, 0x80, (b & 0x1f) as u32),
            0xe0..=0xef => (3, 0x800, (b & 0x0f) as u32),
            0xf0..=0xf4 => (4, 0x10000, (b & 0x07) as u32),
            _ => {
                wynik.push(0xfffd);
                i += 1;
                continue;
            }
        };
        if i + dlugosc > bajty.len() {
            wynik.push(0xfffd);
            i += 1;
            continue;
        }
        let mut kod = start;
        let mut ok = true;
        for j in 1..dlugosc {
            let c = bajty[i + j];
            if c & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            kod = (kod << 6) | (c & 0x3f) as u32;
        }
        if ok && kod >= min && kod <= 0x10ffff {
            wynik.push(kod);
            i += dlugosc;
        } else {
            wynik.push(0xfffd);
            i += 1;
        }
    }
    wynik
}

/// Napis z WTF-8 (surrogaty dozwolone, jak `str.encode("utf-8", "surrogatepass")`) do postaci rdzenia.
pub fn napis_z_wtf8(bajty: &[u8]) -> String {
    napis_z_kodow(&kody_z_wtf8(bajty))
}

/// Napis rdzenia z samotnymi surrogatami do WTF-8 (do Pythona `decode("utf-8", "surrogatepass")`).
pub fn wtf8_z_napisu(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        dodaj_utf8(kod, &mut out);
    }
    out
}
