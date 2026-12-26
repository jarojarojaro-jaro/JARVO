//! Wyszukiwanie skarbca wiedzy (`wiedza/wiedza.py` 861–918, 1486–1503, 1573–1777, 1909–1983, 2074–2241).
//!
//! Port bez Pythona: zapytania FTS5, aliasy notatek, hybryda BM25 + wektory (RRF), przypomnienia przed turą,
//! ocena trafności i zakres marek agentów biznesowych. Baza `wiedza.db` jest otwierana wyłącznie przez wspólny
//! `jarvo_skarbiec::indeks::Indeks` (`baza()`); moduł nie otwiera żadnej bazy samodzielnie.

pub(crate) use crate::zasiew::MAPA_NOTATKA;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use rusqlite::{OptionalExtension, params, params_from_iter};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{parsuj, prawdziwa, repr_float, tekst_pythona, zaokraglij};
use jarvo_fundament::system::{py_isspace, py_split, py_strip};
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, DATA_RE, INDEKS_SWIEZY_S, KOLEJNOSC_TOZSAMOSCI, NOTATKI_PAMIECI, POZA_WYSZUKIWANIEM, PROFIL_TOZSAMOSCI,
    STOPSLOWA, Skarbiec, bez_ogonkow, czas_epoch, czytaj_tekst_zastepczo, podsumowanie_huba,
};
use jarvo_skarbiec::wektory::Osadzacz;

pub(crate) use jarvo_skarbiec::skarbiec::aliasy_notatki;
pub(crate) use jarvo_skarbiec::wektory::{tekst_wektora, wektor_do_bajtow, wektor_z_bajtow};

/// Maksymalna liczba słów zapytania FTS5.
pub(crate) const MAX_SLOW_ZAPYTANIA: usize = 12;
/// Tyle pierwszych słów długiego pytania liczymy w indeksie.
pub(crate) const MAX_SLOW_OCENIANYCH: usize = 60;
/// Pytanie dłuższe niż tyle słów idzie zdaniami.
pub(crate) const DLUGIE_ZAPYTANIE: usize = 25;
/// Maksymalna liczba zdań długiego pytania.
pub(crate) const MAX_ZDAN: usize = 8;
/// Krótszy kawałek długiego pytania nie dostaje wektora.
pub(crate) const MIN_SLOW_ZDANIA: usize = 3;
/// Liczba wektorów w rankingu silnika `wektory`.
pub(crate) const WEKTOROW_W_RANKINGU: usize = 30;
/// Stała RRF dla silnika `wektory`.
pub(crate) const RRF_K: usize = 60;
/// Liczba wektorów w hybrydzie.
pub(crate) const WEKTOROW_HYBRYDY: usize = 60;
/// Stała RRF dla hybrydy.
pub(crate) const RRF_K_HYBRYDY: usize = 30;
/// Dozwolone silniki wyszukiwania.
pub(crate) const SILNIKI: [&str; 3] = ["wektory", "hybryda", "slowa"];
/// Domyślny silnik wyszukiwania.
pub(crate) const SILNIK: &str = "hybryda";
/// Maksymalna liczba tytułów dopisanych do jednego zapytania.
pub(crate) const MAX_DOPISKOW_ALIASOW: usize = 5;
/// Alias wpisany w więcej notatek to słowo ogólne i nie rozszerza pytania.
pub(crate) const MAX_NOTATEK_ALIASU: usize = 2;
/// Waga kolumny `klucze` w bm25.
pub(crate) const WAGA_KLUCZY: f64 = 1.0;
/// Wspólne katalogi widoczne dla każdej marki.
pub(crate) const WSPOLNE_DLA_MAREK: [&str; 3] = ["fleet/", "inspiracje/", "bledy/"];
/// Od tylu punktów notatka księgi błędów wchodzi do przypomnienia, osobno dla skali hybrydy i samych słów.
/// Bez progu na świeżej instalacji zajmowała ponad połowę miejsc.
const PROG_BLEDU_HYBRYDY: f64 = 0.045;
const PROG_BLEDU_SLOW: f64 = 6.0;
const MAPA_AGENTA_PREFIKS: &str = "jak działa ";
const KOLUMNY: &str = "p.sciezka, p.tytul, p.streszczenie, p.typ, p.status, p.folder, p.agent, p.zmieniono";

static SLOWO_CYTATU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_]+(?:['’‘ʼ`´][\p{L}\p{M}]+)*").expect("SLOWO_CYTATU_RE"));
static SLOWO_PY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+").expect("SLOWO_PY_RE"));

/// Opcje wyszukiwania i przypomnień (`Indeks.szukaj`, `notatki_przypomnienia`, `ocena`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Szukanie<'a> {
    pub limit: usize,
    pub folder: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub zrodla: bool,
    pub zakres: &'a [String],
    pub wektory: Option<&'a dyn Osadzacz>,
    pub silnik: Option<&'a str>,
    /// Własna baza sesji omp: `bledy/` to jej zwykłe notatki, a nie wspólna księga błędów z progiem.
    pub wlasna_baza: bool,
}

impl<'a> Default for Szukanie<'a> {
    fn default() -> Self {
        Self {
            limit: 5,
            folder: None,
            agent: None,
            zrodla: false,
            zakres: &[],
            wektory: None,
            silnik: None,
            wlasna_baza: false,
        }
    }
}

fn pierwsze_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// ------------------------------------------------------------------------------------------------ marki

fn blad_marki() -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        "Nieprawidłowa marka agenta. Sprawdź przypisanie marki w konfiguracji floty.",
    )
}

fn poprawna_marka(s: &str) -> bool {
    let mut znaki = s.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !(pierwszy.is_ascii_lowercase() || pierwszy.is_ascii_digit()) {
        return false;
    }
    znaki.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `sprawdz_marke(marka)`: brak przypisania (`None` albo `""`) to pełny zakres, uszkodzone przypisanie rzuca
/// `ValueError` z komunikatem z oryginału.
pub(crate) fn sprawdz_marke(marka: Option<&str>) -> Result<String, Blad> {
    match marka {
        None | Some("") => Ok(String::new()),
        Some(m) if poprawna_marka(m) => Ok(m.to_owned()),
        Some(_) => Err(blad_marki()),
    }
}

/// `sprawdz_marke` dla wartości z JSON-a (odróżnia brakujące `null` od złego typu).
pub(crate) fn sprawdz_marke_wartosc(marka: Option<&Value>) -> Result<String, Blad> {
    match marka {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => sprawdz_marke(Some(s.as_str())),
        Some(_) => Err(blad_marki()),
    }
}

/// `zakres_marki(marka, agent, orzeczenia)`: katalogi z `/` na końcu, pliki orzeczeń bez `.md`.
pub(crate) fn zakres_marki(marka: &str, agent: &str, orzeczenia: &str) -> Result<Vec<String>, Blad> {
    if sprawdz_marke(Some(marka))?.is_empty() {
        return Ok(Vec::new());
    }
    let mut z: Vec<String> = vec![format!("brands/{marka}/")];
    if !agent.is_empty() {
        z.push(format!("agenci/{agent}/"));
    }
    z.extend(WSPOLNE_DLA_MAREK.iter().map(|s| (*s).to_owned()));
    if !orzeczenia.is_empty() {
        z.push(orzeczenia.to_owned());
    }
    z.push(format!("orzeczenia/marki/{marka}"));
    z.push("orzeczenia/wszyscy".to_owned());
    let mut widziane: HashSet<String> = HashSet::new();
    z.retain(|s| widziane.insert(s.clone()));
    Ok(z)
}

/// `marki_z_orzeczeniami(sk)`: marki z plikiem `orzeczenia/marki/<marka>.md`, posortowane.
pub(crate) fn marki_z_orzeczeniami(sk: &Skarbiec) -> Vec<String> {
    let katalog = sk.root.join("orzeczenia").join("marki");
    let Ok(wpisy) = std::fs::read_dir(&katalog) else {
        return Vec::new();
    };
    let mut marki = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa_os = wpis.file_name();
        let Some(nazwa) = nazwa_os.to_str() else {
            continue;
        };
        if !nazwa.ends_with(".md") || nazwa.starts_with('_') || nazwa.starts_with('.') {
            continue;
        }
        if !wpis.path().is_file() {
            continue;
        }
        let stem = &nazwa[..nazwa.len() - 3];
        marki.push(stem.to_owned());
    }
    marki.sort();
    marki
}

pub(crate) use jarvo_skarbiec::wektory::w_zakresie;

/// `folder_w_zakresie(folder, zakres)`: folder `wiedza_szukaj` w zakresie agenta.
pub(crate) fn folder_w_zakresie(folder: &str, zakres: &[String]) -> bool {
    let przyciety = py_strip(folder);
    let f = przyciety.trim_matches('/');
    if zakres.is_empty() {
        return true;
    }
    let prefiks = format!("{f}/");
    zakres
        .iter()
        .any(|z| z.starts_with(&prefiks) || w_zakresie(f, std::slice::from_ref(z)))
}

/// `_warunek_zakresu(zakres)`: warunek SQL na kolumnę `sciezka` tabeli FTS5 i argumenty.
pub(crate) fn warunek_zakresu(zakres: &[String]) -> (String, Vec<String>) {
    let mut czesci = Vec::new();
    let mut arg = Vec::new();
    for z in zakres {
        if z.ends_with('/') {
            czesci.push("sciezka LIKE ? ESCAPE '\\'".to_owned());
            let ucieczka = z.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            arg.push(format!("{ucieczka}%"));
        } else {
            czesci.push("sciezka = ?".to_owned());
            arg.push(z.clone());
        }
    }
    (format!("({})", czesci.join(" OR ")), arg)
}

// ------------------------------------------------------------------------------------------------ słowa i teksty

/// `_slowa_lista(s)`: słowa po `bez_ogonkow` i `lower`, z zachowaniem kolejności i powtórzeń.
pub(crate) fn slowa_lista(s: &str) -> Vec<String> {
    let zlozone = bez_ogonkow(s).to_lowercase();
    SLOWO_PY_RE.find_iter(&zlozone).map(|m| m.as_str().to_owned()).collect()
}

/// Angielskie skróty pisane bez apostrofu i to, co znaczą. „Were” i „well” to też zwykłe słowa, więc ich tu nie ma.
const SKROTY_ANGIELSKIE: [(&str, &str); 29] = [
    ("cannot", "can not"),
    ("cant", "can not"),
    ("wont", "will not"),
    ("dont", "do not"),
    ("doesnt", "does not"),
    ("didnt", "did not"),
    ("isnt", "is not"),
    ("arent", "are not"),
    ("wasnt", "was not"),
    ("werent", "were not"),
    ("hasnt", "has not"),
    ("havent", "have not"),
    ("couldnt", "could not"),
    ("shouldnt", "should not"),
    ("wouldnt", "would not"),
    ("im", "i am"),
    ("ive", "i have"),
    ("youre", "you are"),
    ("youve", "you have"),
    ("youll", "you will"),
    ("theyre", "they are"),
    ("theyve", "they have"),
    ("weve", "we have"),
    ("its", "it is"),
    ("thats", "that is"),
    ("whats", "what is"),
    ("theres", "there is"),
    ("lets", "let us"),
    ("gonna", "going to"),
];

/// Jedno słowo cytatu w postaci do porównania: bez ogonków i wielkości liter, „don’t” jak „do not”, „50kg” jak „50 kg”.
fn rozwin(slowo: &str) -> Vec<String> {
    let s = bez_ogonkow(&slowo.replace(['’', '‘', 'ʼ', '`', '´'], "'")).to_lowercase();
    let zlepek = s.replace('\'', "");
    let pelne = if let Some((_, p)) = SKROTY_ANGIELSKIE.iter().find(|(k, _)| *k == zlepek) {
        (*p).to_owned()
    } else {
        match s.rsplit_once('\'') {
            Some((p, "re")) => format!("{p} are"),
            Some((p, "ll")) => format!("{p} will"),
            Some((p, "ve")) => format!("{p} have"),
            Some((p, "d")) => format!("{p} would"),
            Some((p @ ("he" | "she" | "who" | "where" | "here" | "how"), "s")) => format!("{p} is"),
            _ => zlepek,
        }
    };
    let (mut out, mut cyfra) = (vec![String::new()], false);
    for c in pelne.chars() {
        let ostatnie = out.last_mut().expect("słowo");
        if c == ' ' || (!ostatnie.is_empty() && c.is_ascii_digit() != cyfra) {
            out.push(String::new());
        }
        if c != ' ' {
            cyfra = c.is_ascii_digit();
            out.last_mut().expect("słowo").push(c);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Słowa do porównania cytatu i miejsce każdego w tekście (skrót daje dwa słowa z tym samym miejscem).
pub(crate) fn slowa_cytatu(s: &str) -> Vec<(String, std::ops::Range<usize>)> {
    SLOWO_CYTATU_RE
        .find_iter(s)
        .flat_map(|m| rozwin(m.as_str()).into_iter().map(move |w| (w, m.range())))
        .collect()
}

/// Słowa tekstu bez ogonków, wielkości liter i znaków przestankowych, z odstępem na brzegach: `ma_cytat` porównuje całe słowa.
pub(crate) fn zlozone(s: &str) -> String {
    let slowa: Vec<String> = slowa_cytatu(s).into_iter().map(|(w, _)| w).collect();
    format!(" {} ", slowa.join(" "))
}

/// Czy cytat stoi w tekście z `zlozone` słowo w słowo; wielokropek w cytacie dzieli go na fragmenty.
/// Za wzorem nod (`memory-ops.ts`, Apache-2.0) i iva (`night-input.ts`, MIT): docs/SOURCES.md.
pub(crate) fn ma_cytat(zlozone_zrodlo: &str, cytat: &str) -> bool {
    let mut fragmenty = fragmenty_cytatu(cytat).map(zlozone).filter(|c| c.len() > 2).peekable();
    fragmenty.peek().is_some() && fragmenty.all(|c| zlozone_zrodlo.contains(&c))
}

fn fragmenty_cytatu(cytat: &str) -> impl Iterator<Item = &str> {
    cytat.split('…').flat_map(|c| c.split("..."))
}

/// Cytat w brzmieniu, w jakim padł w tekście („I don't” zamiast „I do not”); `None`, gdy nie padł.
pub(crate) fn wytnij_cytat(zrodlo: &str, cytat: &str) -> Option<String> {
    let slowa = slowa_cytatu(zrodlo);
    let mut out: Vec<String> = Vec::new();
    for f in fragmenty_cytatu(cytat).map(slowa_cytatu).filter(|f| !f.is_empty()) {
        let okno = slowa
            .windows(f.len())
            .find(|o| o.iter().zip(&f).all(|(a, b)| a.0 == b.0))?;
        let koniec = okno[f.len() - 1].1.end;
        let znak = zrodlo[koniec..].chars().next().filter(|c| "%€$£".contains(*c));
        let kawalek = &zrodlo[okno[0].1.start..koniec + znak.map_or(0, char::len_utf8)];
        out.push(kawalek.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    (!out.is_empty()).then(|| out.join(" … "))
}

/// `_ma_fraze(slowa, fraza)`: fraza aliasu w słowach pytania; słowo od 4 liter pasuje też w odmianie.
pub(crate) fn ma_fraze(slowa: &[String], fraza: &[String]) -> bool {
    fn pasuje(slowo: &str, f: &str) -> bool {
        if slowo == f {
            return true;
        }
        let znaki: Vec<char> = f.chars().collect();
        if znaki.len() < 4 {
            // „app” i „apps”, „tax” i „taxes”: angielska liczba mnoga, polskiej odmiany takie słowa nie mają
            return znaki.len() == 3 && matches!(slowo.strip_prefix(f), Some("s" | "es"));
        }
        let dlugosc = std::cmp::max(4, znaki.len() - 2);
        let prefiks: String = znaki.into_iter().take(dlugosc).collect();
        slowo.starts_with(&prefiks)
    }
    let n = fraza.len();
    if n == 0 || slowa.len() < n {
        return false;
    }
    (0..=slowa.len() - n).any(|i| (0..n).all(|j| pasuje(&slowa[i + j], &fraza[j])))
}

/// `_slowa_ascii(s)`: zbiór słów po `bez_ogonkow` i `lower`.
pub(crate) fn slowa_ascii(s: &str) -> HashSet<String> {
    let zlozone = bez_ogonkow(s).to_lowercase();
    SLOWO_PY_RE.find_iter(&zlozone).map(|m| m.as_str().to_owned()).collect()
}

/// `zdania_zapytania(q)`: krótkie pytanie w całości, długie zdaniami (najwyżej `MAX_ZDAN`).
pub(crate) fn zdania_zapytania(q: &str) -> Vec<String> {
    if py_split(q).count() <= DLUGIE_ZAPYTANIE {
        return vec![q.to_owned()];
    }
    let mut out = Vec::new();
    for czesc in podziel_zdania(q) {
        let sklejone = py_split(&czesc).collect::<Vec<_>>().join(" ");
        if py_split(&sklejone).count() >= MIN_SLOW_ZDANIA {
            out.push(sklejone);
            if out.len() >= MAX_ZDAN {
                break;
            }
        }
    }
    if out.is_empty() { vec![q.to_owned()] } else { out }
}

/// Odpowiednik `re.split(r"(?<=[.!?])\s+|\n+| — ", q)` bez lookbehind.
fn podziel_zdania(q: &str) -> Vec<String> {
    let znaki: Vec<char> = q.chars().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < znaki.len() {
        let mut koniec: Option<usize> = None;
        if i > 0 && matches!(znaki[i - 1], '.' | '!' | '?') && py_isspace(znaki[i]) {
            let mut j = i;
            while j < znaki.len() && py_isspace(znaki[j]) {
                j += 1;
            }
            koniec = Some(j);
        } else if znaki[i] == '\n' {
            let mut j = i;
            while j < znaki.len() && znaki[j] == '\n' {
                j += 1;
            }
            koniec = Some(j);
        } else if i + 2 < znaki.len() && znaki[i] == ' ' && znaki[i + 1] == '—' && znaki[i + 2] == ' ' {
            koniec = Some(i + 3);
        }
        if let Some(j) = koniec {
            out.push(znaki[start..i].iter().collect());
            start = j;
            i = j;
        } else {
            i += 1;
        }
    }
    out.push(znaki[start..].iter().collect());
    out
}

/// `math.sumprod` dla wektorów float32: iloczyn skalarny z podwójną precyzją (TwoSum).
fn iloczyn(a: &[f32], b: &[f32]) -> f64 {
    let mut hi = 0.0f64;
    let mut lo = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let p = f64::from(*x) * f64::from(*y);
        let s = hi + p;
        let bb = s - hi;
        let e = (hi - (s - bb)) + (p - bb);
        lo += e;
        hi = s;
    }
    hi + lo
}

/// `najblizsze_wektory(wiersze, pytania, n, zakres)`: ranking kosinusowy wierszy z tabeli `wektory`.
pub(crate) fn najblizsze_wektory(
    wiersze: &[(String, Vec<u8>)],
    pytania: &[Vec<f32>],
    n: usize,
    zakres: &[String],
) -> Vec<(String, f64)> {
    if pytania.is_empty() {
        return Vec::new();
    }
    let wymiar = pytania[0].len();
    let mut wyniki: Vec<(f64, String)> = Vec::new();
    for (s, blob) in wiersze {
        if !zakres.is_empty() && !w_zakresie(s, zakres) {
            continue;
        }
        let v = wektor_z_bajtow(blob);
        if v.len() == wymiar {
            let mut najlepszy = iloczyn(&pytania[0], &v);
            for p in &pytania[1..] {
                let x = iloczyn(p, &v);
                if x > najlepszy {
                    najlepszy = x;
                }
            }
            wyniki.push((-najlepszy, s.clone()));
        }
    }
    wyniki.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    wyniki.into_iter().take(n).map(|(w, s)| (s, -w)).collect()
}

// ------------------------------------------------------------------------------------------------ indeks: szukanie

/// `Indeks.slowa(q)`: słowa zapytania bez stopsłów i powtórzeń, w kolejności z pytania.
pub(crate) fn slowa(q: &str) -> Vec<String> {
    let male = q.to_lowercase();
    let mut widziane: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for m in SLOWO_PY_RE.find_iter(&male) {
        let w = m.as_str();
        if w.chars().count() >= 2 && !STOPSLOWA.contains(w) && widziane.insert(w.to_owned()) {
            out.push(w.to_owned());
        }
    }
    out
}

/// `Indeks.zapytanie(lista_slow)`: zapytanie FTS5 z prefiksami i rdzeniami słów.
pub(crate) fn zapytanie_ze_slow(slowa: &[String]) -> String {
    slowa
        .iter()
        .map(|w| {
            let mut czesc = format!("\"{w}\"*");
            let n = w.chars().count();
            if n >= 5 {
                let k = std::cmp::max(4, n - 3);
                let rdzen = pierwsze_znaki(w, k);
                czesc.push_str(&format!(" OR \"{rdzen}\"*"));
            }
            // tokenizer FTS nie zamienia „ł” na „l”: słowo z „ł” szuka też zapisu bez ogonków (notatka pisana na
            // szybko), a zapis bez ogonków trafia w kolumnę `plaskie` indeksu
            if w.contains('ł') {
                czesc.push_str(&format!(" OR \"{}\"*", bez_ogonkow(w)));
            }
            czesc
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// `Indeks.zapytanie(q)`: zapytanie FTS5 z tekstu (najwyżej `MAX_SLOW_ZAPYTANIA` słów).
pub(crate) fn zapytanie(q: &str) -> String {
    let mut lista = slowa(q);
    lista.truncate(MAX_SLOW_ZAPYTANIA);
    zapytanie_ze_slow(&lista)
}

/// `Indeks.slowa_informacyjne(q, n)`: dla długiego pytania zostawia najrzadsze słowa w skarbcu.
pub(crate) fn slowa_informacyjne(ix: &Indeks, q: &str, n: usize) -> Result<Vec<String>, Blad> {
    let lista = slowa(q);
    if lista.len() <= n {
        return Ok(lista);
    }
    let ocenione: Vec<String> = lista.iter().take(MAX_SLOW_OCENIANYCH).cloned().collect();
    if ocenione.is_empty() {
        return Ok(Vec::new());
    }
    let podzapytania = vec!["(SELECT count(*) FROM fts WHERE fts MATCH ?)"; ocenione.len()].join(", ");
    let sql = format!("SELECT {podzapytania}");
    let paramy: Vec<String> = ocenione.iter().map(|w| format!("\"{w}\"*")).collect();
    let db = ix.baza()?;
    let licznosci: Vec<i64> = db.query_row(&sql, params_from_iter(paramy.iter().map(String::as_str)), |r| {
        (0..ocenione.len())
            .map(|i| r.get::<_, i64>(i))
            .collect::<rusqlite::Result<Vec<i64>>>()
    })?;
    let mut trafne: Vec<usize> = (0..ocenione.len()).filter(|&i| licznosci[i] != 0).collect();
    if trafne.is_empty() {
        return Ok(lista.into_iter().take(n).collect());
    }
    trafne.sort_by_key(|&i| licznosci[i]);
    let wybrane: HashSet<String> = trafne.into_iter().take(n).map(|i| ocenione[i].clone()).collect();
    Ok(lista.into_iter().filter(|w| wybrane.contains(w)).collect())
}

#[derive(Debug, Clone)]
struct Alias {
    poczatek: String,
    fraza: Vec<String>,
    tytul: String,
    tytul_slowa: String,
    sciezka: String,
}

fn wczytaj_aliasy(ix: &Indeks) -> Result<Vec<Alias>, Blad> {
    let db = ix.baza()?;
    // nazwy tematów rozpoznaje `tematy::temat_pytania`; dopisane do pytania przesuwałyby zwykłe notatki
    let mut stmt = db.prepare(
        "SELECT alias, tytul, sciezka FROM aliasy WHERE sciezka NOT LIKE 'tematy/%' ORDER BY sciezka, alias",
    )?;
    let mut rows = stmt.query([])?;
    let mut wiersze: Vec<(String, String, String)> = Vec::new();
    while let Some(r) = rows.next()? {
        let alias: String = r.get(0)?;
        let tytul: String = r.get(1)?;
        let sciezka: String = r.get(2)?;
        wiersze.push((alias, tytul, sciezka));
    }
    let mut ile: HashMap<String, usize> = HashMap::new();
    for (alias, _, _) in &wiersze {
        *ile.entry(alias.clone()).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for (alias, tytul, sciezka) in wiersze {
        if ile.get(&alias).copied().unwrap_or(0) > MAX_NOTATEK_ALIASU {
            continue;
        }
        let pierwsze4 = pierwsze_znaki(&alias, 4);
        let poczatek = pierwsze4
            .split_once(' ')
            .map_or(pierwsze4.as_str(), |(a, _)| a)
            .to_owned();
        let fraza: Vec<String> = py_split(&alias).map(str::to_owned).collect();
        let tytul_slowa = slowa_lista(&tytul).join(" ");
        out.push(Alias {
            poczatek,
            fraza,
            tytul,
            tytul_slowa,
            sciezka,
        });
    }
    Ok(out)
}

fn rozszerz_aliasami(aliasy: &[Alias], q: &str, zakres: &[String]) -> String {
    let lista = slowa_lista(q);
    let mut dopiski: Vec<String> = Vec::new();
    if !lista.is_empty() {
        let w_pytaniu = lista.join(" ");
        let poczatki: HashSet<String> = lista.iter().map(|s| pierwsze_znaki(s, 4)).collect();
        for a in aliasy {
            if !poczatki.contains(&a.poczatek)
                || !ma_fraze(&lista, &a.fraza)
                || dopiski.contains(&a.tytul)
                || w_pytaniu.contains(&a.tytul_slowa)
                || !w_zakresie(&a.sciezka, zakres)
            {
                continue;
            }
            dopiski.push(a.tytul.clone());
            if dopiski.len() >= MAX_DOPISKOW_ALIASOW {
                break;
            }
        }
    }
    if dopiski.is_empty() {
        q.to_owned()
    } else {
        format!("{q} {}", dopiski.join(" "))
    }
}

/// `Indeks.rozszerz(q, zakres)`: dopisuje tytuły notatek, których alias pada w pytaniu.
pub(crate) fn rozszerz(ix: &Indeks, q: &str, zakres: &[String]) -> Result<String, Blad> {
    let aliasy = wczytaj_aliasy(ix)?;
    Ok(rozszerz_aliasami(&aliasy, q, zakres))
}

fn szukaj_wektorami_z(
    ix: &Indeks,
    klient: &dyn Osadzacz,
    q: &str,
    n: usize,
    zakres: &[String],
    aliasy: &[Alias],
) -> Result<Option<Vec<(String, f64)>>, Blad> {
    let model = klient.model();
    if model.is_empty() {
        return Ok(None);
    }
    let teksty: Vec<String> = zdania_zapytania(q)
        .into_iter()
        .map(|z| format!("query: {}", rozszerz_aliasami(aliasy, &z, zakres)))
        .collect();
    if klient.ma_najblizsze() && klient.stan() == Some(ix.sk.stan.as_path()) {
        return klient.najblizsze(&teksty, n, zakres, None);
    }
    let wiersze: Vec<(String, Vec<u8>)> = {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT sciezka, wektor FROM wektory WHERE model = ?")?;
        let mut rows = stmt.query(params![model.as_str()])?;
        let mut v = Vec::new();
        while let Some(r) = rows.next()? {
            let s: String = r.get(0)?;
            let blob: Vec<u8> = r.get(1)?;
            v.push((s, blob));
        }
        v
    };
    if wiersze.is_empty() {
        return Ok(None);
    }
    let Some(pytania) = klient.osadz(&teksty, None)? else {
        return Ok(None);
    };
    if pytania.is_empty() {
        return Ok(None);
    }
    Ok(Some(najblizsze_wektory(&wiersze, &pytania, n, zakres)))
}

/// Zakres ścieżek dla wektorów przy szukaniu w folderze: część wspólna folderu i `zakres`. `None`, gdy się nie stykają.
fn zakres_folderu(folder: Option<&str>, zakres: &[String]) -> Option<Vec<String>> {
    let Some(folder) = folder.map(|f| f.trim_matches('/')).filter(|f| !f.is_empty()) else {
        return Some(zakres.to_vec());
    };
    let prefiks = format!("{folder}/");
    if zakres.is_empty()
        || zakres
            .iter()
            .any(|z| z.ends_with('/') && prefiks.starts_with(z.as_str()))
    {
        return Some(vec![prefiks]);
    }
    let wezsze: Vec<String> = zakres.iter().filter(|z| z.starts_with(&prefiks)).cloned().collect();
    (!wezsze.is_empty()).then_some(wezsze)
}

/// `Indeks.szukaj_wektorami(osadzacz, q, n, zakres)`.
pub(crate) fn szukaj_wektorami(
    ix: &Indeks,
    klient: &dyn Osadzacz,
    q: &str,
    n: usize,
    zakres: &[String],
) -> Result<Option<Vec<(String, f64)>>, Blad> {
    if klient.model().is_empty() {
        return Ok(None);
    }
    let aliasy = wczytaj_aliasy(ix)?;
    szukaj_wektorami_z(ix, klient, q, n, zakres, &aliasy)
}

#[derive(Debug, Clone)]
struct Wpis {
    sciezka: String,
    tytul: Option<String>,
    streszczenie: Option<String>,
    typ: Option<String>,
    status: Option<String>,
    agent: Option<String>,
    zmieniono: Option<String>,
}

fn wpis_z_wiersza(r: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Wpis> {
    Ok(Wpis {
        sciezka: r.get::<_, String>(offset)?,
        tytul: r.get::<_, Option<String>>(offset + 1)?,
        streszczenie: r.get::<_, Option<String>>(offset + 2)?,
        typ: r.get::<_, Option<String>>(offset + 3)?,
        status: r.get::<_, Option<String>>(offset + 4)?,
        agent: r.get::<_, Option<String>>(offset + 6)?,
        zmieniono: r.get::<_, Option<String>>(offset + 7)?,
    })
}

fn opcja_string(v: &Option<String>) -> Value {
    match v {
        Some(s) => Value::String(s.clone()),
        None => Value::Null,
    }
}

fn wpis_na_value(r: &Wpis, punkty: f64) -> Value {
    let mut m = Map::new();
    m.insert("sciezka".to_owned(), Value::String(r.sciezka.clone()));
    m.insert("tytul".to_owned(), opcja_string(&r.tytul));
    m.insert("streszczenie".to_owned(), opcja_string(&r.streszczenie));
    m.insert("typ".to_owned(), opcja_string(&r.typ));
    m.insert("status".to_owned(), opcja_string(&r.status));
    m.insert("zmieniono".to_owned(), opcja_string(&r.zmieniono));
    m.insert("wynik".to_owned(), Value::from(punkty));
    Value::Object(m)
}

fn dopuszczona(
    r: &Wpis,
    folder: Option<&str>,
    agent: Option<&str>,
    zrodla: bool,
    zakres: &[String],
    podzielone: &HashSet<String>,
) -> bool {
    let s = r.sciezka.as_str();
    if podzielone.contains(s) {
        return false;
    }
    if s.starts_with(&format!("{ARCHIWUM}/")) {
        let Some(folder) = folder else {
            return false;
        };
        let bez_ukosnikow = folder.trim_matches('/');
        let pierwszy = bez_ukosnikow.split_once('/').map_or(bez_ukosnikow, |(a, _)| a);
        return pierwszy == ARCHIWUM && s.starts_with(&format!("{}/", folder.trim_end_matches('/')));
    }
    if !zrodla && POZA_WYSZUKIWANIEM.iter().any(|p| s.starts_with(*p)) {
        return false;
    }
    if r.typ.as_deref() == Some("skill") && folder.is_none() {
        return false;
    }
    if let Some(folder) = folder {
        let prefiks = format!("{}/", folder.trim_end_matches('/'));
        if !s.starts_with(&prefiks) {
            return false;
        }
    }
    if !zakres.is_empty() && !w_zakresie(s, zakres) {
        return false;
    }
    if let Some(agent) = agent.filter(|a| !a.is_empty())
        && let Some(ra) = r.agent.as_deref()
        && !ra.is_empty()
        && ra != agent
    {
        return false;
    }
    true
}

/// `folder` i `zrodla` zawężają już w bazie: po odcięciu do `ile` pasujące notatki spoza czołówki by przepadły.
fn bm25(
    ix: &Indeks,
    zap: &str,
    ile: usize,
    zakres: &[String],
    folder: Option<&str>,
    zrodla: bool,
) -> Result<Vec<(Wpis, f64)>, Blad> {
    let mut warunki: Vec<String> = Vec::new();
    let mut arg: Vec<String> = Vec::new();
    let folder = folder.map(|f| vec![format!("{}/", f.trim_end_matches('/'))]);
    for z in [zakres, folder.as_deref().unwrap_or(&[])] {
        if !z.is_empty() {
            let (w, a) = warunek_zakresu(z);
            warunki.push(w);
            arg.extend(a);
        }
    }
    if !zrodla {
        // archiwum przeszukuje się tylko wtedy, gdy ktoś wskazał folder w archiwum (jak w `dopuszczona`)
        let w_archiwum = folder
            .as_deref()
            .is_some_and(|f| f[0].starts_with(&format!("{ARCHIWUM}/")));
        let poza: Vec<String> = POZA_WYSZUKIWANIEM
            .iter()
            .filter(|p| !(w_archiwum && p.starts_with(ARCHIWUM)))
            .map(|p| (*p).to_owned())
            .collect();
        let (w, a) = warunek_zakresu(&poza);
        warunki.push(format!("NOT {w}"));
        arg.extend(a);
    }
    let warunek = warunki.join(" AND ");
    let sql = format!(
        "SELECT rowid, bm25(fts, 0, 3.0, 2.0, 1.0, 1.5, {}) AS w FROM fts WHERE fts MATCH ?{} ORDER BY w",
        repr_float(WAGA_KLUCZY),
        if warunek.is_empty() {
            String::new()
        } else {
            format!(" AND {warunek}")
        }
    );
    let mut paramy: Vec<String> = Vec::with_capacity(1 + arg.len());
    paramy.push(zap.to_owned());
    paramy.extend(arg);
    let db = ix.baza()?;
    let mut top: Vec<(i64, f64)> = Vec::new();
    {
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(paramy.iter().map(String::as_str)))?;
        while let Some(row) = rows.next()? {
            let i: i64 = row.get(0)?;
            let w: f64 = row.get(1)?;
            if ile == 0 {
                return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
            }
            if top.len() >= ile && w != top[ile - 1].1 {
                break;
            }
            top.push((i, w));
        }
    }
    if top.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; top.len()].join(",");
    let sql_wiersze = format!(
        "SELECT f.rowid AS id, {KOLUMNY} FROM fts f JOIN wpisy p ON p.sciezka = f.sciezka WHERE f.rowid IN ({placeholders})"
    );
    let mut wiersze: HashMap<i64, Wpis> = HashMap::new();
    {
        let mut stmt = db.prepare(&sql_wiersze)?;
        let mut rows = stmt.query(params_from_iter(top.iter().map(|(i, _)| *i)))?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let wpis = wpis_z_wiersza(row, 1)?;
            wiersze.insert(id, wpis);
        }
    }
    let mut kolejnosc: Vec<(f64, bool, i64)> = top
        .iter()
        .filter_map(|&(i, w)| wiersze.get(&i).map(|r| (w, r.sciezka.contains('#'), i)))
        .collect();
    kolejnosc.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    kolejnosc.truncate(ile);
    let mut out = Vec::with_capacity(kolejnosc.len());
    for (w, _, i) in kolejnosc {
        if let Some(r) = wiersze.get(&i) {
            out.push((r.clone(), w));
        }
    }
    Ok(out)
}

/// `Indeks.szukaj(q, ...)`: notatki do pytania (BM25, wektory albo hybryda RRF).
pub(crate) fn szukaj(ix: &mut Indeks, q: &str, opcje: Szukanie<'_>) -> Result<Vec<Value>, Blad> {
    Ok(szukaj_i_tematy(ix, q, opcje, false)?.0)
}

/// Trafione sekcje głównych tematów z liczbą notatek przed nimi.
pub(crate) type MiejscaTematow = Vec<(String, usize)>;

/// Wyjmuje z listy wpisy głównych tematów i dolicza ich miejsca do `tematy` (najlepsze miejsce wygrywa).
fn wyjmij_tematy<T>(lista: Vec<T>, sciezka: impl Fn(&T) -> &str, tematy: &mut HashMap<String, usize>) -> Vec<T> {
    let mut out = Vec::with_capacity(lista.len());
    for x in lista {
        if sciezka(&x).starts_with("tematy/") {
            let miejsce = out.len();
            let m = tematy.entry(sciezka(&x).to_owned()).or_insert(miejsce);
            *m = (*m).min(miejsce);
        } else {
            out.push(x);
        }
    }
    out
}

/// Szukanie bez głównych tematów na liście (`osobno`): notatki mają ten sam ranking, jakby tematów nie było, a obok
/// wracają trafione sekcje tematów z liczbą notatek przed nimi.
pub(crate) fn szukaj_i_tematy(
    ix: &mut Indeks,
    q: &str,
    opcje: Szukanie<'_>,
    osobno: bool,
) -> Result<(Vec<Value>, MiejscaTematow), Blad> {
    let zapas: usize = if osobno {
        ix.baza()?
            .query_row("SELECT count(*) FROM wpisy WHERE sciezka LIKE 'tematy/%'", [], |r| {
                r.get::<_, i64>(0)
            })?
            .try_into()
            .unwrap_or(0)
    } else {
        0
    };
    let mut miejsca: HashMap<String, usize> = HashMap::new();
    let silnik = match opcje.silnik {
        Some(s) if SILNIKI.contains(&s) => s,
        _ => SILNIK,
    };
    let aliasy = wczytaj_aliasy(ix)?;
    let mut wek: Option<Vec<(String, f64)>> = None;
    if let Some(klient) = opcje.wektory
        && silnik != "slowa"
    {
        let n = if silnik == "hybryda" {
            WEKTOROW_HYBRYDY
        } else {
            WEKTOROW_W_RANKINGU
        };
        // folder zawęża już samo szukanie: inaczej bliższe notatki z innych folderów zajmują całą czołówkę
        if let Some(zakres) = zakres_folderu(opcje.folder, opcje.zakres) {
            wek = szukaj_wektorami_z(ix, klient, q, n + zapas, &zakres, &aliasy)?;
        }
        if osobno && let Some(w) = wek.take() {
            let mut w = wyjmij_tematy(w, |x| x.0.as_str(), &mut miejsca);
            w.truncate(n);
            wek = Some(w);
        }
    }
    let uzyty = if wek.is_some() { silnik } else { "slowa" };
    ix.silnik = uzyty.to_owned();

    let podzielone: HashSet<String> = {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT DISTINCT rodzic FROM sekcje")?;
        let mut rows = stmt.query([])?;
        let mut s = HashSet::new();
        while let Some(r) = rows.next()? {
            let v: Option<String> = r.get(0)?;
            if let Some(v) = v {
                s.insert(v);
            }
        }
        s
    };

    let folder = opcje.folder.filter(|f| !f.is_empty());
    let agent = opcje.agent.filter(|a| !a.is_empty());
    let mut bm: Vec<(Wpis, f64)> = Vec::new();
    let rozszerzone = rozszerz_aliasami(&aliasy, q, opcje.zakres);
    let informacyjne = slowa_informacyjne(ix, &rozszerzone, MAX_SLOW_ZAPYTANIA)?;
    let zap = zapytanie_ze_slow(&informacyjne);
    if !zap.is_empty() {
        let ile = opcje.limit.saturating_mul(6);
        let mut kandydaci = bm25(ix, &zap, ile.saturating_add(zapas), opcje.zakres, folder, opcje.zrodla)?;
        if osobno {
            kandydaci = wyjmij_tematy(kandydaci, |x| x.0.sciezka.as_str(), &mut miejsca);
            kandydaci.truncate(ile);
        }
        for (r, w) in kandydaci {
            if dopuszczona(&r, folder, agent, opcje.zrodla, opcje.zakres, &podzielone) {
                bm.push((r, w));
            }
        }
    }

    let ranking: Vec<(Wpis, f64)> = if wek.is_none() {
        bm.into_iter().map(|(r, w)| (r, zaokraglij(-w, 3))).collect()
    } else {
        let wek = wek.unwrap_or_default();
        let mut meta: HashMap<String, Wpis> = HashMap::new();
        for (r, _w) in &bm {
            meta.insert(r.sciezka.clone(), r.clone());
        }
        let mut brak: Vec<String> = Vec::new();
        for (s, _w) in &wek {
            if !meta.contains_key(s) {
                brak.push(s.clone());
            }
        }
        for czesc in brak.chunks(500) {
            if czesc.is_empty() {
                continue;
            }
            let placeholders = vec!["?"; czesc.len()].join(",");
            let sql = format!("SELECT {KOLUMNY} FROM wpisy p WHERE p.sciezka IN ({placeholders})");
            let db = ix.baza()?;
            let mut stmt = db.prepare(&sql)?;
            let mut rows = stmt.query(params_from_iter(czesc.iter().map(String::as_str)))?;
            while let Some(row) = rows.next()? {
                let r = wpis_z_wiersza(row, 0)?;
                meta.insert(r.sciezka.clone(), r);
            }
        }
        let lista_wek: Vec<String> = wek
            .iter()
            .filter_map(|(s, _w)| {
                meta.get(s)
                    .filter(|r| dopuszczona(r, folder, agent, opcje.zrodla, opcje.zakres, &podzielone))
                    .map(|_| s.clone())
            })
            .collect();
        let mut wynik: HashMap<String, f64> = HashMap::new();
        if uzyty == "wektory" {
            let klient = opcje
                .wektory
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "brak klienta wektorów"))?;
            let model = klient.model();
            let z_wektorem: HashSet<String> = {
                let db = ix.baza()?;
                let mut stmt = db.prepare("SELECT sciezka FROM wektory WHERE model = ?")?;
                let mut rows = stmt.query(params![model.as_str()])?;
                let mut set = HashSet::new();
                while let Some(r) = rows.next()? {
                    set.insert(r.get::<_, String>(0)?);
                }
                set
            };
            let lista_bm: Vec<String> = bm
                .iter()
                .filter(|(r, _)| !z_wektorem.contains(&r.sciezka))
                .map(|(r, _)| r.sciezka.clone())
                .collect();
            for lista in [&lista_wek, &lista_bm] {
                for (poz, s) in lista.iter().enumerate() {
                    wynik.entry(s.clone()).or_insert(1.0 / (RRF_K as f64 + poz as f64));
                }
            }
        } else {
            let lista_bm: Vec<String> = bm.iter().map(|(r, _)| r.sciezka.clone()).collect();
            for lista in [&lista_bm, &lista_wek] {
                for (poz, s) in lista.iter().enumerate() {
                    *wynik.entry(s.clone()).or_insert(0.0) += 1.0 / (RRF_K_HYBRYDY as f64 + poz as f64);
                }
            }
        }
        let mut klucze: Vec<String> = wynik.keys().cloned().collect();
        klucze.sort_by(|a, b| {
            let wa = wynik.get(a.as_str()).copied().unwrap_or(0.0);
            let wb = wynik.get(b.as_str()).copied().unwrap_or(0.0);
            (-wa)
                .partial_cmp(&(-wb))
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.cmp(b))
        });
        let mut ranking = Vec::with_capacity(klucze.len());
        for s in klucze {
            let punkty = zaokraglij(wynik.get(s.as_str()).copied().unwrap_or(0.0), 5);
            if let Some(r) = meta.get(&s) {
                ranking.push((r.clone(), punkty));
            }
        }
        ranking
    };

    let mut out: Vec<Value> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for (r, punkty) in ranking {
        let s = r.sciezka.clone();
        let baza = s.split_once('#').map_or(s.clone(), |(a, _)| a.to_owned());
        if widziane.contains(&s) || widziane.contains(&baza) {
            continue;
        }
        widziane.insert(s.clone());
        widziane.insert(baza);
        out.push(wpis_na_value(&r, punkty));
        if out.len() >= opcje.limit {
            break;
        }
    }
    let poczatkowe: Vec<String> = out
        .iter()
        .filter_map(|v| v.get("sciezka").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for s in poczatkowe {
        if s.starts_with("brands/") && s[7..].contains('/') {
            let marka = s.split('/').nth(1).unwrap_or("");
            let orz = format!("orzeczenia/marki/{marka}");
            if ix.sk.istnieje(&orz)? && !widziane.contains(&orz) && w_zakresie(&orz, opcje.zakres) {
                widziane.insert(orz.clone());
                let mut m = Map::new();
                m.insert("sciezka".to_owned(), Value::String(orz));
                m.insert("tytul".to_owned(), Value::String(format!("Orzeczenia marki {marka}")));
                m.insert(
                    "streszczenie".to_owned(),
                    Value::String("korekty użytkownika dotyczące tej marki".to_owned()),
                );
                m.insert("typ".to_owned(), Value::String("orzeczenia".to_owned()));
                m.insert("status".to_owned(), Value::String("aktualna".to_owned()));
                m.insert("zmieniono".to_owned(), Value::String(String::new()));
                m.insert("wynik".to_owned(), Value::from(0.0f64));
                out.push(Value::Object(m));
            }
        }
    }
    let mut miejsca: MiejscaTematow = miejsca.into_iter().collect();
    miejsca.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    Ok((out, miejsca))
}

/// `Indeks.terminy_notatek(wyniki)`: mapa pełnej ścieżki wyniku (także sekcji) → `wazne_do` z datą.
pub(crate) fn terminy_notatek(ix: &Indeks, wyniki: &[Value]) -> Result<Map<String, Value>, Blad> {
    let mut out = Map::new();
    if wyniki.is_empty() {
        return Ok(out);
    }
    let mut sciezki: Vec<String> = Vec::with_capacity(wyniki.len());
    for r in wyniki {
        let s = r.get("sciezka").and_then(Value::as_str).unwrap_or("");
        let baza = s.split_once('#').map_or(s, |(a, _)| a);
        sciezki.push(baza.to_owned());
    }
    let placeholders = vec!["?"; sciezki.len()].join(",");
    let sql = format!("SELECT sciezka, wazne_do FROM pliki WHERE sciezka IN ({placeholders})");
    let db = ix.baza()?;
    let mut terminy: HashMap<String, Option<String>> = HashMap::new();
    {
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(sciezki.iter().map(String::as_str)))?;
        while let Some(r) = rows.next()? {
            let s: String = r.get(0)?;
            let wazne: Option<String> = r.get(1)?;
            terminy.insert(s, wazne);
        }
    }
    for (r, baza) in wyniki.iter().zip(sciezki.iter()) {
        let sciezka = r.get("sciezka").and_then(Value::as_str).unwrap_or("");
        if let Some(Some(wazne)) = terminy.get(baza)
            && DATA_RE.is_match(wazne)
        {
            out.insert(sciezka.to_owned(), Value::String(wazne.clone()));
        }
    }
    Ok(out)
}

fn odswiezono(ix: &Indeks) -> f64 {
    let Ok(db) = ix.baza() else {
        return 0.0;
    };
    let wynik = db
        .query_row("SELECT wartosc FROM meta WHERE klucz = 'odswiezono'", [], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional();
    match wynik {
        Ok(Some(Some(s))) => parsuj::<f64>(&s).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn odswiez_ix(ix: &mut Indeks) -> Result<Value, Blad> {
    let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
    ix.odswiez(false, &mut ostrzezenia)
}

/// `Indeks.odswiez_przed_tura()`: pomija przegląd plików, gdy dowolny proces odświeżył indeks niedawno;
/// po zmianie notatek nie przelicza linków (szukanie ich nie czyta).
pub(crate) fn odswiez_przed_tura(ix: &mut Indeks) -> Result<Option<Value>, Blad> {
    if !ix.przebuduj() {
        let delta = czas_epoch() - odswiezono(ix);
        if (0.0..INDEKS_SWIEZY_S).contains(&delta) {
            return Ok(None);
        }
    }
    let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
    match ix.odswiez_bez_linkow(&mut ostrzezenia) {
        Ok(v) => Ok(Some(v)),
        // inny proces właśnie zapisuje indeks: przypomnienie szuka w stanie sprzed chwili, zamiast milczeć
        Err(e) if !ix.przebuduj() && e.to_string().contains("database is locked") => {
            eprintln!("wiedza: indeks zajęty przez inny proces, szukam w poprzednim stanie");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn rdzenie(tekst: &str) -> HashSet<String> {
    slowa(tekst)
        .into_iter()
        .map(|w| pierwsze_znaki(&bez_ogonkow(&w), 5))
        .collect()
}

/// `_ustaw_przypomnienia(ix, q, wyniki)`: dopasowanie do krótkiego kontekstu rozstrzyga między kandydatami hybrydy
/// i słów (gdy usługa wektorów nie odpowie).
pub(crate) fn ustaw_przypomnienia(ix: &Indeks, q: &str, wyniki: &mut [Value]) -> Result<(), Blad> {
    if wyniki.len() < 2 || ix.przebuduj() {
        return Ok(());
    }
    let pytanie: HashSet<String> = slowa(q)
        .into_iter()
        .take(MAX_SLOW_OCENIANYCH)
        .map(|w| pierwsze_znaki(&bez_ogonkow(&w), 5))
        .collect();
    if pytanie.is_empty() {
        return Ok(());
    }
    let sciezki: Vec<String> = wyniki
        .iter()
        .map(|t| t.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned())
        .collect();
    let mut prefiksy: HashSet<String> = HashSet::new();
    for slowo in &pytanie {
        if let Some((poczatek, _)) = slowo.split_once('l') {
            prefiksy.insert(format!("{poczatek}l"));
            prefiksy.insert(format!("{poczatek}ł"));
        } else {
            prefiksy.insert(slowo.clone());
        }
    }
    let zap = prefiksy
        .iter()
        .filter(|p| !p.trim_matches('_').is_empty())
        .map(|p| format!("\"{p}\"*"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let klucze: HashMap<String, String> = if zap.is_empty() {
        HashMap::new()
    } else {
        let db = ix.baza()?;
        let placeholders = vec!["?"; sciezki.len()].join(",");
        let sql = format!("SELECT sciezka, klucze FROM fts WHERE fts MATCH ? AND sciezka IN ({placeholders})");
        let mut paramy: Vec<String> = Vec::with_capacity(sciezki.len() + 1);
        paramy.push(format!("klucze : ({zap})"));
        paramy.extend(sciezki.iter().cloned());
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(paramy.iter().map(String::as_str)))?;
        let mut mapa = HashMap::new();
        while let Some(r) = rows.next()? {
            let s: String = r.get(0)?;
            let k: Option<String> = r.get(1)?;
            mapa.insert(s, k.unwrap_or_default());
        }
        mapa
    };
    for t in wyniki.iter_mut() {
        let tytul_tekst = t.get("tytul").and_then(Value::as_str).unwrap_or("").to_owned();
        let streszczenie_tekst = t.get("streszczenie").and_then(Value::as_str).unwrap_or("").to_owned();
        let sciezka = t.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned();
        let tytul: HashSet<String> = pytanie.intersection(&rdzenie(&tytul_tekst)).cloned().collect();
        let mut trafione: HashSet<String> = tytul.clone();
        trafione.extend(pytanie.intersection(&rdzenie(&streszczenie_tekst)).cloned());
        if let Some(klucze_tekst) = klucze.get(&sciezka) {
            trafione.extend(pytanie.intersection(&rdzenie(klucze_tekst)).cloned());
        }
        let stary = t.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        let nowy = stary * (1.0 + (tytul.len() + trafione.len()) as f64 / pytanie.len() as f64);
        if let Value::Object(m) = t {
            m.insert("wynik".to_owned(), Value::from(nowy));
        }
    }
    wyniki.sort_by(|a, b| {
        let wa = a.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        let wb = b.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        wb.partial_cmp(&wa).unwrap_or(Ordering::Equal)
    });
    Ok(())
}

/// `hub_agenta_nazwany(sciezka, slowa_pytania)`.
pub(crate) fn hub_agenta_nazwany(sciezka: &str, slowa_pytania: &HashSet<String>) -> bool {
    let (katalog, plik) = sciezka.rsplit_once("/_hub-").unwrap_or(("", sciezka));
    let agent = katalog.split_once('/').map_or(katalog, |(_, b)| b);
    let agent = agent.strip_prefix("jarvo-").unwrap_or(agent);
    let nazwy = [slowa_ascii(plik), slowa_ascii(agent)];
    nazwy.iter().any(|n| !n.is_empty() && n.is_subset(slowa_pytania))
}

/// `tozsamosc_w_prompcie(sciezka, agent)`.
pub(crate) fn tozsamosc_w_prompcie(sciezka: &str, agent: &str) -> bool {
    let rel = sciezka.split_once('#').map_or(sciezka, |(a, _)| a);
    if agent == PROFIL_TOZSAMOSCI {
        return KOLEJNOSC_TOZSAMOSCI.contains(&rel) && rel != MAPA_NOTATKA;
    }
    if !rel.starts_with(&format!("agenci/{agent}/")) {
        return false;
    }
    let plik = rel.rsplit('/').next().unwrap_or(rel);
    !plik.starts_with(MAPA_AGENTA_PREFIKS)
}

fn imie_w_tozsamosci(plik: &str) -> Option<&str> {
    const PREFIKSY: [&str; 4] = ["kim jest ", "jak działa ", "zasady pracy ", "zasady krytyczne "];
    for prefiks in PREFIKSY {
        if let Some(reszta) = plik.strip_prefix(prefiks) {
            let koniec = reszta
                .char_indices()
                .find(|(_, c)| py_isspace(*c))
                .map_or(reszta.len(), |(i, _)| i);
            let imie = &reszta[..koniec];
            return if imie.is_empty() { None } else { Some(imie) };
        }
    }
    None
}

/// `tozsamosc_obca(sciezka, agent, slowa_pytania)`.
pub(crate) fn tozsamosc_obca(sciezka: &str, agent: &str, slowa_pytania: &HashSet<String>) -> bool {
    let rel = sciezka.split_once('#').map_or(sciezka, |(a, _)| a);
    if KOLEJNOSC_TOZSAMOSCI.contains(&rel) {
        let pamiec = NOTATKI_PAMIECI.iter().any(|n| n.1 == rel);
        let jarvo = slowa_ascii(PROFIL_TOZSAMOSCI);
        return !pamiec && agent != PROFIL_TOZSAMOSCI && !jarvo.is_subset(slowa_pytania);
    }
    if !rel.starts_with("agenci/") || rel.starts_with(&format!("agenci/{agent}/")) {
        return false;
    }
    let (katalog, plik) = rel.rsplit_once('/').unwrap_or(("", rel));
    let Some(imie) = imie_w_tozsamosci(plik) else {
        return false;
    };
    if katalog.matches('/').count() != 1 {
        return false;
    }
    let nazwa = katalog.split_once('/').map_or(katalog, |(_, b)| b);
    let nazwa = nazwa.strip_prefix("jarvo-").unwrap_or(nazwa);
    let nazwy = [slowa_ascii(nazwa), slowa_ascii(imie)];
    !nazwy.iter().any(|n| !n.is_empty() && n.is_subset(slowa_pytania))
}

fn czy_hub_agenta(sciezka: &str) -> bool {
    let Some(rest) = sciezka.strip_prefix("agenci/") else {
        return false;
    };
    let mut czesci = rest.split('/');
    let Some(agent) = czesci.next() else {
        return false;
    };
    let Some(hub) = czesci.next() else {
        return false;
    };
    if czesci.next().is_some() {
        return false;
    }
    !agent.is_empty() && hub.strip_prefix("_hub-").is_some_and(|k| !k.is_empty())
}

/// `notatki_przypomnienia(ix, q, ...)`: notatki „może się przydać” przed turą.
pub(crate) fn notatki_przypomnienia(
    ix: &mut Indeks,
    q: &str,
    opcje: Szukanie<'_>,
    pomin_tozsamosc: &str,
) -> Result<Vec<Value>, Blad> {
    Ok(przypomnienie_z_tematem(ix, q, opcje, pomin_tozsamosc)?.0)
}

/// Notatki przypomnienia i główny temat, którego dotyczy pytanie. Temat stoi obok listy, więc nie zabiera miejsca
/// notatkom; agent biznesowy (zakres marki) tematów właściciela nie widzi.
pub(crate) fn przypomnienie_z_tematem(
    ix: &mut Indeks,
    q: &str,
    opcje: Szukanie<'_>,
    pomin_tozsamosc: &str,
) -> Result<(Vec<Value>, Option<crate::tematy::Temat>), Blad> {
    let slowa_pytania = slowa_ascii(q);
    let agent = pomin_tozsamosc;
    let wewnetrzne = Szukanie {
        limit: opcje.limit.saturating_add(16),
        folder: None,
        agent: None,
        zrodla: false,
        zakres: opcje.zakres,
        wektory: opcje.wektory,
        silnik: opcje.silnik,
        wlasna_baza: opcje.wlasna_baza,
    };
    let (mut wyniki, trafienia) = szukaj_i_tematy(ix, q, wewnetrzne, true)?;
    if ix.silnik != "wektory" {
        ustaw_przypomnienia(ix, q, &mut wyniki)?;
    }
    let prog_bledu = match ix.silnik.as_str() {
        _ if opcje.wlasna_baza => 0.0,
        "hybryda" => PROG_BLEDU_HYBRYDY,
        "slowa" => PROG_BLEDU_SLOW,
        _ => 0.0,
    };
    let mut out = Vec::new();
    for t in wyniki {
        let typ = t.get("typ").and_then(Value::as_str).unwrap_or("");
        let sciezka = t.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned();
        if typ == "orzeczenia" || (!agent.is_empty() && typ == "tozsamosc" && tozsamosc_w_prompcie(&sciezka, agent)) {
            continue;
        }
        if sciezka.starts_with("briefy/") {
            continue;
        }
        if sciezka.starts_with("bledy/") && t.get("wynik").and_then(Value::as_f64).unwrap_or(0.0) < prog_bledu {
            continue;
        }
        if !agent.is_empty() && tozsamosc_obca(&sciezka, agent, &slowa_pytania) {
            continue;
        }
        if czy_hub_agenta(&sciezka) {
            if !hub_agenta_nazwany(&sciezka, &slowa_pytania) {
                continue;
            }
        } else if typ == "hub" && !ze_streszczeniem(&ix.sk, &sciezka)? {
            continue;
        }
        out.push(t);
        if out.len() >= opcje.limit {
            break;
        }
    }
    let temat = if opcje.zakres.is_empty() {
        crate::tematy::temat_pytania(ix, q, &out, &trafienia)?
    } else {
        None
    };
    Ok((out, temat))
}

/// `_ze_streszczeniem(sk, rel)`: hub ma blok STRESZCZENIE; błędy odczytu i ścieżki dają `false`.
pub(crate) fn ze_streszczeniem(sk: &Skarbiec, rel: &str) -> Result<bool, Blad> {
    let p = match sk.plik(rel) {
        Ok(p) => p,
        Err(Blad::System { .. }) => return Ok(false),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => return Ok(false),
        Err(e) => return Err(e),
    };
    let tekst = match czytaj_tekst_zastepczo(&p) {
        Ok(t) => t,
        Err(Blad::System { .. }) => return Ok(false),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => return Ok(false),
        Err(e) => return Err(e),
    };
    Ok(!podsumowanie_huba(&tekst).is_empty())
}

/// `trafia(sciezka, wzor)`: ta sama ścieżka albo sekcja pasuje do wzorca całej notatki.
pub(crate) fn trafia(sciezka: &str, wzor: &[String]) -> bool {
    wzor.iter().any(|w| w.as_str() == sciezka)
        || (sciezka.contains('#')
            && sciezka
                .split_once('#')
                .is_some_and(|(baza, _)| wzor.iter().any(|w| w.as_str() == baza)))
}

pub(crate) fn blad_zestawu() -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        "zestaw to lista [{\"pytanie\": \"...\", \"wzor\": [\"ścieżka notatki\", ...]}]",
    )
}

pub(crate) fn sprawdz_zestaw(zestaw: &[Value]) -> Result<(), Blad> {
    for p in zestaw {
        let Value::Object(obj) = p else {
            return Err(blad_zestawu());
        };
        let pytanie_ok = match obj.get("pytanie") {
            Some(v) if prawdziwa(v) => {
                let tekst = tekst_pythona(v);
                !py_strip(&tekst).is_empty()
            }
            _ => false,
        };
        if !pytanie_ok || !matches!(obj.get("wzor"), Some(Value::Array(_))) {
            return Err(blad_zestawu());
        }
    }
    Ok(())
}

fn normalizuj_wzor(s: &Value) -> String {
    let surowy = tekst_pythona(s);
    let przyciety = py_strip(&surowy);
    let bez_ukosnikow = przyciety.trim_matches('/');
    bez_ukosnikow.strip_suffix(".md").unwrap_or(bez_ukosnikow).to_owned()
}

/// `ocena(ix, zestaw, ...)`: trafność przypomnień (hit@k, MRR, czasy) na zestawie pytań.
pub(crate) fn ocena(ix: &mut Indeks, zestaw: &[Value], opcje: Szukanie<'_>, pomin_tozsamosc: &str) -> Result<Value, Blad> {
    sprawdz_zestaw(zestaw)?;
    odswiez_ix(ix)?;
    let mut pytania: Vec<Value> = Vec::new();
    let mut czasy: Vec<f64> = Vec::new();
    for p in zestaw {
        let Value::Object(obj) = p else {
            return Err(blad_zestawu());
        };
        let pytanie_val = obj.get("pytanie").cloned().unwrap_or(Value::Null);
        let pytanie_tekst = tekst_pythona(&pytanie_val);
        let Some(Value::Array(wzor_arr)) = obj.get("wzor") else {
            return Err(blad_zestawu());
        };
        let mut wzor: Vec<String> = wzor_arr.iter().map(normalizuj_wzor).collect();
        let poczatkowy = wzor.clone();
        let mut dodatki = Vec::new();
        for s in &poczatkowy {
            if !ix.sk.istnieje(s)?
                && let Some(n) = ix.sk.przekierowanie(s)?
                && !n.is_empty()
                && !poczatkowy.contains(&n)
            {
                dodatki.push(n);
            }
        }
        wzor.extend(dodatki);

        let start = Instant::now();
        odswiez_ix(ix)?;
        let wewnetrzne = Szukanie {
            limit: opcje.limit,
            folder: None,
            agent: None,
            zrodla: false,
            zakres: opcje.zakres,
            wektory: opcje.wektory,
            silnik: opcje.silnik,
            wlasna_baza: opcje.wlasna_baza,
        };
        let (wyniki, temat) = przypomnienie_z_tematem(ix, &pytanie_tekst, wewnetrzne, pomin_tozsamosc)?;
        let ms = zaokraglij(start.elapsed().as_secs_f64() * 1000.0, 1);
        let sciezki: Vec<String> = wyniki
            .iter()
            .map(|t| t.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned())
            .collect();
        // temat stoi w przypomnieniu przed notatkami i ma własne miejsce
        let temat = temat.map(|t| t.rel);
        let pozycja = if temat.as_ref().is_some_and(|t| trafia(t, &wzor)) {
            1
        } else {
            sciezki.iter().position(|s| trafia(s, &wzor)).map_or(0usize, |i| i + 1)
        };
        czasy.push(ms);
        let mut pm = Map::new();
        pm.insert("pytanie".to_owned(), pytanie_val);
        pm.insert(
            "wzor".to_owned(),
            Value::Array(wzor.into_iter().map(Value::String).collect()),
        );
        pm.insert(
            "wyniki".to_owned(),
            Value::Array(sciezki.into_iter().map(Value::String).collect()),
        );
        pm.insert("temat".to_owned(), temat.map_or(Value::Null, Value::String));
        pm.insert("pozycja".to_owned(), Value::from(pozycja as i64));
        pm.insert("ms".to_owned(), Value::from(ms));
        pm.insert("silnik".to_owned(), Value::String(ix.silnik.clone()));
        pytania.push(Value::Object(pm));
    }
    let n = pytania.len();
    let trafione = pytania
        .iter()
        .filter(|p| p.get("pozycja").and_then(Value::as_u64).unwrap_or(0) > 0)
        .count();
    let mut posortowane = czasy.clone();
    posortowane.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mediana = if n > 0 {
        (posortowane[(n - 1) / 2] + posortowane[n / 2]) / 2.0
    } else {
        0.0
    };
    let mut silniki = Map::new();
    for p in &pytania {
        let s = p.get("silnik").and_then(Value::as_str).unwrap_or("").to_owned();
        let ile = silniki.get(s.as_str()).and_then(Value::as_i64).unwrap_or(0) + 1;
        silniki.insert(s, Value::from(ile));
    }
    let hit_at_k = if n > 0 {
        zaokraglij(trafione as f64 / n as f64, 3)
    } else {
        0.0
    };
    let mut suma_mrr = 0.0f64;
    for p in &pytania {
        let pozycja = p.get("pozycja").and_then(Value::as_u64).unwrap_or(0);
        if pozycja > 0 {
            suma_mrr += 1.0 / pozycja as f64;
        }
    }
    let mrr = if n > 0 { zaokraglij(suma_mrr / n as f64, 3) } else { 0.0 };
    let ms_mediana = zaokraglij(mediana, 1);
    let ms_p95 = if n > 0 {
        let idx = (0.95 * (n as f64 - 1.0)).round_ties_even() as usize;
        posortowane[idx.min(n - 1)]
    } else {
        0.0
    };
    let ms_max = czasy.iter().fold(0.0f64, |m, &x| if x > m { x } else { m });
    let mut wynik = Map::new();
    wynik.insert("pytan".to_owned(), Value::from(n as i64));
    wynik.insert("k".to_owned(), Value::from(opcje.limit as i64));
    wynik.insert("trafione".to_owned(), Value::from(trafione as i64));
    wynik.insert("hit_at_k".to_owned(), Value::from(hit_at_k));
    wynik.insert("mrr".to_owned(), Value::from(mrr));
    wynik.insert("ms_mediana".to_owned(), Value::from(ms_mediana));
    wynik.insert("ms_p95".to_owned(), Value::from(ms_p95));
    wynik.insert("ms_max".to_owned(), Value::from(ms_max));
    wynik.insert("silniki".to_owned(), Value::Object(silniki));
    wynik.insert("pytania".to_owned(), Value::Array(pytania));
    Ok(Value::Object(wynik))
}

#[cfg(test)]
mod testy_folderu {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use jarvo_skarbiec::skarbiec::{Skarbiec, sklej};
    use serde_json::{Map, json};

    #[test]
    fn wektory_szukaja_w_folderze_a_nie_w_calym_skarbcu() {
        let z = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
        assert_eq!(zakres_folderu(None, &z(&["user/"])), Some(z(&["user/"])));
        assert_eq!(zakres_folderu(Some("inspiracje"), &[]), Some(z(&["inspiracje/"])));
        assert_eq!(
            zakres_folderu(Some("inspiracje/"), &z(&["inspiracje/", "user/"])),
            Some(z(&["inspiracje/"]))
        );
        assert_eq!(
            zakres_folderu(Some("projekty"), &z(&["projekty/sklep/", "user/"])),
            Some(z(&["projekty/sklep/"]))
        );
        assert_eq!(zakres_folderu(Some("inspiracje"), &z(&["user/"])), None);
        // 60 bliższych wektorów z innego folderu nie zasłania jedynego z szukanego
        let wektor = |x: f32| [x, 1.0f32].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let mut wiersze: Vec<(String, Vec<u8>)> = (0..60)
            .map(|i| (format!("projekty/hosting {i}"), wektor(1.0)))
            .collect();
        wiersze.push(("inspiracje/strona".to_owned(), wektor(0.2)));
        let pytania = vec![vec![1.0f32, 1.0]];
        let w_calym = najblizsze_wektory(&wiersze, &pytania, 10, &[]);
        assert!(w_calym.iter().all(|(s, _)| s.starts_with("projekty/")));
        let w_folderze = najblizsze_wektory(
            &wiersze,
            &pytania,
            10,
            &zakres_folderu(Some("inspiracje"), &[]).unwrap(),
        );
        assert_eq!(
            w_folderze.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            ["inspiracje/strona"]
        );
    }

    #[test]
    fn szukaj_wektorami_w_folderze_widzi_notatke_spoza_czolowki_skarbca() {
        #[derive(Debug)]
        struct StalyOsadzacz;
        impl Osadzacz for StalyOsadzacz {
            fn model(&self) -> String {
                "test".to_owned()
            }
            fn osadz(&self, teksty: &[String], _: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad> {
                Ok(Some(vec![vec![1.0, 0.0]; teksty.len()]))
            }
        }
        let kat = Katalog::nowy();
        let (root, stan) = (kat.sciezka().join("knowledge"), kat.sciezka().join("state"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&stan).unwrap();
        let sk = Skarbiec::nowy(&root, &stan).unwrap();
        let fm = |typ: &str| Map::from_iter([("typ".to_owned(), json!(typ))]);
        for i in 0..60 {
            sk.zapisz_plik(
                &format!("projekty/p{i}"),
                &sklej(&fm("projekt"), &format!("# P{i}\n\nInna treść.\n")),
            )
            .unwrap();
        }
        sk.zapisz_plik(
            "inspiracje/strona",
            &sklej(&fm("inspiracja"), "# Strona\n\nTylko wektor.\n"),
        )
        .unwrap();
        let mut ix = Indeks::nowy(sk).unwrap();
        ix.odswiez(false, &mut |_: &str| {}).unwrap();
        let wek = |x: f32, y: f32| [x, y].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        {
            let db = ix.baza().unwrap();
            for i in 0..60 {
                db.execute(
                    "INSERT INTO wektory(sciezka, hash, model, wektor, mtime, rozmiar) VALUES (?1, '', 'test', ?2, 0.0, 0)",
                    params![format!("projekty/p{i}"), wek(1.0, 0.0)],
                ).unwrap();
            }
            db.execute(
                "INSERT INTO wektory(sciezka, hash, model, wektor, mtime, rozmiar) VALUES ('inspiracje/strona', '', 'test', ?1, 0.0, 0)",
                params![wek(0.5, 0.5)],
            ).unwrap();
        }
        let opcje = Szukanie {
            folder: Some("inspiracje"),
            wektory: Some(&StalyOsadzacz),
            silnik: Some("wektory"),
            ..Szukanie::default()
        };
        let sciezki: Vec<String> = szukaj(&mut ix, "zapytanie bez slow z notatek", opcje)
            .unwrap()
            .iter()
            .map(|w| w["sciezka"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(sciezki, ["inspiracje/strona"]);
    }

    #[test]
    fn szukanie_w_folderze_widzi_notatke_spoza_czolowki_calego_skarbca() {
        let kat = Katalog::nowy();
        let (root, stan) = (kat.sciezka().join("knowledge"), kat.sciezka().join("state"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&stan).unwrap();
        let sk = Skarbiec::nowy(&root, &stan).unwrap();
        let fm = |typ: &str| Map::from_iter([("typ".to_owned(), json!(typ))]);
        // 60 trafniejszych notatek z innego folderu nie może zasłonić jedynej z szukanego
        for i in 0..60 {
            let tresc = format!("# Hosting {i}\n\n**Hosting hosting hosting.**\n");
            sk.zapisz_plik(&format!("projekty/hosting {i}"), &sklej(&fm("projekt"), &tresc))
                .unwrap();
        }
        let dluga = format!(
            "# Strona\n\n**Ładna strona.**\n\n{}Hosting tani.\n",
            "Opis układu strony. ".repeat(40)
        );
        sk.zapisz_plik("inspiracje/strona", &sklej(&fm("inspiracja"), &dluga))
            .unwrap();
        let mut ix = Indeks::nowy(sk).unwrap();
        ix.odswiez(false, &mut |_: &str| {}).unwrap();
        let opcje = Szukanie {
            folder: Some("inspiracje"),
            ..Szukanie::default()
        };
        let sciezki: Vec<String> = szukaj(&mut ix, "hosting", opcje)
            .unwrap()
            .iter()
            .map(|w| w["sciezka"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(sciezki, ["inspiracje/strona"]);
    }
}
