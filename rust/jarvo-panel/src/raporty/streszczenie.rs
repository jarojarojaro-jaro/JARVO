//! Streszczenie raportu rutyny: odczyt zapisu crona, blok `SEDNO:` / punkty, heurystyka treści i zapis JSON.

use std::collections::HashSet;
use std::sync::LazyLock;

use jarvo_fundament::json::{dumps, parsuj};
use jarvo_fundament::system::{py_isspace, py_split, py_strip};
use jarvo_fundament::tekst::linie as linie_py;
use regex::Regex;
use serde_json::{Map, Value};

pub(super) const WERSJA: i64 = 2;

/// Zapis Hermesa, gdy model skończył turę bez tekstu.
const BEZ_ODPOWIEDZI: &str = "(No response generated)";
const PUNKTY_MAKS: usize = 3;
const SEDNO_MAKS: usize = 160;
const WARTOSC_MAKS: usize = 48;
const PYTANIA_MAKS: usize = 10;
const SKROT_MAKS: usize = 320;

/// Wyłącznie jawny licznik, godzina sprawdzenia lub odliczanie. Liczby w punktach,
/// kwotach i terminach pozostają częścią wyniku.
static POMIAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        ^(?:pomiary|measurements):\s*(\d+)$
        |^(?:godzina\ (?:pomiaru|sprawdzenia):|sprawdzono\ o|checked\ at|measurement\ time:)\s*
            ((?:[01]?\d|2[0-3]):[0-5]\d(?::[0-5]\d)?)$
        |\((?:zostało|pozostało|remaining)\ (\d+)\ h\)",
    )
    .unwrap()
});

fn stala_czesc(linia: &str) -> (&str, Option<&str>) {
    let Some(c) = POMIAR.captures(linia) else {
        return (linia, None);
    };
    let m = c.iter().skip(1).flatten().next().expect("wartość pomiaru");
    (&linia[..m.start()], Some(&linia[m.end()..]))
}

pub(super) fn ten_sam_wynik(stary: &str, nowy: &str) -> bool {
    stary == nowy || stary.lines().map(stala_czesc).eq(nowy.lines().map(stala_czesc))
}

static NAGLOWEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^# Cron Job: (.+)$").unwrap());
static STATUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\*\*Status:\*\* (.*)$").unwrap());

static BLOK_SEDNO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^SEDNO[\s\x1c-\x1f]*:[\s\x1c-\x1f]*(.+)$").unwrap());
static BLOK_PUNKT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[•-][\s\x1c-\x1f]*([^:]{1,60}?)[\s\x1c-\x1f]*:[\s\x1c-\x1f]*(.+)$").unwrap());
static LISTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s\x1c-\x1f]*(?:[-*•]|\d{1,2}[.)])[\s\x1c-\x1f]+(.*)$").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\((?:[^()\s\x1c-\x1f]|\([^()\s\x1c-\x1f]*\))+\)").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<?https?://[^\s\x1c-\x1f>)]+>?").unwrap());
static IDENTYFIKATOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x60[0-9a-f]{6,}\x60|(?:[BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})(?:/\d+)?|t_[0-9a-f]{6,})").unwrap()
});
static EMOJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\u{2300}-\u{23ff}\u{2460}-\u{27bf}\u{2900}-\u{2bff}\u{1F000}-\u{1FAFF}\u{fe0f}\u{200d}\u{20e3}]")
        .unwrap()
});
static ETYKIETA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<e>[\p{L}\p{Nl}\p{No}][^:()]{0,40}?)[\s\x1c-\x1f]*(?:\((?P<n>[^()]*)\)[^:()]{0,24})?:(?:[\s\x1c-\x1f]+(?P<w>.*))?$",
    )
    .unwrap()
});
static JEDNOSTKA_CZASU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\d+[\s\x1c-\x1f]*(?:h|godz|min|dni|dzie|tydz)").unwrap());
static DECYZJE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:czeka na ciebie(?:[^\p{L}\p{N}_].*)?|decyzj[ae](?:[\s\x1c-\x1f]+dla[\s\x1c-\x1f]+.+)?|do decyzji|pytani[ae](?:[\s\x1c-\x1f]+do[\s\x1c-\x1f]+.+)?)$",
    )
    .unwrap()
});
static TYTUL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:raport|brief|przegląd|podsumowanie|tydzień floty|dzień dobry|cześć|hej)(?:[^\p{L}\p{N}_]|$)")
        .unwrap()
});
static SUKCES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)✅|(?:^|[^\p{L}\p{N}_])(?:gotowe|zrobione|domknięt[\p{L}\p{N}_]*|zamknięt[\p{L}\p{N}_]*|bez (?:zmian|problemów|błędów)|wszystko działa)",
    )
    .unwrap()
});
static PROBLEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:awaria|błąd|problem|nie działa)").unwrap());
static ODNOSNIK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]*\(z [BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})/\d+\)").unwrap());

static JAK_ODPISAC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(?:odpowiedz|odpisz|reply) (?:np\.|e\.g\.)").unwrap());
static W_NAWIASIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^()]*\)").unwrap());

static BEZ_MD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*|__").unwrap());
static HASH_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\s\x1c-\x1f]*(?:#+|>)[\s\x1c-\x1f]*").unwrap());
static BEZ_MARKDOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*|__|\x60").unwrap());
static NAWIAS_Z: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([\s\x1c-\x1f]*(?:z[\s\x1c-\x1f]*)?\)").unwrap());
static SPACJE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]+").unwrap());
static KROPKA_SRODEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:[\s\x1c-\x1f]*·[\s\x1c-\x1f]*){2,}").unwrap());
static SPACJE_PRZED_INTERPUNKCJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]+([.,;:!?)])").unwrap());
static WPROST_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[*_\s\x1c-\x1f]+").unwrap());
static POZIOMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[-*_=\s\x1c-\x1f]{3,}\z").unwrap());
static POGROBIONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\s\x1c-\x1f]*\*\*[^*]+\*\*:?[\s\x1c-\x1f]*\z").unwrap());
static KROTKO_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r";[\s\x1c-\x1f]|,[\s\x1c-\x1f]|[\s\x1c-\x1f]·[\s\x1c-\x1f]|:[\s\x1c-\x1f]").unwrap());
static SLOWO2_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{Nl}\p{No}]{2,}").unwrap());
static SLOWO_PY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").unwrap());
static CYFRA_ND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Nd}$").unwrap());
static LICZBA_NAWIAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+").unwrap());

const CYFRY_DIGIT_NO: &[(u32, u32)] = &[
    (0x00B2, 0x00B3),
    (0x00B9, 0x00B9),
    (0x1369, 0x1371),
    (0x19DA, 0x19DA),
    (0x2070, 0x2070),
    (0x2074, 0x2079),
    (0x2080, 0x2089),
    (0x2460, 0x2468),
    (0x2474, 0x247C),
    (0x2488, 0x2490),
    (0x24EA, 0x24EA),
    (0x24F5, 0x24FD),
    (0x24FF, 0x24FF),
    (0x2776, 0x277E),
    (0x2780, 0x2788),
    (0x278A, 0x2792),
    (0x10A40, 0x10A43),
    (0x10E60, 0x10E68),
    (0x11052, 0x1105A),
    (0x1F100, 0x1F10A),
];

fn rstrip_zbior<'a>(s: &'a str, zbior: &str) -> &'a str {
    s.trim_end_matches(|c| zbior.contains(c))
}

fn lstrip_zbior<'a>(s: &'a str, zbior: &str) -> &'a str {
    s.trim_start_matches(|c| zbior.contains(c))
}

fn slowo_py(z: char) -> bool {
    let mut bufor = [0u8; 4];
    let s: &str = &*z.encode_utf8(&mut bufor);
    SLOWO_PY.is_match(s)
}

fn isdigit_py(z: char) -> bool {
    let kod = u32::from(z);
    if CYFRY_DIGIT_NO.iter().any(|&(a, b)| (a..=b).contains(&kod)) {
        return true;
    }
    let mut bufor = [0u8; 4];
    let s: &str = &*z.encode_utf8(&mut bufor);
    CYFRA_ND.is_match(s)
}

fn jest_cisza(s: &str) -> bool {
    matches!(s, "[silent]" | "silent" | "no_reply" | "no reply")
}

fn cisza(tekst: &str) -> bool {
    let przyciety = py_strip(tekst);
    let mut linie: Vec<String> = Vec::new();
    for x in linie_py(przyciety) {
        if py_strip(x).is_empty() {
            continue;
        }
        let s = py_strip(x);
        let s = s.trim_matches('`');
        let s = py_strip(s);
        let s = rstrip_zbior(s, ".!");
        linie.push(s.to_lowercase());
    }
    let Some(pierwsza) = linie.first() else {
        return true;
    };
    let ostatnia = linie.last().unwrap();
    jest_cisza(pierwsza) || jest_cisza(ostatnia)
}

fn obiekt_raportu(nazwa: &str, tekst: &str, blad: bool) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
    mapa.insert("blad".to_owned(), Value::Bool(blad));
    Value::Object(mapa)
}

/// Cichy wynik jednorazowego przypomnienia: właściciel prosił o sprawdzenie, więc słyszy też, że nic nie przyszło.
pub(super) fn nic_nowego(tresc: &str, nazwa: &str) -> Option<Value> {
    tresc
        .contains("## Response\n")
        .then(|| obiekt_raportu(nazwa, "Sprawdziłem: nic nowego.", false))
}

pub(super) fn raport(tresc: &str) -> Option<Value> {
    let nazwa = match NAGLOWEK.captures(tresc) {
        Some(m) => {
            let s = m.get(1).map_or("", |g| g.as_str());
            py_strip(s).chars().take(200).collect::<String>()
        }
        None => String::new(),
    };
    if tresc.contains("\n## Response\n") || tresc.starts_with("## Response\n") {
        let po = tresc
            .rfind("## Response\n")
            .map_or(tresc.len(), |i| i + "## Response\n".len());
        let tekst = py_strip(&tresc[po..]);
        if tekst == BEZ_ODPOWIEDZI {
            return Some(obiekt_raportu(&nazwa, tekst, true));
        }
        if cisza(tekst) {
            return None;
        }
        return Some(obiekt_raportu(&nazwa, tekst, false));
    }
    if let Some(st) = STATUS.captures(tresc) {
        let grupa = st.get(1).map_or("", |m| m.as_str());
        if grupa.starts_with("script failed") {
            let koniec = st.get(0).map_or(tresc.len(), |m| m.end());
            let po = py_strip(&tresc[koniec..]);
            let tekst = if po.is_empty() { grupa.to_owned() } else { po.to_owned() };
            return Some(obiekt_raportu(&nazwa, &tekst, true));
        }
        return None;
    }
    if tresc.contains("**Mode:** no_agent") && tresc.contains("\n---\n") {
        let tekst = tresc.split_once("\n---\n").map_or("", |(_, po)| py_strip(po));
        if cisza(tekst) {
            return None;
        }
        return Some(obiekt_raportu(&nazwa, tekst, false));
    }
    if tresc.contains("\n## Error\n") {
        let po = tresc
            .rfind("## Error\n")
            .map_or(tresc.len(), |i| i + "## Error\n".len());
        let krok = py_strip(&tresc[po..]);
        let tekst = py_strip(krok.trim_matches('`'));
        return Some(obiekt_raportu(&nazwa, tekst, true));
    }
    None
}

pub(super) fn zapis(tekst: &str, blad: bool) -> String {
    let mut mapa = Map::new();
    mapa.insert("w".to_owned(), Value::Number(WERSJA.into()));
    for (k, v) in streszczenie(tekst, blad) {
        mapa.insert(k, v);
    }
    dumps(&Value::Object(mapa), false, false, None)
}

/// Raport bez sekcji decyzji i podpowiedzi, jak na nią odpisać, oraz same pytania z tej sekcji: widok daje im przyciski
/// albo wynik. Gdy pytań jest więcej, niż mieści streszczenie, tekst zostaje cały.
pub(super) fn bez_pytan(tekst: &str) -> (String, Vec<String>) {
    let linie = linie_py(py_strip(tekst));
    let od = _blok(&linie).map_or(0, |b| b.2);
    let (_, pytania, sekcje) = _decyzje(&linie[od..]);
    if pytania.is_empty() || pytania.len() == PYTANIA_MAKS {
        return (py_strip(tekst).to_owned(), pytania);
    }
    let reszta: Vec<&str> = linie
        .iter()
        .enumerate()
        .filter(|(i, l)| !(*i >= od && sekcje.contains(&(i - od))) && !JAK_ODPISAC.is_match(l))
        .map(|(_, l)| *l)
        .collect();
    (
        py_strip(&super::zwij_puste_linie(&reszta.join("\n"))).to_owned(),
        pytania,
    )
}

/// Skończone zadanie zaczyna się od tytułu, który stoi już nad nim: skrót to pierwsze zdania wyniku, bez nazw plików
/// i wyliczeń w nawiasach. `None` dla raportu rutyny, który ma własne sedno.
pub(super) fn skrot_wyniku(tekst: &str) -> Option<String> {
    let (tytul, wynik) = tekst.trim().split_once('\n')?;
    if !tytul.starts_with("Skończone zadanie: ") {
        return None;
    }
    let akapit = wynik.trim().split("\n\n").next()?;
    let mut bez = W_NAWIASIE.replace_all(akapit, "").into_owned();
    while W_NAWIASIE.is_match(&bez) {
        bez = W_NAWIASIE.replace_all(&bez, "").into_owned();
    }
    let bez = _czysc(&bez);
    let mut skrot = String::new();
    for z in zdania(&bez).into_iter().take(3) {
        if !skrot.is_empty() && skrot.chars().count() + z.chars().count() > SKROT_MAKS {
            break;
        }
        if !skrot.is_empty() {
            skrot.push(' ');
        }
        skrot.push_str(z);
    }
    (!skrot.is_empty()).then(|| _przytnij(&skrot, SKROT_MAKS))
}

fn _bez_md(s: &str) -> String {
    let bez = BEZ_MD_RE.replace_all(s, "");
    py_strip(bez.as_ref()).to_owned()
}

fn usun_identyfikatory(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    let mut pozycja = 0usize;
    let mut kopia_od = 0usize;
    while pozycja < s.len() {
        let Some(m) = IDENTYFIKATOR_RE.find(&s[pozycja..]) else {
            break;
        };
        let start = pozycja + m.start();
        let end = pozycja + m.end();
        let tekst = m.as_str();
        if tekst.starts_with('`') {
            wynik.push_str(&s[kopia_od..start]);
            kopia_od = end;
            pozycja = end;
            continue;
        }
        let lewa_ok = s[..start].chars().next_back().is_none_or(|c| !slowo_py(c));
        if !lewa_ok {
            pozycja = end;
            continue;
        }
        let prawa_ok = s[end..].chars().next().is_none_or(|c| !slowo_py(c));
        if prawa_ok {
            wynik.push_str(&s[kopia_od..start]);
            kopia_od = end;
            pozycja = end;
        } else if let Some(rel) = tekst.rfind('/') {
            let base_end = start + rel;
            wynik.push_str(&s[kopia_od..start]);
            kopia_od = base_end;
            pozycja = base_end;
        } else {
            pozycja = end;
        }
    }
    wynik.push_str(&s[kopia_od..]);
    wynik
}

fn _czysc(s: &str) -> String {
    let po_linku = LINK.replace_all(s, "${1}");
    let po_url = URL.replace_all(po_linku.as_ref(), "");
    let po_id = usun_identyfikatory(po_url.as_ref());
    let po_emoji = EMOJI.replace_all(&po_id, "");
    let po_hash = HASH_PREFIX.replace_all(po_emoji.as_ref(), "");
    let po_md = BEZ_MARKDOWN.replace_all(po_hash.as_ref(), "");
    let po_nawias = NAWIAS_Z.replace_all(po_md.as_ref(), "");
    let po_spacje = SPACJE.replace_all(po_nawias.as_ref(), " ");
    let po_kropki = KROPKA_SRODEK.replace_all(po_spacje.as_ref(), " · ");
    let po_interp = SPACJE_PRZED_INTERPUNKCJA.replace_all(po_kropki.as_ref(), "${1}");
    let s = py_strip(po_interp.as_ref());
    let s = lstrip_zbior(s, "·:;,-!? ");
    let s = rstrip_zbior(s, "·;, ");
    s.to_owned()
}

fn znajdz_dwuznak(z: &[char], a: char, b: char) -> Option<usize> {
    z.windows(2).position(|w| w[0] == a && w[1] == b)
}

fn _przytnij(z: &str, maks: usize) -> String {
    let z = py_strip(z);
    let mut znaki: Vec<char> = z.chars().collect();
    let idx = znajdz_dwuznak(&znaki, ';', ' ');
    if znaki.len() > 110 && idx.is_some_and(|i| i >= 30 && i < maks) {
        let i = idx.unwrap();
        let mut nowe: Vec<char> = znaki[..i].to_vec();
        nowe.push('.');
        znaki = nowe;
    }
    if znaki.len() > maks {
        let mut pref: Vec<char> = znaki[..maks - 1].to_vec();
        if let Some(pos) = pref.iter().rposition(|&c| c == ' ') {
            pref.truncate(pos);
        }
        while pref.last().is_some_and(|&c| matches!(c, '.' | ':' | ';' | ',')) {
            pref.pop();
        }
        pref.push('…');
        znaki = pref;
    }
    znaki.into_iter().collect()
}

fn _krotko(w: &str) -> String {
    let w = py_strip(w);
    let mut w = rstrip_zbior(w, ".:;,").to_owned();
    if w.chars().count() > 32 {
        let prefix = KROTKO_SPLIT.find(&w).map_or(w.as_str(), |m| &w[..m.start()]);
        let mut skrocone = rstrip_zbior(prefix, ".:;,").to_owned();
        if skrocone.matches('(').count() > skrocone.matches(')').count()
            && let Some(pos) = skrocone.rfind('(')
        {
            skrocone.truncate(pos);
            skrocone = rstrip_zbior(&skrocone, " .:;,").to_owned();
        }
        w = skrocone;
    }
    _przytnij(&w, WARTOSC_MAKS)
}

fn _pomin(surowa: &str) -> bool {
    let s = py_strip(surowa);
    s.is_empty() || s.starts_with('|') || s.starts_with("```") || s.starts_with("~~~") || POZIOMA.is_match(s)
}

fn zdania_znaki(z: char) -> bool {
    z.is_ascii_uppercase()
        || z.is_ascii_digit()
        || matches!(z, 'Ą' | 'Ć' | 'Ę' | 'Ł' | 'Ń' | 'Ó' | 'Ś' | 'Ź' | 'Ż' | '„' | '"')
}

fn podzialy_zdan(s: &str) -> Vec<(usize, usize)> {
    let znaki: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < znaki.len() {
        if !py_isspace(znaki[i].1) {
            i += 1;
            continue;
        }
        let start = znaki[i].0;
        let mut j = i;
        while j < znaki.len() && py_isspace(znaki[j].1) {
            j += 1;
        }
        let end = if j < znaki.len() { znaki[j].0 } else { s.len() };
        if i > 0 && matches!(znaki[i - 1].1, '.' | '!' | '?') && j < znaki.len() && zdania_znaki(znaki[j].1) {
            out.push((start, end));
        }
        i = j;
    }
    out
}

fn zdania(s: &str) -> Vec<&str> {
    let podzialy = podzialy_zdan(s);
    let mut wynik = Vec::with_capacity(podzialy.len() + 1);
    let mut poczatek = 0usize;
    for (start, end) in podzialy {
        wynik.push(&s[poczatek..start]);
        poczatek = end;
    }
    wynik.push(&s[poczatek..]);
    wynik
}

fn pierwsze_zdanie(s: &str) -> &str {
    match podzialy_zdan(s).first() {
        Some((start, _)) => &s[..*start],
        None => s,
    }
}

fn ma_zdania(s: &str) -> bool {
    !podzialy_zdan(s).is_empty()
}

fn _naglowek(surowa: &str, czysta: &str) -> bool {
    czysta.ends_with(':') || (POGROBIONE.is_match(surowa) && !ma_zdania(czysta))
}

fn _etykieta(z: &str, naglowek: bool) -> Option<(String, String, String)> {
    let wejscie = if !naglowek || z.ends_with(':') {
        z.to_owned()
    } else {
        format!("{z}:")
    };
    let caps = ETYKIETA.captures(&wejscie)?;
    let e = caps.name("e").map_or("", |m| m.as_str());
    if py_split(e).count() > 5 {
        return None;
    }
    let e_out = py_strip(e).to_owned();
    let n_out = py_strip(caps.name("n").map_or("", |m| m.as_str())).to_owned();
    let w_raw = caps.name("w").map_or("", |m| m.as_str());
    let w_out = py_strip(rstrip_zbior(py_strip(w_raw), ":")).to_owned();
    Some((e_out, n_out, w_out))
}

fn _liczba_w_nawiasie(n: &str) -> bool {
    n.chars().next().is_some_and(isdigit_py) && !JEDNOSTKA_CZASU.is_match(n)
}

fn _w_liscie(linie: &[&str], i: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut j = i + 1;
    while j < linie.len() && py_strip(linie[j]).is_empty() {
        j += 1;
    }
    while j < linie.len() {
        let Some(caps) = LISTA.captures(linie[j]) else {
            break;
        };
        let tresc = py_strip(caps.get(1).map_or("", |m| m.as_str())).to_owned();
        out.push((j, tresc));
        j += 1;
    }
    out
}

fn _decyzje(linie: &[&str]) -> (u64, Vec<String>, HashSet<usize>) {
    let mut ile: u64 = 0;
    let mut pytania: Vec<String> = Vec::new();
    let mut linie_sekcji: HashSet<usize> = HashSet::new();
    for (i, surowa) in linie.iter().copied().enumerate() {
        if LISTA.is_match(surowa) {
            continue;
        }
        let czysta = _czysc(surowa);
        let Some(et) = _etykieta(&czysta, _naglowek(surowa, &czysta)) else {
            continue;
        };
        if !DECYZJE.is_match(et.0.as_str()) {
            continue;
        }
        let (_, n, w) = et;
        let punkty = _w_liscie(linie, i);
        let wprost = if !w.is_empty() && surowa.contains(':') {
            let po = surowa.split_once(':').map_or("", |(_, b)| b);
            let bez = WPROST_PREFIX.replace_all(po, "");
            py_strip(bez.as_ref()).to_owned()
        } else {
            String::new()
        };
        let nowe: Vec<String> = if !punkty.is_empty() {
            punkty.iter().map(|(_, t)| t.clone()).collect()
        } else if !wprost.is_empty() {
            vec![wprost]
        } else {
            Vec::new()
        };
        if _liczba_w_nawiasie(n.as_str()) {
            ile += LICZBA_NAWIAS
                .find(n.as_str())
                .and_then(|m| parsuj::<u64>(m.as_str()))
                .unwrap_or(0);
        } else {
            ile += nowe.len() as u64;
        }
        for t in &nowe {
            pytania.push(ODNOSNIK.replace_all(t.as_str(), "").into_owned());
        }
        linie_sekcji.insert(i);
        for (j, _) in &punkty {
            linie_sekcji.insert(*j);
        }
    }
    pytania.truncate(PYTANIA_MAKS);
    (ile, pytania, linie_sekcji)
}

fn _krotka(et: &(String, String, String)) -> bool {
    let (_, n, w) = et;
    (!w.is_empty() && (py_split(w.as_str()).count() <= 3 || w.chars().count() <= 24))
        || (w.is_empty() && _liczba_w_nawiasie(n.as_str()))
}

fn _sedno(linie: &[&str]) -> (String, HashSet<usize>) {
    let mut krotkie: Vec<String> = Vec::new();
    let mut uzyte: HashSet<usize> = HashSet::new();
    for (i, surowa) in linie.iter().copied().enumerate() {
        if _pomin(surowa) {
            continue;
        }
        if let Some(li) = LISTA.captures(surowa) {
            if !krotkie.is_empty() {
                break;
            }
            let z = _czysc(li.get(1).map_or("", |m| m.as_str()));
            if !z.is_empty() {
                return (_przytnij(&z, SEDNO_MAKS), uzyte);
            }
            continue;
        }
        let czysta = _czysc(surowa);
        if czysta.is_empty() || _naglowek(surowa, &czysta) {
            continue;
        }
        for z in zdania(&czysta) {
            let z = py_strip(z);
            if z.ends_with(':') || (TYTUL.is_match(z) && py_split(z).count() <= 8) {
                continue;
            }
            if let Some(et) = _etykieta(z, false)
                && _krotka(&et)
            {
                krotkie.push(rstrip_zbior(z, ".").to_owned());
                uzyte.insert(i);
                continue;
            }
            if SLOWO2_RE.find_iter(z).count() < 2 {
                continue;
            }
            if !krotkie.is_empty() {
                break;
            }
            uzyte.insert(i);
            return (_przytnij(z, SEDNO_MAKS), uzyte);
        }
        if !krotkie.is_empty() {
            break;
        }
    }
    if !krotkie.is_empty() {
        let polaczone = krotkie.join(" · ");
        return (_przytnij(&polaczone, SEDNO_MAKS), uzyte);
    }
    let pierwsza = linie
        .iter()
        .copied()
        .map(_czysc)
        .find(|c| !c.is_empty())
        .unwrap_or_default();
    (_przytnij(&pierwsza, SEDNO_MAKS), uzyte)
}

fn _punkty(linie: &[&str], pomin: &HashSet<usize>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for (i, surowa) in linie.iter().copied().enumerate() {
        if pomin.contains(&i) || _pomin(surowa) || LISTA.is_match(surowa) {
            continue;
        }
        let czysta = _czysc(surowa);
        let naglowek = _naglowek(surowa, &czysta);
        let segmenty: Vec<&str> = if naglowek {
            vec![czysta.as_str()]
        } else {
            zdania(&czysta)
        };
        for z in segmenty {
            let Some(et) = _etykieta(py_strip(z), naglowek) else {
                continue;
            };
            if DECYZJE.is_match(et.0.as_str()) || py_split(et.0.as_str()).count() > 4 || et.0.contains(',') {
                continue;
            }
            let (e, n, w) = et;
            let z_nawiasu = _liczba_w_nawiasie(n.as_str());
            let wartosc = if z_nawiasu {
                _krotko(n.split(':').next().unwrap_or(""))
            } else if !w.is_empty() {
                _krotko(w.as_str())
            } else {
                let ile = _w_liscie(linie, i).len();
                if ile == 0 { String::new() } else { ile.to_string() }
            };
            let etykieta = if !n.is_empty() && !z_nawiasu && n.chars().count() <= 16 {
                format!("{e} ({n})")
            } else {
                e
            };
            if wartosc.is_empty() || wartosc.starts_with('/') || wartosc.starts_with("~/") {
                continue;
            }
            let klucz = etykieta.to_lowercase();
            if widziane.contains(&klucz) {
                continue;
            }
            widziane.insert(klucz);
            let mut punkt = Map::new();
            punkt.insert("etykieta".to_owned(), Value::String(etykieta));
            punkt.insert("wartosc".to_owned(), Value::String(wartosc));
            out.push(Value::Object(punkt));
            if out.len() >= PUNKTY_MAKS {
                return out;
            }
        }
    }
    out
}

fn _blok(linie: &[&str]) -> Option<(String, Vec<Value>, usize)> {
    let mut i = 0usize;
    while i < linie.len() && py_strip(linie[i]).is_empty() {
        i += 1;
    }
    if i >= linie.len() {
        return None;
    }
    let bez = _bez_md(linie[i]);
    let m = BLOK_SEDNO.captures(&bez)?;
    let surowe = _bez_md(m.get(1).map_or("", |g| g.as_str()));
    if surowe.is_empty() {
        return None;
    }
    let sedno = _przytnij(pierwsze_zdanie(&surowe), SEDNO_MAKS);
    let mut punkty: Vec<Value> = Vec::new();
    let mut i = i + 1;
    while i < linie.len() && punkty.len() < PUNKTY_MAKS {
        let s = _bez_md(linie[i]);
        if let Some(p) = BLOK_PUNKT.captures(&s) {
            let etykieta = py_strip(p.get(1).map_or("", |g| g.as_str())).to_owned();
            let wartosc = _przytnij(py_strip(p.get(2).map_or("", |g| g.as_str())), WARTOSC_MAKS);
            let mut punkt = Map::new();
            punkt.insert("etykieta".to_owned(), Value::String(etykieta));
            punkt.insert("wartosc".to_owned(), Value::String(wartosc));
            punkty.push(Value::Object(punkt));
        } else if !s.is_empty() {
            break;
        }
        i += 1;
    }
    while i < linie.len() && py_strip(linie[i]).is_empty() {
        i += 1;
    }
    Some((sedno, punkty, i))
}

fn streszczenie(tekst: &str, blad: bool) -> Map<String, Value> {
    let przyciety = py_strip(tekst);
    let linie = linie_py(przyciety);
    let blok = _blok(&linie);
    let od = blok.as_ref().map_or(0, |b| b.2);
    let (decyzje, pytania, sekcje) = _decyzje(&linie[od..]);
    let (sedno, punkty) = if blad {
        let bledy: Vec<String> = linie
            .iter()
            .rev()
            .copied()
            .map(|x| {
                let c = _czysc(x);
                py_strip(c.trim_matches('`')).to_owned()
            })
            .filter(|c| !c.is_empty() && !c.starts_with("Traceback"))
            .collect();
        let zrodlo = if let Some(pierwszy) = bledy.first() {
            pierwszy.clone()
        } else if let Some(pierwsza) = linie.first().copied() {
            _czysc(pierwsza)
        } else {
            String::new()
        };
        (_przytnij(&zrodlo, SEDNO_MAKS), Vec::new())
    } else if let Some(b) = &blok {
        (b.0.clone(), b.1.clone())
    } else {
        let (sedno, uzyte) = _sedno(&linie);
        let mut pomin = uzyte;
        pomin.extend(sekcje.iter().copied());
        let punkty = _punkty(&linie, &pomin);
        (sedno, punkty)
    };
    let stan = if blad || PROBLEM.is_match(sedno.as_str()) {
        "problem"
    } else if decyzje > 0 {
        "decyzja"
    } else if SUKCES.is_match(sedno.as_str()) {
        "ok"
    } else {
        "info"
    };
    let pomin = if pytania.is_empty() {
        Vec::new()
    } else {
        let mut lista: Vec<u64> = sekcje.iter().map(|i| (*i + od) as u64).collect();
        lista.sort_unstable();
        lista
    };
    let mut wynik = Map::new();
    wynik.insert("sedno".to_owned(), Value::String(sedno));
    wynik.insert("punkty".to_owned(), Value::Array(punkty));
    wynik.insert("stan".to_owned(), Value::String(stan.to_owned()));
    wynik.insert("decyzje".to_owned(), Value::Number(decyzje.into()));
    wynik.insert(
        "pytania".to_owned(),
        Value::Array(pytania.into_iter().map(Value::String).collect()),
    );
    wynik.insert("od".to_owned(), Value::Number((od as u64).into()));
    wynik.insert(
        "pomin".to_owned(),
        Value::Array(pomin.into_iter().map(|i| Value::Number(i.into())).collect()),
    );
    wynik
}

#[cfg(test)]
mod testy_widoku {
    use super::*;

    #[test]
    fn raport_bez_pytan_zachowuje_reszte_tresci() {
        let raport = "SEDNO: dwie rzeczy gotowe.\n\n• Gotowe: kit.\n\nCzeka na Ciebie:\n1. Kit: zatwierdzić? (z B-2026-12-24/3)\n2. Drugi: kto?\n\nOdpowiedz np. „1 ok, 2 ok”.\n\nDalej: praca.";
        let (tekst, pytania) = bez_pytan(raport);
        assert_eq!(tekst, "SEDNO: dwie rzeczy gotowe.\n\n• Gotowe: kit.\n\nDalej: praca.");
        assert_eq!(pytania, ["Kit: zatwierdzić?", "Drugi: kto?"]);
        assert_eq!(
            bez_pytan("Wszystko działa."),
            ("Wszystko działa.".to_owned(), Vec::new())
        );
    }

    #[test]
    fn skrot_zadania_to_wynik_a_nie_tytul() {
        let zadanie = "Skończone zadanie: Brand kit marki Trader\n\nPrzygotowałem kit w `knowledge/x/`: BRAND.md (ton (głos), oferta) i znak. Znak ma 3 warianty. Nic nie opublikowano. Czwarte zdanie.\n\nPliki:\n/home/x";
        assert_eq!(
            skrot_wyniku(zadanie).as_deref(),
            Some("Przygotowałem kit w knowledge/x/: BRAND.md i znak. Znak ma 3 warianty. Nic nie opublikowano.")
        );
        assert_eq!(skrot_wyniku("SEDNO: wszystko działa.\n• a: b"), None);
    }
}
