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
        } else if b.is_ascii_alphanumeric()
            || matches!(b, b'_' | b'.' | b'-' | b'~')
            || safe.as_bytes().contains(&b)
        {
            wynik.push(b as char);
        } else {
            wynik.push('%');
            wynik.push(HEX[(b >> 4) as usize] as char);
            wynik.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    wynik
}

static BEZ_FORMATU_KARTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\s/-]").expect("wzór usuwania formatu karty")
});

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

impl Sterownik {
    /// Tekst bez haseł wpisanych z sejfu i ich postaci URL-encoded (dłuższe hasła maskowane jako pierwsze).
    pub(crate) fn bez_hasla(&self, tekst: &str) -> String {
        let hasla: Vec<String> = {
            let wpisane = zamek(&self.wpisane_hasla);
            wpisane.iter().cloned().collect()
        };
        if hasla.is_empty() || tekst.is_empty() {
            return tekst.to_owned();
        }
        let mut warianty: HashSet<String> = HashSet::new();
        for haslo in &hasla {
            if haslo.is_empty() {
                continue;
            }
            warianty.insert(haslo.clone());
            for zakod in [
                zakoduj_procentowo(haslo, "", false),
                zakoduj_procentowo(haslo, "-_.!~*'()", false),
                zakoduj_procentowo(haslo, "", true),
            ] {
                if !zakod.is_empty() && zakod != *haslo {
                    warianty.insert(zakod);
                }
            }
        }
        let mut lista: Vec<String> = warianty.into_iter().collect();
        lista.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
        let mut wynik = tekst.to_owned();
        for wzor in lista {
            if wynik.contains(wzor.as_str()) {
                wynik = wynik.replace(wzor.as_str(), UKRYTE_HASLO);
            }
        }
        wynik
    }

    /// Rekurencyjnie maskuje hasła z sejfu we wszystkich napisach struktury odpowiedzi.
    pub(crate) fn bez_hasla_w_strukturze(&self, wartosc: Value) -> Value {
        let puste = {
            let wpisane = zamek(&self.wpisane_hasla);
            wpisane.is_empty()
        };
        if puste {
            return wartosc;
        }
        match wartosc {
            Value::String(tekst) => Value::String(self.bez_hasla(&tekst)),
            Value::Array(lista) => Value::Array(
                lista
                    .into_iter()
                    .map(|x| self.bez_hasla_w_strukturze(x))
                    .collect(),
            ),
            Value::Object(mapa) => {
                let mut wynik = Map::new();
                for (k, v) in mapa {
                    wynik.insert(k, self.bez_hasla_w_strukturze(v));
                }
                Value::Object(wynik)
            }
            inne => inne,
        }
    }

    /// Końcowe maskowanie haseł z sejfu w odpowiedzi narzędzia (części tekstowe `content` i `structuredContent`).
    pub(crate) fn bez_hasla_w_odpowiedzi(&self, odp: Value) -> Value {
        let puste = {
            let wpisane = zamek(&self.wpisane_hasla);
            wpisane.is_empty()
        };
        if puste {
            return odp;
        }
        let mut obj = match odp {
            Value::Object(m) => m,
            inne => return inne,
        };
        if let Some(Value::Array(content)) = obj.get_mut("content") {
            for c in content.iter_mut() {
                if let Value::Object(element) = c {
                    let typ_tekst =
                        element.get("type").and_then(Value::as_str) == Some("text");
                    if typ_tekst {
                        let tekst = match element.get("text") {
                            Some(Value::String(s)) => s.clone(),
                            _ => continue,
                        };
                        let nowy = self.bez_hasla(&tekst);
                        element.insert("text".to_owned(), Value::String(nowy));
                    }
                }
            }
        }
        if let Some(v) = obj.get("structuredContent").cloned() {
            let nowy = self.bez_hasla_w_strukturze(v);
            obj.insert("structuredContent".to_owned(), nowy);
        }
        Value::Object(obj)
    }

    /// Wartość pola w migawce: numer, ważność i CVC wpisane z sejfu, każdy numer karty i hasła z sejfu ukryte.
    pub(crate) fn bez_karty(&self, wartosc: &str) -> String {
        let klucz = bez_formatu_karty(wartosc);
        let ukryta = {
            let wpisane = zamek(&self.wpisane_karty);
            !wpisane.is_empty() && wpisane.contains(&klucz)
        };
        if ukryta {
            return UKRYTA_KARTA.to_owned();
        }
        self.bez_hasla(&bez_numeru_karty(wartosc))
    }
}
