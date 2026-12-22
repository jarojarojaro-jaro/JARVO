use super::*;

use std::sync::LazyLock;

use regex::Regex;

/// `quote`/`quote_plus` z `urllib.parse`: koduje bajty UTF-8, zostawia litery, cyfry, `_.-~` i znaki `safe`.
pub(crate) fn zakoduj_procentowo(tekst: &str, safe: &str, plus: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut wynik = String::with_capacity(tekst.len());
    for &b in tekst.as_bytes() {
        if plus && b == b' ' {
            wynik.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') || safe.as_bytes().contains(&b) {
            wynik.push(b as char);
        } else {
            wynik.push('%');
            wynik.push(HEX[(b >> 4) as usize] as char);
            wynik.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    wynik
}

static BEZ_FORMATU_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s/-]").expect("wzór usuwania formatu karty"));

/// `re.sub(r"[\s/-]", "", tekst)` z Pythona: wartość pola bez spacji, ukośników i myślników.
pub(crate) fn bez_formatu_karty(tekst: &str) -> String {
    BEZ_FORMATU_KARTY.replace_all(tekst, "").into_owned()
}

/// Losowe bajty z `getrandom` (`secrets.token_hex` i `secrets.choice` w Pythonie).
pub(crate) fn losowe_bajty(ile: usize) -> Option<Vec<u8>> {
    let mut bajty = vec![0u8; ile];
    getrandom::getrandom(&mut bajty).ok()?;
    Some(bajty)
}

/// Liczba z `[0, n)` bez odchylenia (`secrets.choice` / `SystemRandom._randbelow`).
pub(crate) fn losowy_indeks(n: usize) -> Option<usize> {
    if n <= 1 {
        return Some(0);
    }
    let n32 = u32::try_from(n).ok()?;
    let prog = u32::MAX - (u32::MAX % n32);
    loop {
        let mut bajty = [0u8; 4];
        getrandom::getrandom(&mut bajty).ok()?;
        let x = u32::from_le_bytes(bajty);
        if x < prog {
            return Some((x % n32) as usize);
        }
    }
}

/// Liczba zmiennoprzecinkowa z `[0, 1)` jak `random.Random.random()`.
pub(crate) fn losowe_f64() -> f64 {
    let Some(bajty) = losowe_bajty(8) else {
        return 0.5;
    };
    let mut osiem = [0u8; 8];
    osiem.copy_from_slice(&bajty);
    let x = u64::from_le_bytes(osiem);
    ((x >> 11) as f64) / ((1u64 << 53) as f64)
}

/// `random.Random.uniform(a, b)`.
pub(crate) fn losowe_z_zakresu(a: f64, b: f64) -> f64 {
    a + (b - a) * losowe_f64()
}

pub(super) fn token_hex(ile: usize) -> Wynik<String> {
    let bajty = losowe_bajty(ile).ok_or_else(|| Blad::nowy("los", "brak losowości"))?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(ile * 2);
    for b in bajty {
        wynik.push(HEX[(b >> 4) as usize] as char);
        wynik.push(HEX[(b & 0x0f) as usize] as char);
    }
    Ok(wynik)
}

/// Warianty kodowania powstają raz przed wpisaniem, nie przy każdym napisie drzewa AX.
#[derive(Default)]
pub(crate) struct Maski {
    wzory: Vec<(String, &'static str)>,
}

impl std::fmt::Debug for Maski {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Maski").finish_non_exhaustive()
    }
}

impl Maski {
    pub(crate) fn dodaj(&mut self, tekst: &str, maska: &'static str) {
        if tekst.is_empty() || self.wzory.iter().any(|(s, _)| s == tekst) {
            return;
        }
        let mut nowe = if maska == UKRYTA_KARTA {
            super::stan::warianty_karty(&bez_formatu_karty(tekst))
        } else {
            Vec::new()
        };
        nowe.extend([
            tekst.to_owned(),
            zakoduj_procentowo(tekst, "", false),
            zakoduj_procentowo(tekst, "-_.!~*'()", false),
            zakoduj_procentowo(tekst, "", true),
        ]);
        for wzor in nowe {
            if !wzor.is_empty() && !self.wzory.iter().any(|(s, _)| s == &wzor) {
                self.wzory.push((wzor, maska));
            }
        }
        self.wzory.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
    }

    pub(super) fn dla_obrazu(&self) -> Option<String> {
        if self.wzory.is_empty() {
            return None;
        }
        let dane: Vec<_> = self.wzory.iter().map(|(s, _)| s).collect();
        Some(serde_json::to_string(&dane).expect("napisy JSON"))
    }

    fn ukryj(&self, tekst: &mut String) {
        for (wzor, maska) in &self.wzory {
            if tekst.contains(wzor) {
                *tekst = tekst.replace(wzor, maska);
            }
        }
    }

    fn ukryj_w(&self, v: &mut Value) {
        match v {
            Value::String(s) => self.ukryj(s),
            Value::Array(a) => a.iter_mut().for_each(|x| self.ukryj_w(x)),
            Value::Object(o) => {
                for (klucz, x) in o {
                    if !matches!(klucz.as_str(), "snapshot_id" | "element_token") {
                        self.ukryj_w(x);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Sterownik {
    pub(crate) fn bez_hasla(&self, tekst: &str) -> String {
        let mut wynik = tekst.to_owned();
        zamek(&self.maski).ukryj(&mut wynik);
        wynik
    }

    pub(crate) fn bez_hasla_w_strukturze(&self, mut wartosc: Value) -> Value {
        let maski = zamek(&self.maski);
        if !maski.wzory.is_empty() {
            maski.ukryj_w(&mut wartosc);
        }
        wartosc
    }

    pub(crate) fn bez_hasla_w_odpowiedzi(&self, mut odp: Value) -> Value {
        let maski = zamek(&self.maski);
        if !maski.wzory.is_empty() {
            if let Some(content) = odp.get_mut("content").and_then(Value::as_array_mut) {
                for czesc in content {
                    if czesc["type"] == "text"
                        && let Some(Value::String(s)) = czesc.get_mut("text")
                    {
                        maski.ukryj(s);
                    }
                }
            }
            if let Some(sc) = odp.get_mut("structuredContent") {
                maski.ukryj_w(sc);
            }
        }
        odp
    }

    pub(crate) fn bez_karty(&self, wartosc: &str) -> String {
        let mut wynik = bez_numeru_karty(wartosc);
        zamek(&self.maski).ukryj(&mut wynik);
        wynik
    }
}
