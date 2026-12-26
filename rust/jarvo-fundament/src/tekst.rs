use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub(crate) const WZOR_SEKRETU: &str = r"TOKEN|KEY|SECRET|PASS|HASLO|KLUCZ|AUTH|COOKIE";
pub(crate) const WZOR_URL_Z_HASLEM: &str = r"(\w+://)[^/\s@]+@";
static URL_Z_HASLEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_URL_Z_HASLEM).unwrap());

pub fn sekret(nazwa: &str) -> bool {
    let duza = nazwa.to_uppercase();
    WZOR_SEKRETU.split('|').any(|czesc| duza.contains(czesc))
}

pub fn bez_sekretow(tekst: &str) -> String {
    URL_Z_HASLEM.replace_all(tekst, "${1}***@").into_owned()
}

/// Pythonowe `str.isalnum()` nie obejmuje znaków łączących z właściwością Other_Alphabetic.
pub fn alfanumeryczny(c: char) -> bool {
    c.is_alphanumeric() && !is_combining_mark(c)
}

/// Klucz porównania nazw i wzmianek, nie tekst do wyświetlenia.
pub fn zloz(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.nfkd()
        .filter(|&c| !is_combining_mark(c))
        .map(|c| if matches!(c, 'ł' | 'Ł') { 'l' } else { c })
        .collect::<String>()
        .to_lowercase()
}

pub fn linie(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut poczatek = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        if matches!(
            z,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            wynik.push(&s[poczatek..i]);
            poczatek = i + z.len_utf8();
            if z == '\r' && iter.next_if(|&(_, c)| c == '\n').is_some() {
                poczatek += 1;
            }
        }
    }
    if poczatek < s.len() {
        wynik.push(&s[poczatek..]);
    }
    wynik
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn zgodne_klucze_nazw() {
        assert_eq!(zloz("ŁÓDŹ Żółć ﬁ"), "lodz zolc fi");
        assert_eq!(zloz("ło\u{301}dz\u{301}"), "lodz");
    }
}
