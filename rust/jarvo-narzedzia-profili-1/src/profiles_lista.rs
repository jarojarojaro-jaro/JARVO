//! Lista do wyboru (produkty, oferty, opcje) z planem i sprawdzeniem, zanim trafi do wlasciciela.
//!
//! Logika `profiles/jarvo/skills/warsztat/lista-wyboru/scripts/lista.py` bez Pythona: plan w
//! `out/lista-wyboru.json`, pozycje liczone raz na sklep (kolor i rozmiar to warianty), grupy sklepow
//! (LPP, Inditex, H&M) jako jeden sklep, sprawdzenie linkow zapytaniem jak przegladarka i skladu z
//! procentami, wynik Markdown ze stemplem dla panelu HQ.

use jarvo_fundament::wspolne::dlugosc;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_fundament::tekst::{linie, zloz};
use jarvo_fundament::{KROK_PRZERWANIA, sprawdz_przerwanie};

pub(crate) const TIMEOUT: f64 = 8.0;
pub(crate) const WATKI: usize = 6;
pub(crate) const STRONA_MAKS: usize = 3_000_000;
pub(crate) const UDZIAL_GRUPY: f64 = 0.25;
pub(crate) const PODLOGA_INNE: i64 = 15;
pub(crate) const MIN_PROCENT: i64 = 95;
pub(crate) const STEMPEL: &str = "Lista sprawdzona";
pub(crate) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/131.0.0.0 Safari/537.36";
pub(crate) const NAGLOWKI: [(&str, &str); 3] = [
    ("User-Agent", UA),
    (
        "Accept",
        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
    ),
    ("Accept-Language", "pl-PL,pl;q=0.9,en;q=0.8"),
];
pub(crate) const BLOKUJE: [u16; 4] = [401, 403, 429, 503];
pub(crate) const ZRODLA_OGOLNE: [&str; 9] = [
    "inne",
    "inne sklepy",
    "pozostale",
    "pozostale sklepy",
    "other",
    "others",
    "itp",
    "etc",
    "wiecej",
];
pub(crate) const SMIECI_SKLEPU: [&str; 9] = ["www", "pl", "com", "eu", "net", "shop", "sklep", "store", "outlet"];
pub(crate) const GRUPY: [(&str, &[&str]); 3] = [
    (
        "LPP",
        &["reserved", "house", "house brand", "cropp", "mohito", "sinsay"],
    ),
    (
        "Inditex",
        &[
            "zara",
            "pull bear",
            "pull and bear",
            "pullandbear",
            "bershka",
            "massimo dutti",
            "stradivarius",
        ],
    ),
    (
        "H&M",
        &[
            "h m",
            "hm",
            "h and m",
            "handm",
            "cos",
            "weekday",
            "other stories",
            "and other stories",
            "arket",
        ],
    ),
];
pub(crate) const KOLORY_EN: [&str; 23] = [
    "black", "white", "grey", "gray", "navy", "blue", "red", "green", "beige", "brown", "pink", "purple", "orange",
    "yellow", "olive", "cream", "charcoal", "khaki", "ecru", "camel", "lila", "jasno", "ciemno",
];
pub(crate) const ROZMIARY: [&str; 12] = [
    "xxs", "xs", "s", "m", "l", "xl", "xxl", "xxxl", "2xl", "3xl", "rozmiar", "rozm",
];
pub(crate) const WLOKNA: [(&str, &str, &str); 10] = [
    ("bawelna", r"bawel\w*|cotton|coton|baumwolle|algodon", "bawełny"),
    ("poliester", r"poliester\w*|polyester\w*", "poliestru"),
    ("elastan", r"elastan\w*|elastane|spandex|lycra", "elastanu"),
    ("wiskoza", r"wiskoz\w*|viscose|rayon", "wiskozy"),
    ("modal", r"modal\w*", "modalu"),
    ("len", r"len|lnu|lniany|lniana|linen", "lnu"),
    ("welna", r"weln\w*|wool", "wełny"),
    ("poliamid", r"poliamid\w*|polyamide|nylon", "poliamidu"),
    ("akryl", r"akryl\w*|acrylic", "akrylu"),
    ("lyocell", r"lyocell|tencel", "lyocellu"),
];
pub(crate) const POLA: [&str; 7] = ["kategoria", "sklep", "model", "link", "cena", "sklad", "rozmiar"];

pub(crate) const WZOR_KOLOR_PL: &str = r"^(?:jasno|ciemno)?(?:czarn|bial|szar|grafit|antracyt|granat|niebiesk|blekit|czerwon|bordow|burgund|zielon|oliwk|zolt|musztard|bezow|kremow|brazow|rozow|fiolet|pomarancz|turkus|mietow|melanz)\w*$";
pub(crate) const WZOR_MATERIAL_W_ZLECENIU: &str = r"bawel|cotton";
pub(crate) const WZOR_PROCENT: &str = r"(?<![\d.,])(\d{1,3}(?:[.,]\d+)?)\s*%";
pub(crate) const WZOR_POWOD_ZAKAZANY: &str =
    r"\bkrok|\bczasu?\b|zajel|zajmie|dlugo|token|duzo pracy|zbyt wiel|za wiel|pracochlon";
pub(crate) const WZOR_DUZE_ROZMIARY: &str = r"\bmen plus\b|\bplus ?size\b|\bbig (?:and|&)? ?tall\b|\bkingsize\b|\bking size\b|\bbig size\b|\bup to \d+ ?xl\b|\bstomach fit\b|\bduze rozmiary\b|\bdla puszystych\b|\bplus\s+\d+xl\b";

static KOLOR_PL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KOLOR_PL).unwrap());
static MATERIAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_MATERIAL_W_ZLECENIU).unwrap());
static POWOD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POWOD_ZAKAZANY).unwrap());
static DUZE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_DUZE_ROZMIARY).unwrap());
static WLOKNA_RE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    WLOKNA
        .iter()
        .map(|(_, wzor, _)| Regex::new(&format!("^(?:{wzor})$")).unwrap())
        .collect()
});
static PROCENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,3}(?:[.,]\d+)?)\s*%").unwrap());
static ZA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:of\s+)?([a-z]+)").unwrap());
static PRZED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z]+)\s*[:\-]?\s*$").unwrap());
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static ZAKRES_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(\d{1,4})\s*(?:[-–/]|do)?\s*(\d{1,4})?\s*$").unwrap());

/// Domyslna sciezka planu: `out/lista-wyboru.json`.
pub(crate) fn plik_domyslny() -> PathBuf {
    zlacz(Path::new("out"), "lista-wyboru.json")
}

fn blad_listy(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Lista, tekst)
}

fn jest_blad_listy(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::Lista,
            ..
        }
    )
}

fn tekst_prawdziwy(v: &Value) -> String {
    if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
}

fn tekst_zwykly(v: &Value) -> String {
    tekst_pythona(v)
}

fn spacje(s: &str) -> String {
    system::py_split(s).collect::<Vec<_>>().join(" ")
}

/// Male litery bez polskich znakow, reszta znakow bez zmian.
pub(crate) fn bez_ogonkow(tekst: &str) -> String {
    zloz(tekst)
}

/// Male litery bez polskich znakow, wszystko poza literami i cyframi jako pojedyncza spacja.
pub(crate) fn plasko(tekst: &str) -> String {
    let z = zloz(tekst);
    let mut wynik = String::with_capacity(z.len());
    let mut w_slowie = false;
    for c in z.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            wynik.push(c);
            w_slowie = true;
        } else if w_slowie {
            wynik.push(' ');
            w_slowie = false;
        }
    }
    if wynik.ends_with(' ') {
        wynik.pop();
    }
    wynik
}

pub(crate) fn klucz_sklepu(sklep: &str) -> String {
    let p = plasko(sklep);
    let slowa: Vec<&str> = system::py_split(&p).filter(|s| !SMIECI_SKLEPU.contains(s)).collect();
    if slowa.is_empty() { p } else { slowa.join(" ") }
}

/// Nazwa grupy wlascicielskiej sklepu (GRUPY) albo klucz samego sklepu.
pub(crate) fn grupa(sklep: &str) -> String {
    let k = klucz_sklepu(sklep);
    for (g, sklepy) in GRUPY {
        if sklepy.contains(&k.as_str()) {
            return g.to_owned();
        }
    }
    k
}

/// Nazwa modelu bez koloru i rozmiaru: „Koszulka basic czarna L” i „Koszulka basic biala” to ten sam model.
pub(crate) fn klucz_modelu(model: &str, kolor: &str) -> String {
    let kolor_plasko = plasko(kolor);
    let pomin: HashSet<&str> = system::py_split(&kolor_plasko).collect();
    let model_plasko = plasko(model);
    let mut slowa = Vec::new();
    for s in system::py_split(&model_plasko) {
        if pomin.contains(s) || KOLORY_EN.contains(&s) || ROZMIARY.contains(&s) || KOLOR_PL_RE.is_match(s) {
            continue;
        }
        slowa.push(s);
    }
    slowa.join(" ")
}

pub(crate) fn wlokno(slowo: &str) -> &'static str {
    for ((k, _, _), re) in WLOKNA.iter().zip(WLOKNA_RE.iter()) {
        if re.is_match(slowo) {
            return k;
        }
    }
    ""
}

fn wlokna_dopelniacz(w: &str) -> Result<&'static str, Blad> {
    WLOKNA
        .iter()
        .find(|(k, _, _)| *k == w)
        .map(|(_, _, d)| *d)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, w.to_owned()))
}

fn okno_po(t: &str, od: usize, ile: usize) -> &str {
    let reszta = &t[od..];
    let koniec = reszta.char_indices().nth(ile).map_or(reszta.len(), |(i, _)| i);
    &reszta[..koniec]
}

fn okno_przed(t: &str, do_: usize, ile: usize) -> &str {
    let przed = &t[..do_];
    let start = przed
        .char_indices()
        .rev()
        .nth(ile.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    &przed[start..]
}

/// Pary procent + wlokno z tekstu skladu albo strony.
pub(crate) fn sklad_procenty(tekst: &str) -> Vec<(String, Vec<f64>)> {
    let t = bez_ogonkow(tekst);
    let mut po: Vec<(String, f64)> = Vec::new();
    let mut przed: Vec<(String, f64)> = Vec::new();
    for caps in PROCENT_RE.captures_iter(&t) {
        let Some(cale) = caps.get(0) else { continue };
        let start = cale.start();
        if start > 0
            && let Some(prev) = t[..start].chars().next_back()
            && (wartosc_cyfry(prev).is_some() || prev == '.' || prev == ',')
        {
            continue;
        }
        let Some(cyfra) = caps.get(1) else { continue };
        let procent = match parsuj::<f64>(&cyfra.as_str().replace(',', ".")) {
            Some(x) => x,
            None => continue,
        };
        if !(procent > 0.0 && procent <= 100.0) {
            continue;
        }
        let po_okno = okno_po(&t, cale.end(), 40);
        if let Some(za) = ZA_RE.captures(po_okno)
            && let Some(slowo) = za.get(1)
        {
            let w = wlokno(slowo.as_str());
            if !w.is_empty() {
                po.push((w.to_owned(), procent));
            }
        }
        let przed_okno = okno_przed(&t, start, 40);
        if let Some(przd) = PRZED_RE.captures(przed_okno)
            && let Some(slowo) = przd.get(1)
        {
            let w = wlokno(slowo.as_str());
            if !w.is_empty() {
                przed.push((w.to_owned(), procent));
            }
        }
    }
    let wybrane = if po.len() >= przed.len() { po } else { przed };
    let mut wynik: Vec<(String, Vec<f64>)> = Vec::new();
    for (w, procent) in wybrane {
        if let Some((_, wartosci)) = wynik.iter_mut().find(|(k, _)| *k == w) {
            if !wartosci.contains(&procent) {
                wartosci.push(procent);
            }
        } else {
            wynik.push((w, vec![procent]));
        }
    }
    wynik
}

fn max_sklad(sklad: &[(String, Vec<f64>)], w: &str) -> f64 {
    let mut max = 0.0_f64;
    for (k, wartosci) in sklad {
        if k == w {
            for x in wartosci {
                if *x > max {
                    max = *x;
                }
            }
        }
    }
    max
}

fn podmien_u_escape(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < s.len() {
        if bytes[i] == b'\\'
            && i + 6 <= s.len()
            && bytes[i + 1] == b'u'
            && bytes[i + 2..i + 6].iter().all(|b| b.is_ascii_hexdigit())
        {
            let kod = u32::from_str_radix(&s[i + 2..i + 6], 16).unwrap_or(0);
            wynik.push(char::from_u32(kod).unwrap_or('\u{FFFD}'));
            i += 6;
        } else {
            let c = s[i..].chars().next().unwrap_or('\u{FFFD}');
            wynik.push(c);
            i += c.len_utf8();
        }
    }
    wynik
}

fn cp1252(b: u8) -> Option<char> {
    Some(match b {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        0x81 | 0x8D | 0x8F | 0x90 | 0x9D => return None,
        inne => return Some(inne as char),
    })
}

static HTML5_ENCJE: [(&str, &str); 2231] = [
    ("AElig", "Æ"),
    ("AElig;", "Æ"),
    ("AMP", "&"),
    ("AMP;", "&"),
    ("Aacute", "Á"),
    ("Aacute;", "Á"),
    ("Abreve;", "Ă"),
    ("Acirc", "Â"),
    ("Acirc;", "Â"),
    ("Acy;", "А"),
    ("Afr;", "𝔄"),
    ("Agrave", "À"),
    ("Agrave;", "À"),
    ("Alpha;", "Α"),
    ("Amacr;", "Ā"),
    ("And;", "⩓"),
    ("Aogon;", "Ą"),
    ("Aopf;", "𝔸"),
    ("ApplyFunction;", "⁡"),
    ("Aring", "Å"),
    ("Aring;", "Å"),
    ("Ascr;", "𝒜"),
    ("Assign;", "≔"),
    ("Atilde", "Ã"),
    ("Atilde;", "Ã"),
    ("Auml", "Ä"),
    ("Auml;", "Ä"),
    ("Backslash;", "∖"),
    ("Barv;", "⫧"),
    ("Barwed;", "⌆"),
    ("Bcy;", "Б"),
    ("Because;", "∵"),
    ("Bernoullis;", "ℬ"),
    ("Beta;", "Β"),
    ("Bfr;", "𝔅"),
    ("Bopf;", "𝔹"),
    ("Breve;", "˘"),
    ("Bscr;", "ℬ"),
    ("Bumpeq;", "≎"),
    ("CHcy;", "Ч"),
    ("COPY", "©"),
    ("COPY;", "©"),
    ("Cacute;", "Ć"),
    ("Cap;", "⋒"),
    ("CapitalDifferentialD;", "ⅅ"),
    ("Cayleys;", "ℭ"),
    ("Ccaron;", "Č"),
    ("Ccedil", "Ç"),
    ("Ccedil;", "Ç"),
    ("Ccirc;", "Ĉ"),
    ("Cconint;", "∰"),
    ("Cdot;", "Ċ"),
    ("Cedilla;", "¸"),
    ("CenterDot;", "·"),
    ("Cfr;", "ℭ"),
    ("Chi;", "Χ"),
    ("CircleDot;", "⊙"),
    ("CircleMinus;", "⊖"),
    ("CirclePlus;", "⊕"),
    ("CircleTimes;", "⊗"),
    ("ClockwiseContourIntegral;", "∲"),
    ("CloseCurlyDoubleQuote;", "”"),
    ("CloseCurlyQuote;", "’"),
    ("Colon;", "∷"),
    ("Colone;", "⩴"),
    ("Congruent;", "≡"),
    ("Conint;", "∯"),
    ("ContourIntegral;", "∮"),
    ("Copf;", "ℂ"),
    ("Coproduct;", "∐"),
    ("CounterClockwiseContourIntegral;", "∳"),
    ("Cross;", "⨯"),
    ("Cscr;", "𝒞"),
    ("Cup;", "⋓"),
    ("CupCap;", "≍"),
    ("DD;", "ⅅ"),
    ("DDotrahd;", "⤑"),
    ("DJcy;", "Ђ"),
    ("DScy;", "Ѕ"),
    ("DZcy;", "Џ"),
    ("Dagger;", "‡"),
    ("Darr;", "↡"),
    ("Dashv;", "⫤"),
    ("Dcaron;", "Ď"),
    ("Dcy;", "Д"),
    ("Del;", "∇"),
    ("Delta;", "Δ"),
    ("Dfr;", "𝔇"),
    ("DiacriticalAcute;", "´"),
    ("DiacriticalDot;", "˙"),
    ("DiacriticalDoubleAcute;", "˝"),
    ("DiacriticalGrave;", "`"),
    ("DiacriticalTilde;", "˜"),
    ("Diamond;", "⋄"),
    ("DifferentialD;", "ⅆ"),
    ("Dopf;", "𝔻"),
    ("Dot;", "¨"),
    ("DotDot;", "⃜"),
    ("DotEqual;", "≐"),
    ("DoubleContourIntegral;", "∯"),
    ("DoubleDot;", "¨"),
    ("DoubleDownArrow;", "⇓"),
    ("DoubleLeftArrow;", "⇐"),
    ("DoubleLeftRightArrow;", "⇔"),
    ("DoubleLeftTee;", "⫤"),
    ("DoubleLongLeftArrow;", "⟸"),
    ("DoubleLongLeftRightArrow;", "⟺"),
    ("DoubleLongRightArrow;", "⟹"),
    ("DoubleRightArrow;", "⇒"),
    ("DoubleRightTee;", "⊨"),
    ("DoubleUpArrow;", "⇑"),
    ("DoubleUpDownArrow;", "⇕"),
    ("DoubleVerticalBar;", "∥"),
    ("DownArrow;", "↓"),
    ("DownArrowBar;", "⤓"),
    ("DownArrowUpArrow;", "⇵"),
    ("DownBreve;", "̑"),
    ("DownLeftRightVector;", "⥐"),
    ("DownLeftTeeVector;", "⥞"),
    ("DownLeftVector;", "↽"),
    ("DownLeftVectorBar;", "⥖"),
    ("DownRightTeeVector;", "⥟"),
    ("DownRightVector;", "⇁"),
    ("DownRightVectorBar;", "⥗"),
    ("DownTee;", "⊤"),
    ("DownTeeArrow;", "↧"),
    ("Downarrow;", "⇓"),
    ("Dscr;", "𝒟"),
    ("Dstrok;", "Đ"),
    ("ENG;", "Ŋ"),
    ("ETH", "Ð"),
    ("ETH;", "Ð"),
    ("Eacute", "É"),
    ("Eacute;", "É"),
    ("Ecaron;", "Ě"),
    ("Ecirc", "Ê"),
    ("Ecirc;", "Ê"),
    ("Ecy;", "Э"),
    ("Edot;", "Ė"),
    ("Efr;", "𝔈"),
    ("Egrave", "È"),
    ("Egrave;", "È"),
    ("Element;", "∈"),
    ("Emacr;", "Ē"),
    ("EmptySmallSquare;", "◻"),
    ("EmptyVerySmallSquare;", "▫"),
    ("Eogon;", "Ę"),
    ("Eopf;", "𝔼"),
    ("Epsilon;", "Ε"),
    ("Equal;", "⩵"),
    ("EqualTilde;", "≂"),
    ("Equilibrium;", "⇌"),
    ("Escr;", "ℰ"),
    ("Esim;", "⩳"),
    ("Eta;", "Η"),
    ("Euml", "Ë"),
    ("Euml;", "Ë"),
    ("Exists;", "∃"),
    ("ExponentialE;", "ⅇ"),
    ("Fcy;", "Ф"),
    ("Ffr;", "𝔉"),
    ("FilledSmallSquare;", "◼"),
    ("FilledVerySmallSquare;", "▪"),
    ("Fopf;", "𝔽"),
    ("ForAll;", "∀"),
    ("Fouriertrf;", "ℱ"),
    ("Fscr;", "ℱ"),
    ("GJcy;", "Ѓ"),
    ("GT", ">"),
    ("GT;", ">"),
    ("Gamma;", "Γ"),
    ("Gammad;", "Ϝ"),
    ("Gbreve;", "Ğ"),
    ("Gcedil;", "Ģ"),
    ("Gcirc;", "Ĝ"),
    ("Gcy;", "Г"),
    ("Gdot;", "Ġ"),
    ("Gfr;", "𝔊"),
    ("Gg;", "⋙"),
    ("Gopf;", "𝔾"),
    ("GreaterEqual;", "≥"),
    ("GreaterEqualLess;", "⋛"),
    ("GreaterFullEqual;", "≧"),
    ("GreaterGreater;", "⪢"),
    ("GreaterLess;", "≷"),
    ("GreaterSlantEqual;", "⩾"),
    ("GreaterTilde;", "≳"),
    ("Gscr;", "𝒢"),
    ("Gt;", "≫"),
    ("HARDcy;", "Ъ"),
    ("Hacek;", "ˇ"),
    ("Hat;", "^"),
    ("Hcirc;", "Ĥ"),
    ("Hfr;", "ℌ"),
    ("HilbertSpace;", "ℋ"),
    ("Hopf;", "ℍ"),
    ("HorizontalLine;", "─"),
    ("Hscr;", "ℋ"),
    ("Hstrok;", "Ħ"),
    ("HumpDownHump;", "≎"),
    ("HumpEqual;", "≏"),
    ("IEcy;", "Е"),
    ("IJlig;", "Ĳ"),
    ("IOcy;", "Ё"),
    ("Iacute", "Í"),
    ("Iacute;", "Í"),
    ("Icirc", "Î"),
    ("Icirc;", "Î"),
    ("Icy;", "И"),
    ("Idot;", "İ"),
    ("Ifr;", "ℑ"),
    ("Igrave", "Ì"),
    ("Igrave;", "Ì"),
    ("Im;", "ℑ"),
    ("Imacr;", "Ī"),
    ("ImaginaryI;", "ⅈ"),
    ("Implies;", "⇒"),
    ("Int;", "∬"),
    ("Integral;", "∫"),
    ("Intersection;", "⋂"),
    ("InvisibleComma;", "⁣"),
    ("InvisibleTimes;", "⁢"),
    ("Iogon;", "Į"),
    ("Iopf;", "𝕀"),
    ("Iota;", "Ι"),
    ("Iscr;", "ℐ"),
    ("Itilde;", "Ĩ"),
    ("Iukcy;", "І"),
    ("Iuml", "Ï"),
    ("Iuml;", "Ï"),
    ("Jcirc;", "Ĵ"),
    ("Jcy;", "Й"),
    ("Jfr;", "𝔍"),
    ("Jopf;", "𝕁"),
    ("Jscr;", "𝒥"),
    ("Jsercy;", "Ј"),
    ("Jukcy;", "Є"),
    ("KHcy;", "Х"),
    ("KJcy;", "Ќ"),
    ("Kappa;", "Κ"),
    ("Kcedil;", "Ķ"),
    ("Kcy;", "К"),
    ("Kfr;", "𝔎"),
    ("Kopf;", "𝕂"),
    ("Kscr;", "𝒦"),
    ("LJcy;", "Љ"),
    ("LT", "<"),
    ("LT;", "<"),
    ("Lacute;", "Ĺ"),
    ("Lambda;", "Λ"),
    ("Lang;", "⟪"),
    ("Laplacetrf;", "ℒ"),
    ("Larr;", "↞"),
    ("Lcaron;", "Ľ"),
    ("Lcedil;", "Ļ"),
    ("Lcy;", "Л"),
    ("LeftAngleBracket;", "⟨"),
    ("LeftArrow;", "←"),
    ("LeftArrowBar;", "⇤"),
    ("LeftArrowRightArrow;", "⇆"),
    ("LeftCeiling;", "⌈"),
    ("LeftDoubleBracket;", "⟦"),
    ("LeftDownTeeVector;", "⥡"),
    ("LeftDownVector;", "⇃"),
    ("LeftDownVectorBar;", "⥙"),
    ("LeftFloor;", "⌊"),
    ("LeftRightArrow;", "↔"),
    ("LeftRightVector;", "⥎"),
    ("LeftTee;", "⊣"),
    ("LeftTeeArrow;", "↤"),
    ("LeftTeeVector;", "⥚"),
    ("LeftTriangle;", "⊲"),
    ("LeftTriangleBar;", "⧏"),
    ("LeftTriangleEqual;", "⊴"),
    ("LeftUpDownVector;", "⥑"),
    ("LeftUpTeeVector;", "⥠"),
    ("LeftUpVector;", "↿"),
    ("LeftUpVectorBar;", "⥘"),
    ("LeftVector;", "↼"),
    ("LeftVectorBar;", "⥒"),
    ("Leftarrow;", "⇐"),
    ("Leftrightarrow;", "⇔"),
    ("LessEqualGreater;", "⋚"),
    ("LessFullEqual;", "≦"),
    ("LessGreater;", "≶"),
    ("LessLess;", "⪡"),
    ("LessSlantEqual;", "⩽"),
    ("LessTilde;", "≲"),
    ("Lfr;", "𝔏"),
    ("Ll;", "⋘"),
    ("Lleftarrow;", "⇚"),
    ("Lmidot;", "Ŀ"),
    ("LongLeftArrow;", "⟵"),
    ("LongLeftRightArrow;", "⟷"),
    ("LongRightArrow;", "⟶"),
    ("Longleftarrow;", "⟸"),
    ("Longleftrightarrow;", "⟺"),
    ("Longrightarrow;", "⟹"),
    ("Lopf;", "𝕃"),
    ("LowerLeftArrow;", "↙"),
    ("LowerRightArrow;", "↘"),
    ("Lscr;", "ℒ"),
    ("Lsh;", "↰"),
    ("Lstrok;", "Ł"),
    ("Lt;", "≪"),
    ("Map;", "⤅"),
    ("Mcy;", "М"),
    ("MediumSpace;", " "),
    ("Mellintrf;", "ℳ"),
    ("Mfr;", "𝔐"),
    ("MinusPlus;", "∓"),
    ("Mopf;", "𝕄"),
    ("Mscr;", "ℳ"),
    ("Mu;", "Μ"),
    ("NJcy;", "Њ"),
    ("Nacute;", "Ń"),
    ("Ncaron;", "Ň"),
    ("Ncedil;", "Ņ"),
    ("Ncy;", "Н"),
    ("NegativeMediumSpace;", "\u{200B}"),
    ("NegativeThickSpace;", "\u{200B}"),
    ("NegativeThinSpace;", "\u{200B}"),
    ("NegativeVeryThinSpace;", "\u{200B}"),
    ("NestedGreaterGreater;", "≫"),
    ("NestedLessLess;", "≪"),
    ("NewLine;", "\n"),
    ("Nfr;", "𝔑"),
    ("NoBreak;", "\u{2060}"),
    ("NonBreakingSpace;", " "),
    ("Nopf;", "ℕ"),
    ("Not;", "⫬"),
    ("NotCongruent;", "≢"),
    ("NotCupCap;", "≭"),
    ("NotDoubleVerticalBar;", "∦"),
    ("NotElement;", "∉"),
    ("NotEqual;", "≠"),
    ("NotEqualTilde;", "≂̸"),
    ("NotExists;", "∄"),
    ("NotGreater;", "≯"),
    ("NotGreaterEqual;", "≱"),
    ("NotGreaterFullEqual;", "≧̸"),
    ("NotGreaterGreater;", "≫̸"),
    ("NotGreaterLess;", "≹"),
    ("NotGreaterSlantEqual;", "⩾̸"),
    ("NotGreaterTilde;", "≵"),
    ("NotHumpDownHump;", "≎̸"),
    ("NotHumpEqual;", "≏̸"),
    ("NotLeftTriangle;", "⋪"),
    ("NotLeftTriangleBar;", "⧏̸"),
    ("NotLeftTriangleEqual;", "⋬"),
    ("NotLess;", "≮"),
    ("NotLessEqual;", "≰"),
    ("NotLessGreater;", "≸"),
    ("NotLessLess;", "≪̸"),
    ("NotLessSlantEqual;", "⩽̸"),
    ("NotLessTilde;", "≴"),
    ("NotNestedGreaterGreater;", "⪢̸"),
    ("NotNestedLessLess;", "⪡̸"),
    ("NotPrecedes;", "⊀"),
    ("NotPrecedesEqual;", "⪯̸"),
    ("NotPrecedesSlantEqual;", "⋠"),
    ("NotReverseElement;", "∌"),
    ("NotRightTriangle;", "⋫"),
    ("NotRightTriangleBar;", "⧐̸"),
    ("NotRightTriangleEqual;", "⋭"),
    ("NotSquareSubset;", "⊏̸"),
    ("NotSquareSubsetEqual;", "⋢"),
    ("NotSquareSuperset;", "⊐̸"),
    ("NotSquareSupersetEqual;", "⋣"),
    ("NotSubset;", "⊂⃒"),
    ("NotSubsetEqual;", "⊈"),
    ("NotSucceeds;", "⊁"),
    ("NotSucceedsEqual;", "⪰̸"),
    ("NotSucceedsSlantEqual;", "⋡"),
    ("NotSucceedsTilde;", "≿̸"),
    ("NotSuperset;", "⊃⃒"),
    ("NotSupersetEqual;", "⊉"),
    ("NotTilde;", "≁"),
    ("NotTildeEqual;", "≄"),
    ("NotTildeFullEqual;", "≇"),
    ("NotTildeTilde;", "≉"),
    ("NotVerticalBar;", "∤"),
    ("Nscr;", "𝒩"),
    ("Ntilde", "Ñ"),
    ("Ntilde;", "Ñ"),
    ("Nu;", "Ν"),
    ("OElig;", "Œ"),
    ("Oacute", "Ó"),
    ("Oacute;", "Ó"),
    ("Ocirc", "Ô"),
    ("Ocirc;", "Ô"),
    ("Ocy;", "О"),
    ("Odblac;", "Ő"),
    ("Ofr;", "𝔒"),
    ("Ograve", "Ò"),
    ("Ograve;", "Ò"),
    ("Omacr;", "Ō"),
    ("Omega;", "Ω"),
    ("Omicron;", "Ο"),
    ("Oopf;", "𝕆"),
    ("OpenCurlyDoubleQuote;", "“"),
    ("OpenCurlyQuote;", "‘"),
    ("Or;", "⩔"),
    ("Oscr;", "𝒪"),
    ("Oslash", "Ø"),
    ("Oslash;", "Ø"),
    ("Otilde", "Õ"),
    ("Otilde;", "Õ"),
    ("Otimes;", "⨷"),
    ("Ouml", "Ö"),
    ("Ouml;", "Ö"),
    ("OverBar;", "‾"),
    ("OverBrace;", "⏞"),
    ("OverBracket;", "⎴"),
    ("OverParenthesis;", "⏜"),
    ("PartialD;", "∂"),
    ("Pcy;", "П"),
    ("Pfr;", "𝔓"),
    ("Phi;", "Φ"),
    ("Pi;", "Π"),
    ("PlusMinus;", "±"),
    ("Poincareplane;", "ℌ"),
    ("Popf;", "ℙ"),
    ("Pr;", "⪻"),
    ("Precedes;", "≺"),
    ("PrecedesEqual;", "⪯"),
    ("PrecedesSlantEqual;", "≼"),
    ("PrecedesTilde;", "≾"),
    ("Prime;", "″"),
    ("Product;", "∏"),
    ("Proportion;", "∷"),
    ("Proportional;", "∝"),
    ("Pscr;", "𝒫"),
    ("Psi;", "Ψ"),
    ("QUOT", "\""),
    ("QUOT;", "\""),
    ("Qfr;", "𝔔"),
    ("Qopf;", "ℚ"),
    ("Qscr;", "𝒬"),
    ("RBarr;", "⤐"),
    ("REG", "®"),
    ("REG;", "®"),
    ("Racute;", "Ŕ"),
    ("Rang;", "⟫"),
    ("Rarr;", "↠"),
    ("Rarrtl;", "⤖"),
    ("Rcaron;", "Ř"),
    ("Rcedil;", "Ŗ"),
    ("Rcy;", "Р"),
    ("Re;", "ℜ"),
    ("ReverseElement;", "∋"),
    ("ReverseEquilibrium;", "⇋"),
    ("ReverseUpEquilibrium;", "⥯"),
    ("Rfr;", "ℜ"),
    ("Rho;", "Ρ"),
    ("RightAngleBracket;", "⟩"),
    ("RightArrow;", "→"),
    ("RightArrowBar;", "⇥"),
    ("RightArrowLeftArrow;", "⇄"),
    ("RightCeiling;", "⌉"),
    ("RightDoubleBracket;", "⟧"),
    ("RightDownTeeVector;", "⥝"),
    ("RightDownVector;", "⇂"),
    ("RightDownVectorBar;", "⥕"),
    ("RightFloor;", "⌋"),
    ("RightTee;", "⊢"),
    ("RightTeeArrow;", "↦"),
    ("RightTeeVector;", "⥛"),
    ("RightTriangle;", "⊳"),
    ("RightTriangleBar;", "⧐"),
    ("RightTriangleEqual;", "⊵"),
    ("RightUpDownVector;", "⥏"),
    ("RightUpTeeVector;", "⥜"),
    ("RightUpVector;", "↾"),
    ("RightUpVectorBar;", "⥔"),
    ("RightVector;", "⇀"),
    ("RightVectorBar;", "⥓"),
    ("Rightarrow;", "⇒"),
    ("Ropf;", "ℝ"),
    ("RoundImplies;", "⥰"),
    ("Rrightarrow;", "⇛"),
    ("Rscr;", "ℛ"),
    ("Rsh;", "↱"),
    ("RuleDelayed;", "⧴"),
    ("SHCHcy;", "Щ"),
    ("SHcy;", "Ш"),
    ("SOFTcy;", "Ь"),
    ("Sacute;", "Ś"),
    ("Sc;", "⪼"),
    ("Scaron;", "Š"),
    ("Scedil;", "Ş"),
    ("Scirc;", "Ŝ"),
    ("Scy;", "С"),
    ("Sfr;", "𝔖"),
    ("ShortDownArrow;", "↓"),
    ("ShortLeftArrow;", "←"),
    ("ShortRightArrow;", "→"),
    ("ShortUpArrow;", "↑"),
    ("Sigma;", "Σ"),
    ("SmallCircle;", "∘"),
    ("Sopf;", "𝕊"),
    ("Sqrt;", "√"),
    ("Square;", "□"),
    ("SquareIntersection;", "⊓"),
    ("SquareSubset;", "⊏"),
    ("SquareSubsetEqual;", "⊑"),
    ("SquareSuperset;", "⊐"),
    ("SquareSupersetEqual;", "⊒"),
    ("SquareUnion;", "⊔"),
    ("Sscr;", "𝒮"),
    ("Star;", "⋆"),
    ("Sub;", "⋐"),
    ("Subset;", "⋐"),
    ("SubsetEqual;", "⊆"),
    ("Succeeds;", "≻"),
    ("SucceedsEqual;", "⪰"),
    ("SucceedsSlantEqual;", "≽"),
    ("SucceedsTilde;", "≿"),
    ("SuchThat;", "∋"),
    ("Sum;", "∑"),
    ("Sup;", "⋑"),
    ("Superset;", "⊃"),
    ("SupersetEqual;", "⊇"),
    ("Supset;", "⋑"),
    ("THORN", "Þ"),
    ("THORN;", "Þ"),
    ("TRADE;", "™"),
    ("TSHcy;", "Ћ"),
    ("TScy;", "Ц"),
    ("Tab;", "\t"),
    ("Tau;", "Τ"),
    ("Tcaron;", "Ť"),
    ("Tcedil;", "Ţ"),
    ("Tcy;", "Т"),
    ("Tfr;", "𝔗"),
    ("Therefore;", "∴"),
    ("Theta;", "Θ"),
    ("ThickSpace;", "  "),
    ("ThinSpace;", " "),
    ("Tilde;", "∼"),
    ("TildeEqual;", "≃"),
    ("TildeFullEqual;", "≅"),
    ("TildeTilde;", "≈"),
    ("Topf;", "𝕋"),
    ("TripleDot;", "⃛"),
    ("Tscr;", "𝒯"),
    ("Tstrok;", "Ŧ"),
    ("Uacute", "Ú"),
    ("Uacute;", "Ú"),
    ("Uarr;", "↟"),
    ("Uarrocir;", "⥉"),
    ("Ubrcy;", "Ў"),
    ("Ubreve;", "Ŭ"),
    ("Ucirc", "Û"),
    ("Ucirc;", "Û"),
    ("Ucy;", "У"),
    ("Udblac;", "Ű"),
    ("Ufr;", "𝔘"),
    ("Ugrave", "Ù"),
    ("Ugrave;", "Ù"),
    ("Umacr;", "Ū"),
    ("UnderBar;", "_"),
    ("UnderBrace;", "⏟"),
    ("UnderBracket;", "⎵"),
    ("UnderParenthesis;", "⏝"),
    ("Union;", "⋃"),
    ("UnionPlus;", "⊎"),
    ("Uogon;", "Ų"),
    ("Uopf;", "𝕌"),
    ("UpArrow;", "↑"),
    ("UpArrowBar;", "⤒"),
    ("UpArrowDownArrow;", "⇅"),
    ("UpDownArrow;", "↕"),
    ("UpEquilibrium;", "⥮"),
    ("UpTee;", "⊥"),
    ("UpTeeArrow;", "↥"),
    ("Uparrow;", "⇑"),
    ("Updownarrow;", "⇕"),
    ("UpperLeftArrow;", "↖"),
    ("UpperRightArrow;", "↗"),
    ("Upsi;", "ϒ"),
    ("Upsilon;", "Υ"),
    ("Uring;", "Ů"),
    ("Uscr;", "𝒰"),
    ("Utilde;", "Ũ"),
    ("Uuml", "Ü"),
    ("Uuml;", "Ü"),
    ("VDash;", "⊫"),
    ("Vbar;", "⫫"),
    ("Vcy;", "В"),
    ("Vdash;", "⊩"),
    ("Vdashl;", "⫦"),
    ("Vee;", "⋁"),
    ("Verbar;", "‖"),
    ("Vert;", "‖"),
    ("VerticalBar;", "∣"),
    ("VerticalLine;", "|"),
    ("VerticalSeparator;", "❘"),
    ("VerticalTilde;", "≀"),
    ("VeryThinSpace;", " "),
    ("Vfr;", "𝔙"),
    ("Vopf;", "𝕍"),
    ("Vscr;", "𝒱"),
    ("Vvdash;", "⊪"),
    ("Wcirc;", "Ŵ"),
    ("Wedge;", "⋀"),
    ("Wfr;", "𝔚"),
    ("Wopf;", "𝕎"),
    ("Wscr;", "𝒲"),
    ("Xfr;", "𝔛"),
    ("Xi;", "Ξ"),
    ("Xopf;", "𝕏"),
    ("Xscr;", "𝒳"),
    ("YAcy;", "Я"),
    ("YIcy;", "Ї"),
    ("YUcy;", "Ю"),
    ("Yacute", "Ý"),
    ("Yacute;", "Ý"),
    ("Ycirc;", "Ŷ"),
    ("Ycy;", "Ы"),
    ("Yfr;", "𝔜"),
    ("Yopf;", "𝕐"),
    ("Yscr;", "𝒴"),
    ("Yuml;", "Ÿ"),
    ("ZHcy;", "Ж"),
    ("Zacute;", "Ź"),
    ("Zcaron;", "Ž"),
    ("Zcy;", "З"),
    ("Zdot;", "Ż"),
    ("ZeroWidthSpace;", "\u{200B}"),
    ("Zeta;", "Ζ"),
    ("Zfr;", "ℨ"),
    ("Zopf;", "ℤ"),
    ("Zscr;", "𝒵"),
    ("aacute", "á"),
    ("aacute;", "á"),
    ("abreve;", "ă"),
    ("ac;", "∾"),
    ("acE;", "∾̳"),
    ("acd;", "∿"),
    ("acirc", "â"),
    ("acirc;", "â"),
    ("acute", "´"),
    ("acute;", "´"),
    ("acy;", "а"),
    ("aelig", "æ"),
    ("aelig;", "æ"),
    ("af;", "⁡"),
    ("afr;", "𝔞"),
    ("agrave", "à"),
    ("agrave;", "à"),
    ("alefsym;", "ℵ"),
    ("aleph;", "ℵ"),
    ("alpha;", "α"),
    ("amacr;", "ā"),
    ("amalg;", "⨿"),
    ("amp", "&"),
    ("amp;", "&"),
    ("and;", "∧"),
    ("andand;", "⩕"),
    ("andd;", "⩜"),
    ("andslope;", "⩘"),
    ("andv;", "⩚"),
    ("ang;", "∠"),
    ("ange;", "⦤"),
    ("angle;", "∠"),
    ("angmsd;", "∡"),
    ("angmsdaa;", "⦨"),
    ("angmsdab;", "⦩"),
    ("angmsdac;", "⦪"),
    ("angmsdad;", "⦫"),
    ("angmsdae;", "⦬"),
    ("angmsdaf;", "⦭"),
    ("angmsdag;", "⦮"),
    ("angmsdah;", "⦯"),
    ("angrt;", "∟"),
    ("angrtvb;", "⊾"),
    ("angrtvbd;", "⦝"),
    ("angsph;", "∢"),
    ("angst;", "Å"),
    ("angzarr;", "⍼"),
    ("aogon;", "ą"),
    ("aopf;", "𝕒"),
    ("ap;", "≈"),
    ("apE;", "⩰"),
    ("apacir;", "⩯"),
    ("ape;", "≊"),
    ("apid;", "≋"),
    ("apos;", "'"),
    ("approx;", "≈"),
    ("approxeq;", "≊"),
    ("aring", "å"),
    ("aring;", "å"),
    ("ascr;", "𝒶"),
    ("ast;", "*"),
    ("asymp;", "≈"),
    ("asympeq;", "≍"),
    ("atilde", "ã"),
    ("atilde;", "ã"),
    ("auml", "ä"),
    ("auml;", "ä"),
    ("awconint;", "∳"),
    ("awint;", "⨑"),
    ("bNot;", "⫭"),
    ("backcong;", "≌"),
    ("backepsilon;", "϶"),
    ("backprime;", "‵"),
    ("backsim;", "∽"),
    ("backsimeq;", "⋍"),
    ("barvee;", "⊽"),
    ("barwed;", "⌅"),
    ("barwedge;", "⌅"),
    ("bbrk;", "⎵"),
    ("bbrktbrk;", "⎶"),
    ("bcong;", "≌"),
    ("bcy;", "б"),
    ("bdquo;", "„"),
    ("becaus;", "∵"),
    ("because;", "∵"),
    ("bemptyv;", "⦰"),
    ("bepsi;", "϶"),
    ("bernou;", "ℬ"),
    ("beta;", "β"),
    ("beth;", "ℶ"),
    ("between;", "≬"),
    ("bfr;", "𝔟"),
    ("bigcap;", "⋂"),
    ("bigcirc;", "◯"),
    ("bigcup;", "⋃"),
    ("bigodot;", "⨀"),
    ("bigoplus;", "⨁"),
    ("bigotimes;", "⨂"),
    ("bigsqcup;", "⨆"),
    ("bigstar;", "★"),
    ("bigtriangledown;", "▽"),
    ("bigtriangleup;", "△"),
    ("biguplus;", "⨄"),
    ("bigvee;", "⋁"),
    ("bigwedge;", "⋀"),
    ("bkarow;", "⤍"),
    ("blacklozenge;", "⧫"),
    ("blacksquare;", "▪"),
    ("blacktriangle;", "▴"),
    ("blacktriangledown;", "▾"),
    ("blacktriangleleft;", "◂"),
    ("blacktriangleright;", "▸"),
    ("blank;", "␣"),
    ("blk12;", "▒"),
    ("blk14;", "░"),
    ("blk34;", "▓"),
    ("block;", "█"),
    ("bne;", "=⃥"),
    ("bnequiv;", "≡⃥"),
    ("bnot;", "⌐"),
    ("bopf;", "𝕓"),
    ("bot;", "⊥"),
    ("bottom;", "⊥"),
    ("bowtie;", "⋈"),
    ("boxDL;", "╗"),
    ("boxDR;", "╔"),
    ("boxDl;", "╖"),
    ("boxDr;", "╓"),
    ("boxH;", "═"),
    ("boxHD;", "╦"),
    ("boxHU;", "╩"),
    ("boxHd;", "╤"),
    ("boxHu;", "╧"),
    ("boxUL;", "╝"),
    ("boxUR;", "╚"),
    ("boxUl;", "╜"),
    ("boxUr;", "╙"),
    ("boxV;", "║"),
    ("boxVH;", "╬"),
    ("boxVL;", "╣"),
    ("boxVR;", "╠"),
    ("boxVh;", "╫"),
    ("boxVl;", "╢"),
    ("boxVr;", "╟"),
    ("boxbox;", "⧉"),
    ("boxdL;", "╕"),
    ("boxdR;", "╒"),
    ("boxdl;", "┐"),
    ("boxdr;", "┌"),
    ("boxh;", "─"),
    ("boxhD;", "╥"),
    ("boxhU;", "╨"),
    ("boxhd;", "┬"),
    ("boxhu;", "┴"),
    ("boxminus;", "⊟"),
    ("boxplus;", "⊞"),
    ("boxtimes;", "⊠"),
    ("boxuL;", "╛"),
    ("boxuR;", "╘"),
    ("boxul;", "┘"),
    ("boxur;", "└"),
    ("boxv;", "│"),
    ("boxvH;", "╪"),
    ("boxvL;", "╡"),
    ("boxvR;", "╞"),
    ("boxvh;", "┼"),
    ("boxvl;", "┤"),
    ("boxvr;", "├"),
    ("bprime;", "‵"),
    ("breve;", "˘"),
    ("brvbar", "¦"),
    ("brvbar;", "¦"),
    ("bscr;", "𝒷"),
    ("bsemi;", "⁏"),
    ("bsim;", "∽"),
    ("bsime;", "⋍"),
    ("bsol;", "\\"),
    ("bsolb;", "⧅"),
    ("bsolhsub;", "⟈"),
    ("bull;", "•"),
    ("bullet;", "•"),
    ("bump;", "≎"),
    ("bumpE;", "⪮"),
    ("bumpe;", "≏"),
    ("bumpeq;", "≏"),
    ("cacute;", "ć"),
    ("cap;", "∩"),
    ("capand;", "⩄"),
    ("capbrcup;", "⩉"),
    ("capcap;", "⩋"),
    ("capcup;", "⩇"),
    ("capdot;", "⩀"),
    ("caps;", "∩︀"),
    ("caret;", "⁁"),
    ("caron;", "ˇ"),
    ("ccaps;", "⩍"),
    ("ccaron;", "č"),
    ("ccedil", "ç"),
    ("ccedil;", "ç"),
    ("ccirc;", "ĉ"),
    ("ccups;", "⩌"),
    ("ccupssm;", "⩐"),
    ("cdot;", "ċ"),
    ("cedil", "¸"),
    ("cedil;", "¸"),
    ("cemptyv;", "⦲"),
    ("cent", "¢"),
    ("cent;", "¢"),
    ("centerdot;", "·"),
    ("cfr;", "𝔠"),
    ("chcy;", "ч"),
    ("check;", "✓"),
    ("checkmark;", "✓"),
    ("chi;", "χ"),
    ("cir;", "○"),
    ("cirE;", "⧃"),
    ("circ;", "ˆ"),
    ("circeq;", "≗"),
    ("circlearrowleft;", "↺"),
    ("circlearrowright;", "↻"),
    ("circledR;", "®"),
    ("circledS;", "Ⓢ"),
    ("circledast;", "⊛"),
    ("circledcirc;", "⊚"),
    ("circleddash;", "⊝"),
    ("cire;", "≗"),
    ("cirfnint;", "⨐"),
    ("cirmid;", "⫯"),
    ("cirscir;", "⧂"),
    ("clubs;", "♣"),
    ("clubsuit;", "♣"),
    ("colon;", ":"),
    ("colone;", "≔"),
    ("coloneq;", "≔"),
    ("comma;", ","),
    ("commat;", "@"),
    ("comp;", "∁"),
    ("compfn;", "∘"),
    ("complement;", "∁"),
    ("complexes;", "ℂ"),
    ("cong;", "≅"),
    ("congdot;", "⩭"),
    ("conint;", "∮"),
    ("copf;", "𝕔"),
    ("coprod;", "∐"),
    ("copy", "©"),
    ("copy;", "©"),
    ("copysr;", "℗"),
    ("crarr;", "↵"),
    ("cross;", "✗"),
    ("cscr;", "𝒸"),
    ("csub;", "⫏"),
    ("csube;", "⫑"),
    ("csup;", "⫐"),
    ("csupe;", "⫒"),
    ("ctdot;", "⋯"),
    ("cudarrl;", "⤸"),
    ("cudarrr;", "⤵"),
    ("cuepr;", "⋞"),
    ("cuesc;", "⋟"),
    ("cularr;", "↶"),
    ("cularrp;", "⤽"),
    ("cup;", "∪"),
    ("cupbrcap;", "⩈"),
    ("cupcap;", "⩆"),
    ("cupcup;", "⩊"),
    ("cupdot;", "⊍"),
    ("cupor;", "⩅"),
    ("cups;", "∪︀"),
    ("curarr;", "↷"),
    ("curarrm;", "⤼"),
    ("curlyeqprec;", "⋞"),
    ("curlyeqsucc;", "⋟"),
    ("curlyvee;", "⋎"),
    ("curlywedge;", "⋏"),
    ("curren", "¤"),
    ("curren;", "¤"),
    ("curvearrowleft;", "↶"),
    ("curvearrowright;", "↷"),
    ("cuvee;", "⋎"),
    ("cuwed;", "⋏"),
    ("cwconint;", "∲"),
    ("cwint;", "∱"),
    ("cylcty;", "⌭"),
    ("dArr;", "⇓"),
    ("dHar;", "⥥"),
    ("dagger;", "†"),
    ("daleth;", "ℸ"),
    ("darr;", "↓"),
    ("dash;", "‐"),
    ("dashv;", "⊣"),
    ("dbkarow;", "⤏"),
    ("dblac;", "˝"),
    ("dcaron;", "ď"),
    ("dcy;", "д"),
    ("dd;", "ⅆ"),
    ("ddagger;", "‡"),
    ("ddarr;", "⇊"),
    ("ddotseq;", "⩷"),
    ("deg", "°"),
    ("deg;", "°"),
    ("delta;", "δ"),
    ("demptyv;", "⦱"),
    ("dfisht;", "⥿"),
    ("dfr;", "𝔡"),
    ("dharl;", "⇃"),
    ("dharr;", "⇂"),
    ("diam;", "⋄"),
    ("diamond;", "⋄"),
    ("diamondsuit;", "♦"),
    ("diams;", "♦"),
    ("die;", "¨"),
    ("digamma;", "ϝ"),
    ("disin;", "⋲"),
    ("div;", "÷"),
    ("divide", "÷"),
    ("divide;", "÷"),
    ("divideontimes;", "⋇"),
    ("divonx;", "⋇"),
    ("djcy;", "ђ"),
    ("dlcorn;", "⌞"),
    ("dlcrop;", "⌍"),
    ("dollar;", "$"),
    ("dopf;", "𝕕"),
    ("dot;", "˙"),
    ("doteq;", "≐"),
    ("doteqdot;", "≑"),
    ("dotminus;", "∸"),
    ("dotplus;", "∔"),
    ("dotsquare;", "⊡"),
    ("doublebarwedge;", "⌆"),
    ("downarrow;", "↓"),
    ("downdownarrows;", "⇊"),
    ("downharpoonleft;", "⇃"),
    ("downharpoonright;", "⇂"),
    ("drbkarow;", "⤐"),
    ("drcorn;", "⌟"),
    ("drcrop;", "⌌"),
    ("dscr;", "𝒹"),
    ("dscy;", "ѕ"),
    ("dsol;", "⧶"),
    ("dstrok;", "đ"),
    ("dtdot;", "⋱"),
    ("dtri;", "▿"),
    ("dtrif;", "▾"),
    ("duarr;", "⇵"),
    ("duhar;", "⥯"),
    ("dwangle;", "⦦"),
    ("dzcy;", "џ"),
    ("dzigrarr;", "⟿"),
    ("eDDot;", "⩷"),
    ("eDot;", "≑"),
    ("eacute", "é"),
    ("eacute;", "é"),
    ("easter;", "⩮"),
    ("ecaron;", "ě"),
    ("ecir;", "≖"),
    ("ecirc", "ê"),
    ("ecirc;", "ê"),
    ("ecolon;", "≕"),
    ("ecy;", "э"),
    ("edot;", "ė"),
    ("ee;", "ⅇ"),
    ("efDot;", "≒"),
    ("efr;", "𝔢"),
    ("eg;", "⪚"),
    ("egrave", "è"),
    ("egrave;", "è"),
    ("egs;", "⪖"),
    ("egsdot;", "⪘"),
    ("el;", "⪙"),
    ("elinters;", "⏧"),
    ("ell;", "ℓ"),
    ("els;", "⪕"),
    ("elsdot;", "⪗"),
    ("emacr;", "ē"),
    ("empty;", "∅"),
    ("emptyset;", "∅"),
    ("emptyv;", "∅"),
    ("emsp13;", " "),
    ("emsp14;", " "),
    ("emsp;", " "),
    ("eng;", "ŋ"),
    ("ensp;", " "),
    ("eogon;", "ę"),
    ("eopf;", "𝕖"),
    ("epar;", "⋕"),
    ("eparsl;", "⧣"),
    ("eplus;", "⩱"),
    ("epsi;", "ε"),
    ("epsilon;", "ε"),
    ("epsiv;", "ϵ"),
    ("eqcirc;", "≖"),
    ("eqcolon;", "≕"),
    ("eqsim;", "≂"),
    ("eqslantgtr;", "⪖"),
    ("eqslantless;", "⪕"),
    ("equals;", "="),
    ("equest;", "≟"),
    ("equiv;", "≡"),
    ("equivDD;", "⩸"),
    ("eqvparsl;", "⧥"),
    ("erDot;", "≓"),
    ("erarr;", "⥱"),
    ("escr;", "ℯ"),
    ("esdot;", "≐"),
    ("esim;", "≂"),
    ("eta;", "η"),
    ("eth", "ð"),
    ("eth;", "ð"),
    ("euml", "ë"),
    ("euml;", "ë"),
    ("euro;", "€"),
    ("excl;", "!"),
    ("exist;", "∃"),
    ("expectation;", "ℰ"),
    ("exponentiale;", "ⅇ"),
    ("fallingdotseq;", "≒"),
    ("fcy;", "ф"),
    ("female;", "♀"),
    ("ffilig;", "ﬃ"),
    ("fflig;", "ﬀ"),
    ("ffllig;", "ﬄ"),
    ("ffr;", "𝔣"),
    ("filig;", "ﬁ"),
    ("fjlig;", "fj"),
    ("flat;", "♭"),
    ("fllig;", "ﬂ"),
    ("fltns;", "▱"),
    ("fnof;", "ƒ"),
    ("fopf;", "𝕗"),
    ("forall;", "∀"),
    ("fork;", "⋔"),
    ("forkv;", "⫙"),
    ("fpartint;", "⨍"),
    ("frac12", "½"),
    ("frac12;", "½"),
    ("frac13;", "⅓"),
    ("frac14", "¼"),
    ("frac14;", "¼"),
    ("frac15;", "⅕"),
    ("frac16;", "⅙"),
    ("frac18;", "⅛"),
    ("frac23;", "⅔"),
    ("frac25;", "⅖"),
    ("frac34", "¾"),
    ("frac34;", "¾"),
    ("frac35;", "⅗"),
    ("frac38;", "⅜"),
    ("frac45;", "⅘"),
    ("frac56;", "⅚"),
    ("frac58;", "⅝"),
    ("frac78;", "⅞"),
    ("frasl;", "⁄"),
    ("frown;", "⌢"),
    ("fscr;", "𝒻"),
    ("gE;", "≧"),
    ("gEl;", "⪌"),
    ("gacute;", "ǵ"),
    ("gamma;", "γ"),
    ("gammad;", "ϝ"),
    ("gap;", "⪆"),
    ("gbreve;", "ğ"),
    ("gcirc;", "ĝ"),
    ("gcy;", "г"),
    ("gdot;", "ġ"),
    ("ge;", "≥"),
    ("gel;", "⋛"),
    ("geq;", "≥"),
    ("geqq;", "≧"),
    ("geqslant;", "⩾"),
    ("ges;", "⩾"),
    ("gescc;", "⪩"),
    ("gesdot;", "⪀"),
    ("gesdoto;", "⪂"),
    ("gesdotol;", "⪄"),
    ("gesl;", "⋛︀"),
    ("gesles;", "⪔"),
    ("gfr;", "𝔤"),
    ("gg;", "≫"),
    ("ggg;", "⋙"),
    ("gimel;", "ℷ"),
    ("gjcy;", "ѓ"),
    ("gl;", "≷"),
    ("glE;", "⪒"),
    ("gla;", "⪥"),
    ("glj;", "⪤"),
    ("gnE;", "≩"),
    ("gnap;", "⪊"),
    ("gnapprox;", "⪊"),
    ("gne;", "⪈"),
    ("gneq;", "⪈"),
    ("gneqq;", "≩"),
    ("gnsim;", "⋧"),
    ("gopf;", "𝕘"),
    ("grave;", "`"),
    ("gscr;", "ℊ"),
    ("gsim;", "≳"),
    ("gsime;", "⪎"),
    ("gsiml;", "⪐"),
    ("gt", ">"),
    ("gt;", ">"),
    ("gtcc;", "⪧"),
    ("gtcir;", "⩺"),
    ("gtdot;", "⋗"),
    ("gtlPar;", "⦕"),
    ("gtquest;", "⩼"),
    ("gtrapprox;", "⪆"),
    ("gtrarr;", "⥸"),
    ("gtrdot;", "⋗"),
    ("gtreqless;", "⋛"),
    ("gtreqqless;", "⪌"),
    ("gtrless;", "≷"),
    ("gtrsim;", "≳"),
    ("gvertneqq;", "≩︀"),
    ("gvnE;", "≩︀"),
    ("hArr;", "⇔"),
    ("hairsp;", " "),
    ("half;", "½"),
    ("hamilt;", "ℋ"),
    ("hardcy;", "ъ"),
    ("harr;", "↔"),
    ("harrcir;", "⥈"),
    ("harrw;", "↭"),
    ("hbar;", "ℏ"),
    ("hcirc;", "ĥ"),
    ("hearts;", "♥"),
    ("heartsuit;", "♥"),
    ("hellip;", "…"),
    ("hercon;", "⊹"),
    ("hfr;", "𝔥"),
    ("hksearow;", "⤥"),
    ("hkswarow;", "⤦"),
    ("hoarr;", "⇿"),
    ("homtht;", "∻"),
    ("hookleftarrow;", "↩"),
    ("hookrightarrow;", "↪"),
    ("hopf;", "𝕙"),
    ("horbar;", "―"),
    ("hscr;", "𝒽"),
    ("hslash;", "ℏ"),
    ("hstrok;", "ħ"),
    ("hybull;", "⁃"),
    ("hyphen;", "‐"),
    ("iacute", "í"),
    ("iacute;", "í"),
    ("ic;", "⁣"),
    ("icirc", "î"),
    ("icirc;", "î"),
    ("icy;", "и"),
    ("iecy;", "е"),
    ("iexcl", "¡"),
    ("iexcl;", "¡"),
    ("iff;", "⇔"),
    ("ifr;", "𝔦"),
    ("igrave", "ì"),
    ("igrave;", "ì"),
    ("ii;", "ⅈ"),
    ("iiiint;", "⨌"),
    ("iiint;", "∭"),
    ("iinfin;", "⧜"),
    ("iiota;", "℩"),
    ("ijlig;", "ĳ"),
    ("imacr;", "ī"),
    ("image;", "ℑ"),
    ("imagline;", "ℐ"),
    ("imagpart;", "ℑ"),
    ("imath;", "ı"),
    ("imof;", "⊷"),
    ("imped;", "Ƶ"),
    ("in;", "∈"),
    ("incare;", "℅"),
    ("infin;", "∞"),
    ("infintie;", "⧝"),
    ("inodot;", "ı"),
    ("int;", "∫"),
    ("intcal;", "⊺"),
    ("integers;", "ℤ"),
    ("intercal;", "⊺"),
    ("intlarhk;", "⨗"),
    ("intprod;", "⨼"),
    ("iocy;", "ё"),
    ("iogon;", "į"),
    ("iopf;", "𝕚"),
    ("iota;", "ι"),
    ("iprod;", "⨼"),
    ("iquest", "¿"),
    ("iquest;", "¿"),
    ("iscr;", "𝒾"),
    ("isin;", "∈"),
    ("isinE;", "⋹"),
    ("isindot;", "⋵"),
    ("isins;", "⋴"),
    ("isinsv;", "⋳"),
    ("isinv;", "∈"),
    ("it;", "⁢"),
    ("itilde;", "ĩ"),
    ("iukcy;", "і"),
    ("iuml", "ï"),
    ("iuml;", "ï"),
    ("jcirc;", "ĵ"),
    ("jcy;", "й"),
    ("jfr;", "𝔧"),
    ("jmath;", "ȷ"),
    ("jopf;", "𝕛"),
    ("jscr;", "𝒿"),
    ("jsercy;", "ј"),
    ("jukcy;", "є"),
    ("kappa;", "κ"),
    ("kappav;", "ϰ"),
    ("kcedil;", "ķ"),
    ("kcy;", "к"),
    ("kfr;", "𝔨"),
    ("kgreen;", "ĸ"),
    ("khcy;", "х"),
    ("kjcy;", "ќ"),
    ("kopf;", "𝕜"),
    ("kscr;", "𝓀"),
    ("lAarr;", "⇚"),
    ("lArr;", "⇐"),
    ("lAtail;", "⤛"),
    ("lBarr;", "⤎"),
    ("lE;", "≦"),
    ("lEg;", "⪋"),
    ("lHar;", "⥢"),
    ("lacute;", "ĺ"),
    ("laemptyv;", "⦴"),
    ("lagran;", "ℒ"),
    ("lambda;", "λ"),
    ("lang;", "⟨"),
    ("langd;", "⦑"),
    ("langle;", "⟨"),
    ("lap;", "⪅"),
    ("laquo", "«"),
    ("laquo;", "«"),
    ("larr;", "←"),
    ("larrb;", "⇤"),
    ("larrbfs;", "⤟"),
    ("larrfs;", "⤝"),
    ("larrhk;", "↩"),
    ("larrlp;", "↫"),
    ("larrpl;", "⤹"),
    ("larrsim;", "⥳"),
    ("larrtl;", "↢"),
    ("lat;", "⪫"),
    ("latail;", "⤙"),
    ("late;", "⪭"),
    ("lates;", "⪭︀"),
    ("lbarr;", "⤌"),
    ("lbbrk;", "❲"),
    ("lbrace;", "{"),
    ("lbrack;", "["),
    ("lbrke;", "⦋"),
    ("lbrksld;", "⦏"),
    ("lbrkslu;", "⦍"),
    ("lcaron;", "ľ"),
    ("lcedil;", "ļ"),
    ("lceil;", "⌈"),
    ("lcub;", "{"),
    ("lcy;", "л"),
    ("ldca;", "⤶"),
    ("ldquo;", "“"),
    ("ldquor;", "„"),
    ("ldrdhar;", "⥧"),
    ("ldrushar;", "⥋"),
    ("ldsh;", "↲"),
    ("le;", "≤"),
    ("leftarrow;", "←"),
    ("leftarrowtail;", "↢"),
    ("leftharpoondown;", "↽"),
    ("leftharpoonup;", "↼"),
    ("leftleftarrows;", "⇇"),
    ("leftrightarrow;", "↔"),
    ("leftrightarrows;", "⇆"),
    ("leftrightharpoons;", "⇋"),
    ("leftrightsquigarrow;", "↭"),
    ("leftthreetimes;", "⋋"),
    ("leg;", "⋚"),
    ("leq;", "≤"),
    ("leqq;", "≦"),
    ("leqslant;", "⩽"),
    ("les;", "⩽"),
    ("lescc;", "⪨"),
    ("lesdot;", "⩿"),
    ("lesdoto;", "⪁"),
    ("lesdotor;", "⪃"),
    ("lesg;", "⋚︀"),
    ("lesges;", "⪓"),
    ("lessapprox;", "⪅"),
    ("lessdot;", "⋖"),
    ("lesseqgtr;", "⋚"),
    ("lesseqqgtr;", "⪋"),
    ("lessgtr;", "≶"),
    ("lesssim;", "≲"),
    ("lfisht;", "⥼"),
    ("lfloor;", "⌊"),
    ("lfr;", "𝔩"),
    ("lg;", "≶"),
    ("lgE;", "⪑"),
    ("lhard;", "↽"),
    ("lharu;", "↼"),
    ("lharul;", "⥪"),
    ("lhblk;", "▄"),
    ("ljcy;", "љ"),
    ("ll;", "≪"),
    ("llarr;", "⇇"),
    ("llcorner;", "⌞"),
    ("llhard;", "⥫"),
    ("lltri;", "◺"),
    ("lmidot;", "ŀ"),
    ("lmoust;", "⎰"),
    ("lmoustache;", "⎰"),
    ("lnE;", "≨"),
    ("lnap;", "⪉"),
    ("lnapprox;", "⪉"),
    ("lne;", "⪇"),
    ("lneq;", "⪇"),
    ("lneqq;", "≨"),
    ("lnsim;", "⋦"),
    ("loang;", "⟬"),
    ("loarr;", "⇽"),
    ("lobrk;", "⟦"),
    ("longleftarrow;", "⟵"),
    ("longleftrightarrow;", "⟷"),
    ("longmapsto;", "⟼"),
    ("longrightarrow;", "⟶"),
    ("looparrowleft;", "↫"),
    ("looparrowright;", "↬"),
    ("lopar;", "⦅"),
    ("lopf;", "𝕝"),
    ("loplus;", "⨭"),
    ("lotimes;", "⨴"),
    ("lowast;", "∗"),
    ("lowbar;", "_"),
    ("loz;", "◊"),
    ("lozenge;", "◊"),
    ("lozf;", "⧫"),
    ("lpar;", "("),
    ("lparlt;", "⦓"),
    ("lrarr;", "⇆"),
    ("lrcorner;", "⌟"),
    ("lrhar;", "⇋"),
    ("lrhard;", "⥭"),
    ("lrm;", "‎"),
    ("lrtri;", "⊿"),
    ("lsaquo;", "‹"),
    ("lscr;", "𝓁"),
    ("lsh;", "↰"),
    ("lsim;", "≲"),
    ("lsime;", "⪍"),
    ("lsimg;", "⪏"),
    ("lsqb;", "["),
    ("lsquo;", "‘"),
    ("lsquor;", "‚"),
    ("lstrok;", "ł"),
    ("lt", "<"),
    ("lt;", "<"),
    ("ltcc;", "⪦"),
    ("ltcir;", "⩹"),
    ("ltdot;", "⋖"),
    ("lthree;", "⋋"),
    ("ltimes;", "⋉"),
    ("ltlarr;", "⥶"),
    ("ltquest;", "⩻"),
    ("ltrPar;", "⦖"),
    ("ltri;", "◃"),
    ("ltrie;", "⊴"),
    ("ltrif;", "◂"),
    ("lurdshar;", "⥊"),
    ("luruhar;", "⥦"),
    ("lvertneqq;", "≨︀"),
    ("lvnE;", "≨︀"),
    ("mDDot;", "∺"),
    ("macr", "¯"),
    ("macr;", "¯"),
    ("male;", "♂"),
    ("malt;", "✠"),
    ("maltese;", "✠"),
    ("map;", "↦"),
    ("mapsto;", "↦"),
    ("mapstodown;", "↧"),
    ("mapstoleft;", "↤"),
    ("mapstoup;", "↥"),
    ("marker;", "▮"),
    ("mcomma;", "⨩"),
    ("mcy;", "м"),
    ("mdash;", "—"),
    ("measuredangle;", "∡"),
    ("mfr;", "𝔪"),
    ("mho;", "℧"),
    ("micro", "µ"),
    ("micro;", "µ"),
    ("mid;", "∣"),
    ("midast;", "*"),
    ("midcir;", "⫰"),
    ("middot", "·"),
    ("middot;", "·"),
    ("minus;", "−"),
    ("minusb;", "⊟"),
    ("minusd;", "∸"),
    ("minusdu;", "⨪"),
    ("mlcp;", "⫛"),
    ("mldr;", "…"),
    ("mnplus;", "∓"),
    ("models;", "⊧"),
    ("mopf;", "𝕞"),
    ("mp;", "∓"),
    ("mscr;", "𝓂"),
    ("mstpos;", "∾"),
    ("mu;", "μ"),
    ("multimap;", "⊸"),
    ("mumap;", "⊸"),
    ("nGg;", "⋙̸"),
    ("nGt;", "≫⃒"),
    ("nGtv;", "≫̸"),
    ("nLeftarrow;", "⇍"),
    ("nLeftrightarrow;", "⇎"),
    ("nLl;", "⋘̸"),
    ("nLt;", "≪⃒"),
    ("nLtv;", "≪̸"),
    ("nRightarrow;", "⇏"),
    ("nVDash;", "⊯"),
    ("nVdash;", "⊮"),
    ("nabla;", "∇"),
    ("nacute;", "ń"),
    ("nang;", "∠⃒"),
    ("nap;", "≉"),
    ("napE;", "⩰̸"),
    ("napid;", "≋̸"),
    ("napos;", "ŉ"),
    ("napprox;", "≉"),
    ("natur;", "♮"),
    ("natural;", "♮"),
    ("naturals;", "ℕ"),
    ("nbsp", "\u{a0}"),
    ("nbsp;", "\u{a0}"),
    ("nbump;", "≎̸"),
    ("nbumpe;", "≏̸"),
    ("ncap;", "⩃"),
    ("ncaron;", "ň"),
    ("ncedil;", "ņ"),
    ("ncong;", "≇"),
    ("ncongdot;", "⩭̸"),
    ("ncup;", "⩂"),
    ("ncy;", "н"),
    ("ndash;", "–"),
    ("ne;", "≠"),
    ("neArr;", "⇗"),
    ("nearhk;", "⤤"),
    ("nearr;", "↗"),
    ("nearrow;", "↗"),
    ("nedot;", "≐̸"),
    ("nequiv;", "≢"),
    ("nesear;", "⤨"),
    ("nesim;", "≂̸"),
    ("nexist;", "∄"),
    ("nexists;", "∄"),
    ("nfr;", "𝔫"),
    ("ngE;", "≧̸"),
    ("nge;", "≱"),
    ("ngeq;", "≱"),
    ("ngeqq;", "≧̸"),
    ("ngeqslant;", "⩾̸"),
    ("nges;", "⩾̸"),
    ("ngsim;", "≵"),
    ("ngt;", "≯"),
    ("ngtr;", "≯"),
    ("nhArr;", "⇎"),
    ("nharr;", "↮"),
    ("nhpar;", "⫲"),
    ("ni;", "∋"),
    ("nis;", "⋼"),
    ("nisd;", "⋺"),
    ("niv;", "∋"),
    ("njcy;", "њ"),
    ("nlArr;", "⇍"),
    ("nlE;", "≦̸"),
    ("nlarr;", "↚"),
    ("nldr;", "‥"),
    ("nle;", "≰"),
    ("nleftarrow;", "↚"),
    ("nleftrightarrow;", "↮"),
    ("nleq;", "≰"),
    ("nleqq;", "≦̸"),
    ("nleqslant;", "⩽̸"),
    ("nles;", "⩽̸"),
    ("nless;", "≮"),
    ("nlsim;", "≴"),
    ("nlt;", "≮"),
    ("nltri;", "⋪"),
    ("nltrie;", "⋬"),
    ("nmid;", "∤"),
    ("nopf;", "𝕟"),
    ("not", "¬"),
    ("not;", "¬"),
    ("notin;", "∉"),
    ("notinE;", "⋹̸"),
    ("notindot;", "⋵̸"),
    ("notinva;", "∉"),
    ("notinvb;", "⋷"),
    ("notinvc;", "⋶"),
    ("notni;", "∌"),
    ("notniva;", "∌"),
    ("notnivb;", "⋾"),
    ("notnivc;", "⋽"),
    ("npar;", "∦"),
    ("nparallel;", "∦"),
    ("nparsl;", "⫽⃥"),
    ("npart;", "∂̸"),
    ("npolint;", "⨔"),
    ("npr;", "⊀"),
    ("nprcue;", "⋠"),
    ("npre;", "⪯̸"),
    ("nprec;", "⊀"),
    ("npreceq;", "⪯̸"),
    ("nrArr;", "⇏"),
    ("nrarr;", "↛"),
    ("nrarrc;", "⤳̸"),
    ("nrarrw;", "↝̸"),
    ("nrightarrow;", "↛"),
    ("nrtri;", "⋫"),
    ("nrtrie;", "⋭"),
    ("nsc;", "⊁"),
    ("nsccue;", "⋡"),
    ("nsce;", "⪰̸"),
    ("nscr;", "𝓃"),
    ("nshortmid;", "∤"),
    ("nshortparallel;", "∦"),
    ("nsim;", "≁"),
    ("nsime;", "≄"),
    ("nsimeq;", "≄"),
    ("nsmid;", "∤"),
    ("nspar;", "∦"),
    ("nsqsube;", "⋢"),
    ("nsqsupe;", "⋣"),
    ("nsub;", "⊄"),
    ("nsubE;", "⫅̸"),
    ("nsube;", "⊈"),
    ("nsubset;", "⊂⃒"),
    ("nsubseteq;", "⊈"),
    ("nsubseteqq;", "⫅̸"),
    ("nsucc;", "⊁"),
    ("nsucceq;", "⪰̸"),
    ("nsup;", "⊅"),
    ("nsupE;", "⫆̸"),
    ("nsupe;", "⊉"),
    ("nsupset;", "⊃⃒"),
    ("nsupseteq;", "⊉"),
    ("nsupseteqq;", "⫆̸"),
    ("ntgl;", "≹"),
    ("ntilde", "ñ"),
    ("ntilde;", "ñ"),
    ("ntlg;", "≸"),
    ("ntriangleleft;", "⋪"),
    ("ntrianglelefteq;", "⋬"),
    ("ntriangleright;", "⋫"),
    ("ntrianglerighteq;", "⋭"),
    ("nu;", "ν"),
    ("num;", "#"),
    ("numero;", "№"),
    ("numsp;", " "),
    ("nvDash;", "⊭"),
    ("nvHarr;", "⤄"),
    ("nvap;", "≍⃒"),
    ("nvdash;", "⊬"),
    ("nvge;", "≥⃒"),
    ("nvgt;", ">⃒"),
    ("nvinfin;", "⧞"),
    ("nvlArr;", "⤂"),
    ("nvle;", "≤⃒"),
    ("nvlt;", "<⃒"),
    ("nvltrie;", "⊴⃒"),
    ("nvrArr;", "⤃"),
    ("nvrtrie;", "⊵⃒"),
    ("nvsim;", "∼⃒"),
    ("nwArr;", "⇖"),
    ("nwarhk;", "⤣"),
    ("nwarr;", "↖"),
    ("nwarrow;", "↖"),
    ("nwnear;", "⤧"),
    ("oS;", "Ⓢ"),
    ("oacute", "ó"),
    ("oacute;", "ó"),
    ("oast;", "⊛"),
    ("ocir;", "⊚"),
    ("ocirc", "ô"),
    ("ocirc;", "ô"),
    ("ocy;", "о"),
    ("odash;", "⊝"),
    ("odblac;", "ő"),
    ("odiv;", "⨸"),
    ("odot;", "⊙"),
    ("odsold;", "⦼"),
    ("oelig;", "œ"),
    ("ofcir;", "⦿"),
    ("ofr;", "𝔬"),
    ("ogon;", "˛"),
    ("ograve", "ò"),
    ("ograve;", "ò"),
    ("ogt;", "⧁"),
    ("ohbar;", "⦵"),
    ("ohm;", "Ω"),
    ("oint;", "∮"),
    ("olarr;", "↺"),
    ("olcir;", "⦾"),
    ("olcross;", "⦻"),
    ("oline;", "‾"),
    ("olt;", "⧀"),
    ("omacr;", "ō"),
    ("omega;", "ω"),
    ("omicron;", "ο"),
    ("omid;", "⦶"),
    ("ominus;", "⊖"),
    ("oopf;", "𝕠"),
    ("opar;", "⦷"),
    ("operp;", "⦹"),
    ("oplus;", "⊕"),
    ("or;", "∨"),
    ("orarr;", "↻"),
    ("ord;", "⩝"),
    ("order;", "ℴ"),
    ("orderof;", "ℴ"),
    ("ordf", "ª"),
    ("ordf;", "ª"),
    ("ordm", "º"),
    ("ordm;", "º"),
    ("origof;", "⊶"),
    ("oror;", "⩖"),
    ("orslope;", "⩗"),
    ("orv;", "⩛"),
    ("oscr;", "ℴ"),
    ("oslash", "ø"),
    ("oslash;", "ø"),
    ("osol;", "⊘"),
    ("otilde", "õ"),
    ("otilde;", "õ"),
    ("otimes;", "⊗"),
    ("otimesas;", "⨶"),
    ("ouml", "ö"),
    ("ouml;", "ö"),
    ("ovbar;", "⌽"),
    ("par;", "∥"),
    ("para", "¶"),
    ("para;", "¶"),
    ("parallel;", "∥"),
    ("parsim;", "⫳"),
    ("parsl;", "⫽"),
    ("part;", "∂"),
    ("pcy;", "п"),
    ("percnt;", "%"),
    ("period;", "."),
    ("permil;", "‰"),
    ("perp;", "⊥"),
    ("pertenk;", "‱"),
    ("pfr;", "𝔭"),
    ("phi;", "φ"),
    ("phiv;", "ϕ"),
    ("phmmat;", "ℳ"),
    ("phone;", "☎"),
    ("pi;", "π"),
    ("pitchfork;", "⋔"),
    ("piv;", "ϖ"),
    ("planck;", "ℏ"),
    ("planckh;", "ℎ"),
    ("plankv;", "ℏ"),
    ("plus;", "+"),
    ("plusacir;", "⨣"),
    ("plusb;", "⊞"),
    ("pluscir;", "⨢"),
    ("plusdo;", "∔"),
    ("plusdu;", "⨥"),
    ("pluse;", "⩲"),
    ("plusmn", "±"),
    ("plusmn;", "±"),
    ("plussim;", "⨦"),
    ("plustwo;", "⨧"),
    ("pm;", "±"),
    ("pointint;", "⨕"),
    ("popf;", "𝕡"),
    ("pound", "£"),
    ("pound;", "£"),
    ("pr;", "≺"),
    ("prE;", "⪳"),
    ("prap;", "⪷"),
    ("prcue;", "≼"),
    ("pre;", "⪯"),
    ("prec;", "≺"),
    ("precapprox;", "⪷"),
    ("preccurlyeq;", "≼"),
    ("preceq;", "⪯"),
    ("precnapprox;", "⪹"),
    ("precneqq;", "⪵"),
    ("precnsim;", "⋨"),
    ("precsim;", "≾"),
    ("prime;", "′"),
    ("primes;", "ℙ"),
    ("prnE;", "⪵"),
    ("prnap;", "⪹"),
    ("prnsim;", "⋨"),
    ("prod;", "∏"),
    ("profalar;", "⌮"),
    ("profline;", "⌒"),
    ("profsurf;", "⌓"),
    ("prop;", "∝"),
    ("propto;", "∝"),
    ("prsim;", "≾"),
    ("prurel;", "⊰"),
    ("pscr;", "𝓅"),
    ("psi;", "ψ"),
    ("puncsp;", " "),
    ("qfr;", "𝔮"),
    ("qint;", "⨌"),
    ("qopf;", "𝕢"),
    ("qprime;", "⁗"),
    ("qscr;", "𝓆"),
    ("quaternions;", "ℍ"),
    ("quatint;", "⨖"),
    ("quest;", "?"),
    ("questeq;", "≟"),
    ("quot", "\""),
    ("quot;", "\""),
    ("rAarr;", "⇛"),
    ("rArr;", "⇒"),
    ("rAtail;", "⤜"),
    ("rBarr;", "⤏"),
    ("rHar;", "⥤"),
    ("race;", "∽̱"),
    ("racute;", "ŕ"),
    ("radic;", "√"),
    ("raemptyv;", "⦳"),
    ("rang;", "⟩"),
    ("rangd;", "⦒"),
    ("range;", "⦥"),
    ("rangle;", "⟩"),
    ("raquo", "»"),
    ("raquo;", "»"),
    ("rarr;", "→"),
    ("rarrap;", "⥵"),
    ("rarrb;", "⇥"),
    ("rarrbfs;", "⤠"),
    ("rarrc;", "⤳"),
    ("rarrfs;", "⤞"),
    ("rarrhk;", "↪"),
    ("rarrlp;", "↬"),
    ("rarrpl;", "⥅"),
    ("rarrsim;", "⥴"),
    ("rarrtl;", "↣"),
    ("rarrw;", "↝"),
    ("ratail;", "⤚"),
    ("ratio;", "∶"),
    ("rationals;", "ℚ"),
    ("rbarr;", "⤍"),
    ("rbbrk;", "❳"),
    ("rbrace;", "}"),
    ("rbrack;", "]"),
    ("rbrke;", "⦌"),
    ("rbrksld;", "⦎"),
    ("rbrkslu;", "⦐"),
    ("rcaron;", "ř"),
    ("rcedil;", "ŗ"),
    ("rceil;", "⌉"),
    ("rcub;", "}"),
    ("rcy;", "р"),
    ("rdca;", "⤷"),
    ("rdldhar;", "⥩"),
    ("rdquo;", "”"),
    ("rdquor;", "”"),
    ("rdsh;", "↳"),
    ("real;", "ℜ"),
    ("realine;", "ℛ"),
    ("realpart;", "ℜ"),
    ("reals;", "ℝ"),
    ("rect;", "▭"),
    ("reg", "®"),
    ("reg;", "®"),
    ("rfisht;", "⥽"),
    ("rfloor;", "⌋"),
    ("rfr;", "𝔯"),
    ("rhard;", "⇁"),
    ("rharu;", "⇀"),
    ("rharul;", "⥬"),
    ("rho;", "ρ"),
    ("rhov;", "ϱ"),
    ("rightarrow;", "→"),
    ("rightarrowtail;", "↣"),
    ("rightharpoondown;", "⇁"),
    ("rightharpoonup;", "⇀"),
    ("rightleftarrows;", "⇄"),
    ("rightleftharpoons;", "⇌"),
    ("rightrightarrows;", "⇉"),
    ("rightsquigarrow;", "↝"),
    ("rightthreetimes;", "⋌"),
    ("ring;", "˚"),
    ("risingdotseq;", "≓"),
    ("rlarr;", "⇄"),
    ("rlhar;", "⇌"),
    ("rlm;", "‏"),
    ("rmoust;", "⎱"),
    ("rmoustache;", "⎱"),
    ("rnmid;", "⫮"),
    ("roang;", "⟭"),
    ("roarr;", "⇾"),
    ("robrk;", "⟧"),
    ("ropar;", "⦆"),
    ("ropf;", "𝕣"),
    ("roplus;", "⨮"),
    ("rotimes;", "⨵"),
    ("rpar;", ")"),
    ("rpargt;", "⦔"),
    ("rppolint;", "⨒"),
    ("rrarr;", "⇉"),
    ("rsaquo;", "›"),
    ("rscr;", "𝓇"),
    ("rsh;", "↱"),
    ("rsqb;", "]"),
    ("rsquo;", "’"),
    ("rsquor;", "’"),
    ("rthree;", "⋌"),
    ("rtimes;", "⋊"),
    ("rtri;", "▹"),
    ("rtrie;", "⊵"),
    ("rtrif;", "▸"),
    ("rtriltri;", "⧎"),
    ("ruluhar;", "⥨"),
    ("rx;", "℞"),
    ("sacute;", "ś"),
    ("sbquo;", "‚"),
    ("sc;", "≻"),
    ("scE;", "⪴"),
    ("scap;", "⪸"),
    ("scaron;", "š"),
    ("sccue;", "≽"),
    ("sce;", "⪰"),
    ("scedil;", "ş"),
    ("scirc;", "ŝ"),
    ("scnE;", "⪶"),
    ("scnap;", "⪺"),
    ("scnsim;", "⋩"),
    ("scpolint;", "⨓"),
    ("scsim;", "≿"),
    ("scy;", "с"),
    ("sdot;", "⋅"),
    ("sdotb;", "⊡"),
    ("sdote;", "⩦"),
    ("seArr;", "⇘"),
    ("searhk;", "⤥"),
    ("searr;", "↘"),
    ("searrow;", "↘"),
    ("sect", "§"),
    ("sect;", "§"),
    ("semi;", ";"),
    ("seswar;", "⤩"),
    ("setminus;", "∖"),
    ("setmn;", "∖"),
    ("sext;", "✶"),
    ("sfr;", "𝔰"),
    ("sfrown;", "⌢"),
    ("sharp;", "♯"),
    ("shchcy;", "щ"),
    ("shcy;", "ш"),
    ("shortmid;", "∣"),
    ("shortparallel;", "∥"),
    ("shy", "\u{AD}"),
    ("shy;", "\u{AD}"),
    ("sigma;", "σ"),
    ("sigmaf;", "ς"),
    ("sigmav;", "ς"),
    ("sim;", "∼"),
    ("simdot;", "⩪"),
    ("sime;", "≃"),
    ("simeq;", "≃"),
    ("simg;", "⪞"),
    ("simgE;", "⪠"),
    ("siml;", "⪝"),
    ("simlE;", "⪟"),
    ("simne;", "≆"),
    ("simplus;", "⨤"),
    ("simrarr;", "⥲"),
    ("slarr;", "←"),
    ("smallsetminus;", "∖"),
    ("smashp;", "⨳"),
    ("smeparsl;", "⧤"),
    ("smid;", "∣"),
    ("smile;", "⌣"),
    ("smt;", "⪪"),
    ("smte;", "⪬"),
    ("smtes;", "⪬︀"),
    ("softcy;", "ь"),
    ("sol;", "/"),
    ("solb;", "⧄"),
    ("solbar;", "⌿"),
    ("sopf;", "𝕤"),
    ("spades;", "♠"),
    ("spadesuit;", "♠"),
    ("spar;", "∥"),
    ("sqcap;", "⊓"),
    ("sqcaps;", "⊓︀"),
    ("sqcup;", "⊔"),
    ("sqcups;", "⊔︀"),
    ("sqsub;", "⊏"),
    ("sqsube;", "⊑"),
    ("sqsubset;", "⊏"),
    ("sqsubseteq;", "⊑"),
    ("sqsup;", "⊐"),
    ("sqsupe;", "⊒"),
    ("sqsupset;", "⊐"),
    ("sqsupseteq;", "⊒"),
    ("squ;", "□"),
    ("square;", "□"),
    ("squarf;", "▪"),
    ("squf;", "▪"),
    ("srarr;", "→"),
    ("sscr;", "𝓈"),
    ("ssetmn;", "∖"),
    ("ssmile;", "⌣"),
    ("sstarf;", "⋆"),
    ("star;", "☆"),
    ("starf;", "★"),
    ("straightepsilon;", "ϵ"),
    ("straightphi;", "ϕ"),
    ("strns;", "¯"),
    ("sub;", "⊂"),
    ("subE;", "⫅"),
    ("subdot;", "⪽"),
    ("sube;", "⊆"),
    ("subedot;", "⫃"),
    ("submult;", "⫁"),
    ("subnE;", "⫋"),
    ("subne;", "⊊"),
    ("subplus;", "⪿"),
    ("subrarr;", "⥹"),
    ("subset;", "⊂"),
    ("subseteq;", "⊆"),
    ("subseteqq;", "⫅"),
    ("subsetneq;", "⊊"),
    ("subsetneqq;", "⫋"),
    ("subsim;", "⫇"),
    ("subsub;", "⫕"),
    ("subsup;", "⫓"),
    ("succ;", "≻"),
    ("succapprox;", "⪸"),
    ("succcurlyeq;", "≽"),
    ("succeq;", "⪰"),
    ("succnapprox;", "⪺"),
    ("succneqq;", "⪶"),
    ("succnsim;", "⋩"),
    ("succsim;", "≿"),
    ("sum;", "∑"),
    ("sung;", "♪"),
    ("sup1", "¹"),
    ("sup1;", "¹"),
    ("sup2", "²"),
    ("sup2;", "²"),
    ("sup3", "³"),
    ("sup3;", "³"),
    ("sup;", "⊃"),
    ("supE;", "⫆"),
    ("supdot;", "⪾"),
    ("supdsub;", "⫘"),
    ("supe;", "⊇"),
    ("supedot;", "⫄"),
    ("suphsol;", "⟉"),
    ("suphsub;", "⫗"),
    ("suplarr;", "⥻"),
    ("supmult;", "⫂"),
    ("supnE;", "⫌"),
    ("supne;", "⊋"),
    ("supplus;", "⫀"),
    ("supset;", "⊃"),
    ("supseteq;", "⊇"),
    ("supseteqq;", "⫆"),
    ("supsetneq;", "⊋"),
    ("supsetneqq;", "⫌"),
    ("supsim;", "⫈"),
    ("supsub;", "⫔"),
    ("supsup;", "⫖"),
    ("swArr;", "⇙"),
    ("swarhk;", "⤦"),
    ("swarr;", "↙"),
    ("swarrow;", "↙"),
    ("swnwar;", "⤪"),
    ("szlig", "ß"),
    ("szlig;", "ß"),
    ("target;", "⌖"),
    ("tau;", "τ"),
    ("tbrk;", "⎴"),
    ("tcaron;", "ť"),
    ("tcedil;", "ţ"),
    ("tcy;", "т"),
    ("tdot;", "⃛"),
    ("telrec;", "⌕"),
    ("tfr;", "𝔱"),
    ("there4;", "∴"),
    ("therefore;", "∴"),
    ("theta;", "θ"),
    ("thetasym;", "ϑ"),
    ("thetav;", "ϑ"),
    ("thickapprox;", "≈"),
    ("thicksim;", "∼"),
    ("thinsp;", " "),
    ("thkap;", "≈"),
    ("thksim;", "∼"),
    ("thorn", "þ"),
    ("thorn;", "þ"),
    ("tilde;", "˜"),
    ("times", "×"),
    ("times;", "×"),
    ("timesb;", "⊠"),
    ("timesbar;", "⨱"),
    ("timesd;", "⨰"),
    ("tint;", "∭"),
    ("toea;", "⤨"),
    ("top;", "⊤"),
    ("topbot;", "⌶"),
    ("topcir;", "⫱"),
    ("topf;", "𝕥"),
    ("topfork;", "⫚"),
    ("tosa;", "⤩"),
    ("tprime;", "‴"),
    ("trade;", "™"),
    ("triangle;", "▵"),
    ("triangledown;", "▿"),
    ("triangleleft;", "◃"),
    ("trianglelefteq;", "⊴"),
    ("triangleq;", "≜"),
    ("triangleright;", "▹"),
    ("trianglerighteq;", "⊵"),
    ("tridot;", "◬"),
    ("trie;", "≜"),
    ("triminus;", "⨺"),
    ("triplus;", "⨹"),
    ("trisb;", "⧍"),
    ("tritime;", "⨻"),
    ("trpezium;", "⏢"),
    ("tscr;", "𝓉"),
    ("tscy;", "ц"),
    ("tshcy;", "ћ"),
    ("tstrok;", "ŧ"),
    ("twixt;", "≬"),
    ("twoheadleftarrow;", "↞"),
    ("twoheadrightarrow;", "↠"),
    ("uArr;", "⇑"),
    ("uHar;", "⥣"),
    ("uacute", "ú"),
    ("uacute;", "ú"),
    ("uarr;", "↑"),
    ("ubrcy;", "ў"),
    ("ubreve;", "ŭ"),
    ("ucirc", "û"),
    ("ucirc;", "û"),
    ("ucy;", "у"),
    ("udarr;", "⇅"),
    ("udblac;", "ű"),
    ("udhar;", "⥮"),
    ("ufisht;", "⥾"),
    ("ufr;", "𝔲"),
    ("ugrave", "ù"),
    ("ugrave;", "ù"),
    ("uharl;", "↿"),
    ("uharr;", "↾"),
    ("uhblk;", "▀"),
    ("ulcorn;", "⌜"),
    ("ulcorner;", "⌜"),
    ("ulcrop;", "⌏"),
    ("ultri;", "◸"),
    ("umacr;", "ū"),
    ("uml", "¨"),
    ("uml;", "¨"),
    ("uogon;", "ų"),
    ("uopf;", "𝕦"),
    ("uparrow;", "↑"),
    ("updownarrow;", "↕"),
    ("upharpoonleft;", "↿"),
    ("upharpoonright;", "↾"),
    ("uplus;", "⊎"),
    ("upsi;", "υ"),
    ("upsih;", "ϒ"),
    ("upsilon;", "υ"),
    ("upuparrows;", "⇈"),
    ("urcorn;", "⌝"),
    ("urcorner;", "⌝"),
    ("urcrop;", "⌎"),
    ("uring;", "ů"),
    ("urtri;", "◹"),
    ("uscr;", "𝓊"),
    ("utdot;", "⋰"),
    ("utilde;", "ũ"),
    ("utri;", "▵"),
    ("utrif;", "▴"),
    ("uuarr;", "⇈"),
    ("uuml", "ü"),
    ("uuml;", "ü"),
    ("uwangle;", "⦧"),
    ("vArr;", "⇕"),
    ("vBar;", "⫨"),
    ("vBarv;", "⫩"),
    ("vDash;", "⊨"),
    ("vangrt;", "⦜"),
    ("varepsilon;", "ϵ"),
    ("varkappa;", "ϰ"),
    ("varnothing;", "∅"),
    ("varphi;", "ϕ"),
    ("varpi;", "ϖ"),
    ("varpropto;", "∝"),
    ("varr;", "↕"),
    ("varrho;", "ϱ"),
    ("varsigma;", "ς"),
    ("varsubsetneq;", "⊊︀"),
    ("varsubsetneqq;", "⫋︀"),
    ("varsupsetneq;", "⊋︀"),
    ("varsupsetneqq;", "⫌︀"),
    ("vartheta;", "ϑ"),
    ("vartriangleleft;", "⊲"),
    ("vartriangleright;", "⊳"),
    ("vcy;", "в"),
    ("vdash;", "⊢"),
    ("vee;", "∨"),
    ("veebar;", "⊻"),
    ("veeeq;", "≚"),
    ("vellip;", "⋮"),
    ("verbar;", "|"),
    ("vert;", "|"),
    ("vfr;", "𝔳"),
    ("vltri;", "⊲"),
    ("vnsub;", "⊂⃒"),
    ("vnsup;", "⊃⃒"),
    ("vopf;", "𝕧"),
    ("vprop;", "∝"),
    ("vrtri;", "⊳"),
    ("vscr;", "𝓋"),
    ("vsubnE;", "⫋︀"),
    ("vsubne;", "⊊︀"),
    ("vsupnE;", "⫌︀"),
    ("vsupne;", "⊋︀"),
    ("vzigzag;", "⦚"),
    ("wcirc;", "ŵ"),
    ("wedbar;", "⩟"),
    ("wedge;", "∧"),
    ("wedgeq;", "≙"),
    ("weierp;", "℘"),
    ("wfr;", "𝔴"),
    ("wopf;", "𝕨"),
    ("wp;", "℘"),
    ("wr;", "≀"),
    ("wreath;", "≀"),
    ("wscr;", "𝓌"),
    ("xcap;", "⋂"),
    ("xcirc;", "◯"),
    ("xcup;", "⋃"),
    ("xdtri;", "▽"),
    ("xfr;", "𝔵"),
    ("xhArr;", "⟺"),
    ("xharr;", "⟷"),
    ("xi;", "ξ"),
    ("xlArr;", "⟸"),
    ("xlarr;", "⟵"),
    ("xmap;", "⟼"),
    ("xnis;", "⋻"),
    ("xodot;", "⨀"),
    ("xopf;", "𝕩"),
    ("xoplus;", "⨁"),
    ("xotime;", "⨂"),
    ("xrArr;", "⟹"),
    ("xrarr;", "⟶"),
    ("xscr;", "𝓍"),
    ("xsqcup;", "⨆"),
    ("xuplus;", "⨄"),
    ("xutri;", "△"),
    ("xvee;", "⋁"),
    ("xwedge;", "⋀"),
    ("yacute", "ý"),
    ("yacute;", "ý"),
    ("yacy;", "я"),
    ("ycirc;", "ŷ"),
    ("ycy;", "ы"),
    ("yen", "¥"),
    ("yen;", "¥"),
    ("yfr;", "𝔶"),
    ("yicy;", "ї"),
    ("yopf;", "𝕪"),
    ("yscr;", "𝓎"),
    ("yucy;", "ю"),
    ("yuml", "ÿ"),
    ("yuml;", "ÿ"),
    ("zacute;", "ź"),
    ("zcaron;", "ž"),
    ("zcy;", "з"),
    ("zdot;", "ż"),
    ("zeetrf;", "ℨ"),
    ("zeta;", "ζ"),
    ("zfr;", "𝔷"),
    ("zhcy;", "ж"),
    ("zigrarr;", "⇝"),
    ("zopf;", "𝕫"),
    ("zscr;", "𝓏"),
    ("zwj;", "‍"),
    ("zwnj;", "‌"),
];
fn wartosc_encje_nazwanej(nazwa: &str) -> Option<&'static str> {
    HTML5_ENCJE
        .binary_search_by(|(k, _)| (*k).cmp(nazwa))
        .ok()
        .map(|i| HTML5_ENCJE[i].1)
}

fn wartosc_charref(num: u64) -> Option<char> {
    match num {
        0x00 => return Some('\u{FFFD}'),
        0x0D => return Some('\r'),
        0x80..=0x9F => {
            return Some(cp1252(num as u8).unwrap_or_else(|| char::from_u32(num as u32).unwrap_or('\u{FFFD}')));
        }
        _ => {}
    }
    if (0xD800..=0xDFFF).contains(&num) || num > 0x10FFFF {
        return Some('\u{FFFD}');
    }
    let n = num as u32;
    let nieprawidlowy = (0x01..=0x08).contains(&n)
        || n == 0x0B
        || (0x0E..=0x1F).contains(&n)
        || (0x7F..=0x9F).contains(&n)
        || (0xFDD0..=0xFDEF).contains(&n)
        || (n & 0xFFFE) == 0xFFFE;
    if nieprawidlowy {
        return None;
    }
    char::from_u32(n)
}

fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let znaki: Vec<char> = s.chars().collect();
    let mut wynik = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < znaki.len() {
        if znaki[i] != '&' {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        if i + 1 < znaki.len() && znaki[i + 1] == '#' {
            let mut j = i + 2;
            let szesnastkowo = j < znaki.len() && matches!(znaki[j], 'x' | 'X');
            if szesnastkowo {
                j += 1;
            }
            let poczatek = j;
            let mut wartosc: u64 = 0;
            let mut za_duza = false;
            while j < znaki.len() {
                let cyfra = if szesnastkowo {
                    znaki[j].to_digit(16)
                } else {
                    znaki[j].to_digit(10).filter(|d| *d < 10)
                };
                let Some(cyfra) = cyfra else { break };
                if !za_duza {
                    wartosc = wartosc
                        .saturating_mul(if szesnastkowo { 16 } else { 10 })
                        .saturating_add(u64::from(cyfra));
                    if wartosc > 0x10FFFF {
                        za_duza = true;
                    }
                }
                j += 1;
            }
            if j > poczatek {
                if j < znaki.len() && znaki[j] == ';' {
                    j += 1;
                }
                let znak = if za_duza {
                    Some('\u{FFFD}')
                } else {
                    wartosc_charref(wartosc)
                };
                if let Some(znak) = znak {
                    wynik.push(znak);
                }
                i = j;
                continue;
            }
            wynik.push('&');
            i += 1;
            continue;
        }
        let poczatek = i + 1;
        let mut j = poczatek;
        let mut ile = 0usize;
        while j < znaki.len() && ile < 32 && !matches!(znaki[j], '\t' | '\n' | '\u{000c}' | ' ' | '<' | '&' | '#' | ';')
        {
            j += 1;
            ile += 1;
        }
        if j > poczatek {
            if j < znaki.len() && znaki[j] == ';' {
                j += 1;
            }
            let kandydat: String = znaki[poczatek..j].iter().collect();
            if let Some(w) = wartosc_encje_nazwanej(&kandydat) {
                wynik.push_str(w);
                i = j;
                continue;
            }
            let k_znaki: Vec<char> = kandydat.chars().collect();
            let mut dopasowane = None;
            for x in (2..k_znaki.len()).rev() {
                let prefiks: String = k_znaki[..x].iter().collect();
                if let Some(w) = wartosc_encje_nazwanej(&prefiks) {
                    dopasowane = Some((w, x));
                    break;
                }
            }
            if let Some((w, x)) = dopasowane {
                wynik.push_str(w);
                for c in &k_znaki[x..] {
                    wynik.push(*c);
                }
                i = j;
                continue;
            }
        }
        wynik.push('&');
        i += 1;
    }
    wynik
}

/// Strona bez znacznikow HTML, z encjami i ucieczkami `\uXXXX` z JSON-a na znaki.
pub(crate) fn tekst_strony(surowy: &str) -> String {
    let z_unicodami = podmien_u_escape(surowy);
    let bez_tagow = TAG_RE.replace_all(&z_unicodami, " ");
    html_unescape(&bez_tagow)
}

pub(crate) fn ogolne(zrodlo: &str) -> bool {
    let k = plasko(zrodlo);
    ZRODLA_OGOLNE.contains(&k.as_str()) || k.starts_with("inne ")
}

pub(crate) fn zakres_repr(tekst: &str, repr: &str) -> Result<(i64, Option<i64>), Blad> {
    let caps = ZAKRES_RE
        .captures(tekst)
        .ok_or_else(|| blad_listy(format!("--ile: {repr} to nie liczba ani zakres (np. 30-40)")))?;
    let od = caps
        .get(1)
        .and_then(|m| parsuj::<i64>(m.as_str()))
        .ok_or_else(|| blad_listy(format!("--ile: {repr} to nie liczba ani zakres (np. 30-40)")))?;
    let do_ = match caps.get(2) {
        Some(m) if !m.as_str().is_empty() => Some(
            parsuj::<i64>(m.as_str())
                .ok_or_else(|| blad_listy(format!("--ile: {repr} to nie liczba ani zakres (np. 30-40)")))?,
        ),
        _ => None,
    };
    if od < 1 || do_.is_some_and(|d| d < od) {
        return Err(blad_listy(format!("--ile: zły zakres {repr}")));
    }
    Ok((od, do_))
}

pub fn zakres(tekst: &str) -> Result<(i64, Option<i64>), Blad> {
    zakres_repr(tekst, &system::repr_napisu(tekst))
}

pub(crate) fn lista_z_przecinkow(tekst: &str) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for x in tekst.split([',', ';', '\n']) {
        let x = spacje(x);
        if x.is_empty() {
            continue;
        }
        let k = plasko(&x);
        if widziane.insert(k) {
            wynik.push(x);
        }
    }
    wynik
}

fn jako_obiekt(v: &Value) -> Result<&Map<String, Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn jako_obiekt_mut(v: &mut Value) -> Result<&mut Map<String, Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pobierz<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pobierz_opcjonalnie<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn jako_tablica(v: &Value) -> Result<&Vec<Value>, Blad> {
    match v {
        Value::Array(a) => Ok(a),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn liczba_i64(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem int"))
            } else if let Some(f) = n.as_f64()
                && f.fract() == 0.0
            {
                Ok(f as i64)
            } else {
                Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej"))
            }
        }
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as an integer", typ_pythona(inne)),
        )),
    }
}

fn liczba_f64(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as a real number", typ_pythona(inne)),
        )),
    }
}

fn tekst_pola(v: &Value, klucz: &str) -> Result<String, Blad> {
    Ok(tekst_zwykly(pobierz(v, klucz)?))
}

fn grupy_ref<'a>(pozycje: &'a [Value]) -> Result<Vec<(String, Vec<&'a Value>)>, Blad> {
    let mut wynik: Vec<(String, Vec<&'a Value>)> = Vec::new();
    for p in pozycje {
        let sklep = tekst_pola(p, "sklep")?;
        let g = grupa(&sklep);
        if let Some((_, lista)) = wynik.iter_mut().find(|(n, _)| *n == g) {
            lista.push(p);
        } else {
            wynik.push((g, vec![p]));
        }
    }
    Ok(wynik)
}

pub(crate) fn po_grupach(pozycje: &[Value]) -> Result<Vec<(String, Vec<Value>)>, Blad> {
    let grupy = grupy_ref(pozycje)?;
    Ok(grupy
        .into_iter()
        .map(|(g, v)| (g, v.into_iter().cloned().collect()))
        .collect())
}

fn opis_grupy_ref(g: &str, pozycje: &[&Value]) -> Result<String, Blad> {
    let mut sklepy: Vec<String> = Vec::new();
    for p in pozycje {
        let s = tekst_pola(p, "sklep")?;
        if !sklepy.contains(&s) {
            sklepy.push(s);
        }
    }
    let nazwa = if GRUPY.iter().any(|(n, _)| *n == g) {
        format!("{g} ({})", sklepy.join(", "))
    } else {
        sklepy.first().cloned().unwrap_or_default()
    };
    Ok(format!("{nazwa} {}", pozycje.len()))
}

pub(crate) fn opis_grupy(g: &str, pozycje: &[Value]) -> Result<String, Blad> {
    let refs: Vec<&Value> = pozycje.iter().collect();
    opis_grupy_ref(g, &refs)
}

fn blad_json(komunikat: &str, tekst: &str, pozycja: usize) -> Blad {
    Blad::Json {
        komunikat: komunikat.to_owned(),
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn pomij_biale(znaki: &[char], mut pos: usize) -> usize {
    while pos < znaki.len() && matches!(znaki[pos], ' ' | '\t' | '\n' | '\r') {
        pos += 1;
    }
    pos
}

fn zaczyna_sie(znaki: &[char], pos: usize, slowo: &str) -> bool {
    let Some(reszta) = znaki.get(pos..) else {
        return false;
    };
    slowo.chars().enumerate().all(|(i, c)| reszta.get(i) == Some(&c))
}

fn parsuj_napis_json(znaki: &[char], start: usize, tekst: &str) -> Result<(String, usize), Blad> {
    let mut pos = start + 1;
    let mut wynik = String::new();
    loop {
        if pos >= znaki.len() {
            return Err(blad_json("Unterminated string starting at", tekst, start));
        }
        let c = znaki[pos];
        if c == '"' {
            return Ok((wynik, pos + 1));
        }
        if c == '\\' {
            let ucieczka = pos;
            pos += 1;
            if pos >= znaki.len() {
                return Err(blad_json("Unterminated string starting at", tekst, start));
            }
            match znaki[pos] {
                '"' => {
                    wynik.push('"');
                    pos += 1;
                }
                '\\' => {
                    wynik.push('\\');
                    pos += 1;
                }
                '/' => {
                    wynik.push('/');
                    pos += 1;
                }
                'b' => {
                    wynik.push('\u{0008}');
                    pos += 1;
                }
                'f' => {
                    wynik.push('\u{000c}');
                    pos += 1;
                }
                'n' => {
                    wynik.push('\n');
                    pos += 1;
                }
                'r' => {
                    wynik.push('\r');
                    pos += 1;
                }
                't' => {
                    wynik.push('\t');
                    pos += 1;
                }
                'u' => {
                    let u_pos = pos;
                    let mut kod = 0u32;
                    for k in 1..=4 {
                        let Some(c) = znaki.get(u_pos + k) else {
                            return Err(blad_json("Invalid \\uXXXX escape", tekst, u_pos));
                        };
                        let Some(cyfra) = c.to_digit(16) else {
                            return Err(blad_json("Invalid \\uXXXX escape", tekst, u_pos));
                        };
                        kod = kod * 16 + cyfra;
                    }
                    pos = u_pos + 5;
                    if (0xD800..=0xDBFF).contains(&kod)
                        && pos + 1 < znaki.len()
                        && znaki[pos] == '\\'
                        && znaki[pos + 1] == 'u'
                    {
                        let u2_pos = pos + 1;
                        let mut kod2 = 0u32;
                        let mut ok = true;
                        for k in 1..=4 {
                            let Some(c) = znaki.get(u2_pos + k) else {
                                ok = false;
                                break;
                            };
                            let Some(cyfra) = c.to_digit(16) else {
                                ok = false;
                                break;
                            };
                            kod2 = kod2 * 16 + cyfra;
                        }
                        if !ok {
                            return Err(blad_json("Invalid \\uXXXX escape", tekst, u2_pos));
                        }
                        if (0xDC00..=0xDFFF).contains(&kod2) {
                            let znak = 0x10000 + (((kod - 0xD800) << 10) | (kod2 - 0xDC00));
                            wynik.push(char::from_u32(znak).unwrap_or('\u{FFFD}'));
                            pos = u2_pos + 5;
                            continue;
                        }
                    }
                    wynik.push(char::from_u32(kod).unwrap_or('\u{FFFD}'));
                }
                _ => return Err(blad_json("Invalid \\escape", tekst, ucieczka)),
            }
            continue;
        }
        if (c as u32) < 0x20 {
            return Err(blad_json("Invalid control character at", tekst, pos));
        }
        wynik.push(c);
        pos += 1;
    }
}

fn parsuj_liczbe_json(znaki: &[char], start: usize, tekst: &str) -> Result<(Value, usize), Blad> {
    let mut pos = start;
    if pos < znaki.len() && znaki[pos] == '-' {
        pos += 1;
    }
    if pos >= znaki.len() || !znaki[pos].is_ascii_digit() {
        return Err(blad_json("Expecting value", tekst, start));
    }
    if znaki[pos] == '0' {
        pos += 1;
    } else {
        while pos < znaki.len() && znaki[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    let mut ulamek = false;
    if pos + 1 < znaki.len() && znaki[pos] == '.' && znaki[pos + 1].is_ascii_digit() {
        ulamek = true;
        pos += 2;
        while pos < znaki.len() && znaki[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    if pos < znaki.len() && matches!(znaki[pos], 'e' | 'E') {
        let mut koniec = pos + 1;
        if koniec < znaki.len() && matches!(znaki[koniec], '+' | '-') {
            koniec += 1;
        }
        if koniec < znaki.len() && znaki[koniec].is_ascii_digit() {
            ulamek = true;
            koniec += 1;
            while koniec < znaki.len() && znaki[koniec].is_ascii_digit() {
                koniec += 1;
            }
            pos = koniec;
        }
    }
    let napis: String = znaki[start..pos].iter().collect();
    if ulamek {
        let x: f64 = napis.parse().map_err(|_| blad_json("Expecting value", tekst, start))?;
        let liczba = Number::from_f64(x).ok_or_else(|| blad_json("Expecting value", tekst, start))?;
        Ok((Value::Number(liczba), pos))
    } else if let Ok(i) = napis.parse::<i64>() {
        Ok((Value::Number(Number::from(i)), pos))
    } else if let Ok(u) = napis.parse::<u64>() {
        Ok((Value::Number(Number::from(u)), pos))
    } else {
        let x: f64 = napis.parse().map_err(|_| blad_json("Expecting value", tekst, start))?;
        let liczba = Number::from_f64(x).ok_or_else(|| blad_json("Expecting value", tekst, start))?;
        Ok((Value::Number(liczba), pos))
    }
}

fn parsuj_wartosc_json(znaki: &[char], pos: usize, tekst: &str) -> Result<(Value, usize), Blad> {
    if pos >= znaki.len() {
        return Err(blad_json("Expecting value", tekst, pos));
    }
    match znaki[pos] {
        '{' => parsuj_obiekt_json(znaki, pos, tekst),
        '[' => parsuj_tablice_json(znaki, pos, tekst),
        '"' => {
            let (s, koniec) = parsuj_napis_json(znaki, pos, tekst)?;
            Ok((Value::String(s), koniec))
        }
        't' if zaczyna_sie(znaki, pos, "true") => Ok((Value::Bool(true), pos + 4)),
        'f' if zaczyna_sie(znaki, pos, "false") => Ok((Value::Bool(false), pos + 5)),
        'n' if zaczyna_sie(znaki, pos, "null") => Ok((Value::Null, pos + 4)),
        '-' | '0'..='9' => parsuj_liczbe_json(znaki, pos, tekst),
        _ => Err(blad_json("Expecting value", tekst, pos)),
    }
}

fn parsuj_obiekt_json(znaki: &[char], start: usize, tekst: &str) -> Result<(Value, usize), Blad> {
    let mut pos = pomij_biale(znaki, start + 1);
    let mut mapa = Map::new();
    if pos < znaki.len() && znaki[pos] == '}' {
        return Ok((Value::Object(mapa), pos + 1));
    }
    if pos >= znaki.len() || znaki[pos] != '"' {
        return Err(blad_json(
            "Expecting property name enclosed in double quotes",
            tekst,
            pos,
        ));
    }
    loop {
        let (klucz, dalej) = parsuj_napis_json(znaki, pos, tekst)?;
        pos = pomij_biale(znaki, dalej);
        if pos >= znaki.len() || znaki[pos] != ':' {
            return Err(blad_json("Expecting ':' delimiter", tekst, pos));
        }
        pos = pomij_biale(znaki, pos + 1);
        let (wartosc, dalej) = parsuj_wartosc_json(znaki, pos, tekst)?;
        pos = dalej;
        mapa.insert(klucz, wartosc);
        pos = pomij_biale(znaki, pos);
        if pos >= znaki.len() {
            return Err(blad_json("Expecting ',' delimiter", tekst, pos));
        }
        match znaki[pos] {
            '}' => return Ok((Value::Object(mapa), pos + 1)),
            ',' => {
                pos = pomij_biale(znaki, pos + 1);
                if pos >= znaki.len() || znaki[pos] != '"' {
                    return Err(blad_json(
                        "Expecting property name enclosed in double quotes",
                        tekst,
                        pos,
                    ));
                }
            }
            _ => return Err(blad_json("Expecting ',' delimiter", tekst, pos)),
        }
    }
}

fn parsuj_tablice_json(znaki: &[char], start: usize, tekst: &str) -> Result<(Value, usize), Blad> {
    let mut pos = pomij_biale(znaki, start + 1);
    let mut lista = Vec::new();
    if pos < znaki.len() && znaki[pos] == ']' {
        return Ok((Value::Array(lista), pos + 1));
    }
    loop {
        let (wartosc, dalej) = parsuj_wartosc_json(znaki, pos, tekst)?;
        lista.push(wartosc);
        pos = pomij_biale(znaki, dalej);
        if pos >= znaki.len() {
            return Err(blad_json("Expecting ',' delimiter", tekst, pos));
        }
        match znaki[pos] {
            ']' => return Ok((Value::Array(lista), pos + 1)),
            ',' => pos = pomij_biale(znaki, pos + 1),
            _ => return Err(blad_json("Expecting ',' delimiter", tekst, pos)),
        }
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(blad_json("Unexpected UTF-8 BOM (decode using utf-8-sig)", tekst, 0));
    }
    let znaki: Vec<char> = tekst.chars().collect();
    let start = pomij_biale(&znaki, 0);
    let (wartosc, koniec) = parsuj_wartosc_json(&znaki, start, tekst)?;
    let koniec = pomij_biale(&znaki, koniec);
    if koniec != znaki.len() {
        return Err(blad_json("Extra data", tekst, koniec));
    }
    Ok(wartosc)
}

pub(crate) fn wczytaj(plik: &Path) -> Result<Value, Blad> {
    let p = system::pathlib(plik.as_os_str());
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => {
            return Err(blad_listy(format!(
                "brak planu {}: najpierw `jarvo skrypt lista start`",
                tekst_sciezki(&p)
            )));
        }
        Err(e @ Blad::Utf8 { .. }) => {
            return Err(blad_listy(format!(
                "plan {} nie jest poprawnym JSON: {e}",
                tekst_sciezki(&p)
            )));
        }
        Err(e) => return Err(e),
    };
    match parsuj_json(&tekst) {
        Ok(v) => Ok(v),
        Err(e) => Err(blad_listy(format!(
            "plan {} nie jest poprawnym JSON: {e}",
            tekst_sciezki(&p)
        ))),
    }
}

pub(crate) fn zapisz(plik: &Path, plan: &Value) -> Result<(), Blad> {
    let p = system::pathlib(plik.as_os_str());
    let tekst = format!("{}\n", dumps(plan, false, false, Some(2)));
    przenosne::zapisz_platformowo(&p, &tekst)
}

pub(crate) fn podpis(plan: &Value) -> Result<String, Blad> {
    let mapa = jako_obiekt(plan)?;
    let mut tresc = Map::new();
    for k in [
        "ile",
        "kategorie",
        "zrodla",
        "min_zrodel",
        "material",
        "pozycje",
        "pominiete",
    ] {
        tresc.insert(k.to_owned(), mapa.get(k).cloned().unwrap_or(Value::Null));
    }
    let tekst = dumps(&Value::Object(tresc), false, true, None);
    Ok(sha256_hex(tekst.as_bytes())[..16].to_owned())
}

pub(crate) fn kategoria_planu(plan: &Value, kategoria: &str) -> Result<String, Blad> {
    let k = plasko(kategoria);
    if k.is_empty() {
        return Err(blad_listy("--kategoria jest pusta"));
    }
    let kategorie = jako_tablica(pobierz(plan, "kategorie")?)?;
    let k_len = k.chars().count();
    let mut pasuje: Vec<String> = Vec::new();
    for nazwa_v in kategorie {
        let nazwa = tekst_zwykly(nazwa_v);
        let n = plasko(&nazwa);
        let n_len = n.chars().count();
        let wspolny = std::cmp::max(4, std::cmp::min(n_len, k_len).saturating_sub(2));
        let prefiks = |s: &str| s.chars().take(wspolny).collect::<String>();
        if n == k || (n_len >= wspolny && k_len >= wspolny && prefiks(&n) == prefiks(&k)) {
            pasuje.push(nazwa);
        }
    }
    if pasuje.len() != 1 {
        let lista = kategorie.iter().map(tekst_zwykly).collect::<Vec<_>>().join(", ");
        return Err(blad_listy(format!(
            "kategoria {} nie pasuje do planu; kategorie z zamówienia: {lista}",
            system::repr_napisu(kategoria)
        )));
    }
    Ok(pasuje.into_iter().next().unwrap_or_default())
}

fn format_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    if !x.is_finite() {
        return if x.is_nan() {
            "nan".to_owned()
        } else if x > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        };
    }
    let neg = x < 0.0;
    let wart = x.abs();
    let prec = 6usize;
    let nauka = format!("{:.*e}", prec - 1, wart);
    let (mantysa, wykladnik) = nauka.split_once('e').unwrap_or((nauka.as_str(), "0"));
    let exp: i32 = wykladnik.parse().unwrap_or(0);
    let mut wynik = if exp < -4 || exp >= prec as i32 {
        let m = trim_zeros(mantysa);
        format!("{m}e{exp:+03}")
    } else {
        let miejsca = (prec as i32 - 1 - exp).max(0) as usize;
        let s = format!("{:.*}", miejsca, wart);
        trim_zeros(&s).to_owned()
    };
    if neg && wynik != "0" {
        wynik.insert(0, '-');
    }
    wynik
}

fn trim_zeros(s: &str) -> &str {
    if !s.contains('.') {
        return s;
    }
    s.trim_end_matches('0').trim_end_matches('.')
}

fn opis_materialu_z(min: f64, dopelniacz: &str) -> String {
    format!("co najmniej {}% {dopelniacz}", format_g(min))
}

pub(crate) fn opis_materialu(m: &Value) -> Result<String, Blad> {
    let w = tekst_pola(m, "wlokno")?;
    let min = liczba_f64(pobierz(m, "min")?)?;
    let dop = wlokna_dopelniacz(&w)?;
    Ok(opis_materialu_z(min, dop))
}

fn teraz_iso() -> String {
    let sekundy = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dni = sekundy.div_euclid(86400);
    let reszta = sekundy.rem_euclid(86400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let godzina = reszta / 3600;
    let minuta = (reszta % 3600) / 60;
    let sekunda = reszta % 60;
    format!("{rok:04}-{miesiac:02}-{dzien:02}T{godzina:02}:{minuta:02}:{sekunda:02}+00:00")
}

fn cywil_z_dni(dni: i64) -> (i64, u32, u32) {
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = if m <= 2 { y + 1 } else { y };
    (rok, m as u32, d as u32)
}

/// Argumenty polecenia `start`.
#[derive(Debug, Clone)]
pub(crate) struct ArgumentyStart {
    pub plik: PathBuf,
    pub zlecenie: String,
    pub ile: String,
    pub kategorie: String,
    pub zrodla: String,
    pub min_zrodel: Option<i64>,
    pub material: Option<String>,
    pub min_procent: Option<f64>,
    pub od_nowa: bool,
}

/// Argumenty polecenia `dodaj`.
#[derive(Debug, Clone)]
pub(crate) struct ArgumentyDodaj {
    pub plik: PathBuf,
    pub z_pliku: Option<PathBuf>,
    pub pola: [Option<String>; 7],
    pub kolor: Option<String>,
    pub widziane: bool,
}

/// Argumenty polecenia `pomin`.
#[derive(Debug, Clone)]
pub(crate) struct ArgumentyPomin {
    pub plik: PathBuf,
    pub zrodlo: String,
    pub powod: String,
}

pub(crate) fn start(a: &ArgumentyStart) -> Result<String, Blad> {
    let plik = system::pathlib(a.plik.as_os_str());
    if plik.exists() && !a.od_nowa {
        let stary = wczytaj(&plik)?;
        let stare_pozycje = pobierz_opcjonalnie(&stary, "pozycje")?;
        if let Some(pozycje) = stare_pozycje
            && prawdziwa(pozycje)
        {
            let n = match pozycje {
                Value::Array(v) => v.len(),
                Value::Object(m) => m.len(),
                Value::String(s) => s.chars().count(),
                _ => 0,
            };
            return Err(blad_listy(format!(
                "plan {} ma już {n} pozycji; nowa lista: `start --od-nowa`",
                tekst_sciezki(&plik)
            )));
        }
    }
    let kategorie = lista_z_przecinkow(&a.kategorie);
    let zrodla = lista_z_przecinkow(&a.zrodla);
    if system::py_strip(&a.zlecenie).is_empty() {
        return Err(blad_listy("--zlecenie: wpisz słowa właściciela (zamówienie)"));
    }
    if kategorie.is_empty() {
        return Err(blad_listy("--kategorie: wypisz każdą kategorię z zamówienia"));
    }
    if zrodla.is_empty() {
        return Err(blad_listy(
            "--zrodla: wypisz każde źródło z zamówienia (sklepy z nazwy, a gdy właściciel chce więcej: inne)",
        ));
    }
    let nazwane: Vec<String> = zrodla.iter().filter(|z| !ogolne(z.as_str())).cloned().collect();
    let podloga = std::cmp::max(
        if nazwane.len() < zrodla.len() { PODLOGA_INNE } else { 3 },
        nazwane.len() as i64,
    );
    let min_zrodel = a.min_zrodel.unwrap_or(podloga);
    if min_zrodel < nazwane.len() as i64 {
        return Err(blad_listy(format!(
            "--min-zrodel {min_zrodel} mniej niż źródeł nazwanych w zamówieniu ({})",
            nazwane.len()
        )));
    }
    if nazwane.len() < zrodla.len() && min_zrodel < PODLOGA_INNE {
        return Err(blad_listy(format!(
            "--min-zrodel {min_zrodel}: „inne” w zamówieniu znaczy co najmniej {PODLOGA_INNE} różnych sklepów \
             albo grup (sklepy jednej grupy, np. LPP, to jeden sklep)"
        )));
    }
    let mut material: Option<(String, f64)> = None;
    if let Some(mat) = &a.material
        && !mat.is_empty()
    {
        let w = wlokno(&plasko(mat));
        if w.is_empty() {
            let znane = WLOKNA.iter().map(|(k, _, _)| *k).collect::<Vec<_>>().join(", ");
            return Err(blad_listy(format!(
                "--material {}: znane włókna: {znane}",
                system::repr_napisu(mat)
            )));
        }
        let min = a.min_procent.unwrap_or(MIN_PROCENT as f64);
        material = Some((w.to_owned(), min));
    } else if MATERIAL_RE.is_match(&plasko(&a.zlecenie)) {
        let min = a.min_procent.unwrap_or(MIN_PROCENT as f64);
        material = Some(("bawelna".to_owned(), min));
    }
    if let Some((_, min)) = &material
        && !(0.0 < *min && *min <= 100.0)
    {
        return Err(blad_listy("--min-procent: liczba od 1 do 100"));
    }
    let (od, do_) = zakres(&a.ile)?;
    let mut plan = Map::new();
    plan.insert(
        "zlecenie".to_owned(),
        Value::String(system::py_strip(&a.zlecenie).to_owned()),
    );
    plan.insert(
        "ile".to_owned(),
        Value::Array(vec![
            Value::Number(Number::from(od)),
            match do_ {
                Some(d) => Value::Number(Number::from(d)),
                None => Value::Null,
            },
        ]),
    );
    plan.insert(
        "kategorie".to_owned(),
        Value::Array(kategorie.iter().cloned().map(Value::String).collect()),
    );
    plan.insert(
        "zrodla".to_owned(),
        Value::Array(zrodla.iter().cloned().map(Value::String).collect()),
    );
    plan.insert("min_zrodel".to_owned(), Value::Number(Number::from(min_zrodel)));
    plan.insert(
        "material".to_owned(),
        match &material {
            Some((w, min)) => {
                let mut m = Map::new();
                m.insert("wlokno".to_owned(), Value::String(w.clone()));
                m.insert(
                    "min".to_owned(),
                    Number::from_f64(*min).map_or(Value::Null, Value::Number),
                );
                Value::Object(m)
            }
            None => Value::Null,
        },
    );
    plan.insert("pozycje".to_owned(), Value::Array(Vec::new()));
    plan.insert("pominiete".to_owned(), Value::Object(Map::new()));
    plan.insert("sprawdzone".to_owned(), Value::Null);
    plan.insert("utworzono".to_owned(), Value::String(teraz_iso()));
    zapisz(&plik, &Value::Object(plan))?;
    let ile = match do_ {
        Some(d) => format!("{od}-{d}"),
        None => format!("co najmniej {od}"),
    };
    let mut linie = vec![
        format!("Plan zapisany: {}", tekst_sciezki(&plik)),
        format!("Pozycji: {ile} różnych modeli"),
        format!("Kategorie: {}", kategorie.join(", ")),
        format!(
            "Źródła: {} (różnych sklepów co najmniej {min_zrodel}; jedna grupa, np. LPP, to jeden sklep i najwyżej {:.0}% pozycji)",
            zrodla.join(", "),
            UDZIAL_GRUPY * 100.0
        ),
    ];
    if let Some((w, min)) = &material {
        let dop = wlokna_dopelniacz(w)?;
        linie.push(format!(
            "Materiał: {}; skład z procentami czytasz z karty produktu",
            opis_materialu_z(*min, dop)
        ));
    }
    linie.push(
        "Dalej: najpierw lista sklepów z różnych grup, potem każdy sklep w przeglądarce (filtry: rozmiar, materiał, kategoria) i każdy model `jarvo skrypt lista dodaj`."
            .to_owned(),
    );
    Ok(linie.join("\n"))
}

fn podziel_url(url: &str) -> (String, String, String) {
    let mut oczyszczony = String::with_capacity(url.len());
    for c in url.chars() {
        if !matches!(c, '\t' | '\r' | '\n') {
            oczyszczony.push(c);
        }
    }
    let url = oczyszczony.trim_matches(|c: char| c <= ' ' || c == '\u{7f}');
    let mut scheme = String::new();
    let mut reszta = url;
    if let Some(colon) = url.find(':') {
        let kand = &url[..colon];
        let mut znaki = kand.chars();
        if let Some(pierwszy) = znaki.next()
            && pierwszy.is_ascii_alphabetic()
            && znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            scheme = kand.to_ascii_lowercase();
            reszta = &url[colon + 1..];
        }
    }
    let (netloc, reszta2) = if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        (po[..koniec].to_owned(), &po[koniec..])
    } else {
        (String::new(), reszta)
    };
    let koniec = reszta2.find(['?', '#']).unwrap_or(reszta2.len());
    (scheme, netloc, reszta2[..koniec].to_owned())
}

fn link_in_list(p: &Value, klucz: &str, link: &str) -> Result<bool, Blad> {
    let lista = jako_tablica(pobierz(p, klucz)?)?;
    Ok(lista.iter().any(|v| v.as_str() == Some(link)))
}

fn dodaj_jedna(plan: &mut Value, poz: &Map<String, Value>) -> Result<String, Blad> {
    for pole in POLA {
        let v = poz.get(pole).unwrap_or(&Value::Null);
        if system::py_strip(&tekst_prawdziwy(v)).is_empty() {
            return Err(blad_listy(format!("--{pole} jest puste")));
        }
    }
    let kategoria_val = poz.get("kategoria").unwrap_or(&Value::Null);
    let kategoria = kategoria_planu(plan, &tekst_zwykly(kategoria_val))?;
    let link = system::py_strip(&tekst_zwykly(poz.get("link").unwrap_or(&Value::Null))).to_owned();
    let sklep = spacje(&tekst_zwykly(poz.get("sklep").unwrap_or(&Value::Null)));
    let model = spacje(&tekst_zwykly(poz.get("model").unwrap_or(&Value::Null)));
    let (scheme, netloc, _) = podziel_url(&link);
    if !(scheme == "http" || scheme == "https") || netloc.is_empty() {
        return Err(blad_listy(format!(
            "--link {} to nie adres http(s)",
            system::repr_napisu(&link)
        )));
    }
    let zlecenie = tekst_pola(plan, "zlecenie")?;
    if DUZE_RE.is_match(&plasko(&format!("{model} {}", link.replace('-', " "))))
        && !DUZE_RE.is_match(&plasko(&zlecenie))
    {
        return Err(blad_listy(format!(
            "{} to linia na duże rozmiary (plus size), a zamówienie jej nie chce: rozmiar L ma być zwykłym L",
            system::repr_napisu(&model)
        )));
    }
    let material = pobierz_opcjonalnie(plan, "material")?;
    if let Some(material) = material
        && prawdziwa(material)
    {
        let sklad_oryg = poz.get("sklad").unwrap_or(&Value::Null);
        let sklad_tekst = tekst_zwykly(sklad_oryg);
        let sklad = sklad_procenty(&sklad_tekst);
        if sklad.is_empty() {
            return Err(blad_listy(format!(
                "--sklad {} bez procentów: przepisz skład z karty produktu, np. „95% bawełna, 5% elastan”",
                repr_wartosci(sklad_oryg)
            )));
        }
        let w = tekst_pola(material, "wlokno")?;
        let min = liczba_f64(pobierz(material, "min")?)?;
        let dop = wlokna_dopelniacz(&w)?;
        let ile = max_sklad(&sklad, &w);
        if ile < min {
            return Err(blad_listy(format!(
                "{model}: {}% {dop}, zamówienie wymaga {}",
                format_g(ile),
                opis_materialu_z(min, dop)
            )));
        }
    }
    let kolor = spacje(&tekst_prawdziwy(poz.get("kolor").unwrap_or(&Value::Null)));
    let km = klucz_modelu(&model, &kolor);
    if km.is_empty() {
        return Err(blad_listy(format!(
            "--model {} to sam kolor albo rozmiar; podaj nazwę modelu",
            system::repr_napisu(&model)
        )));
    }
    let ks = klucz_sklepu(&sklep);
    let (od, do_) = {
        let ile = jako_tablica(pobierz(plan, "ile")?)?;
        if ile.len() != 2 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "not enough values to unpack (expected 2)",
            ));
        }
        let od = liczba_i64(&ile[0])?;
        let do_ = match &ile[1] {
            Value::Null => None,
            v => Some(liczba_i64(v)?),
        };
        (od, do_)
    };
    let sklad = system::py_strip(&tekst_zwykly(poz.get("sklad").unwrap_or(&Value::Null))).to_owned();
    let widziane_poz = poz.get("widziane").is_some_and(prawdziwa);
    let dalej = jako_tablica(pobierz(plan, "pozycje")?)?.len();
    let plan_map = jako_obiekt_mut(plan)?;
    let pozycje = plan_map
        .get_mut("pozycje")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "pozycje"))?;
    let pozycje = match pozycje {
        Value::Array(a) => a,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    for (idx, p) in pozycje.iter_mut().enumerate() {
        let i = idx as i64 + 1;
        let p_sklep = tekst_pola(p, "sklep")?;
        let p_model = tekst_pola(p, "model")?;
        let kolory_join = {
            let p_kolory = jako_tablica(pobierz(p, "kolory")?)?;
            p_kolory.iter().map(tekst_zwykly).collect::<Vec<_>>().join(" ")
        };
        if klucz_sklepu(&p_sklep) == ks && klucz_modelu(&p_model, &kolory_join) == km {
            let p_map = jako_obiekt_mut(p)?;
            let mut nowe: Vec<String> = Vec::new();
            if !kolor.is_empty() {
                let kolor_plasko = plasko(&kolor);
                let kolory = p_map
                    .get_mut("kolory")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "kolory"))?;
                let kolory = match kolory {
                    Value::Array(a) => a,
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("'{}' object has no attribute 'append'", typ_pythona(inne)),
                        ));
                    }
                };
                let juz = kolory.iter().any(|k| plasko(&tekst_zwykly(k)) == kolor_plasko);
                if !juz {
                    kolory.push(Value::String(kolor.clone()));
                    nowe.push(format!("kolor {kolor}"));
                }
            }
            let linki = p_map
                .get_mut("linki")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "linki"))?;
            let linki = match linki {
                Value::Array(a) => a,
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object has no attribute 'append'", typ_pythona(inne)),
                    ));
                }
            };
            if !linki.iter().any(|v| v.as_str() == Some(link.as_str())) {
                linki.push(Value::String(link.clone()));
            }
            let mut widziane = widziane_poz || p_map.get("widziane").is_some_and(prawdziwa);
            if p_map.get("sklad").map(tekst_zwykly).as_deref() != Some(sklad.as_str()) {
                nowe.push(format!("skład {sklad}"));
                p_map.insert("sklad".to_owned(), Value::String(sklad.clone()));
                // potwierdzenie z przeglądarki dotyczyło poprzedniego składu
                widziane = widziane_poz;
            }
            p_map.insert("widziane".to_owned(), Value::Bool(widziane));
            let co = if nowe.is_empty() {
                "nic nowego".to_owned()
            } else {
                nowe.join(", ")
            };
            return Ok(format!(
                "Ten sam model co pozycja #{i} ({p_sklep}: {p_model}): dopisane {co}. Pozycji dalej {dalej}."
            ));
        }
        if link_in_list(p, "linki", &link)? {
            return Err(blad_listy(format!(
                "link {link} ma już pozycja #{i} ({p_sklep}: {p_model}); jeden link to jeden model"
            )));
        }
    }
    let mut nowa = Map::new();
    nowa.insert("kategoria".to_owned(), Value::String(kategoria.clone()));
    nowa.insert("sklep".to_owned(), Value::String(sklep.clone()));
    nowa.insert("model".to_owned(), Value::String(model.clone()));
    nowa.insert("link".to_owned(), Value::String(link.clone()));
    nowa.insert("linki".to_owned(), Value::Array(vec![Value::String(link.clone())]));
    nowa.insert(
        "cena".to_owned(),
        Value::String(system::py_strip(&tekst_zwykly(poz.get("cena").unwrap_or(&Value::Null))).to_owned()),
    );
    nowa.insert("sklad".to_owned(), Value::String(sklad));
    nowa.insert(
        "rozmiar".to_owned(),
        Value::String(system::py_strip(&tekst_zwykly(poz.get("rozmiar").unwrap_or(&Value::Null))).to_owned()),
    );
    nowa.insert(
        "kolory".to_owned(),
        if kolor.is_empty() {
            Value::Array(Vec::new())
        } else {
            Value::Array(vec![Value::String(kolor)])
        },
    );
    nowa.insert("widziane".to_owned(), Value::Bool(widziane_poz));
    pozycje.push(Value::Object(nowa));
    let n = pozycje.len() as i64;
    let koniec = match do_ {
        Some(d) if d != 0 => format!("-{d}"),
        _ => "+".to_owned(),
    };
    Ok(format!(
        "Pozycja #{n} ({kategoria}, {sklep}): {model}. Pozycji {n} z {od}{koniec}."
    ))
}

pub(crate) fn dodaj(a: &ArgumentyDodaj) -> Result<(String, i32), Blad> {
    let plik = system::pathlib(a.plik.as_os_str());
    let mut plan = wczytaj(&plik)?;
    let (wyniki, bledy);
    if let Some(z_pliku) = &a.z_pliku {
        let z_pliku = system::pathlib(z_pliku.as_os_str());
        let tekst = match przenosne::czytaj_tekst(&z_pliku, Kodowanie::Utf8, 10) {
            Ok(t) => t,
            Err(e @ Blad::System { .. }) => {
                return Err(blad_listy(format!("--z-pliku: {e}")));
            }
            Err(e) => return Err(e),
        };
        let mut lista_wynikow: Vec<String> = Vec::new();
        let mut liczba_bledow = 0;
        let wiersze_linii = linie(&tekst);
        for (idx, linia) in wiersze_linii.iter().enumerate() {
            let nr = idx + 1;
            if system::py_strip(linia).is_empty() {
                continue;
            }
            let poz_val = match parsuj_json(linia) {
                Ok(v) => v,
                Err(e) => {
                    liczba_bledow += 1;
                    lista_wynikow.push(format!("Linia {nr}: błąd: {e}"));
                    continue;
                }
            };
            let Value::Object(poz) = poz_val else {
                liczba_bledow += 1;
                lista_wynikow.push(format!("Linia {nr}: błąd: linia to nie obiekt JSON"));
                continue;
            };
            match dodaj_jedna(&mut plan, &poz) {
                Ok(t) => lista_wynikow.push(t),
                Err(e) if jest_blad_listy(&e) => {
                    liczba_bledow += 1;
                    lista_wynikow.push(format!("Linia {nr}: błąd: {e}"));
                }
                Err(e) => return Err(e),
            }
        }
        wyniki = lista_wynikow;
        bledy = if liczba_bledow > 0 { 1 } else { 0 };
    } else {
        let mut brak: Vec<String> = Vec::new();
        for (i, pole) in POLA.iter().enumerate() {
            if a.pola[i].is_none() {
                brak.push(format!("--{pole}"));
            }
        }
        if !brak.is_empty() {
            return Err(blad_listy(format!("brak {} (albo `--z-pliku`)", brak.join(", "))));
        }
        let mut poz = Map::new();
        for (i, pole) in POLA.iter().enumerate() {
            let v = match &a.pola[i] {
                Some(s) => Value::String(s.clone()),
                None => Value::Null,
            };
            poz.insert((*pole).to_owned(), v);
        }
        poz.insert(
            "kolor".to_owned(),
            match &a.kolor {
                Some(s) => Value::String(s.clone()),
                None => Value::Null,
            },
        );
        poz.insert("widziane".to_owned(), Value::Bool(a.widziane));
        wyniki = vec![dodaj_jedna(&mut plan, &poz)?];
        bledy = 0;
    }
    if let Value::Object(mapa) = &mut plan {
        mapa.insert("sprawdzone".to_owned(), Value::Null);
    } else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "'list' object does not support item assignment",
        ));
    }
    zapisz(&plik, &plan)?;
    Ok((wyniki.join("\n"), bledy))
}

pub(crate) fn pomin(a: &ArgumentyPomin) -> Result<String, Blad> {
    let plik = system::pathlib(a.plik.as_os_str());
    let mut plan = wczytaj(&plik)?;
    let k = klucz_sklepu(&a.zrodlo);
    let zrodla = jako_tablica(pobierz(&plan, "zrodla")?)?;
    let zrodlo = zrodla
        .iter()
        .map(tekst_zwykly)
        .find(|z| klucz_sklepu(z.as_str()) == k && !ogolne(z.as_str()));
    let Some(zrodlo) = zrodlo else {
        let lista = zrodla.iter().map(tekst_zwykly).collect::<Vec<_>>().join(", ");
        return Err(blad_listy(format!(
            "{} nie jest źródłem nazwanym w planie: {lista}",
            system::repr_napisu(&a.zrodlo)
        )));
    };
    let powod = spacje(&a.powod);
    if powod.chars().count() < 15 {
        return Err(blad_listy(
            "--powod: jedno zdanie, co blokuje źródło (np. wymaga zaproszenia, strona nie działa)",
        ));
    }
    if POWOD_RE.is_match(&plasko(&powod)) {
        return Err(blad_listy(
            "liczba kroków, czas ani długość pracy nie są powodem pominięcia źródła; przejrzyj je w przeglądarce",
        ));
    }
    let mapa = jako_obiekt_mut(&mut plan)?;
    let pominiete = mapa
        .get_mut("pominiete")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "pominiete"))?;
    match pominiete {
        Value::Object(m) => {
            m.insert(zrodlo.clone(), Value::String(powod.clone()));
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            ));
        }
    }
    mapa.insert("sprawdzone".to_owned(), Value::Null);
    zapisz(&plik, &plan)?;
    Ok(format!(
        "Źródło {zrodlo} pominięte: {powod}. Właściciel zobaczy to w wyniku."
    ))
}

fn typ_bledu_transportu(tekst: &str) -> &'static str {
    let t = tekst.to_lowercase();
    if t.contains("timed out") || t.contains("timeout") {
        "TimeoutError"
    } else if t.contains("dns") || t.contains("resolve") || t.contains("host not found") || t.contains("name") {
        "gaierror"
    } else if t.contains("connection refused") || t.contains("refused") {
        "ConnectionRefusedError"
    } else if t.contains("invalid url") || t.contains("unknown scheme") || t.contains("url") {
        "ValueError"
    } else if t.contains("certificate") || t.contains("tls") || t.contains("ssl") {
        "SSLError"
    } else {
        "URLError"
    }
}

fn charset_z_naglowka(ct: Option<&str>) -> String {
    if let Some(ct) = ct {
        for czesc in ct.split(';').skip(1) {
            if let Some((k, v)) = czesc.split_once('=')
                && k.trim().eq_ignore_ascii_case("charset")
            {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return v.to_ascii_lowercase();
                }
            }
        }
    }
    "utf-8".to_owned()
}

const ISO_8859_2: [u32; 256] = [
    0x0000, 0x0001, 0x0002, 0x0003, 0x0004, 0x0005, 0x0006, 0x0007, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D,
    0x000E, 0x000F, 0x0010, 0x0011, 0x0012, 0x0013, 0x0014, 0x0015, 0x0016, 0x0017, 0x0018, 0x0019, 0x001A, 0x001B,
    0x001C, 0x001D, 0x001E, 0x001F, 0x0020, 0x0021, 0x0022, 0x0023, 0x0024, 0x0025, 0x0026, 0x0027, 0x0028, 0x0029,
    0x002A, 0x002B, 0x002C, 0x002D, 0x002E, 0x002F, 0x0030, 0x0031, 0x0032, 0x0033, 0x0034, 0x0035, 0x0036, 0x0037,
    0x0038, 0x0039, 0x003A, 0x003B, 0x003C, 0x003D, 0x003E, 0x003F, 0x0040, 0x0041, 0x0042, 0x0043, 0x0044, 0x0045,
    0x0046, 0x0047, 0x0048, 0x0049, 0x004A, 0x004B, 0x004C, 0x004D, 0x004E, 0x004F, 0x0050, 0x0051, 0x0052, 0x0053,
    0x0054, 0x0055, 0x0056, 0x0057, 0x0058, 0x0059, 0x005A, 0x005B, 0x005C, 0x005D, 0x005E, 0x005F, 0x0060, 0x0061,
    0x0062, 0x0063, 0x0064, 0x0065, 0x0066, 0x0067, 0x0068, 0x0069, 0x006A, 0x006B, 0x006C, 0x006D, 0x006E, 0x006F,
    0x0070, 0x0071, 0x0072, 0x0073, 0x0074, 0x0075, 0x0076, 0x0077, 0x0078, 0x0079, 0x007A, 0x007B, 0x007C, 0x007D,
    0x007E, 0x007F, 0x0080, 0x0081, 0x0082, 0x0083, 0x0084, 0x0085, 0x0086, 0x0087, 0x0088, 0x0089, 0x008A, 0x008B,
    0x008C, 0x008D, 0x008E, 0x008F, 0x0090, 0x0091, 0x0092, 0x0093, 0x0094, 0x0095, 0x0096, 0x0097, 0x0098, 0x0099,
    0x009A, 0x009B, 0x009C, 0x009D, 0x009E, 0x009F, 0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7,
    0x00A8, 0x0160, 0x015E, 0x0164, 0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E,
    0x015B, 0x02C7, 0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102,
    0x00C4, 0x0139, 0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143,
    0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF,
    0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED,
    0x00EE, 0x010F, 0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171,
    0x00FC, 0x00FD, 0x0163, 0x02D9,
];

const CP1250: [u32; 256] = [
    0x0000, 0x0001, 0x0002, 0x0003, 0x0004, 0x0005, 0x0006, 0x0007, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D,
    0x000E, 0x000F, 0x0010, 0x0011, 0x0012, 0x0013, 0x0014, 0x0015, 0x0016, 0x0017, 0x0018, 0x0019, 0x001A, 0x001B,
    0x001C, 0x001D, 0x001E, 0x001F, 0x0020, 0x0021, 0x0022, 0x0023, 0x0024, 0x0025, 0x0026, 0x0027, 0x0028, 0x0029,
    0x002A, 0x002B, 0x002C, 0x002D, 0x002E, 0x002F, 0x0030, 0x0031, 0x0032, 0x0033, 0x0034, 0x0035, 0x0036, 0x0037,
    0x0038, 0x0039, 0x003A, 0x003B, 0x003C, 0x003D, 0x003E, 0x003F, 0x0040, 0x0041, 0x0042, 0x0043, 0x0044, 0x0045,
    0x0046, 0x0047, 0x0048, 0x0049, 0x004A, 0x004B, 0x004C, 0x004D, 0x004E, 0x004F, 0x0050, 0x0051, 0x0052, 0x0053,
    0x0054, 0x0055, 0x0056, 0x0057, 0x0058, 0x0059, 0x005A, 0x005B, 0x005C, 0x005D, 0x005E, 0x005F, 0x0060, 0x0061,
    0x0062, 0x0063, 0x0064, 0x0065, 0x0066, 0x0067, 0x0068, 0x0069, 0x006A, 0x006B, 0x006C, 0x006D, 0x006E, 0x006F,
    0x0070, 0x0071, 0x0072, 0x0073, 0x0074, 0x0075, 0x0076, 0x0077, 0x0078, 0x0079, 0x007A, 0x007B, 0x007C, 0x007D,
    0x007E, 0x007F, 0x20AC, 0xFFFD, 0x201A, 0xFFFD, 0x201E, 0x2026, 0x2020, 0x2021, 0xFFFD, 0x2030, 0x0160, 0x2039,
    0x015A, 0x0164, 0x017D, 0x0179, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122,
    0x0161, 0x203A, 0x015B, 0x0165, 0x017E, 0x017A, 0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7,
    0x00A8, 0x00A9, 0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B, 0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5,
    0x00B6, 0x00B7, 0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102,
    0x00C4, 0x0139, 0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143,
    0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF,
    0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED,
    0x00EE, 0x010F, 0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171,
    0x00FC, 0x00FD, 0x0163, 0x02D9,
];

fn normalizuj_kodowanie(nazwa: &str) -> String {
    let mut wynik = String::with_capacity(nazwa.len());
    let mut separator = false;
    for c in nazwa.chars() {
        if c.is_ascii_alphanumeric() || c == '.' {
            if separator && !wynik.is_empty() {
                wynik.push('_');
            }
            separator = false;
            wynik.push(c.to_ascii_lowercase());
        } else {
            separator = true;
        }
    }
    wynik
}

fn dekoduj_tabele(bajty: &[u8], tabela: &[u32; 256]) -> String {
    bajty
        .iter()
        .map(|&b| char::from_u32(tabela[b as usize]).unwrap_or('\u{FFFD}'))
        .collect()
}

fn dekoduj_tekst(bajty: &[u8], charset: &str) -> Option<String> {
    let nazwa = normalizuj_kodowanie(charset);
    match nazwa.as_str() {
        "" | "utf_8" | "utf8" | "u8" | "utf" => Some(String::from_utf8_lossy(bajty).into_owned()),
        "utf_8_sig" | "utf8_sig" => {
            let b = bajty.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bajty);
            Some(String::from_utf8_lossy(b).into_owned())
        }
        "ascii" | "us_ascii" | "ansi_x3_4_1968" | "646" | "cp367" | "csascii" | "ibm367" | "iso646_us" | "iso_ir_6"
        | "us" => Some(
            bajty
                .iter()
                .map(|&b| if b < 0x80 { b as char } else { '\u{FFFD}' })
                .collect(),
        ),
        "latin_1" | "latin1" | "iso_8859_1" | "iso8859_1" | "cp819" | "l1" | "iso_ir_100" | "csisolatin1"
        | "iso_8859_1_1987" => Some(bajty.iter().map(|&b| b as char).collect()),
        "windows_1252" | "cp1252" | "1252" => Some(
            bajty
                .iter()
                .map(|&b| {
                    if b < 0x80 {
                        b as char
                    } else {
                        cp1252(b).unwrap_or('\u{FFFD}')
                    }
                })
                .collect(),
        ),
        "windows_1250" | "cp1250" | "1250" => Some(dekoduj_tabele(bajty, &CP1250)),
        "iso_8859_2" | "iso8859_2" | "latin_2" | "latin2" | "l2" | "iso_ir_101" | "csisolatin2" | "iso_8859_2_1987" => {
            Some(dekoduj_tabele(bajty, &ISO_8859_2))
        }
        _ => None,
    }
}

pub(crate) type StanLinku = (String, String, String);
type WierszOceny = (String, bool, String);

fn ocena_statusu(kod: u16, url: &str, koniec: &str, tresc: String) -> StanLinku {
    if (200..400).contains(&kod) {
        let (_, _, sciezka_konca) = podziel_url(koniec);
        let (_, _, sciezka_url) = podziel_url(url);
        if (sciezka_konca.is_empty() || sciezka_konca == "/") && !(sciezka_url.is_empty() || sciezka_url == "/") {
            return (
                "martwy".to_owned(),
                "przekierowuje na stronę główną (produktu nie ma)".to_owned(),
                String::new(),
            );
        }
        return ("ok".to_owned(), format!("HTTP {kod}"), tresc);
    }
    if BLOKUJE.contains(&kod) {
        return (
            "blokuje".to_owned(),
            format!("HTTP {kod} (sklep blokuje skrypty)"),
            String::new(),
        );
    }
    ("martwy".to_owned(), format!("HTTP {kod}"), String::new())
}

fn status_linku_blokujace(url: &str, timeout: f64) -> StanLinku {
    if timeout.is_nan() || timeout < 0.0 {
        return (
            "martwy".to_owned(),
            "nie odpowiada (ValueError)".to_owned(),
            String::new(),
        );
    }
    let (scheme, netloc, _) = podziel_url(url);
    if !matches!(scheme.as_str(), "http" | "https") || netloc.is_empty() || url::Url::parse(url).is_err() {
        return (
            "martwy".to_owned(),
            "nie odpowiada (ValueError)".to_owned(),
            String::new(),
        );
    }
    let mut budowniczy = ureq::AgentBuilder::new().redirects(10);
    if timeout.is_finite()
        && timeout > 0.0
        && let Ok(d) = Duration::try_from_secs_f64(timeout)
    {
        budowniczy = budowniczy.timeout_connect(d).timeout_read(d).timeout_write(d);
    }
    let agent = budowniczy.build();
    let odp = match agent
        .get(url)
        .set("User-Agent", UA)
        .set("Accept", NAGLOWKI[1].1)
        .set("Accept-Language", NAGLOWKI[2].1)
        .call()
    {
        Ok(o) => o,
        Err(ureq::Error::Status(kod, _)) => return ocena_statusu(kod, url, url, String::new()),
        Err(ureq::Error::Transport(t)) => {
            let typ = typ_bledu_transportu(&t.to_string());
            return ("martwy".to_owned(), format!("nie odpowiada ({typ})"), String::new());
        }
    };
    let kod = odp.status();
    let koniec = odp.get_url().to_owned();
    let charset = charset_z_naglowka(odp.header("content-type"));
    let tresc = {
        let mut buf = Vec::new();
        let mut reader = odp.into_reader().take(STRONA_MAKS as u64);
        match reader.read_to_end(&mut buf) {
            Ok(_) => dekoduj_tekst(&buf, &charset).unwrap_or_default(),
            Err(_) => String::new(),
        }
    };
    ocena_statusu(kod, url, &koniec, tresc)
}

fn sprawdz_linki(
    linki: &[String],
    timeout: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<StanLinku>, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    if linki.is_empty() {
        return Ok(Vec::new());
    }
    let n = linki.len();
    let dane = Arc::new(linki.to_vec());
    let nastepny = Arc::new(AtomicUsize::new(0));
    let (nadawca, odbiorca) = mpsc::channel::<(usize, StanLinku)>();
    let watki = WATKI.min(n).max(1);
    let mut uchwyty = Vec::with_capacity(watki);
    for _ in 0..watki {
        let dane = Arc::clone(&dane);
        let nastepny = Arc::clone(&nastepny);
        let nadawca = nadawca.clone();
        uchwyty.push(thread::spawn(move || {
            loop {
                let i = nastepny.fetch_add(1, Ordering::Relaxed);
                if i >= dane.len() {
                    break;
                }
                let wynik = status_linku_blokujace(&dane[i], timeout);
                if nadawca.send((i, wynik)).is_err() {
                    break;
                }
            }
        }));
    }
    drop(nadawca);
    let mut wyniki: Vec<Option<StanLinku>> = vec![None; n];
    let mut odebrano = 0usize;
    let mut przerwane: Option<Blad> = None;
    while odebrano < n {
        if let Err(e) = sprawdz_przerwanie(przerwanie) {
            przerwane = Some(e);
            break;
        }
        match odbiorca.recv_timeout(KROK_PRZERWANIA) {
            Ok((i, r)) => {
                wyniki[i] = Some(r);
                odebrano += 1;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(e) = przerwane {
        return Err(e);
    }
    for uchwyt in uchwyty {
        let _ = uchwyt.join();
    }
    Ok(wyniki
        .into_iter()
        .map(|x| {
            x.unwrap_or_else(|| {
                (
                    "martwy".to_owned(),
                    "nie odpowiada (URLError)".to_owned(),
                    String::new(),
                )
            })
        })
        .collect())
}

pub(crate) fn status_linku_z_przerwaniem(
    url: &str,
    timeout: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<StanLinku, Blad> {
    let mut wynik = sprawdz_linki(&[url.to_owned()], timeout, przerwanie)?;
    Ok(wynik.pop().unwrap_or_else(|| {
        (
            "martwy".to_owned(),
            "nie odpowiada (URLError)".to_owned(),
            String::new(),
        )
    }))
}

pub(crate) fn status_linku(url: &str, timeout: f64) -> StanLinku {
    let mut brak = || Ok(());
    status_linku_z_przerwaniem(url, timeout, &mut brak).unwrap_or_else(|_| {
        (
            "martwy".to_owned(),
            "nie odpowiada (URLError)".to_owned(),
            String::new(),
        )
    })
}

fn sklad_pozycji(p: &Value, w: &str, prog: f64, dop: &str, strona: &str) -> Result<(String, String), Blad> {
    let sklad = sklad_procenty(&tekst_pola(p, "sklad")?);
    let deklaracja = max_sklad(&sklad, w);
    if deklaracja < prog {
        return Ok((
            "ponizej".to_owned(),
            format!("{}% {dop} (próg {}%)", format_g(deklaracja), format_g(prog)),
        ));
    }
    let na_stronie = if strona.is_empty() {
        Vec::new()
    } else {
        sklad_procenty(&tekst_strony(strona))
    };
    if !na_stronie.is_empty() {
        let zgodne = na_stronie
            .iter()
            .find(|(k, _)| k == w)
            .is_some_and(|(_, v)| v.iter().any(|x| (deklaracja - *x).abs() < 0.5));
        if zgodne {
            return Ok(("potwierdzony".to_owned(), String::new()));
        }
        let mut czesci: Vec<String> = Vec::new();
        for (k, v) in &na_stronie {
            let mut posortowane = v.clone();
            posortowane.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            for x in posortowane {
                czesci.push(format!("{}% {k}", format_g(x)));
            }
        }
        let znalezione = czesci.join(", ");
        return Ok((
            "niezgodny".to_owned(),
            format!("wpisane {}, a strona pokazuje {znalezione}", tekst_pola(p, "sklad")?),
        ));
    }
    if pobierz_opcjonalnie(p, "widziane")?.is_some_and(prawdziwa) {
        return Ok(("widziane".to_owned(), String::new()));
    }
    Ok(("niepotwierdzony".to_owned(), "składu nie ma w kodzie strony".to_owned()))
}

fn ocena_z(plan: &Value, stany: &[StanLinku]) -> Result<(Vec<WierszOceny>, Vec<String>), Blad> {
    let pozycje = jako_tablica(pobierz(plan, "pozycje")?)?;
    let n = pozycje.len() as i64;
    let ile = jako_tablica(pobierz(plan, "ile")?)?;
    if ile.len() != 2 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "not enough values to unpack (expected 2)",
        ));
    }
    let od = liczba_i64(&ile[0])?;
    let do_ = match &ile[1] {
        Value::Null => None,
        v => Some(liczba_i64(v)?),
    };
    let mut wiersze: Vec<WierszOceny> = Vec::new();
    let mut uwagi: Vec<String> = Vec::new();
    let zakres_txt = match do_ {
        Some(d) if d != 0 => format!("{od}-{d}"),
        _ => format!("co najmniej {od}"),
    };
    let ok_modele = od <= n && do_.is_none_or(|d| n <= d);
    let opis_modele = if n < od {
        format!("{n} (brakuje {})", od - n)
    } else if let Some(d) = do_
        && d != 0
        && n > d
    {
        format!("{n} (o {} za dużo)", n - d)
    } else {
        format!("{n}")
    };
    wiersze.push((format!("Różne modele: {zakres_txt}"), ok_modele, opis_modele));

    let kategorie = jako_tablica(pobierz(plan, "kategorie")?)?;
    let mut na_kat: Vec<(String, i64)> = Vec::new();
    for k_val in kategorie {
        let k = tekst_zwykly(k_val);
        let mut ile_kat = 0i64;
        for p in pozycje {
            if pobierz(p, "kategoria")? == k_val {
                ile_kat += 1;
            }
        }
        if let Some((_, c)) = na_kat.iter_mut().find(|(nazwa, _)| *nazwa == k) {
            *c = ile_kat;
        } else {
            na_kat.push((k, ile_kat));
        }
    }
    let brak_kat: Vec<String> = na_kat.iter().filter(|(_, c)| *c == 0).map(|(k, _)| k.clone()).collect();
    let opis_kat = format!(
        "{}{}",
        na_kat
            .iter()
            .map(|(k, c)| format!("{k} {c}"))
            .collect::<Vec<_>>()
            .join(", "),
        if brak_kat.is_empty() {
            String::new()
        } else {
            format!("; brak: {}", brak_kat.join(", "))
        }
    );
    wiersze.push(("Każda kategoria z zamówienia".to_owned(), brak_kat.is_empty(), opis_kat));

    let zrodla = jako_tablica(pobierz(plan, "zrodla")?)?;
    let pominiete = jako_obiekt(pobierz(plan, "pominiete")?)?;
    let mut sklepy: HashSet<String> = HashSet::new();
    for p in pozycje {
        sklepy.insert(klucz_sklepu(&tekst_pola(p, "sklep")?));
    }
    let nazwane: Vec<String> = zrodla
        .iter()
        .map(tekst_zwykly)
        .filter(|z| !ogolne(z.as_str()))
        .collect();
    let brak_zr: Vec<String> = nazwane
        .iter()
        .filter(|z| !sklepy.contains(&klucz_sklepu(z.as_str())) && !pominiete.contains_key(*z))
        .cloned()
        .collect();
    let opis_zr_baza = if nazwane.is_empty() {
        "bez nazwanych".to_owned()
    } else {
        nazwane
            .iter()
            .map(|z| {
                let ile_z = pozycje
                    .iter()
                    .filter(|p| {
                        tekst_pola(p, "sklep")
                            .map(|s| klucz_sklepu(&s) == klucz_sklepu(z.as_str()))
                            .unwrap_or(false)
                    })
                    .count();
                let pom = if pominiete.contains_key(z) { " (pominięte)" } else { "" };
                format!("{z} {ile_z}{pom}")
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let opis_zr = format!(
        "{opis_zr_baza}{}",
        if brak_zr.is_empty() {
            String::new()
        } else {
            format!("; brak: {}", brak_zr.join(", "))
        }
    );
    wiersze.push(("Każde źródło z zamówienia".to_owned(), brak_zr.is_empty(), opis_zr));

    let grupy = grupy_ref(pozycje)?;
    let min_zrodel = liczba_i64(pobierz(plan, "min_zrodel")?)?;
    let opis_grup = grupy
        .iter()
        .map(|(g, v)| opis_grupy_ref(g, v))
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    wiersze.push((
        format!("Różne sklepy (grupa to jeden): co najmniej {min_zrodel}"),
        grupy.len() as i64 >= min_zrodel,
        format!("{}: {opis_grup}", grupy.len()),
    ));

    let mut najwieksza_idx: Option<usize> = None;
    for (idx, (_, v)) in grupy.iter().enumerate() {
        if najwieksza_idx.is_none_or(|i| v.len() > grupy[i].1.len()) {
            najwieksza_idx = Some(idx);
        }
    }
    let limit = ((n as f64 * UDZIAL_GRUPY) as i64).max(1);
    let ok_grupa = n == 0 || najwieksza_idx.is_some_and(|i| grupy[i].1.len() as i64 <= limit);
    let opis_grupa = match najwieksza_idx {
        Some(i) => {
            let (g, v) = &grupy[i];
            format!("{} z {n} (limit {limit})", opis_grupy_ref(g, v)?)
        }
        None => "brak pozycji".to_owned(),
    };
    wiersze.push((
        format!("Jedna grupa najwyżej na {:.0}% pozycji", UDZIAL_GRUPY * 100.0),
        ok_grupa,
        opis_grupa,
    ));

    let mut martwe: Vec<i64> = Vec::new();
    let mut bez_okna: Vec<i64> = Vec::new();
    for (idx, (p, (stan, opis, _))) in pozycje.iter().zip(stany.iter()).enumerate() {
        let i = idx as i64 + 1;
        let sklep = tekst_pola(p, "sklep")?;
        let model = tekst_pola(p, "model")?;
        let link = tekst_pola(p, "link")?;
        if stan.as_str() == "martwy" {
            martwe.push(i);
            uwagi.push(format!("#{i} {sklep}: {model}: {opis}: {link}"));
        } else if stan.as_str() == "blokuje" && !pobierz_opcjonalnie(p, "widziane")?.is_some_and(prawdziwa) {
            bez_okna.push(i);
            uwagi.push(format!(
                "#{i} {sklep}: {model}: {opis}; otwórz link w przeglądarce i dodaj pozycję jeszcze raz z `--widziane`: {link}"
            ));
        }
    }
    let blokuje_ok = pozycje
        .iter()
        .zip(stany.iter())
        .filter(|(p, (s, _, _))| {
            s.as_str() == "blokuje" && pobierz_opcjonalnie(p, "widziane").is_ok_and(|v| v.is_some_and(prawdziwa))
        })
        .count();
    let mut opis_l = format!("{} z {n} działa", n - martwe.len() as i64 - bez_okna.len() as i64);
    if blokuje_ok > 0 {
        opis_l.push_str(&format!(" ({blokuje_ok} sprawdzone w przeglądarce)"));
    }
    if !martwe.is_empty() {
        opis_l.push_str(&format!(
            "; nie działa: {}",
            martwe.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ")
        ));
    }
    if !bez_okna.is_empty() {
        opis_l.push_str(&format!(
            "; sklep blokuje skrypt, brak `--widziane`: {}",
            bez_okna.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ")
        ));
    }
    wiersze.push((
        "Działający link każdej pozycji".to_owned(),
        !pozycje.is_empty() && martwe.is_empty() && bez_okna.is_empty(),
        opis_l,
    ));

    let material = pobierz_opcjonalnie(plan, "material")?;
    if let Some(material) = material
        && prawdziwa(material)
    {
        let w = tekst_pola(material, "wlokno")?;
        let prog = liczba_f64(pobierz(material, "min")?)?;
        let dop = wlokna_dopelniacz(&w)?;
        let mut potwierdzony: Vec<i64> = Vec::new();
        let mut widziane: Vec<i64> = Vec::new();
        let mut ponizej: Vec<i64> = Vec::new();
        let mut niezgodny: Vec<i64> = Vec::new();
        let mut niepotwierdzony: Vec<i64> = Vec::new();
        for (idx, (p, (_, _, strona))) in pozycje.iter().zip(stany.iter()).enumerate() {
            let i = idx as i64 + 1;
            let (stan, opis) = sklad_pozycji(p, &w, prog, dop, strona)?;
            let sklep = tekst_pola(p, "sklep")?;
            let model = tekst_pola(p, "model")?;
            match stan.as_str() {
                "potwierdzony" => potwierdzony.push(i),
                "widziane" => widziane.push(i),
                "ponizej" => {
                    ponizej.push(i);
                    uwagi.push(format!(
                        "#{i} {sklep}: {model}: skład poniżej progu: {opis}; usuń tę pozycję z listy"
                    ));
                }
                "niezgodny" => {
                    niezgodny.push(i);
                    uwagi.push(format!(
                        "#{i} {sklep}: {model}: skład nie zgadza się ze stroną: {opis}: {}",
                        tekst_pola(p, "link")?
                    ));
                }
                _ => {
                    niepotwierdzony.push(i);
                    uwagi.push(format!(
                        "#{i} {sklep}: {model}: {opis}; przeczytaj skład na karcie produktu w przeglądarce i dodaj pozycję jeszcze raz z poprawnym `--sklad` i `--widziane`: {}",
                        tekst_pola(p, "link")?
                    ));
                }
            }
        }
        let mut opis_s = format!(
            "{} potwierdzone na stronie, {} z przeglądarki",
            potwierdzony.len(),
            widziane.len()
        );
        for (lista, nazwa) in [
            (&ponizej, "poniżej progu"),
            (&niezgodny, "skład nie zgadza się ze stroną"),
            (&niepotwierdzony, "niepotwierdzony"),
        ] {
            if !lista.is_empty() {
                opis_s.push_str(&format!(
                    "; {nazwa}: {}",
                    lista.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ")
                ));
            }
        }
        wiersze.push((
            format!("Skład: {}, potwierdzony", opis_materialu_z(prog, dop)),
            !pozycje.is_empty() && ponizej.is_empty() && niezgodny.is_empty() && niepotwierdzony.is_empty(),
            opis_s,
        ));
    }
    Ok((wiersze, uwagi))
}

fn wczytaj_plan_i_linki(plik: &Path) -> Result<(Value, Vec<String>), Blad> {
    let plan = wczytaj(plik)?;
    let pozycje = jako_tablica(pobierz(&plan, "pozycje")?)?;
    let mut linki = Vec::with_capacity(pozycje.len());
    for p in pozycje {
        linki.push(tekst_pola(p, "link")?);
    }
    Ok((plan, linki))
}

fn sprawdz_z_planem(plik: &Path, mut plan: Value, stany: &[StanLinku]) -> Result<(String, i32), Blad> {
    let (wiersze, uwagi) = ocena_z(&plan, stany)?;
    let ok = wiersze.iter().all(|(_, o, _)| *o);
    let sprawdzone = if ok {
        let mut m = Map::new();
        m.insert("podpis".to_owned(), Value::String(podpis(&plan)?));
        m.insert("at".to_owned(), Value::String(teraz_iso()));
        Value::Object(m)
    } else {
        Value::Null
    };
    if let Value::Object(mapa) = &mut plan {
        mapa.insert("sprawdzone".to_owned(), sprawdzone);
    } else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "'list' object does not support item assignment",
        ));
    }
    zapisz(plik, &plan)?;
    let mut linie = vec!["| Warunek | Wynik | Szczegóły |".to_owned(), "|---|---|---|".to_owned()];
    for (w, o, s) in &wiersze {
        linie.push(format!("| {w} | {} | {s} |", if *o { "OK" } else { "BRAK" }));
    }
    if !uwagi.is_empty() {
        linie.push(String::new());
        linie.push("Do poprawy:".to_owned());
        for u in &uwagi {
            linie.push(format!("- {u}"));
        }
    }
    let pominiete = jako_obiekt(pobierz(&plan, "pominiete")?)?;
    if !pominiete.is_empty() {
        linie.push(String::new());
        linie.push("Pominięte źródła:".to_owned());
        for (z, p) in pominiete {
            linie.push(format!("- {z}: {}", tekst_zwykly(p)));
        }
    }
    linie.push(String::new());
    linie.push(if ok {
        "Wynik: PRZESZŁA, teraz `jarvo skrypt lista wynik`.".to_owned()
    } else {
        "Wynik: NIE PRZESZŁA. Popraw braki (`dodaj`, `pomin` tylko dla źródła naprawdę niedostępnego) i `sprawdz` jeszcze raz.".to_owned()
    });
    Ok((linie.join("\n"), if ok { 0 } else { 1 }))
}

pub(crate) fn sprawdz_z_przerwaniem(
    plik: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, i32), Blad> {
    let plik = system::pathlib(plik.as_os_str());
    let (plan, linki) = wczytaj_plan_i_linki(&plik)?;
    let stany = sprawdz_linki(&linki, TIMEOUT, przerwanie)?;
    sprawdz_z_planem(&plik, plan, &stany)
}

pub(crate) fn stempel(plan: &Value) -> Result<String, Blad> {
    let pozycje = jako_tablica(pobierz(plan, "pozycje")?)?;
    let kategorie = jako_tablica(pobierz(plan, "kategorie")?)?;
    let mut czesci = Vec::new();
    for k_val in kategorie {
        let k = tekst_zwykly(k_val);
        let mut ile = 0usize;
        for p in pozycje {
            if pobierz(p, "kategoria")? == k_val {
                ile += 1;
            }
        }
        czesci.push(format!("{k} {ile}"));
    }
    let grupy = grupy_ref(pozycje)?;
    Ok(format!(
        "{STEMPEL}: {} pozycji, {} sklepów, kategorie: {}.",
        pozycje.len(),
        grupy.len(),
        czesci.join(", ")
    ))
}

pub(crate) fn wynik(plik: &Path) -> Result<String, Blad> {
    let plik = system::pathlib(plik.as_os_str());
    let plan = wczytaj(&plik)?;
    let mapa = jako_obiekt(&plan)?;
    let spr = mapa.get("sprawdzone");
    let aktualny_podpis = podpis(&plan)?;
    let ok_spr = match spr {
        Some(v) if prawdziwa(v) => {
            let m = jako_obiekt(v)?;
            m.get("podpis").and_then(Value::as_str) == Some(aktualny_podpis.as_str())
        }
        _ => false,
    };
    if !ok_spr {
        return Err(blad_listy(
            "lista nie przeszła `jarvo skrypt lista sprawdz` albo zmieniła się po nim; najpierw `sprawdz`",
        ));
    }
    let mut linie = vec![format!("Zamówienie: {}", tekst_pola(&plan, "zlecenie")?), String::new()];
    let kategorie = jako_tablica(pobierz(&plan, "kategorie")?)?;
    let pozycje = jako_tablica(pobierz(&plan, "pozycje")?)?;
    let mut nr = 0i64;
    for k_val in kategorie {
        let k = tekst_zwykly(k_val);
        let mut poz_w_kat: Vec<&Value> = Vec::new();
        for p in pozycje {
            if pobierz(p, "kategoria")? == k_val {
                poz_w_kat.push(p);
            }
        }
        linie.push(format!("### {k} ({})", poz_w_kat.len()));
        for p in poz_w_kat {
            nr += 1;
            let kolory = jako_tablica(pobierz(p, "kolory")?)?;
            let kolory_txt = if kolory.is_empty() {
                String::new()
            } else {
                let lista = kolory.iter().map(tekst_zwykly).collect::<Vec<_>>().join(", ");
                format!(" · kolory: {lista}")
            };
            linie.push(format!(
                "{nr}. **{}** · {} · {} · {} · {}{} · {}",
                tekst_pola(p, "model")?,
                tekst_pola(p, "sklep")?,
                tekst_pola(p, "cena")?,
                tekst_pola(p, "sklad")?,
                tekst_pola(p, "rozmiar")?,
                kolory_txt,
                tekst_pola(p, "link")?
            ));
        }
        linie.push(String::new());
    }
    let grupy = grupy_ref(pozycje)?;
    let opis_sklepow = grupy
        .iter()
        .map(|(g, v)| opis_grupy_ref(g, v))
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    linie.push(format!("Sklepy: {opis_sklepow}."));
    let material = pobierz_opcjonalnie(&plan, "material")?;
    if let Some(material) = material
        && prawdziwa(material)
    {
        linie.push(format!(
            "Skład: {}, sprawdzony na stronie produktu albo na karcie produktu.",
            opis_materialu(material)?
        ));
    }
    let pominiete = jako_obiekt(pobierz(&plan, "pominiete")?)?;
    if !pominiete.is_empty() {
        linie.push(format!(
            "Pominięte źródła: {}.",
            pominiete
                .iter()
                .map(|(z, p)| format!("{z}: {}", tekst_zwykly(p)))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    linie.push(stempel(&plan)?);
    Ok(linie.join("\n"))
}

/// Wynik `main`: zwykly kod z wyjsciem na stdout/stderr albo `SystemExit` z pomoca/bledem argumentow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Kod { kod: i32, stdout: String, stderr: String },
    Pomoc { tekst: String },
    BladArgumentow { tekst: String },
}

fn szerokosc_terminala() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2).max(11)
}

fn formatuj_usage(prog: &str, podkomenda: Option<&str>, tokeny: &[&str], szerokosc: usize) -> String {
    let wciecie = 7 + dlugosc(prog) + 1 + podkomenda.map_or(0, |s| dlugosc(s) + 1);
    let mut biezaca = format!(
        "usage: {prog}{}",
        podkomenda.map_or_else(String::new, |s| format!(" {s}"))
    );
    let mut linie: Vec<String> = Vec::new();
    for token in tokeny {
        if dlugosc(&biezaca) + 1 + dlugosc(token) > szerokosc && dlugosc(&biezaca) > wciecie {
            linie.push(biezaca);
            biezaca = " ".repeat(wciecie);
            biezaca.push_str(token);
        } else {
            biezaca.push(' ');
            biezaca.push_str(token);
        }
    }
    linie.push(biezaca);
    linie.join("\n")
}

fn usage_glowne(prog: &str, szerokosc: usize) -> String {
    formatuj_usage(
        prog,
        None,
        &["[-h]", "[--plik PLIK]", "{start,dodaj,pomin,sprawdz,wynik}", "..."],
        szerokosc,
    )
}

fn usage_pod(prog: &str, polecenie: &str, szerokosc: usize) -> String {
    let tokeny: Vec<&str> = match polecenie {
        "start" => vec![
            "[-h]",
            "--zlecenie ZLECENIE",
            "--ile ILE",
            "--kategorie KATEGORIE",
            "--zrodla ZRODLA",
            "[--min-zrodel MIN_ZRODEL]",
            "[--material MATERIAL]",
            "[--min-procent MIN_PROCENT]",
            "[--od-nowa]",
        ],
        "dodaj" => vec![
            "[-h]",
            "[--kategoria KATEGORIA]",
            "[--sklep SKLEP]",
            "[--model MODEL]",
            "[--link LINK]",
            "[--cena CENA]",
            "[--sklad SKLAD]",
            "[--rozmiar ROZMIAR]",
            "[--kolor KOLOR]",
            "[--widziane]",
            "[--z-pliku Z_PLIKU]",
        ],
        "pomin" => vec!["[-h]", "--zrodlo ZRODLO", "--powod POWOD"],
        "sprawdz" | "wynik" => vec!["[-h]"],
        _ => vec![],
    };
    formatuj_usage(prog, Some(polecenie), &tokeny, szerokosc)
}

fn pomoc_glowna(prog: &str, szerokosc: usize) -> String {
    let usage = usage_glowne(prog, szerokosc);
    format!(
        "{usage}\n\nLista do wyboru: plan, pozycje, sprawdzenie, wynik ze stemplem.\n\npositional arguments:\n  {{start,dodaj,pomin,sprawdz,wynik}}\n    start               plan z zamówienia\n    dodaj               jeden model z jednego sklepu albo wiele z pliku JSONL\n    pomin               źródło z zamówienia naprawdę niedostępne\n    sprawdz             tabela warunków listy\n    wynik               lista ze stemplem po udanym sprawdzeniu\n\noptions:\n  -h, --help            show this help message and exit\n  --plik PLIK           plan listy (domyślnie out/lista-wyboru.json)\n"
    )
}

fn pomoc_pod(prog: &str, polecenie: &str, szerokosc: usize) -> String {
    let usage = usage_pod(prog, polecenie, szerokosc);
    let cialo = match polecenie {
        "start" => concat!(
            "options:\n",
            "  -h, --help            show this help message and exit\n",
            "  --zlecenie ZLECENIE\n",
            "  --ile ILE             liczba albo zakres różnych modeli, np. 30-40\n",
            "  --kategorie KATEGORIE\n",
            "                        każda kategoria z zamówienia, po przecinku\n",
            "  --zrodla ZRODLA       każde źródło z zamówienia, po przecinku; „inne”, gdy\n",
            "                        właściciel chce więcej\n",
            "  --min-zrodel MIN_ZRODEL\n",
            "                        najmniej różnych sklepów albo grup (domyślnie:\n",
            "                        nazwane, co najmniej 3; z „inne” 15)\n",
            "  --material MATERIAL   włókno z zamówienia (domyślnie bawełna, gdy zamówienie\n",
            "                        o niej mówi)\n",
            "  --min-procent MIN_PROCENT\n",
            "                        najmniej procent włókna (domyślnie 95)\n",
            "  --od-nowa             zastąp plan z pozycjami\n",
        ),
        "dodaj" => concat!(
            "options:\n",
            "  -h, --help            show this help message and exit\n",
            "  --kategoria KATEGORIA\n",
            "  --sklep SKLEP\n",
            "  --model MODEL\n",
            "  --link LINK\n",
            "  --cena CENA\n",
            "  --sklad SKLAD\n",
            "  --rozmiar ROZMIAR\n",
            "  --kolor KOLOR\n",
            "  --widziane            pozycja i jej skład przeczytane na karcie produktu w\n",
            "                        przeglądarce\n",
            "  --z-pliku Z_PLIKU     plik JSONL: w linii obiekt z polami jak flagi (bez --)\n",
        ),
        "pomin" => concat!(
            "options:\n",
            "  -h, --help       show this help message and exit\n",
            "  --zrodlo ZRODLO\n",
            "  --powod POWOD\n",
        ),
        "sprawdz" | "wynik" => concat!("options:\n", "  -h, --help  show this help message and exit\n",),
        _ => "",
    };
    format!("{usage}\n\n{cialo}")
}

fn blad_argumentow_main(prog: &str, szerokosc: usize, komunikat: &str) -> WynikMain {
    WynikMain::BladArgumentow {
        tekst: format!("{}\n{prog}: error: {komunikat}\n", usage_glowne(prog, szerokosc)),
    }
}

fn blad_argumentow_pod(prog: &str, polecenie: &str, szerokosc: usize, komunikat: &str) -> WynikMain {
    WynikMain::BladArgumentow {
        tekst: format!(
            "{}\n{prog} {polecenie}: error: {komunikat}\n",
            usage_pod(prog, polecenie, szerokosc)
        ),
    }
}

fn dopasuj_dluga<'a>(token: &str, opcje: &[(&'a str, bool)]) -> Result<Option<(&'a str, Option<String>)>, String> {
    let (nazwa, wartosc) = match token.split_once('=') {
        Some((n, w)) => (n, Some(w.to_owned())),
        None => (token, None),
    };
    if let Some(para) = opcje.iter().find(|(n, _)| *n == nazwa) {
        return Ok(Some((para.0, wartosc)));
    }
    let pasujace: Vec<&'a str> = opcje
        .iter()
        .filter(|(n, _)| n.starts_with(nazwa))
        .map(|(n, _)| *n)
        .collect();
    match pasujace.as_slice() {
        [jedna] => Ok(Some((*jedna, wartosc))),
        [] => Ok(None),
        wiele => Err(format!("ambiguous option: {nazwa} could match {}", wiele.join(", "))),
    }
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.chars().all(|c| wartosc_cyfry(c).is_some()) {
        return true;
    }
    if let Some((przed, po)) = reszta.split_once('.') {
        return !po.is_empty()
            && po.chars().all(|c| wartosc_cyfry(c).is_some())
            && przed.chars().all(|c| wartosc_cyfry(c).is_some());
    }
    false
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !wyglada_na_liczbe_ujemna(s)
}

fn wartosc_opcji(
    argv: &[String],
    indeks: &mut usize,
    wbudowana: Option<String>,
    opcja: &str,
    prog: &str,
    polecenie: Option<&str>,
    szerokosc: usize,
) -> Result<String, WynikMain> {
    if let Some(w) = wbudowana {
        return Ok(w);
    }
    if *indeks >= argv.len() || wyglada_na_opcje(&argv[*indeks]) {
        let komunikat = format!("argument {opcja}: expected one argument");
        return Err(match polecenie {
            Some(p) => blad_argumentow_pod(prog, p, szerokosc, &komunikat),
            None => blad_argumentow_main(prog, szerokosc, &komunikat),
        });
    }
    let w = argv[*indeks].clone();
    *indeks += 1;
    Ok(w)
}

#[derive(Debug)]
enum Polecenie {
    Start(ArgumentyStart),
    Dodaj(ArgumentyDodaj),
    Pomin(ArgumentyPomin),
    Sprawdz { plik: PathBuf },
    Wynik { plik: PathBuf },
}

fn parsuj_cli(argv: &[String], prog: &str, szerokosc: usize) -> Result<Polecenie, WynikMain> {
    let mut plik = plik_domyslny();
    let mut indeks = 0usize;
    let mut extras: Vec<String> = Vec::new();
    let mut podkomenda: Option<&'static str> = None;
    let opcje_glowne = [("--help", false), ("--plik", true)];
    while indeks < argv.len() {
        let arg = argv[indeks].clone();
        indeks += 1;
        if arg == "--" {
            if indeks < argv.len() {
                let token = argv[indeks].clone();
                indeks += 1;
                match token.as_str() {
                    "start" => {
                        podkomenda = Some("start");
                        break;
                    }
                    "dodaj" => {
                        podkomenda = Some("dodaj");
                        break;
                    }
                    "pomin" => {
                        podkomenda = Some("pomin");
                        break;
                    }
                    "sprawdz" => {
                        podkomenda = Some("sprawdz");
                        break;
                    }
                    "wynik" => {
                        podkomenda = Some("wynik");
                        break;
                    }
                    inne => {
                        return Err(blad_argumentow_main(
                            prog,
                            szerokosc,
                            &format!(
                                "argument polecenie: invalid choice: {} (choose from 'start', 'dodaj', 'pomin', 'sprawdz', 'wynik')",
                                system::repr_napisu(inne)
                            ),
                        ));
                    }
                }
            }
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Err(WynikMain::Pomoc {
                tekst: pomoc_glowna(prog, szerokosc),
            });
        }
        if arg.starts_with("--") {
            let dopasowanie = match dopasuj_dluga(&arg, &opcje_glowne) {
                Ok(d) => d,
                Err(k) => return Err(blad_argumentow_main(prog, szerokosc, &k)),
            };
            match dopasowanie {
                Some(("--help", wbudowana)) => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentow_main(
                            prog,
                            szerokosc,
                            &format!("argument --help: ignored explicit argument {}", system::repr_napisu(&w)),
                        ));
                    }
                    return Err(WynikMain::Pomoc {
                        tekst: pomoc_glowna(prog, szerokosc),
                    });
                }
                Some(("--plik", wbudowana)) => {
                    let wartosc = wartosc_opcji(argv, &mut indeks, wbudowana, "--plik", prog, None, szerokosc)?;
                    plik = system::pathlib(OsStr::new(&wartosc));
                }
                _ => extras.push(arg),
            }
            continue;
        }
        if arg.starts_with('-') && wyglada_na_opcje(&arg) {
            extras.push(arg);
            continue;
        }
        match arg.as_str() {
            "start" => {
                podkomenda = Some("start");
                break;
            }
            "dodaj" => {
                podkomenda = Some("dodaj");
                break;
            }
            "pomin" => {
                podkomenda = Some("pomin");
                break;
            }
            "sprawdz" => {
                podkomenda = Some("sprawdz");
                break;
            }
            "wynik" => {
                podkomenda = Some("wynik");
                break;
            }
            inne => {
                return Err(blad_argumentow_main(
                    prog,
                    szerokosc,
                    &format!(
                        "argument polecenie: invalid choice: {} (choose from 'start', 'dodaj', 'pomin', 'sprawdz', 'wynik')",
                        system::repr_napisu(inne)
                    ),
                ));
            }
        }
    }
    let Some(polecenie) = podkomenda else {
        return Err(blad_argumentow_main(
            prog,
            szerokosc,
            "the following arguments are required: polecenie",
        ));
    };
    let reszta = &argv[indeks..];
    let mut extras_pod: Vec<String> = Vec::new();
    let wynik = match polecenie {
        "start" => {
            let opcje = [
                ("--help", false),
                ("--zlecenie", true),
                ("--ile", true),
                ("--kategorie", true),
                ("--zrodla", true),
                ("--min-zrodel", true),
                ("--material", true),
                ("--min-procent", true),
                ("--od-nowa", false),
            ];
            let mut zlecenie: Option<String> = None;
            let mut ile: Option<String> = None;
            let mut kategorie: Option<String> = None;
            let mut zrodla: Option<String> = None;
            let mut min_zrodel: Option<i64> = None;
            let mut material: Option<String> = None;
            let mut min_procent: Option<f64> = None;
            let mut od_nowa = false;
            let mut i = 0usize;
            while i < reszta.len() {
                let token = reszta[i].clone();
                i += 1;
                if token == "-h" || token == "--help" {
                    return Err(WynikMain::Pomoc {
                        tekst: pomoc_pod(prog, "start", szerokosc),
                    });
                }
                if token == "--" {
                    extras_pod.extend(reszta[i..].iter().cloned());
                    break;
                }
                if token.starts_with("--") {
                    let dopasowanie = match dopasuj_dluga(&token, &opcje) {
                        Ok(d) => d,
                        Err(k) => return Err(blad_argumentow_pod(prog, "start", szerokosc, &k)),
                    };
                    match dopasowanie {
                        Some((opcja, wbudowana)) => {
                            let wymaga = opcje.iter().find(|(n, _)| *n == opcja).is_some_and(|(_, w)| *w);
                            if !wymaga {
                                if let Some(w) = wbudowana {
                                    return Err(blad_argumentow_pod(
                                        prog,
                                        "start",
                                        szerokosc,
                                        &format!(
                                            "argument {opcja}: ignored explicit argument {}",
                                            system::repr_napisu(&w)
                                        ),
                                    ));
                                }
                                match opcja {
                                    "--help" => {
                                        return Err(WynikMain::Pomoc {
                                            tekst: pomoc_pod(prog, "start", szerokosc),
                                        });
                                    }
                                    "--od-nowa" => od_nowa = true,
                                    _ => {}
                                }
                                continue;
                            }
                            let wartosc =
                                wartosc_opcji(reszta, &mut i, wbudowana, opcja, prog, Some("start"), szerokosc)?;
                            match opcja {
                                "--zlecenie" => zlecenie = Some(wartosc),
                                "--ile" => ile = Some(wartosc),
                                "--kategorie" => kategorie = Some(wartosc),
                                "--zrodla" => zrodla = Some(wartosc),
                                "--min-zrodel" => match parsuj::<i64>(&wartosc) {
                                    Some(v) => min_zrodel = Some(v),
                                    None => {
                                        return Err(blad_argumentow_pod(
                                            prog,
                                            "start",
                                            szerokosc,
                                            &format!(
                                                "argument --min-zrodel: invalid int value: {}",
                                                system::repr_napisu(&wartosc)
                                            ),
                                        ));
                                    }
                                },
                                "--material" => material = Some(wartosc),
                                "--min-procent" => match parsuj::<f64>(&wartosc) {
                                    Some(v) => min_procent = Some(v),
                                    None => {
                                        return Err(blad_argumentow_pod(
                                            prog,
                                            "start",
                                            szerokosc,
                                            &format!(
                                                "argument --min-procent: invalid float value: {}",
                                                system::repr_napisu(&wartosc)
                                            ),
                                        ));
                                    }
                                },
                                _ => {}
                            }
                        }
                        None => extras_pod.push(token),
                    }
                    continue;
                }
                if token.starts_with('-') && wyglada_na_opcje(&token) {
                    extras_pod.push(token);
                    continue;
                }
                extras_pod.push(token);
            }
            let mut brak: Vec<&str> = Vec::new();
            if zlecenie.is_none() {
                brak.push("--zlecenie");
            }
            if ile.is_none() {
                brak.push("--ile");
            }
            if kategorie.is_none() {
                brak.push("--kategorie");
            }
            if zrodla.is_none() {
                brak.push("--zrodla");
            }
            if !brak.is_empty() {
                return Err(blad_argumentow_pod(
                    prog,
                    "start",
                    szerokosc,
                    &format!("the following arguments are required: {}", brak.join(", ")),
                ));
            }
            Polecenie::Start(ArgumentyStart {
                plik,
                zlecenie: zlecenie.unwrap_or_default(),
                ile: ile.unwrap_or_default(),
                kategorie: kategorie.unwrap_or_default(),
                zrodla: zrodla.unwrap_or_default(),
                min_zrodel,
                material,
                min_procent,
                od_nowa,
            })
        }
        "dodaj" => {
            let opcje = [
                ("--help", false),
                ("--kategoria", true),
                ("--sklep", true),
                ("--model", true),
                ("--link", true),
                ("--cena", true),
                ("--sklad", true),
                ("--rozmiar", true),
                ("--kolor", true),
                ("--widziane", false),
                ("--z-pliku", true),
            ];
            let mut pola: [Option<String>; 7] = std::array::from_fn(|_| None);
            let mut kolor: Option<String> = Some(String::new());
            let mut widziane = false;
            let mut z_pliku: Option<PathBuf> = None;
            let mut i = 0usize;
            while i < reszta.len() {
                let token = reszta[i].clone();
                i += 1;
                if token == "-h" || token == "--help" {
                    return Err(WynikMain::Pomoc {
                        tekst: pomoc_pod(prog, "dodaj", szerokosc),
                    });
                }
                if token == "--" {
                    extras_pod.extend(reszta[i..].iter().cloned());
                    break;
                }
                if token.starts_with("--") {
                    let dopasowanie = match dopasuj_dluga(&token, &opcje) {
                        Ok(d) => d,
                        Err(k) => return Err(blad_argumentow_pod(prog, "dodaj", szerokosc, &k)),
                    };
                    match dopasowanie {
                        Some((opcja, wbudowana)) => {
                            let wymaga = opcje.iter().find(|(n, _)| *n == opcja).is_some_and(|(_, w)| *w);
                            if !wymaga {
                                if let Some(w) = wbudowana {
                                    return Err(blad_argumentow_pod(
                                        prog,
                                        "dodaj",
                                        szerokosc,
                                        &format!(
                                            "argument {opcja}: ignored explicit argument {}",
                                            system::repr_napisu(&w)
                                        ),
                                    ));
                                }
                                match opcja {
                                    "--help" => {
                                        return Err(WynikMain::Pomoc {
                                            tekst: pomoc_pod(prog, "dodaj", szerokosc),
                                        });
                                    }
                                    "--widziane" => widziane = true,
                                    _ => {}
                                }
                                continue;
                            }
                            let wartosc =
                                wartosc_opcji(reszta, &mut i, wbudowana, opcja, prog, Some("dodaj"), szerokosc)?;
                            if let Some(idx) = POLA.iter().position(|p| format!("--{p}") == opcja) {
                                pola[idx] = Some(wartosc);
                            } else if opcja == "--kolor" {
                                kolor = Some(wartosc);
                            } else if opcja == "--z-pliku" {
                                z_pliku = Some(system::pathlib(OsStr::new(&wartosc)));
                            }
                        }
                        None => extras_pod.push(token),
                    }
                    continue;
                }
                if token.starts_with('-') && wyglada_na_opcje(&token) {
                    extras_pod.push(token);
                    continue;
                }
                extras_pod.push(token);
            }
            Polecenie::Dodaj(ArgumentyDodaj {
                plik,
                z_pliku,
                pola,
                kolor,
                widziane,
            })
        }
        "pomin" => {
            let opcje = [("--help", false), ("--zrodlo", true), ("--powod", true)];
            let mut zrodlo: Option<String> = None;
            let mut powod: Option<String> = None;
            let mut i = 0usize;
            while i < reszta.len() {
                let token = reszta[i].clone();
                i += 1;
                if token == "-h" || token == "--help" {
                    return Err(WynikMain::Pomoc {
                        tekst: pomoc_pod(prog, "pomin", szerokosc),
                    });
                }
                if token == "--" {
                    extras_pod.extend(reszta[i..].iter().cloned());
                    break;
                }
                if token.starts_with("--") {
                    let dopasowanie = match dopasuj_dluga(&token, &opcje) {
                        Ok(d) => d,
                        Err(k) => return Err(blad_argumentow_pod(prog, "pomin", szerokosc, &k)),
                    };
                    match dopasowanie {
                        Some((opcja, wbudowana)) => {
                            let wymaga = opcje.iter().find(|(n, _)| *n == opcja).is_some_and(|(_, w)| *w);
                            if !wymaga {
                                if let Some(w) = wbudowana {
                                    return Err(blad_argumentow_pod(
                                        prog,
                                        "pomin",
                                        szerokosc,
                                        &format!(
                                            "argument {opcja}: ignored explicit argument {}",
                                            system::repr_napisu(&w)
                                        ),
                                    ));
                                }
                                if opcja == "--help" {
                                    return Err(WynikMain::Pomoc {
                                        tekst: pomoc_pod(prog, "pomin", szerokosc),
                                    });
                                }
                                continue;
                            }
                            let wartosc =
                                wartosc_opcji(reszta, &mut i, wbudowana, opcja, prog, Some("pomin"), szerokosc)?;
                            match opcja {
                                "--zrodlo" => zrodlo = Some(wartosc),
                                "--powod" => powod = Some(wartosc),
                                _ => {}
                            }
                        }
                        None => extras_pod.push(token),
                    }
                    continue;
                }
                if token.starts_with('-') && wyglada_na_opcje(&token) {
                    extras_pod.push(token);
                    continue;
                }
                extras_pod.push(token);
            }
            let mut brak: Vec<&str> = Vec::new();
            if zrodlo.is_none() {
                brak.push("--zrodlo");
            }
            if powod.is_none() {
                brak.push("--powod");
            }
            if !brak.is_empty() {
                return Err(blad_argumentow_pod(
                    prog,
                    "pomin",
                    szerokosc,
                    &format!("the following arguments are required: {}", brak.join(", ")),
                ));
            }
            Polecenie::Pomin(ArgumentyPomin {
                plik,
                zrodlo: zrodlo.unwrap_or_default(),
                powod: powod.unwrap_or_default(),
            })
        }
        "sprawdz" | "wynik" => {
            let mut i = 0usize;
            while i < reszta.len() {
                let token = reszta[i].clone();
                i += 1;
                if token == "-h" || token == "--help" {
                    return Err(WynikMain::Pomoc {
                        tekst: pomoc_pod(prog, polecenie, szerokosc),
                    });
                }
                if token == "--" {
                    extras_pod.extend(reszta[i..].iter().cloned());
                    break;
                }
                if token.starts_with('-') && wyglada_na_opcje(&token) {
                    extras_pod.push(token);
                    continue;
                }
                extras_pod.push(token);
            }
            if polecenie == "sprawdz" {
                Polecenie::Sprawdz { plik }
            } else {
                Polecenie::Wynik { plik }
            }
        }
        _ => unreachable!(),
    };
    extras.extend(extras_pod);
    if !extras.is_empty() {
        return Err(blad_argumentow_main(
            prog,
            szerokosc,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(wynik)
}

pub fn main_z_przerwaniem(
    argv: &[String],
    prog: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, Blad> {
    let szerokosc = szerokosc_terminala();
    let polecenie = match parsuj_cli(argv, prog, szerokosc) {
        Ok(p) => p,
        Err(wynik) => return Ok(wynik),
    };
    let wynik: Result<(String, i32), Blad> = match polecenie {
        Polecenie::Start(a) => start(&a).map(|t| (t, 0)),
        Polecenie::Dodaj(a) => dodaj(&a),
        Polecenie::Pomin(a) => pomin(&a).map(|t| (t, 0)),
        Polecenie::Sprawdz { plik } => sprawdz_z_przerwaniem(&plik, przerwanie),
        Polecenie::Wynik { plik } => wynik(&plik).map(|t| (t, 0)),
    };
    match wynik {
        Ok((tekst, kod)) => Ok(WynikMain::Kod {
            kod,
            stdout: format!("{tekst}\n"),
            stderr: String::new(),
        }),
        Err(e) if jest_blad_listy(&e) => Ok(WynikMain::Kod {
            kod: 1,
            stdout: String::new(),
            stderr: format!("Błąd: {e}\n"),
        }),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn plan_testowy() -> Value {
        json!({
            "zlecenie": "30/40 opcji, męskie L, basic z bawełny",
            "ile": [2, 3],
            "kategorie": ["longsleeve", "koszulka"],
            "zrodla": ["Zalando", "Reserved"],
            "min_zrodel": 2,
            "material": {"wlokno": "bawelna", "min": 95.0},
            "pozycje": [
                {"kategoria": "longsleeve", "sklep": "Zalando", "model": "Model A", "link": "https://z.example/a",
                 "linki": ["https://z.example/a"], "cena": "59,90 zł", "sklad": "100% bawełna", "rozmiar": "L",
                 "kolory": [], "widziane": false},
                {"kategoria": "koszulka", "sklep": "Reserved", "model": "Model B", "link": "https://r.example/b",
                 "linki": ["https://r.example/b"], "cena": "39,90 zł", "sklad": "100% bawełna", "rozmiar": "L",
                 "kolory": ["czarny"], "widziane": true}
            ],
            "pominiete": {},
            "sprawdzone": null,
            "utworzono": "2026-12-21T18:00:00+00:00"
        })
    }

    #[test]
    fn normalizacja_grupy_i_sklad() {
        assert_eq!(bez_ogonkow("ŁÓDŹ Żółć"), "lodz zolc");
        assert_eq!(plasko("  Koszulka—Basic! "), "koszulka basic");
        assert_eq!(klucz_sklepu("www.zalando.pl"), "zalando");
        assert_eq!(grupa("Pull&Bear"), "Inditex");
        assert_eq!(grupa("zara.com"), "Inditex");
        assert_eq!(grupa("Zalando"), "zalando");
        assert_eq!(klucz_modelu("Koszulka basic czarna L", "czarny"), "koszulka basic");
        assert_eq!(wlokno("cotton"), "bawelna");
        assert_eq!(wlokno("bawelna"), "bawelna");
        assert_eq!(wlokno("x"), "");
        let sklad = sklad_procenty("95% bawełna, 5% elastan");
        assert_eq!(max_sklad(&sklad, "bawelna"), 95.0);
        assert_eq!(max_sklad(&sklad, "elastan"), 5.0);
        let sklad2 = sklad_procenty("Bawełna 60% Poliester 40%");
        assert_eq!(max_sklad(&sklad2, "bawelna"), 60.0);
        assert_eq!(max_sklad(&sklad2, "poliester"), 40.0);
        assert!(sklad_procenty("-30% taniej, darmowa dostawa").is_empty());
        assert_eq!(sklad_procenty("Materiał: 100 % Cotton")[0].0, "bawelna");
    }

    #[test]
    fn tekst_strony_i_zakres_granice() {
        let strona = "<p>60% bawe\\u0142na &amp; 40% poliester</p>";
        let tekst = tekst_strony(strona);
        assert_eq!(tekst, " 60% bawełna & 40% poliester ");
        let sklad = sklad_procenty(&tekst);
        assert_eq!(max_sklad(&sklad, "bawelna"), 60.0);
        assert_eq!(max_sklad(&sklad, "poliester"), 40.0);
        assert_eq!(tekst_strony("&#322;&#x105;"), "łą");
        assert_eq!(tekst_strony("&notit;"), "¬it;");
        assert_eq!(
            tekst_strony("&notin; &NotEqualTilde; &Aacute &Aacute; &CounterClockwiseContourIntegral;"),
            "∉ ≂̸ Á Á ∳"
        );
        assert_eq!(
            tekst_strony("&#x1F600; &#0; &#1; &#x81; &#x110000; &#xD800; &#13; &#x7f;"),
            "😀 \u{fffd}  \u{81} \u{fffd} \u{fffd} \r "
        );
        assert_eq!(zakres("30-40").unwrap(), (30, Some(40)));
        assert_eq!(zakres(" 12 do 15 ").unwrap(), (12, Some(15)));
        assert_eq!(zakres("5").unwrap(), (5, None));
        let blad = zakres("0").unwrap_err();
        assert_eq!(blad.to_string(), "--ile: zły zakres '0'");
        let blad = zakres("abc").unwrap_err();
        assert_eq!(blad.to_string(), "--ile: 'abc' to nie liczba ani zakres (np. 30-40)");
        assert_eq!(lista_z_przecinkow("a; b\na, B"), vec!["a".to_owned(), "b".to_owned()]);
    }

    #[test]
    fn plan_zapis_odczyt_i_podpis() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("out").join("lista-wyboru.json");
        let plan = plan_testowy();
        zapisz(&plik, &plan).unwrap();
        let tekst = fs::read_to_string(&plik).unwrap();
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert!(tekst.starts_with(&format!("{{{nl}  \"zlecenie\": \"30/40 opcji")));
        assert!(tekst.ends_with(nl));
        let wczytany = wczytaj(&plik).unwrap();
        assert_eq!(wczytany, plan);
        let podpis1 = podpis(&plan).unwrap();
        assert_eq!(podpis1.len(), 16);
        let mut zmieniony = plan.clone();
        zmieniony["pozycje"][0]["cena"] = json!("49,90 zł");
        assert_ne!(podpis(&zmieniony).unwrap(), podpis1);
        assert_eq!(kategoria_planu(&plan, "Longsleevy").unwrap(), "longsleeve");
        assert!(
            kategoria_planu(&plan, "kurtka")
                .unwrap_err()
                .to_string()
                .contains("kategorie z zamówienia")
        );
        assert_eq!(opis_materialu(&plan["material"]).unwrap(), "co najmniej 95% bawełny");
        assert_eq!(
            stempel(&plan).unwrap(),
            "Lista sprawdzona: 2 pozycji, 2 sklepów, kategorie: longsleeve 1, koszulka 1."
        );
        let brak = wczytaj(&t.sciezka().join("nie-ma.json")).unwrap_err();
        assert!(brak.to_string().starts_with("brak planu "));
        let zly = t.sciezka().join("zly.json");
        fs::write(&zly, "to nie json").unwrap();
        let blad = wczytaj(&zly).unwrap_err();
        assert!(blad.to_string().contains("nie jest poprawnym JSON: Expecting value"));
        let blad = parsuj_json("to nie json").unwrap_err();
        assert_eq!(blad.to_string(), "Expecting value: line 1 column 1 (char 0)");
        let blad = parsuj_json("[1,]").unwrap_err();
        assert_eq!(blad.to_string(), "Expecting value: line 1 column 4 (char 3)");
        let blad = parsuj_json("{\"a\":1,}").unwrap_err();
        assert_eq!(
            blad.to_string(),
            "Expecting property name enclosed in double quotes: line 1 column 8 (char 7)"
        );
        let blad = parsuj_json("\"a\\q\"").unwrap_err();
        assert_eq!(blad.to_string(), "Invalid \\escape: line 1 column 3 (char 2)");
        let zly_utf = t.sciezka().join("zly-utf.json");
        fs::write(&zly_utf, b"{\"a\": \"\xff\"}").unwrap();
        let blad = wczytaj(&zly_utf).unwrap_err();
        assert!(blad.to_string().contains("'utf-8' codec can't decode byte 0xff"));
    }

    #[test]
    fn ponowne_dodanie_modelu_poprawia_sklad() {
        let mut plan = plan_testowy();
        let mut dodaj = |sklep: &str, model: &str, link: &str, kolor: &str, sklad: &str, widziane: bool| {
            let poz = json!({
                "kategoria": "koszulka", "sklep": sklep, "model": model, "link": link, "cena": "59,90 zł",
                "sklad": sklad, "rozmiar": "L", "kolor": kolor, "widziane": widziane
            });
            let tekst = dodaj_jedna(&mut plan, poz.as_object().unwrap()).unwrap();
            (tekst, plan["pozycje"].clone())
        };
        let nowy = "97% bawełna, 3% elastan";
        let (tekst, pozycje) = dodaj("Zalando", "Model A", "https://z.example/a", "", nowy, true);
        assert_eq!(pozycje[0]["sklad"], nowy);
        assert_eq!(pozycje[0]["widziane"], true);
        assert!(tekst.contains(nowy), "{tekst}");
        // skład, którego nikt nie widział, nie dziedziczy potwierdzenia po poprzednim
        let (_, pozycje) = dodaj("Reserved", "Model B", "https://r.example/b", "czarny", nowy, false);
        assert_eq!(pozycje[1]["sklad"], nowy);
        assert_eq!(pozycje[1]["widziane"], false);
        // ten sam skład: potwierdzenie zostaje
        let (tekst, pozycje) = dodaj("Zalando", "Model A", "https://z.example/a", "", nowy, false);
        assert_eq!(pozycje[0]["widziane"], true);
        assert!(tekst.contains("nic nowego"), "{tekst}");
    }

    #[test]
    fn ocena_z_bez_sieci_i_granice() {
        let plan = plan_testowy();
        let stany = vec![
            ("ok".to_owned(), "HTTP 200".to_owned(), "<p>100% bawełna</p>".to_owned()),
            (
                "blokuje".to_owned(),
                "HTTP 403 (sklep blokuje skrypty)".to_owned(),
                String::new(),
            ),
        ];
        let (wiersze, uwagi) = ocena_z(&plan, &stany).unwrap();
        assert!(wiersze.iter().all(|(_, ok, _)| *ok), "{wiersze:?} {uwagi:?}");
        assert!(uwagi.is_empty());
        let stany_zle = vec![
            ("martwy".to_owned(), "HTTP 404".to_owned(), String::new()),
            (
                "ok".to_owned(),
                "HTTP 200".to_owned(),
                "<p>60% bawełna, 40% poliester</p>".to_owned(),
            ),
        ];
        let (wiersze, uwagi) = ocena_z(&plan, &stany_zle).unwrap();
        assert!(
            wiersze
                .iter()
                .any(|(w, ok, s)| w == "Działający link każdej pozycji" && !*ok && s.contains("nie działa: #1"))
        );
        assert!(uwagi.iter().any(|u| u.contains("skład nie zgadza się ze stroną")));
        assert_eq!(
            ocena_statusu(
                200,
                "https://sklep.example/p/1",
                "https://sklep.example/",
                String::new()
            )
            .1,
            "przekierowuje na stronę główną (produktu nie ma)"
        );
        assert_eq!(
            ocena_statusu(
                403,
                "https://sklep.example/p/1",
                "https://sklep.example/p/1",
                String::new()
            )
            .0,
            "blokuje"
        );
        assert_eq!(
            ocena_statusu(
                404,
                "https://sklep.example/p/1",
                "https://sklep.example/p/1",
                String::new()
            ),
            ("martwy".to_owned(), "HTTP 404".to_owned(), String::new())
        );
        assert_eq!(
            charset_z_naglowka(Some("text/html; charset=\"ISO-8859-1\"")),
            "iso-8859-1"
        );
        assert_eq!(dekoduj_tekst(b"x", "nie-ma"), None);
        assert_eq!(dekoduj_tekst(b"za\xf3\xb3\xe6", "iso-8859-1").unwrap(), "zaó³æ");
        assert_eq!(dekoduj_tekst(b"x\x81\x80", "windows-1252").unwrap(), "x\u{fffd}€");
        assert_eq!(
            dekoduj_tekst(b"Za\xbf\xf3\xb3\xe6 g\xea\xb6l\xb1 ja\xbc\xf1", "ISO-8859-2").unwrap(),
            "Zażółć gęślą jaźń"
        );
        assert_eq!(
            dekoduj_tekst(b"Za\xbf\xf3\xb3\xe6 g\xea\x9cl\xb9 ja\x9f\xf1", "windows-1250").unwrap(),
            "Zażółć gęślą jaźń"
        );
        assert_eq!(dekoduj_tekst(b"\xb3\xa3", "latin2").unwrap(), "łŁ");
    }

    #[test]
    fn przerwanie_sprawdz_i_status() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("plan.json");
        zapisz(&plik, &plan_testowy()).unwrap();
        let przed = fs::read(&plik).unwrap();
        let mut wolania = 0;
        let mut przerwanie = || {
            wolania += 1;
            if wolania >= 1 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        let blad = sprawdz_z_przerwaniem(&plik, &mut przerwanie).unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
        assert_eq!(fs::read(&plik).unwrap(), przed);
        let mut przerwanie2 = || Err(io::Error::from(io::ErrorKind::Interrupted));
        let blad = status_linku_z_przerwaniem("https://sklep.example/p/1", TIMEOUT, &mut przerwanie2).unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
    }

    #[test]
    fn cli_pomoc_bledy_i_start() {
        let mut bez = || Ok(());
        let pomoc = main_z_przerwaniem(&["--help".to_owned()], "jarvo skrypt lista", &mut bez).unwrap();
        match pomoc {
            WynikMain::Pomoc { tekst } => {
                assert!(tekst.starts_with("usage: jarvo skrypt lista [-h] [--plik PLIK] {start,dodaj,pomin,sprawdz,wynik}\n                          ...\n\nLista do wyboru: plan, pozycje, sprawdzenie, wynik ze stemplem.\n"));
                assert!(tekst.ends_with("  --plik PLIK           plan listy (domyślnie out/lista-wyboru.json)\n"));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let blad = main_z_przerwaniem(&[], "jarvo skrypt lista", &mut bez).unwrap();
        match blad {
            WynikMain::BladArgumentow { tekst } => {
                assert!(
                    tekst.ends_with("jarvo skrypt lista: error: the following arguments are required: polecenie\n")
                );
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let t = Katalog::nowy();
        let plik = t.sciezka().join("plan.json");
        let argv = vec![
            "--plik".to_owned(),
            plik.to_string_lossy().into_owned(),
            "start".to_owned(),
            "--zlecenie".to_owned(),
            "lista".to_owned(),
            "--ile".to_owned(),
            "5".to_owned(),
            "--kategorie".to_owned(),
            "buty".to_owned(),
            "--zrodla".to_owned(),
            "Zalando".to_owned(),
        ];
        let wynik = main_z_przerwaniem(&argv, "jarvo skrypt lista", &mut bez).unwrap();
        match wynik {
            WynikMain::Kod { kod, stdout, stderr } => {
                assert_eq!(kod, 0, "{stderr}");
                assert!(stdout.contains("Plan zapisany:"));
                assert!(stderr.is_empty());
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let plan = wczytaj(&plik).unwrap();
        assert_eq!(plan["min_zrodel"], json!(3));
        assert!(plan["material"].is_null());
    }
}
