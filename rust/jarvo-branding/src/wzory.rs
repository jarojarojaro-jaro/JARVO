//! Wzorce i podmiany w stylu Pythona `re` dla `branding/patch_dashboard.py` (c69cbc2b).
//!
//! Skrzynia `regex` nie ma lookaround ani odwołań wstecznych w samym wzorcu. Lookaround na brzegach wzorca
//! (jak w `powloka.json`) jest tu sprawdzany przy dopasowaniu, a `\w` znaczy to samo co w Pythonie:
//! litery, cyfry i podkreślenie (`\p{L}\p{N}_`), bez znaków łączących.

use regex::{Captures, Regex, RegexBuilder};

use jarvo_rdzen::{Blad, Rodzaj};

#[derive(Debug, Clone, Copy)]
enum Miejsce {
    PrzedStartem,
    PoStarcie,
    PrzedKoncem,
    PoKoncu,
}

#[derive(Debug)]
struct Warunek {
    re: Regex,
    negatywny: bool,
    miejsce: Miejsce,
}

/// Skompilowany wzorzec Pythona z obsługą `\w` i lookaround na brzegach.
#[derive(Debug)]
pub(crate) struct Wzor {
    re: Regex,
    warunki: Vec<Warunek>,
}

fn blad_re(tekst: impl std::fmt::Display) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, format!("re.error: {tekst}"))
}

/// Zamienia `\w` na klasę Pythona (`\p{L}\p{N}_`); resztę składni zostawia dla `regex`.
fn tlumacz_wzor(wzor: &str) -> String {
    let mut wynik = String::with_capacity(wzor.len());
    let mut w_klasie = false;
    let mut znaki = wzor.chars();
    while let Some(c) = znaki.next() {
        if c == '\\' {
            if let Some(n) = znaki.next() {
                match n {
                    'w' => {
                        if w_klasie {
                            wynik.push_str("\\p{L}\\p{N}_");
                        } else {
                            wynik.push_str("[\\p{L}\\p{N}_]");
                        }
                    }
                    'W' => {
                        if w_klasie {
                            wynik.push_str("\\W");
                        } else {
                            wynik.push_str("[^\\p{L}\\p{N}_]");
                        }
                    }
                    _ => {
                        wynik.push('\\');
                        wynik.push(n);
                    }
                }
            } else {
                wynik.push('\\');
            }
            continue;
        }
        match c {
            '[' if !w_klasie => {
                w_klasie = true;
                wynik.push(c);
            }
            ']' if w_klasie => {
                w_klasie = false;
                wynik.push(c);
            }
            _ => wynik.push(c),
        }
    }
    wynik
}

/// Koniec grupy zaczynającej się na `start` (indeks bajtowy `(`), z pominięciem klas i ucieczek.
fn koniec_grupy(pat: &str, start: usize) -> Option<usize> {
    let mut glebokosc = 0usize;
    let mut w_klasie = false;
    let mut ucieczka = false;
    for (przesuniecie, c) in pat[start..].char_indices() {
        let i = start + przesuniecie;
        if ucieczka {
            ucieczka = false;
            continue;
        }
        if c == '\\' {
            ucieczka = true;
            continue;
        }
        if w_klasie {
            if c == ']' {
                w_klasie = false;
            }
            continue;
        }
        match c {
            '[' => w_klasie = true,
            '(' => glebokosc += 1,
            ')' => {
                glebokosc = glebokosc.saturating_sub(1);
                if glebokosc == 0 {
                    return Some(i + c.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn zrob_warunek(inner: &str, negatywny: bool, miejsce: Miejsce) -> Result<Warunek, Blad> {
    let przetlumaczony = tlumacz_wzor(inner);
    let wzor = match miejsce {
        Miejsce::PrzedStartem | Miejsce::PrzedKoncem => format!("(?:{przetlumaczony})\\z"),
        Miejsce::PoStarcie | Miejsce::PoKoncu => format!("\\A(?:{przetlumaczony})"),
    };
    let re = Regex::new(&wzor).map_err(blad_re)?;
    Ok(Warunek { re, negatywny, miejsce })
}

fn wyciagnij_poczatkowe(pat: &mut String, warunki: &mut Vec<Warunek>) -> Result<(), Blad> {
    loop {
        let (lookbehind, negatywny, prefiks) = if pat.starts_with("(?<=") {
            (true, false, 4)
        } else if pat.starts_with("(?<!") {
            (true, true, 4)
        } else if pat.starts_with("(?=") {
            (false, false, 3)
        } else if pat.starts_with("(?!") {
            (false, true, 3)
        } else {
            break;
        };
        let close = koniec_grupy(pat, 0).ok_or_else(|| blad_re("niepełny lookaround"))?;
        if close < prefiks + 1 {
            return Err(blad_re("niepełny lookaround"));
        }
        let inner = pat[prefiks..close - 1].to_owned();
        let miejsce = if lookbehind {
            Miejsce::PrzedStartem
        } else {
            Miejsce::PoStarcie
        };
        warunki.push(zrob_warunek(&inner, negatywny, miejsce)?);
        let reszta = pat[close..].to_owned();
        *pat = reszta;
    }
    Ok(())
}

fn wyciagnij_koncowe(pat: &mut String, warunki: &mut Vec<Warunek>) -> Result<(), Blad> {
    loop {
        let mut kandydat: Option<(usize, usize, bool, bool, usize)> = None;
        let mut i = 0usize;
        while i < pat.len() {
            let c = pat[i..].chars().next().unwrap();
            if c == '\\' {
                i += c.len_utf8();
                if i < pat.len() {
                    let z = pat[i..].chars().next().unwrap();
                    i += z.len_utf8();
                }
                continue;
            }
            if c == '[' {
                i += c.len_utf8();
                let mut ucieczka = false;
                while i < pat.len() {
                    let z = pat[i..].chars().next().unwrap();
                    i += z.len_utf8();
                    if ucieczka {
                        ucieczka = false;
                    } else if z == '\\' {
                        ucieczka = true;
                    } else if z == ']' {
                        break;
                    }
                }
                continue;
            }
            if c == '(' {
                let (lookbehind, negatywny, prefiks) = if pat[i..].starts_with("(?<=") {
                    (true, false, 4)
                } else if pat[i..].starts_with("(?<!") {
                    (true, true, 4)
                } else if pat[i..].starts_with("(?=") {
                    (false, false, 3)
                } else if pat[i..].starts_with("(?!") {
                    (false, true, 3)
                } else {
                    (false, false, 0)
                };
                if prefiks > 0 {
                    if let Some(close) = koniec_grupy(pat, i) {
                        if close == pat.len() {
                            kandydat = Some((i, close, lookbehind, negatywny, prefiks));
                        }
                        i = close;
                        continue;
                    }
                }
                if let Some(close) = koniec_grupy(pat, i) {
                    i = close;
                    continue;
                }
                i += c.len_utf8();
                continue;
            }
            i += c.len_utf8();
        }
        let Some((start, close, lookbehind, negatywny, prefiks)) = kandydat else {
            break;
        };
        let inner = pat[start + prefiks..close - 1].to_owned();
        let miejsce = if lookbehind {
            Miejsce::PrzedKoncem
        } else {
            Miejsce::PoKoncu
        };
        warunki.push(zrob_warunek(&inner, negatywny, miejsce)?);
        pat.truncate(start);
    }
    Ok(())
}

fn nastepna_granica(tekst: &str, idx: usize) -> usize {
    if idx >= tekst.len() {
        return tekst.len();
    }
    idx + tekst[idx..].chars().next().map(char::len_utf8).unwrap_or(0)
}

fn grupa(caps: &Captures, idx: usize) -> Result<String, Blad> {
    if idx >= caps.len() {
        return Err(blad_re(format!("invalid group reference {idx}")));
    }
    Ok(caps.get(idx).map(|m| m.as_str().to_owned()).unwrap_or_default())
}

/// Rozwija szablon zamiany Pythona (`\1`, `\g<1>`, `\\`, `\n`…) na tekst.
pub(crate) fn rozwin_szablon(szablon: &str, caps: &Captures) -> Result<String, Blad> {
    let znaki: Vec<char> = szablon.chars().collect();
    let mut wynik = String::with_capacity(szablon.len());
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c != '\\' {
            wynik.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= znaki.len() {
            wynik.push('\\');
            break;
        }
        let n = znaki[i];
        match n {
            '\\' => {
                wynik.push('\\');
                i += 1;
            }
            'n' => {
                wynik.push('\n');
                i += 1;
            }
            'r' => {
                wynik.push('\r');
                i += 1;
            }
            't' => {
                wynik.push('\t');
                i += 1;
            }
            'f' => {
                wynik.push('\u{0c}');
                i += 1;
            }
            'v' => {
                wynik.push('\u{0b}');
                i += 1;
            }
            'a' => {
                wynik.push('\u{07}');
                i += 1;
            }
            'b' => {
                wynik.push('\u{08}');
                i += 1;
            }
            'g' => {
                if i + 1 >= znaki.len() || znaki[i + 1] != '<' {
                    return Err(blad_re("bad escape \\g"));
                }
                let start = i + 2;
                let mut j = start;
                while j < znaki.len() && znaki[j] != '>' {
                    j += 1;
                }
                if j >= znaki.len() {
                    return Err(blad_re("bad group name"));
                }
                let nazwa: String = znaki[start..j].iter().collect();
                let idx = nazwa
                    .parse::<usize>()
                    .map_err(|_| blad_re(format!("bad group name {nazwa}")))?;
                wynik.push_str(&grupa(caps, idx)?);
                i = j + 1;
            }
            d if d.is_ascii_digit() => {
                if d == '0' {
                    let mut wartosc = 0u32;
                    let mut j = i;
                    let mut ile = 0;
                    while j < znaki.len() && ile < 3 && matches!(znaki[j], '0'..='7') {
                        wartosc = wartosc * 8 + (znaki[j] as u32 - '0' as u32);
                        j += 1;
                        ile += 1;
                    }
                    if let Some(znak) = char::from_u32(wartosc) {
                        wynik.push(znak);
                    }
                    i = j;
                } else {
                    let mut j = i;
                    let mut liczba = 0usize;
                    let mut cyfry = 0;
                    while j < znaki.len() && cyfry < 2 && znaki[j].is_ascii_digit() {
                        liczba = liczba * 10 + (znaki[j] as u32 - '0' as u32) as usize;
                        j += 1;
                        cyfry += 1;
                    }
                    if cyfry == 2 && liczba >= caps.len() {
                        liczba = (znaki[i] as u32 - '0' as u32) as usize;
                        j = i + 1;
                    }
                    wynik.push_str(&grupa(caps, liczba)?);
                    i = j;
                }
            }
            inne => {
                if inne.is_ascii_alphabetic() {
                    return Err(blad_re(format!("bad escape \\{inne}")));
                }
                wynik.push(inne);
                i += 1;
            }
        }
    }
    Ok(wynik)
}

impl Wzor {
    pub(crate) fn nowy(wzor: &str, dotall: bool) -> Result<Self, Blad> {
        let mut reszta = wzor.to_owned();
        let mut warunki = Vec::new();
        wyciagnij_poczatkowe(&mut reszta, &mut warunki)?;
        wyciagnij_koncowe(&mut reszta, &mut warunki)?;
        let przetlumaczony = tlumacz_wzor(&reszta);
        let re = RegexBuilder::new(&przetlumaczony)
            .dot_matches_new_line(dotall)
            .build()
            .map_err(blad_re)?;
        Ok(Wzor { re, warunki })
    }

    fn spelnia(&self, tekst: &str, start: usize, koniec: usize) -> bool {
        for w in &self.warunki {
            let pasuje = match w.miejsce {
                Miejsce::PrzedStartem => w.re.is_match(&tekst[..start]),
                Miejsce::PoStarcie => w.re.is_match(&tekst[start..]),
                Miejsce::PrzedKoncem => w.re.is_match(&tekst[..koniec]),
                Miejsce::PoKoncu => w.re.is_match(&tekst[koniec..]),
            };
            if pasuje == w.negatywny {
                return false;
            }
        }
        true
    }

    /// Liczba dopasowań (jak `len(re.findall(...))`).
    pub(crate) fn policz(&self, tekst: &str) -> usize {
        if self.warunki.is_empty() {
            return self.re.find_iter(tekst).count();
        }
        let mut ile = 0usize;
        let mut poz = 0usize;
        while poz <= tekst.len() {
            let Some(caps) = self.re.captures_at(tekst, poz) else {
                break;
            };
            let Some(m) = caps.get(0) else {
                break;
            };
            if self.spelnia(tekst, m.start(), m.end()) {
                ile += 1;
                if m.end() == m.start() {
                    if m.end() >= tekst.len() {
                        break;
                    }
                    poz = nastepna_granica(tekst, m.end());
                } else {
                    poz = m.end();
                }
            } else {
                let nastepny = nastepna_granica(tekst, m.start());
                if nastepny <= m.start() || nastepny > tekst.len() {
                    break;
                }
                poz = nastepny;
            }
        }
        ile
    }

    /// Pierwsza grupa pierwszego dopasowania (jak `m.group(idx)` z `re.search`).
    pub(crate) fn pierwsza_grupa(&self, tekst: &str, idx: usize) -> Option<String> {
        let mut poz = 0usize;
        while poz <= tekst.len() {
            let caps = self.re.captures_at(tekst, poz)?;
            let m = caps.get(0)?;
            if self.spelnia(tekst, m.start(), m.end()) {
                return Some(caps.get(idx).map(|g| g.as_str().to_owned()).unwrap_or_default());
            }
            let nastepny = nastepna_granica(tekst, m.start());
            if nastepny <= m.start() || nastepny > tekst.len() {
                return None;
            }
            poz = nastepny;
        }
        None
    }

    pub(crate) fn podmien_filtruj(
        &self,
        tekst: &str,
        limit: usize,
        mut wybierz: impl FnMut(&Captures) -> Result<bool, Blad>,
        mut zamiana: impl FnMut(&Captures) -> Result<String, Blad>,
    ) -> Result<(String, usize), Blad> {
        let mut wynik = String::with_capacity(tekst.len());
        let mut ostatni = 0usize;
        let mut poz = 0usize;
        let mut ile = 0usize;
        while poz <= tekst.len() {
            if limit > 0 && ile >= limit {
                break;
            }
            let Some(caps) = self.re.captures_at(tekst, poz) else {
                break;
            };
            let Some(m) = caps.get(0) else {
                break;
            };
            let start = m.start();
            let koniec = m.end();
            let ok = self.spelnia(tekst, start, koniec) && wybierz(&caps)?;
            if !ok {
                let nastepny = nastepna_granica(tekst, start);
                if nastepny <= start || nastepny > tekst.len() {
                    break;
                }
                poz = nastepny;
                continue;
            }
            wynik.push_str(&tekst[ostatni..start]);
            wynik.push_str(&zamiana(&caps)?);
            ile += 1;
            if koniec == start {
                if koniec >= tekst.len() {
                    ostatni = koniec;
                    break;
                }
                let nastepny = nastepna_granica(tekst, koniec);
                wynik.push_str(&tekst[koniec..nastepny]);
                ostatni = nastepny;
                poz = nastepny;
            } else {
                ostatni = koniec;
                poz = koniec;
            }
        }
        wynik.push_str(&tekst[ostatni..]);
        Ok((wynik, ile))
    }

    /// `re.subn` z szablonem zamiany Pythona.
    pub(crate) fn podmien(&self, tekst: &str, limit: usize, szablon: &str) -> Result<(String, usize), Blad> {
        self.podmien_filtruj(
            tekst,
            limit,
            |_| Ok::<bool, Blad>(true),
            |caps| rozwin_szablon(szablon, caps),
        )
    }

    /// `re.subn` z funkcją zamieniającą dopasowanie.
    pub(crate) fn podmien_funkcja(
        &self,
        tekst: &str,
        limit: usize,
        mut zamiana: impl FnMut(&Captures) -> String,
    ) -> Result<(String, usize), Blad> {
        self.podmien_filtruj(
            tekst,
            limit,
            |_| Ok::<bool, Blad>(true),
            |caps| Ok::<String, Blad>(zamiana(caps)),
        )
    }
}
