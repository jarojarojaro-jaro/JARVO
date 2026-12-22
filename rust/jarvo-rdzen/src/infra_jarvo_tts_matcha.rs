//! Fonemizer polskiego lektora Matcha-TTS-PL v2: tekst → IPA (espeak-ng) → numery symboli modelu.
//!
//! Port czystej logiki `infra/bin/jarvo_tts_matcha.py` (wyrocznia c69cbc2b, zmiany do main 0a30e08f) bez Pythona:
//! tablica symboli, skróty, normalizacja interpunkcji, `fonemy` z wstrzykniętym backendem i `na_id`. Samo espeak-ng
//! i phonemizer zostaje w cienkim styku `infra/bin/jarvo_tts_matcha_model.py`; trzy próby bez Pythona opisuje raport
//! `badania/rust/skrypty/mowa-1.md` i `zespol notka 354`.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::LazyLock;

use serde_json::Value;

use crate::fundament::sciezka::tekst_sciezki;
use crate::system;
use crate::{Blad, Rodzaj};

/// Pierwszy symbol tablicy Matcha (`_`).
pub const PAD: char = '_';
/// Interpunkcja i odstęp tablicy Matcha (kolejność jak w oryginale).
pub const PUNCTUATION: &str = ";:,.!?¡¿—…\"«»“” ";
/// Wielkie i małe litery łacińskie tablicy Matcha.
pub const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// Symbole IPA tablicy Matcha-TTS z tyldą U+0303 (samogłoski nosowe).
pub const LETTERS_IPA: &str = concat!(
    "ɑɐɒæɓʙβɔɕçɗɖðʤəɘɚɛɜɝɞɟʄɡɠɢʛɦɧħɥʜɨɪʝɭɬɫɮʟɱɯɰŋɳɲɴøɵɸθœɶʘɹɺɾɻʀʁɽʂʃʈʧʉʊʋⱱʌɣɤʍχʎʏʑʐʒʔʡʕʢǀǁǂǃˈˌːˑʼʴʰʱʲʷˠˤ˞",
    "↓↑→↗↘'̩'ᵻ̃"
);

/// Tablica symboli Matcha-TTS-PL v2 (179 znaków; podwójny apostrof zostaje, wygrywa ostatni jak w Matcha).
pub const SYMBOLE: [char; 179] = [
    '_', ';', ':', ',', '.', '!', '?', '¡', '¿', '—',
    '…', '"', '«', '»', '“', '”', ' ', 'A', 'B', 'C',
    'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M',
    'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W',
    'X', 'Y', 'Z', 'a', 'b', 'c', 'd', 'e', 'f', 'g',
    'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q',
    'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', 'ɑ',
    'ɐ', 'ɒ', 'æ', 'ɓ', 'ʙ', 'β', 'ɔ', 'ɕ', 'ç', 'ɗ',
    'ɖ', 'ð', 'ʤ', 'ə', 'ɘ', 'ɚ', 'ɛ', 'ɜ', 'ɝ', 'ɞ',
    'ɟ', 'ʄ', 'ɡ', 'ɠ', 'ɢ', 'ʛ', 'ɦ', 'ɧ', 'ħ', 'ɥ',
    'ʜ', 'ɨ', 'ɪ', 'ʝ', 'ɭ', 'ɬ', 'ɫ', 'ɮ', 'ʟ', 'ɱ',
    'ɯ', 'ɰ', 'ŋ', 'ɳ', 'ɲ', 'ɴ', 'ø', 'ɵ', 'ɸ', 'θ',
    'œ', 'ɶ', 'ʘ', 'ɹ', 'ɺ', 'ɾ', 'ɻ', 'ʀ', 'ʁ', 'ɽ',
    'ʂ', 'ʃ', 'ʈ', 'ʧ', 'ʉ', 'ʊ', 'ʋ', 'ⱱ', 'ʌ', 'ɣ',
    'ɤ', 'ʍ', 'χ', 'ʎ', 'ʏ', 'ʑ', 'ʐ', 'ʒ', 'ʔ', 'ʡ',
    'ʕ', 'ʢ', 'ǀ', 'ǁ', 'ǂ', 'ǃ', 'ˈ', 'ˌ', 'ː', 'ˑ',
    'ʼ', 'ʴ', 'ʰ', 'ʱ', 'ʲ', 'ʷ', 'ˠ', 'ˤ', '˞', '↓',
    '↑', '→', '↗', '↘', '\'', '̩', '\'', 'ᵻ', '̃',
];

/// Numer symbolu w tablicy Matcha; przy powtórzonym znaku wygrywa ostatni indeks.
pub static SYMBOL_ID: LazyLock<HashMap<char, usize>> =
    LazyLock::new(|| SYMBOLE.iter().enumerate().map(|(i, &c)| (c, i)).collect());

/// Numer symbolu Matcha albo `None` dla znaku spoza tablicy.
pub fn symbol_id(znak: char) -> Option<usize> {
    SYMBOL_ID.get(&znak).copied()
}

const PL_ABBREV: [(&str, &str); 20] = [
    ("np.", "na przykład"),
    ("tzn.", "to znaczy"),
    ("tj.", "to jest"),
    ("itd.", "i tak dalej"),
    ("itp.", "i tym podobne"),
    ("m.in.", "między innymi"),
    ("dr", "doktor"),
    ("prof.", "profesor"),
    ("inż.", "inżynier"),
    ("mgr", "magister"),
    ("ul.", "ulica"),
    ("al.", "aleja"),
    ("r.", "roku"),
    ("w.", "wieku"),
    ("godz.", "godzina"),
    ("min.", "minut"),
    ("św.", "święty"),
    ("nr", "numer"),
    ("tel.", "telefon"),
    ("zł", "złotych"),
];

fn jest_pl_word(znak: char) -> bool {
    matches!(
        znak,
        '0'..='9' | 'a'..='z' | 'ą' | 'ć' | 'ę' | 'ł' | 'ń' | 'ó' | 'ś' | 'ź' | 'ż'
    )
}

/// Jedna zamiana skrótu z `_PL_ABBREV`: `r.`/`w.` po liczbie lub liczbie rzymskiej, reszta na granicy słowa.
fn podstaw_skrot(tekst: &str, klucz: &str, wartosc: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    if klucz == "r." || klucz == "w." {
        let zamiana = format!(" {wartosc}");
        while i < tekst.len() {
            let c = tekst[i..].chars().next().unwrap();
            let poprzedni = tekst[..i].chars().next_back();
            let mut dopasowanie: Option<usize> = None;
            if poprzedni.is_some_and(|p| matches!(p, '0'..='9' | 'i' | 'v' | 'x')) {
                if system::py_isspace(c) {
                    let po_spacji = i + c.len_utf8();
                    if tekst[po_spacji..].starts_with(klucz) {
                        dopasowanie = Some(po_spacji + klucz.len());
                    }
                }
                if dopasowanie.is_none() && tekst[i..].starts_with(klucz) {
                    dopasowanie = Some(i + klucz.len());
                }
            }
            if let Some(koniec) = dopasowanie {
                wynik.push_str(&zamiana);
                i = koniec;
            } else {
                wynik.push(c);
                i += c.len_utf8();
            }
        }
        return wynik;
    }
    let wymaga_konca = !klucz.ends_with('.');
    while i < tekst.len() {
        let c = tekst[i..].chars().next().unwrap();
        let mut dopasowanie: Option<usize> = None;
        if tekst[i..].starts_with(klucz) {
            let przed_ok = i == 0 || tekst[..i].chars().next_back().is_none_or(|p| !jest_pl_word(p));
            let koniec = i + klucz.len();
            let po_ok = !wymaga_konca
                || koniec == tekst.len()
                || tekst[koniec..].chars().next().is_none_or(|n| !jest_pl_word(n));
            if przed_ok && po_ok {
                dopasowanie = Some(koniec);
            }
        }
        if let Some(koniec) = dopasowanie {
            wynik.push_str(wartosc);
            i = koniec;
        } else {
            wynik.push(c);
            i += c.len_utf8();
        }
    }
    wynik
}

/// Rozwinięcie polskich skrótów w kolejności oryginału (`_expand_pl_abbreviations`).
pub fn expand_pl_abbreviations(tekst: &str) -> String {
    let mut wynik = tekst.to_owned();
    for (klucz, wartosc) in PL_ABBREV {
        wynik = podstaw_skrot(&wynik, klucz, wartosc);
    }
    wynik
}

/// Zwinięcie ciągów odstępów Unicode do jednej spacji i przycięcie brzegów (`_collapse_whitespace`).
pub fn collapse_whitespace(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut spacja = false;
    for c in tekst.chars() {
        if system::py_isspace(c) {
            if !wynik.is_empty() {
                spacja = true;
            }
        } else {
            if spacja {
                wynik.push(' ');
                spacja = false;
            }
            wynik.push(c);
        }
    }
    wynik
}

/// Zamiana myślników na przecinek i usunięcie cudzysłowów (`_normalize_punct`).
pub fn normalize_punct(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < tekst.len() {
        let c = tekst[i..].chars().next().unwrap();
        if !system::py_isspace(c) && c != '—' && c != '–' {
            wynik.push(c);
            i += c.len_utf8();
            continue;
        }
        let mut konce = vec![i];
        let mut p = i;
        while p < tekst.len() {
            let d = tekst[p..].chars().next().unwrap();
            if system::py_isspace(d) {
                p += d.len_utf8();
                konce.push(p);
            } else {
                break;
            }
        }
        let mut dopasowanie: Option<usize> = None;
        for &j in konce.iter().rev() {
            let reszta = &tekst[j..];
            let mut koniec = if reszta.starts_with('—') || reszta.starts_with('–') {
                j + reszta.chars().next().unwrap().len_utf8()
            } else if reszta.starts_with(" - ") {
                j + 3
            } else {
                continue;
            };
            while koniec < tekst.len() {
                let d = tekst[koniec..].chars().next().unwrap();
                if system::py_isspace(d) {
                    koniec += d.len_utf8();
                } else {
                    break;
                }
            }
            dopasowanie = Some(koniec);
            break;
        }
        if let Some(koniec) = dopasowanie {
            wynik.push_str(", ");
            i = koniec;
        } else {
            wynik.push(c);
            i += c.len_utf8();
        }
    }
    wynik
        .replace('…', "...")
        .chars()
        .filter(|c| !matches!(c, '„' | '”' | '“' | '"' | '«' | '»'))
        .collect()
}

/// `re.sub(r"\s+\?", "?", text)`: odstępy przed pytajnikiem znikają.
fn usun_spacje_przed_pytajnikiem(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < tekst.len() {
        let c = tekst[i..].chars().next().unwrap();
        if system::py_isspace(c) {
            let poczatek = i;
            let mut j = i;
            while j < tekst.len() {
                let d = tekst[j..].chars().next().unwrap();
                if system::py_isspace(d) {
                    j += d.len_utf8();
                } else {
                    break;
                }
            }
            if tekst[j..].starts_with('?') {
                wynik.push('?');
                i = j + 1;
            } else {
                wynik.push_str(&tekst[poczatek..j]);
                i = j;
            }
        } else {
            wynik.push(c);
            i += c.len_utf8();
        }
    }
    wynik
}

#[derive(Debug)]
struct Nawias<'a> {
    start: usize,
    end: usize,
    inner: &'a str,
}

/// `re.finditer(r"\{([^{}]+)\}", tekst)`: niepuste klamry bez zagnieżdżonych nawiasów.
fn nawiasy(tekst: &str) -> Vec<Nawias<'_>> {
    let mut wynik = Vec::new();
    let mut szukaj = 0;
    while szukaj < tekst.len() {
        let Some(wzgledny) = tekst[szukaj..].find('{') else {
            break;
        };
        let start = szukaj + wzgledny;
        let mut j = start + 1;
        let mut zamkniety = false;
        while j < tekst.len() {
            let c = tekst[j..].chars().next().unwrap();
            if c == '}' {
                zamkniety = j > start + 1;
                break;
            }
            if c == '{' {
                break;
            }
            j += c.len_utf8();
        }
        if zamkniety {
            let end = j + 1;
            wynik.push(Nawias {
                start,
                end,
                inner: &tekst[start + 1..j],
            });
            szukaj = end;
        } else {
            szukaj = start + 1;
        }
    }
    wynik
}

/// `re.search(r"(?:^|\s)([wzaiouWZAIOU])\s*$", pl)`: jednoliterowy przyimek przed angielskim słowem.
fn przyimek(pl: &str) -> Option<(usize, char)> {
    let mut koniec = pl.len();
    while koniec > 0 {
        let c = pl[..koniec].chars().next_back().unwrap();
        if system::py_isspace(c) {
            koniec -= c.len_utf8();
        } else {
            break;
        }
    }
    if koniec == 0 {
        return None;
    }
    let (start, znak) = pl[..koniec].char_indices().next_back().unwrap();
    if !matches!(
        znak,
        'w' | 'z' | 'a' | 'i' | 'o' | 'u' | 'W' | 'Z' | 'A' | 'I' | 'O' | 'U'
    ) {
        return None;
    }
    if start > 0 {
        let przed = pl[..start].chars().next_back().unwrap();
        if !system::py_isspace(przed) {
            return None;
        }
    }
    Some((start, znak))
}

const VOICELESS: [&str; 23] = [
    "p", "t", "k", "f", "s", "ʃ", "θ", "h", "tʃ", "ˈp", "ˈt", "ˈk", "ˈf", "ˈs", "ˈʃ", "ˈθ", "ˈh", "ˌp", "ˌt", "ˌk",
    "ˌf", "ˌs", "ˌh",
];

/// Jednoliterowy przyimek przed angielskim słowem: `w`/`z` oddźwięcznia się przed bezdźwięczną.
pub fn one_letter(w: char, next_ph: &str) -> Option<&'static str> {
    let voiceless = VOICELESS.iter().any(|p| next_ph.starts_with(*p));
    Some(match w {
        'w' => {
            if voiceless {
                "f"
            } else {
                "v"
            }
        }
        'z' => {
            if voiceless {
                "s"
            } else {
                "z"
            }
        }
        'i' => "i",
        'a' => "a",
        'o' => "ɔ",
        'u' => "u",
        _ => return None,
    })
}

/// Polska końcówka doklejona do angielskiego słowa (`{Slack}a`) jest nieakcentowana.
pub fn unstress(ph: &str) -> String {
    let (head, rest) = match ph.split_once(' ') {
        Some((h, r)) => (h, Some(r)),
        None => (ph, None),
    };
    let mut wynik: String = head.chars().filter(|&c| c != 'ˈ' && c != 'ˌ').collect();
    if let Some(rest) = rest
        && !rest.is_empty()
    {
        wynik.push(' ');
        wynik.push_str(rest);
    }
    wynik
}

/// Backend fonemizera: `_fon(jezyk, tekst)` z oryginału (`phonemize([text], strip=True, njobs=1)[0]`).
pub trait Backend {
    fn fon(&mut self, jezyk: &str, tekst: &str) -> Result<String, Blad>;
}

impl<F> Backend for F
where
    F: FnMut(&str, &str) -> Result<String, Blad>,
{
    fn fon(&mut self, jezyk: &str, tekst: &str) -> Result<String, Blad> {
        self(jezyk, tekst)
    }
}

/// Tekst polski po normalizacji → IPA (`_pl_phon`): `iʲ` znika jak w danych treningowych.
pub fn pl_phon<B: Backend + ?Sized>(tekst: &str, backend: &mut B) -> Result<String, Blad> {
    let maly = tekst.to_lowercase();
    let normalny = expand_pl_abbreviations(&normalize_punct(&maly));
    if system::py_strip(&normalny).is_empty() {
        return Ok(String::new());
    }
    let fon = backend.fon("pl", &normalny)?;
    Ok(fon.replace("iʲ", "i"))
}

/// Angielska wstawka z klamer → IPA (`_en_phon`): `ʲ` znika.
pub fn en_phon<B: Backend + ?Sized>(tekst: &str, backend: &mut B) -> Result<String, Blad> {
    let fon = backend.fon("en-us", tekst)?;
    Ok(fon.replace('ʲ', ""))
}

/// Tekst po normalizacji → IPA jak w treningu: polski przez backend `pl`, `{klamry}` przez backend `en-us`.
pub fn fonemy<B: Backend + ?Sized>(tekst: &str, backend: &mut B) -> Result<String, Blad> {
    let tekst = usun_spacje_przed_pytajnikiem(tekst);
    if !tekst.contains('{') {
        let ph = pl_phon(&tekst, backend)?;
        return Ok(collapse_whitespace(&ph));
    }
    let mut out = String::new();
    let mut pos = 0usize;
    for m in nawiasy(&tekst) {
        let mut pl = &tekst[pos..m.start];
        let mut prep: Option<char> = None;
        if let Some((start, znak)) = przyimek(pl) {
            prep = Some(znak.to_ascii_lowercase());
            pl = &pl[..start];
        }
        if !system::py_strip(pl).is_empty() {
            let pierwszy = pl.chars().next().unwrap();
            let glue = !system::py_isspace(pierwszy) && !out.is_empty();
            let ph = pl_phon(pl, backend)?;
            if !glue {
                out.push(' ');
            }
            if glue {
                out.push_str(&unstress(&ph));
            } else {
                out.push_str(&ph);
            }
        }
        let en = en_phon(m.inner, backend)?;
        if let Some(znak) = prep {
            out.push(' ');
            if let Some(lit) = one_letter(znak, &en) {
                out.push_str(lit);
            }
        }
        let glue = m.start > 0
            && !system::py_isspace(tekst[..m.start].chars().next_back().unwrap())
            && !out.is_empty();
        if !glue {
            out.push(' ');
        }
        out.push_str(&en);
        pos = m.end;
    }
    let tail = &tekst[pos..];
    if !system::py_strip(tail).is_empty() {
        let pierwszy = tail.chars().next().unwrap();
        let glue = !system::py_isspace(pierwszy);
        let ph = pl_phon(tail, backend)?;
        if !glue {
            out.push(' ');
        }
        if glue {
            out.push_str(&unstress(&ph));
        } else {
            out.push_str(&ph);
        }
    }
    Ok(collapse_whitespace(&out))
}

/// IPA → numery symboli przeplatane zerem (intersperse z Matcha); nieznane znaki pominięte.
pub fn na_id(ipa: &str) -> Vec<usize> {
    let ids: Vec<usize> = ipa.chars().filter_map(symbol_id).collect();
    let mut out = vec![0usize; 2 * ids.len() + 1];
    for (i, id) in ids.into_iter().enumerate() {
        out[2 * i + 1] = id;
    }
    out
}

struct ProcesModelu {
    dziecko: Child,
    wejscie: ChildStdin,
    wyjscie: BufReader<ChildStdout>,
}

impl ProcesModelu {
    fn zapytaj(&mut self, jezyk: &str, tekst: &str) -> Result<String, Blad> {
        let zapytanie = serde_json::json!({"jezyk": jezyk, "tekst": tekst}).to_string();
        self.wejscie.write_all(zapytanie.as_bytes()).map_err(Blad::bez_sciezki)?;
        self.wejscie.write_all(b"\n").map_err(Blad::bez_sciezki)?;
        self.wejscie.flush().map_err(Blad::bez_sciezki)?;
        let mut linia = String::new();
        let n = self.wyjscie.read_line(&mut linia).map_err(Blad::bez_sciezki)?;
        if n == 0 {
            return Err(Blad::komunikat(
                Rodzaj::Model,
                "styk mowy zakończył się bez odpowiedzi",
            ));
        }
        let v: Value = serde_json::from_str(linia.trim_end_matches(|c| c == '\r' || c == '\n'))
            .map_err(|e| Blad::komunikat(Rodzaj::Model, format!("styk mowy: {e}")))?;
        if let Some(blad) = v.get("blad").and_then(Value::as_str) {
            return Err(Blad::komunikat(Rodzaj::Model, blad.to_owned()));
        }
        v.get("ipa")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Blad::komunikat(Rodzaj::Model, "styk mowy: brak ipa"))
    }
}

/// Backend fonemizera przez cienki styk Pythona `infra/bin/jarvo_tts_matcha_model.py` (espeakng_loader + phonemizer).
///
/// Proces Pythona jest jeden na backend i wymienia z Rustem linie JSON: `{"jezyk": ..., "tekst": ...}` →
/// `{"ipa": ...}` albo `{"blad": ...}`.
pub struct BackendModelu {
    python: PathBuf,
    helper: PathBuf,
    proces: Option<ProcesModelu>,
}

impl fmt::Debug for BackendModelu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackendModelu")
            .field("python", &self.python)
            .field("helper", &self.helper)
            .finish()
    }
}

impl BackendModelu {
    /// Backend z jawnymi ścieżkami Pythona i styku.
    pub fn nowy(python: impl Into<PathBuf>, helper: impl Into<PathBuf>) -> Self {
        Self {
            python: python.into(),
            helper: helper.into(),
            proces: None,
        }
    }

    /// Backend z otoczenia: Python z `JARVO_TOOLS_PYTHON` (albo `JARVO_HERMES_PYTHON`) i styk z kodu Jarva.
    pub fn z_otoczenia() -> Result<Self, Blad> {
        let python = python_z_otoczenia()?;
        let helper = znajdz_model().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::Model,
                "brak infra/bin/jarvo_tts_matcha_model.py (ustaw JARVO_REPO albo uruchom z katalogu kodu Jarva)",
            )
        })?;
        Ok(Self::nowy(python, helper))
    }

    fn uruchom(&mut self) -> Result<(), Blad> {
        let mut cmd = Command::new(&self.python);
        cmd.arg("-I")
            .arg("-X")
            .arg("utf8")
            .arg(&self.helper)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut dziecko = cmd.spawn().map_err(|e| {
            Blad::komunikat(
                Rodzaj::Model,
                format!("nie uruchomię {} ({e})", tekst_sciezki(&self.python)),
            )
        })?;
        let wejscie = dziecko
            .stdin
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Model, "styk mowy: brak stdin"))?;
        let wyjscie = dziecko
            .stdout
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Model, "styk mowy: brak stdout"))?;
        self.proces = Some(ProcesModelu {
            dziecko,
            wejscie,
            wyjscie: BufReader::new(wyjscie),
        });
        Ok(())
    }

    fn zamknij(&mut self) {
        if let Some(mut proces) = self.proces.take() {
            let _ = proces.dziecko.kill();
            let _ = proces.dziecko.wait();
        }
    }
}

impl Backend for BackendModelu {
    fn fon(&mut self, jezyk: &str, tekst: &str) -> Result<String, Blad> {
        if self.proces.is_none() {
            self.uruchom()?;
        }
        let wynik = match self.proces.as_mut() {
            Some(proces) => proces.zapytaj(jezyk, tekst),
            None => Err(Blad::komunikat(Rodzaj::Model, "styk mowy: brak procesu")),
        };
        if wynik.is_err() {
            self.zamknij();
        }
        wynik
    }
}

impl Drop for BackendModelu {
    fn drop(&mut self) {
        self.zamknij();
    }
}

fn python_z_otoczenia() -> Result<PathBuf, Blad> {
    for nazwa in ["JARVO_TOOLS_PYTHON", "JARVO_HERMES_PYTHON"] {
        if let Some(wartosc) = std::env::var_os(nazwa).filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(wartosc));
        }
    }
    Err(Blad::komunikat(
        Rodzaj::Model,
        "brak Pythona z phonemizerem (JARVO_TOOLS_PYTHON; styk infra/bin/jarvo_tts_matcha_model.py)",
    ))
}

/// Ścieżka `infra/bin/jarvo_tts_matcha_model.py` w kodzie Jarva (`JARVO_REPO`, katalog bieżący albo obok programu).
pub fn znajdz_model() -> Option<PathBuf> {
    let mut kandydaci = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(
            PathBuf::from(repo)
                .join("infra")
                .join("bin")
                .join("jarvo_tts_matcha_model.py"),
        );
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            kandydaci.push(
                korzen
                    .join("infra")
                    .join("bin")
                    .join("jarvo_tts_matcha_model.py"),
            );
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            kandydaci.push(
                korzen
                    .join("infra")
                    .join("bin")
                    .join("jarvo_tts_matcha_model.py"),
            );
        }
    }
    kandydaci.into_iter().find(|p| p.is_file())
}

/// `fonemy` z domyślnym backendem cienkiego styku (`JARVO_TOOLS_PYTHON`).
pub fn fonemy_z_modelem(tekst: &str) -> Result<String, Blad> {
    let mut backend = BackendModelu::z_otoczenia()?;
    fonemy(tekst, &mut backend)
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn symbole_i_na_id() {
        assert_eq!(SYMBOLE.len(), 179);
        assert_eq!(SYMBOLE[0], '_');
        assert_eq!(*SYMBOLE.last().unwrap(), '̃');
        assert_eq!(symbol_id(' '), Some(16));
        assert_eq!(symbol_id('\''), Some(176));
        assert_eq!(
            na_id("ab"),
            vec![0, symbol_id('a').unwrap(), 0, symbol_id('b').unwrap(), 0]
        );
        assert_eq!(na_id("a☃b"), na_id("ab"));
        assert_eq!(na_id(""), vec![0]);
    }

    #[test]
    fn skroty_jak_w_oryginale() {
        assert_eq!(
            expand_pl_abbreviations("np. w poniedziałek, itd."),
            "na przykład w poniedziałek, i tak dalej"
        );
        assert_eq!(expand_pl_abbreviations("dr dramat Dr"), "doktor dramat Dr");
        assert_eq!(expand_pl_abbreviations("5 zł złoty"), "5 złotych złoty");
        assert_eq!(expand_pl_abbreviations("2026 r. Piotr."), "2026 roku Piotr.");
        assert_eq!(expand_pl_abbreviations("2026r."), "2026 roku");
        assert_eq!(expand_pl_abbreviations("2026  r."), "2026  r.");
        assert_eq!(expand_pl_abbreviations("W XXI w. x"), "W XXI w. x");
        assert_eq!(expand_pl_abbreviations("r. w. 2 w."), "r. w. 2 wieku");
        assert_eq!(expand_pl_abbreviations("m.in. test"), "między innymi test");
        assert_eq!(expand_pl_abbreviations("ul. Długa"), "ulica Długa");
        assert_eq!(expand_pl_abbreviations("inż. Kowalski"), "inżynier Kowalski");
        assert_eq!(expand_pl_abbreviations("św. Jan"), "święty Jan");
        assert_eq!(expand_pl_abbreviations("nr 12"), "numer 12");
        assert_eq!(expand_pl_abbreviations("tel. 123"), "telefon 123");
    }

    #[test]
    fn interpunkcja_i_spacje() {
        assert_eq!(normalize_punct("a — b"), "a, b");
        assert_eq!(normalize_punct("a – b"), "a, b");
        assert_eq!(normalize_punct("a - b"), "a, b");
        assert_eq!(normalize_punct("a…b"), "a...b");
        assert_eq!(normalize_punct("„cyt”"), "cyt");
        assert_eq!(normalize_punct("a\n—\tb"), "a, b");
        assert_eq!(normalize_punct("a  —  b"), "a, b");
        assert_eq!(normalize_punct("a - - b"), "a, - b");
        assert_eq!(normalize_punct("a -"), "a -");
        assert_eq!(normalize_punct("- a"), "- a");
        assert_eq!(collapse_whitespace("  a \t\n b  "), "a b");
        assert_eq!(collapse_whitespace("\u{1c}a\u{1f}"), "a");
        assert_eq!(collapse_whitespace(""), "");
    }

    #[test]
    fn unstress_i_jedna_litera() {
        assert_eq!(unstress("ˈabc ˌdef"), "abc ˌdef");
        assert_eq!(unstress("ˈabc"), "abc");
        assert_eq!(unstress("abc "), "abc");
        assert_eq!(unstress(" a"), " a");
        assert_eq!(one_letter('w', "t..."), Some("f"));
        assert_eq!(one_letter('w', "v..."), Some("v"));
        assert_eq!(one_letter('z', "s..."), Some("s"));
        assert_eq!(one_letter('z', "a"), Some("z"));
        assert_eq!(one_letter('o', ""), Some("ɔ"));
        assert_eq!(one_letter('a', ""), Some("a"));
        assert_eq!(one_letter('i', ""), Some("i"));
        assert_eq!(one_letter('u', ""), Some("u"));
        assert_eq!(one_letter('x', ""), None);
    }

    #[test]
    fn fonemy_z_wstrzyknietym_backendem() {
        let wywolania = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
        let mut backend = {
            let w = Rc::clone(&wywolania);
            move |jezyk: &str, tekst: &str| -> Result<String, Blad> {
                w.borrow_mut().push((jezyk.to_owned(), tekst.to_owned()));
                Ok(format!("<{jezyk}:{tekst}>"))
            }
        };
        assert_eq!(
            fonemy("Dzięki za {feedback}.", &mut backend).unwrap(),
            "<pl:dzięki za > <en-us:feedback><pl:.>"
        );
        assert_eq!(
            *wywolania.borrow(),
            vec![
                ("pl".to_owned(), "dzięki za ".to_owned()),
                ("en-us".to_owned(), "feedback".to_owned()),
                ("pl".to_owned(), ".".to_owned()),
            ]
        );
        wywolania.borrow_mut().clear();
        assert_eq!(fonemy("Cześć ?", &mut backend).unwrap(), "<pl:cześć?>");
        assert_eq!(
            *wywolania.borrow(),
            vec![("pl".to_owned(), "cześć?".to_owned())]
        );
        wywolania.borrow_mut().clear();
        assert_eq!(fonemy("a{Slack}a", &mut backend).unwrap(), "a<en-us:Slack><pl:a>");
        assert_eq!(
            *wywolania.borrow(),
            vec![
                ("en-us".to_owned(), "Slack".to_owned()),
                ("pl".to_owned(), "a".to_owned()),
            ]
        );
    }

    #[test]
    fn fonemy_w_i_z_i_znaki_specjalne() {
        let mut backend = |jezyk: &str, tekst: &str| -> Result<String, Blad> {
            Ok(match jezyk {
                "en-us" => "slˈak".to_owned(),
                _ => format!("{tekst}"),
            })
        };
        assert_eq!(fonemy("w {Slack}", &mut backend).unwrap(), "f slˈak");
        let mut backend = |_: &str, _: &str| -> Result<String, Blad> { Ok("tɕiʲa".to_owned()) };
        assert_eq!(fonemy("x", &mut backend).unwrap(), "tɕia");
        let mut backend = |jezyk: &str, _: &str| -> Result<String, Blad> {
            Ok(if jezyk == "en-us" { "fʲi".to_owned() } else { "p".to_owned() })
        };
        assert_eq!(fonemy("{x}", &mut backend).unwrap(), "fi");
        let mut backend = |_: &str, _: &str| -> Result<String, Blad> {
            panic!("backend nie powinien być wołany dla pustego tekstu")
        };
        assert_eq!(fonemy("  \t ", &mut backend).unwrap(), "");
    }
}
