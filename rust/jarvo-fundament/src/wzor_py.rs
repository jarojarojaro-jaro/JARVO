//! Wzorce Pythona (`re` bez flagi ASCII) dla skrzyń `regex` i `fancy_regex`.
//!
//! W Pythonie `\w` to `L*`, `N*` i `_`, a `\s` obejmuje też U+001C do U+001F. W `regex` `\w` bierze dodatkowo znaki łączące,
//! `Pc` i ZWJ (U+FE0F po emoji byłby częścią słowa), a nie bierze `No` (`²`, `½`, `①`). `wzor_py` zamienia te klasy na pythonowe.

/// Zawartość klasy znaków równej pythonowemu `\w`.
pub(crate) const SLOWO: &str = r"\p{L}\p{N}_";
/// Granica słowa jak pythonowe `\b`, tylko dla `fancy_regex`.
pub(crate) const GRANICA: &str = r"(?:(?<=[\p{L}\p{N}_])(?![\p{L}\p{N}_])|(?<![\p{L}\p{N}_])(?=[\p{L}\p{N}_]))";

/// `\w`, `\W`, `\s` i `\S` jak w Pythonie. Fragmentów z `(?-u` nie zmienia. `\b` zostaje: gdy przy granicy może stać emoji,
/// znak łączący albo `²`, użyj `wzor_py_granice` z `fancy_regex`.
///
/// # Panics
/// Gdy `\W` albo `\S` stoi w klasie znaków (nie ma prostego odpowiednika).
pub fn wzor_py(wzor: &str) -> String {
    przepisz(wzor, false)
}

/// Jak `wzor_py`, także z `\b` i `\B` jak w Pythonie. Wynik wymaga `fancy_regex`.
///
/// # Panics
/// Jak `wzor_py`.
pub fn wzor_py_granice(wzor: &str) -> String {
    przepisz(wzor, true)
}

fn przepisz(wzor: &str, granice: bool) -> String {
    if wzor.contains("(?-u") {
        return wzor.to_owned();
    }
    let mut wynik = String::with_capacity(wzor.len() + 32);
    let mut klasa = 0_u32;
    let mut znaki = wzor.chars().peekable();
    while let Some(z) = znaki.next() {
        match z {
            '\\' => {
                let Some(n) = znaki.next() else {
                    wynik.push('\\');
                    break;
                };
                match (n, klasa > 0) {
                    ('w', true) => wynik.push_str(SLOWO),
                    ('w', false) => wynik.push_str(r"[\p{L}\p{N}_]"),
                    ('W', false) => wynik.push_str(r"[^\p{L}\p{N}_]"),
                    ('s', true) => wynik.push_str(r"\s\x1c-\x1f"),
                    ('s', false) => wynik.push_str(r"[\s\x1c-\x1f]"),
                    ('S', false) => wynik.push_str(r"[^\s\x1c-\x1f]"),
                    ('b', false) if granice => wynik.push_str(GRANICA),
                    ('B', false) if granice => {
                        wynik.push_str("(?!");
                        wynik.push_str(GRANICA);
                        wynik.push(')');
                    }
                    ('W' | 'S', true) => panic!("zaprzeczona klasa w klasie znaków: {wzor}"),
                    _ => {
                        wynik.push('\\');
                        wynik.push(n);
                    }
                }
            }
            '[' => {
                klasa += 1;
                wynik.push('[');
                // `[]...]` i `[^]...]`: pierwszy nawias zamykający jest zwykłym znakiem.
                if znaki.peek() == Some(&'^') {
                    znaki.next();
                    wynik.push('^');
                }
                if znaki.peek() == Some(&']') {
                    znaki.next();
                    wynik.push_str(r"\]");
                }
            }
            ']' if klasa > 0 => {
                klasa -= 1;
                wynik.push(']');
            }
            _ => wynik.push(z),
        }
    }
    wynik
}

#[cfg(test)]
mod testy {
    use super::{wzor_py, wzor_py_granice};
    use regex::Regex;

    #[test]
    fn slowa_i_biale_znaki_jak_w_pythonie() {
        let slowo = Regex::new(&format!("^{}$", wzor_py(r"\w"))).unwrap();
        for z in ["a", "ż", "_", "7", "²", "½", "①", "٣", "中"] {
            assert!(slowo.is_match(z), "{z}");
        }
        for z in ["\u{fe0f}", "\u{307}", "\u{200d}", "\u{203f}", "-", " "] {
            assert!(!slowo.is_match(z), "{z:?}");
        }
        let bialy = Regex::new(&format!("^{}$", wzor_py(r"\s"))).unwrap();
        assert!(
            ["\x1c", "\x1d", "\x1e", "\x1f", " ", "\u{a0}", "\u{85}"]
                .iter()
                .all(|z| bialy.is_match(z))
        );
        assert_eq!(
            wzor_py(r"[\w.-]+\\w\W[^]\w]"),
            r"[\p{L}\p{N}_.-]+\\w[^\p{L}\p{N}_][^\]\p{L}\p{N}_]"
        );
        assert_eq!(
            Regex::new(&wzor_py(r"\w+"))
                .unwrap()
                .find_iter("⚠️ karta m² 3½")
                .count(),
            3
        );
    }

    #[test]
    fn granica_po_emoji_i_znaku_laczacym() {
        let r = fancy_regex::Regex::new(&wzor_py_granice(r"\bkarta\b")).unwrap();
        assert!(r.is_match("⚠\u{fe0f}karta").unwrap());
        assert!(!r.is_match("m²karta").unwrap() && !r.is_match("kartana").unwrap());
    }
}
