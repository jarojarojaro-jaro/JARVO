//! Przyrostowy odczyt argumentów narzędzia z niepełnego JSON-a (port `ArgumentyNaZywo` z `sesje/plugin/__init__.py`).
//!
//! Operuje na kodach Unicode (u32) dekodowanych z WTF-8 (poprawny UTF-8 plus 3-bajtowe surogaty
//! `0xD800..=0xDFFF` z Pythona `encode("utf-8", "surrogatepass")`). Dzięki temu zachowanie jest 1:1
//! z iteracją `for c in kawalek:` w CPythonie, także dla par zastępczych i samotnych surogatów
//! rozdzielonych między dowolne kawałki.

const KLUCZE_KODU: &[&str] = &["content", "new_string", "patch", "code"];
const KLUCZE_SCIEZKI: &[&str] = &["path", "file_path"];
const MAKS_SCIEZKA: usize = 1000;

/// Dekoduje kolejny kod Unicode z bufora WTF-8 (poprawny UTF-8 lub 3-bajtowy surogat CESU-8/WTF-8).
#[inline]
pub fn next_wtf8(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos >= bytes.len() {
        return None;
    }
    let b0 = bytes[*pos];
    if b0 < 0x80 {
        *pos += 1;
        return Some(b0 as u32);
    }
    if b0 & 0xE0 == 0xC0 && *pos + 1 < bytes.len() {
        let b1 = bytes[*pos + 1];
        if b1 & 0xC0 == 0x80 {
            *pos += 2;
            return Some(((b0 as u32 & 0x1F) << 6) | (b1 as u32 & 0x3F));
        }
    }
    if b0 & 0xF0 == 0xE0 && *pos + 2 < bytes.len() {
        let b1 = bytes[*pos + 1];
        let b2 = bytes[*pos + 2];
        if b1 & 0xC0 == 0x80 && b2 & 0xC0 == 0x80 {
            *pos += 3;
            return Some(((b0 as u32 & 0x0F) << 12) | ((b1 as u32 & 0x3F) << 6) | (b2 as u32 & 0x3F));
        }
    }
    if b0 & 0xF8 == 0xF0 && *pos + 3 < bytes.len() {
        let b1 = bytes[*pos + 1];
        let b2 = bytes[*pos + 2];
        let b3 = bytes[*pos + 3];
        if b1 & 0xC0 == 0x80 && b2 & 0xC0 == 0x80 && b3 & 0xC0 == 0x80 {
            *pos += 4;
            return Some(
                ((b0 as u32 & 0x07) << 18)
                    | ((b1 as u32 & 0x3F) << 12)
                    | ((b2 as u32 & 0x3F) << 6)
                    | (b3 as u32 & 0x3F),
            );
        }
    }
    // Niepoprawny bajt (nie powinien wystąpić z encode('utf-8', 'surrogatepass')): znak zastępczy.
    *pos += 1;
    Some(0xFFFD)
}

/// Zapisuje kod Unicode (w tym samotny surogat `0xD800..=0xDFFF`) w kodowaniu WTF-8.
/// Zwraca `true`, jeśli zapisany kod był surogatem spoza poprawnego UTF-8.
#[inline]
pub fn push_wtf8(out: &mut Vec<u8>, code: u32) -> bool {
    if code < 0x80 {
        out.push(code as u8);
        false
    } else if code < 0x800 {
        out.push((0xC0 | (code >> 6)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
        false
    } else if code < 0x10000 {
        out.push((0xE0 | (code >> 12)) as u8);
        out.push((0x80 | ((code >> 6) & 0x3F)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
        (0xD800..=0xDFFF).contains(&code)
    } else {
        out.push((0xF0 | (code >> 18)) as u8);
        out.push((0x80 | ((code >> 12) & 0x3F)) as u8);
        out.push((0x80 | ((code >> 6) & 0x3F)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cel {
    Brak,
    Kod,
    Sciezka,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ucieczka {
    Brak,
    Ukosen,
    Unicode { len: u8, buf: [u32; 4] },
}

/// Stan parsera przyrostowego dla jednego slotu narzędzia.
#[derive(Debug, Clone)]
pub struct ArgumentyNaZywo {
    glebokosc: i64,
    w_napisie: bool,
    czeka_klucz: bool,
    to_klucz: bool,
    bufor_klucza: Vec<u8>,
    klucz: Option<Vec<u8>>,
    cel: Cel,
    ucieczka: Ucieczka,
    wysoki: Option<u32>,
    klucz_kodu: Option<Vec<u8>>,
    bufor_sciezki: Vec<u8>,
    dl_sciezki: usize,
    sciezka: Option<Vec<u8>>,
    sciezka_ma_surogat: bool,
}

impl Default for ArgumentyNaZywo {
    fn default() -> Self {
        Self::new()
    }
}

impl ArgumentyNaZywo {
    pub fn new() -> Self {
        Self {
            glebokosc: 0,
            w_napisie: false,
            czeka_klucz: false,
            to_klucz: false,
            bufor_klucza: Vec::new(),
            klucz: None,
            cel: Cel::Brak,
            ucieczka: Ucieczka::Brak,
            wysoki: None,
            klucz_kodu: None,
            bufor_sciezki: Vec::new(),
            dl_sciezki: 0,
            sciezka: None,
            sciezka_ma_surogat: false,
        }
    }

    #[inline]
    fn ucieczka_prosta(c: u32) -> u32 {
        match c {
            0x6E => 0x0A, // n -> \n
            0x74 => 0x09, // t -> \t
            0x72 => 0x0D, // r -> \r
            0x62 => 0x08, // b -> \b
            0x66 => 0x0C, // f -> \f
            _ => c,
        }
    }

    #[inline]
    fn znak(&mut self, ch: u32, out: &mut Vec<u8>, out_surogat: &mut bool) {
        if self.to_klucz {
            let _ = push_wtf8(&mut self.bufor_klucza, ch);
        } else if self.cel == Cel::Kod {
            if push_wtf8(out, ch) {
                *out_surogat = true;
            }
        } else if self.cel == Cel::Sciezka && self.dl_sciezki < MAKS_SCIEZKA {
            if push_wtf8(&mut self.bufor_sciezki, ch) {
                self.sciezka_ma_surogat = true;
            }
            self.dl_sciezki += 1;
        }
    }

    #[inline]
    fn para_bez_drugiej(&mut self, out: &mut Vec<u8>, out_surogat: &mut bool) {
        if self.wysoki.is_some() {
            self.wysoki = None;
            self.znak(0xFFFD, out, out_surogat);
        }
    }

    #[inline]
    fn jest_kluczem(klucz: &[u8], lista: &[&str]) -> bool {
        lista.iter().any(|k| k.as_bytes() == klucz)
    }

    /// Karmi parser kolejnym fragmentem JSON-a (WTF-8). Zwraca `true`, jeśli `out` zawiera samotny surogat.
    pub fn karm(&mut self, kawalek: &[u8], out: &mut Vec<u8>) -> bool {
        let mut out_surogat = false;
        let mut pos = 0;
        while let Some(c) = next_wtf8(kawalek, &mut pos) {
            if self.w_napisie {
                match self.ucieczka {
                    Ucieczka::Ukosen => {
                        if c == b'u' as u32 {
                            self.ucieczka = Ucieczka::Unicode { len: 0, buf: [0; 4] };
                            continue;
                        }
                        self.ucieczka = Ucieczka::Brak;
                        self.para_bez_drugiej(out, &mut out_surogat);
                        let zn = Self::ucieczka_prosta(c);
                        self.znak(zn, out, &mut out_surogat);
                        continue;
                    }
                    Ucieczka::Unicode { mut len, mut buf } => {
                        buf[len as usize] = c;
                        len += 1;
                        if len < 4 {
                            self.ucieczka = Ucieczka::Unicode { len, buf };
                            continue;
                        }
                        self.ucieczka = Ucieczka::Brak;
                        let kod = parsuj_hex4(buf).unwrap_or(0xFFFD);
                        if (0xD800..0xDC00).contains(&kod) {
                            self.para_bez_drugiej(out, &mut out_surogat);
                            self.wysoki = Some(kod);
                            continue;
                        }
                        let ch = if (0xDC00..0xE000).contains(&kod) {
                            let res = match self.wysoki {
                                Some(w) => 0x10000 + ((w - 0xD800) << 10) + (kod - 0xDC00),
                                None => 0xFFFD,
                            };
                            self.wysoki = None;
                            res
                        } else {
                            self.para_bez_drugiej(out, &mut out_surogat);
                            kod
                        };
                        self.znak(ch, out, &mut out_surogat);
                        continue;
                    }
                    Ucieczka::Brak => {}
                }
                if c == b'\\' as u32 {
                    self.ucieczka = Ucieczka::Ukosen;
                    continue;
                }
                self.para_bez_drugiej(out, &mut out_surogat);
                if c == b'"' as u32 {
                    self.w_napisie = false;
                    if self.to_klucz {
                        self.klucz = Some(std::mem::take(&mut self.bufor_klucza));
                        self.to_klucz = false;
                    } else if self.cel == Cel::Sciezka {
                        self.sciezka = Some(std::mem::take(&mut self.bufor_sciezki));
                    }
                    self.cel = Cel::Brak;
                    continue;
                }
                self.znak(c, out, &mut out_surogat);
                continue;
            }
            if c == b'"' as u32 {
                self.w_napisie = true;
                self.to_klucz = self.glebokosc == 1 && self.czeka_klucz;
                if self.to_klucz {
                    self.bufor_klucza.clear();
                } else if self.glebokosc == 1
                    && let Some(klucz) = self.klucz.as_deref()
                {
                    if Self::jest_kluczem(klucz, KLUCZE_KODU)
                        && (self.klucz_kodu.is_none() || self.klucz_kodu.as_deref() == Some(klucz))
                    {
                        if self.klucz_kodu.is_none() {
                            self.klucz_kodu = Some(klucz.to_vec());
                        }
                        self.cel = Cel::Kod;
                    } else if Self::jest_kluczem(klucz, KLUCZE_SCIEZKI) && self.sciezka.is_none() {
                        self.cel = Cel::Sciezka;
                        self.bufor_sciezki.clear();
                        self.dl_sciezki = 0;
                        self.sciezka_ma_surogat = false;
                    }
                }
            } else if c == b'{' as u32 || c == b'[' as u32 {
                self.glebokosc += 1;
                self.czeka_klucz = c == b'{' as u32 && self.glebokosc == 1;
            } else if c == b'}' as u32 || c == b']' as u32 {
                self.glebokosc -= 1;
            } else if self.glebokosc == 1 && c == b':' as u32 {
                self.czeka_klucz = false;
            } else if self.glebokosc == 1 && c == b',' as u32 {
                self.czeka_klucz = true;
            }
        }
        out_surogat
    }

    /// Zwraca `(bajty_wtf8, ma_surogat)` dla domkniętej ścieżki albo `None`.
    pub fn sciezka(&self) -> Option<(&[u8], bool)> {
        self.sciezka.as_deref().map(|b| (b, self.sciezka_ma_surogat))
    }

    /// Czy ścieżka jest już domknięta.
    pub fn ma_sciezke(&self) -> bool {
        self.sciezka.is_some()
    }
}

/// Parsuje dokładnie 4 znaki heksadecymalne w sposób zgodny z Pythonowym `int(s, 16)`:
/// dopuszcza cyfry ASCII, `a-f`/`A-F`, ale nie toleruje `_`, znaków `+`/`-` i spacji?
/// Uwaga: w oryginale `int(self.ucieczka[1:], 16)` w Pythonie akceptuje też wiodące/końcowe spacje,
/// znak `+`/`-` oraz `_` między cyframi oraz cyfry Unicode `Decimal` (jak `٠`). Zachowajmy 1:1.
#[inline]
fn parsuj_hex4(buf: [u32; 4]) -> Option<u32> {
    // Szybka ścieżka dla 99.9999%: 4 cyfry hex ASCII
    let mut val = 0u32;
    let mut szybka = true;
    for &c in &buf {
        let d = match c {
            0x30..=0x39 => c - 0x30,      // '0'..='9'
            0x61..=0x66 => c - 0x61 + 10, // 'a'..='f'
            0x41..=0x46 => c - 0x41 + 10, // 'A'..='F'
            _ => {
                szybka = false;
                break;
            }
        };
        val = (val << 4) | d;
    }
    if szybka {
        return Some(val);
    }
    // Wolna ścieżka: dokładna emulacja `int(s, 16)` Pythona na 4 znakach (np. "  1a", "+1a", "1_a", "-1").
    let mut chars = Vec::with_capacity(4);
    for &c in &buf {
        let ch = char::from_u32(c)?;
        chars.push(ch);
    }
    let s: String = chars.into_iter().collect();
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (neg, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r)
    } else {
        (false, trimmed)
    };
    if rest.is_empty() || rest.starts_with('_') || rest.ends_with('_') || rest.contains("__") {
        return None;
    }
    let mut acc = 0i32;
    for ch in rest.chars() {
        if ch == '_' {
            continue;
        }
        let d = if ch.is_ascii_hexdigit() {
            ch.to_digit(16)? as i32
        } else {
            return None;
        };
        acc = acc * 16 + d;
    }
    if neg {
        acc = -acc;
    }
    // Pythonowy `chr(kod)` dla ujemnego rzuca ValueError; w oryginale tylko ValueError przy `int(...)` -> 0xFFFD,
    // a w praktyce poprawne `\uXXXX` nie ma minusa (obsłużymy < 0 też bezpiecznie jako 0xFFFD).
    if acc < 0 { None } else { Some(acc as u32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn karm_str(p: &mut ArgumentyNaZywo, s: &str) -> String {
        let mut out = Vec::new();
        p.karm(s.as_bytes(), &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn podstawowy_i_pary_zastepcze() {
        let tekst = r#"{"path": "gra/index.html", "content": "linia \"1\"\n\t\ud83d\ude00 \u2028 koniec\\", "extra": {"content": "nie"}}"#;
        let oczekiwany = "linia \"1\"\n\t😀 \u{2028} koniec\\";
        for krok in [1, 2, 3, 5, 7, tekst.len()] {
            let mut p = ArgumentyNaZywo::new();
            let mut out = String::new();
            let znaki: Vec<char> = tekst.chars().collect();
            for chunk in znaki.chunks(krok) {
                let s: String = chunk.iter().collect();
                out.push_str(&karm_str(&mut p, &s));
            }
            assert_eq!(out, oczekiwany, "krok={krok}");
            assert_eq!(p.sciezka().unwrap().0, b"gra/index.html");
        }
    }

    #[test]
    fn samotne_surogaty_i_zle_u() {
        let mut p = ArgumentyNaZywo::new();
        let mut out = Vec::new();
        p.karm(br#"{"content": "\ud83dX\ude00\u12zz\ud83d"}"#, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "\u{FFFD}X\u{FFFD}\u{FFFD}\u{FFFD}");
    }

    #[test]
    fn urwany_strumien_trzyma_stan() {
        let mut p = ArgumentyNaZywo::new();
        assert_eq!(karm_str(&mut p, r#"{"content": "a\ud83"#), "a");
        assert_eq!(karm_str(&mut p, r#"d\ude"#), "");
        assert_eq!(karm_str(&mut p, r#"00b"#), "😀b");
    }

    #[test]
    fn limit_sciezki_1000() {
        let dluga = "ą".repeat(1200);
        let tekst = format!(r#"{{"path": "{dluga}"}}"#);
        let mut p = ArgumentyNaZywo::new();
        assert_eq!(karm_str(&mut p, &tekst), "");
        let (sc, _) = p.sciezka().unwrap();
        assert_eq!(std::str::from_utf8(sc).unwrap().chars().count(), 1000);
    }

    #[test]
    fn wtf8_surowy_surogat() {
        // Samotny wysoki surogat U+D83D w WTF-8: ED A0 BD
        let mut we = Vec::new();
        we.extend_from_slice(br#"{"content": ""#);
        we.extend_from_slice(&[0xED, 0xA0, 0xBD]);
        we.extend_from_slice(br#""}"#);
        let mut p = ArgumentyNaZywo::new();
        let mut out = Vec::new();
        let ma = p.karm(&we, &mut out);
        assert!(ma);
        assert_eq!(out, vec![0xED, 0xA0, 0xBD]);
    }
}
