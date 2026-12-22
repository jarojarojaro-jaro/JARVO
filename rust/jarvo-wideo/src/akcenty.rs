//! Wspólna miara akcentu mowy z `jarvo skrypt typografia`: odchylenie głośności od mediany (MAD) i waga słowa.
//! Używa jej `jarvo skrypt klipy` (zbliżenia na akcentach); `jarvo skrypt typografia` skorzysta z tego samego modułu.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

/// Końcówki zdania z `jarvo skrypt typografia`.
pub(crate) const INTERP_KONIEC: [&str; 4] = [".", "!", "?", "…"];

pub(crate) static STOP: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "a aby ale albo ani az aż bo by być byc byl był byla była bylo było by co czy dla do gdy gdzie go i ich im ja jak \
     jaki jako je jego jej jest jestem jestes jesteś jeszcze juz już ku ma mam mi mnie mu na nad nam nas nawet niech \
     nim o od on ona one oni ono oraz po pod przez przy sa są się sie sobie tak tam te tego tej ten to tu ty tylko tym \
     u w we wiec więc z za ze że ze żeby zeby \
     the a an and or but of to in on at for from with by is are was were be been am it its this that these those \
     you your i me my we our he she they them his her their do does did so if as just than then there here"
        .split_whitespace()
        .collect()
});

pub(crate) static LICZEBNIKI: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "pół półtora jeden jedna jedno dwa dwie dwóch trzy trzech cztery czterech pięć sześć siedem osiem dziewięć dziesięć \
     jedenaście dwanaście piętnaście dwadzieścia trzydzieści czterdzieści pięćdziesiąt sto dwieście trzysta pięćset \
     tysiąc tysiące tysięcy milion miliony milionów miliard miliardy miliardów \
     one two three four five ten twenty fifty hundred thousand million billion"
        .split_whitespace()
        .collect()
});

static RE_LICZBA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d|%|zł|\$|€").expect("wzorzec liczby w słowie"));

pub(crate) fn czyste(slowo: &str) -> String {
    slowo
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || matches!(*c, '%' | '$' | '€'))
        .collect()
}

/// Odchylenie od typowej głośności mówcy (mediana, MAD): +2 = wyraźnie głośniej niż zwykle.
pub(crate) fn z_glosnosci(db: &[f64]) -> Vec<f64> {
    if db.is_empty() {
        return Vec::new();
    }
    let mut s = db.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let med = s[s.len() / 2];
    let mut odchylenia: Vec<f64> = db.iter().map(|x| (x - med).abs()).collect();
    odchylenia.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mad_raw = odchylenia[odchylenia.len() / 2];
    let mad = if mad_raw == 0.0 { 1.0 } else { mad_raw };
    db.iter()
        .map(|x| crate::edytor::zaokraglij((x - med) / (1.4826 * mad), 2))
        .collect()
}

/// Waga przed zaokrągleniem: słowo funkcyjne 0, treść 1, plus głośność, długość, liczby, koniec zdania.
pub(crate) fn wynik_slowa(tekst: &str, z: f64, ostatnie_w_zdaniu: bool) -> f64 {
    let c = czyste(tekst);
    if STOP.contains(c.as_str()) {
        return if z >= 1.6 { 1.0 } else { 0.0 };
    }
    let mut s = 1.0f64;
    if z >= 1.0 {
        s += 1.0;
    }
    if z >= 2.0 {
        s += 1.0;
    }
    if c.chars().count() >= 7 {
        s += 0.5;
    }
    let lower = tekst.to_lowercase();
    if RE_LICZBA.is_match(&lower) {
        s += 1.5;
    } else if LICZEBNIKI.contains(c.as_str()) {
        s += 0.8;
    }
    let przyciete = tekst.trim_end();
    if przyciete.ends_with('!') {
        s += 1.0;
    }
    if przyciete.ends_with('?') {
        s += 0.8;
    }
    if ostatnie_w_zdaniu {
        s += 0.6;
    }
    s
}
