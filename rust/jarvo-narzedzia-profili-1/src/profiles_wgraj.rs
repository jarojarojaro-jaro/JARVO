//! Wgrywanie stron właściciela na hosting (SEOHost) przez SSH, tylko planu przypiętego do odcisku.
//!
//! Każda strona to repo `jarojarojaro-jaro/<domena>`, którego korzeń to dokładnie `public_html` serwera; gałąź `main`
//! = strona na żywo. Metadane repo (`.git/`, `.github/`, `.gitignore`, `.strona.json`) nigdy nie trafiają na serwer.
//! Pliki pasujące do `chronione` z `.strona.json` narzędzie nigdy nie wysyła i nigdy nie usuwa; śledzony plik pasujący
//! do `chronione` jest pomijany z ostrzeżeniem. Śledzony plik pasujący do `.gitignore` strony (sekret dodany na siłę)
//! = odmowa.
//!
//! Zasady hostingu: jedno połączenie SSH na przebieg (ControlMaster, przez nie każde ssh i rsync), jedna próba
//! logowania (nieudane logowania banują IP dla wszystkich stron), jedno wgrywanie naraz w całej flocie (blokada w
//! katalogu stanu), sprawdzanie sumami sha256 przez to samo połączenie, nigdy seriami zapytań HTTP.
//!
//! Logika bez Pythona; wiązanie: `rust/jarvo-py/src/profiles_wgraj.rs`. Katalogi `_sciezki` pochodzą z
//! `crate::profiles__sciezki`, a połączenie z serwerem z implementacji traitu `Polaczenie`.

use crate::profiles_prosty::liczba_ujemna;
use std::collections::{HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Number, Value};

use crate::profiles__sciezki;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{self, dumps, repr_wartosci, zaokraglij};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie, Zamek};
use jarvo_fundament::sciezka::{nazwa_path, tekst_sciezki, zlacz_wiele};
use jarvo_fundament::skrot;
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

pub(crate) const HOST_DOMYSLNY: &str = "seohost";
pub(crate) const METADANE: [&str; 4] = ["/.git", "/.github/", "/.gitignore", "/.strona.json"];
pub(crate) const ROZSZERZENIA_TEKSTU: [&str; 5] = [".html", ".js", ".json", ".txt", ".xml"];
pub(crate) const KLUCZE: [(&str, &str); 9] = [
    ("domena", "str"),
    ("katalog_na_serwerze", "str"),
    ("zrodlo", "str"),
    ("chronione", "list"),
    ("kopie_na_serwerze", "int"),
    ("z_buildu", "list"),
    ("zakazane_sciezki", "list"),
    ("zakazane_wzorce", "list"),
    ("wymagane_teksty", "dict"),
];
pub(crate) const BEZPIECZNA_SCIEZKA_WZOR: &str = r"[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*";
pub(crate) const DOMENA_WZOR: &str = r"[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+";
pub(crate) const KOPIA_WZOR: &str = r"\d{8}-\d{6}\.tar\.gz";
pub(crate) const POKAZ_MAX: usize = 100;
pub(crate) const KOD_WERYFIKACJI: i32 = 3;
pub(crate) const SUMA: &str =
    r#"if command -v sha256sum >/dev/null 2>&1; then S="sha256sum --"; else S="shasum -a 256 --"; fi"#;

static BEZPIECZNA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\A{BEZPIECZNA_SCIEZKA_WZOR}\z")).unwrap());
static DOMENA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{DOMENA_WZOR}\z")).unwrap());
static KOPIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{KOPIA_WZOR}\z")).unwrap());

fn odmowa(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Odmowa, tekst)
}

fn jest_odmowa(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::Odmowa,
            ..
        }
    )
}

/// Wynik polecenia po stronie serwera (odpowiednik `subprocess.CompletedProcess`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikUruchomienia {
    pub kod: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Strona serwera: `uruchom` wykonuje skrypt sh w katalogu domowym, `rsync_cel`/`rsync_opcje` wskazują cel rsync.
pub trait Polaczenie {
    fn potrzebne(&self) -> Result<Vec<String>, Blad>;
    fn otworz(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad>;
    fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad>;
    fn uruchom(
        &mut self,
        skrypt: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<WynikUruchomienia, Blad>;
    fn rsync_opcje(&self) -> Result<Vec<String>, Blad>;
    fn rsync_cel(&self, katalog: &str) -> Result<String, Blad>;
    fn opis(&self) -> Result<String, Blad>;
}

// ---------------------------------------------------------------- wzorce (rsync i gitignore)

fn wzorzec_re(wz: &str) -> String {
    let znaki: Vec<char> = wz.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '*' {
            if i + 1 < znaki.len() && znaki[i + 1] == '*' {
                out.push_str(".*");
                i += 2;
                continue;
            }
            out.push_str("[^/]*");
        } else if c == '?' {
            out.push_str("[^/]");
        } else if c == '[' {
            let start = if i + 1 < znaki.len() && matches!(znaki[i + 1], '!' | '^') {
                i + 2
            } else {
                i + 1
            };
            let od = if start < znaki.len() && znaki[start] == ']' {
                start + 1
            } else {
                start
            };
            if let Some(j) = (od..znaki.len()).find(|&k| znaki[k] == ']') {
                let mut body: String = znaki[i + 1..j].iter().collect();
                if let Some(reszta) = body.strip_prefix('!').or_else(|| body.strip_prefix('^')) {
                    body = format!("^{reszta}");
                }
                out.push('[');
                out.push_str(&body.replace('\\', "\\\\"));
                out.push(']');
                i = j + 1;
                continue;
            }
            out.push_str(&regex::escape(&c.to_string()));
        } else {
            out.push_str(&regex::escape(&c.to_string()));
        }
        i += 1;
    }
    out
}

/// Wzorzec ścieżki względem public_html. Styl rsync (`chronione`, reguły `--filter`): `/` na początku kotwiczy w
/// korzeniu, `/` w środku albo `**` = dopasowanie do końcówki ścieżki od granicy katalogu, bez `/` = do nazwy na
/// każdym poziomie, `/` na końcu = tylko katalog. Styl gitignore różni się jednym: `/` w środku kotwiczy w korzeniu.
#[derive(Debug, Clone)]
pub(crate) struct Wzorzec {
    pub tekst: String,
    pub katalog: bool,
    pub pelna: bool,
    pub wzor: String,
    pub wzor_py: String,
    regex: Regex,
}

impl Wzorzec {
    pub(crate) fn nowy(tekst: &str, gitignore: bool) -> Result<Wzorzec, Blad> {
        let katalog = tekst.ends_with('/');
        let p = tekst.trim_end_matches('/');
        let zakotwiczony = p.starts_with('/') || (gitignore && p.contains('/'));
        let p = p.trim_start_matches('/');
        let pelna = zakotwiczony || p.contains('/') || p.contains("**");
        let rx = wzorzec_re(p);
        let wzor = if zakotwiczony || !pelna {
            format!(r"\A{rx}\z")
        } else {
            format!(r"\A(?:.*/)?{rx}\z")
        };
        let wzor_py = if zakotwiczony || !pelna {
            format!(r"{rx}\Z")
        } else {
            format!(r"(?:.*/)?{rx}\Z")
        };
        let regex = RegexBuilder::new(&wzor)
            .dot_matches_new_line(true)
            .build()
            .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
        Ok(Wzorzec {
            tekst: tekst.to_owned(),
            katalog,
            pelna,
            wzor,
            wzor_py,
            regex,
        })
    }

    fn pasuje_poziom(&self, sciezka: &str, katalog: bool) -> bool {
        if self.katalog && !katalog {
            return false;
        }
        let cel = if self.pelna {
            sciezka
        } else {
            sciezka.rsplit('/').next().unwrap_or(sciezka)
        };
        self.regex.is_match(cel)
    }

    pub(crate) fn pasuje(&self, sciezka: &str) -> bool {
        let mut poczatek = 0usize;
        while let Some(i) = sciezka[poczatek..].find('/') {
            let koniec = poczatek + i;
            if self.pasuje_poziom(&sciezka[..koniec], true) {
                return true;
            }
            poczatek = koniec + 1;
        }
        self.pasuje_poziom(sciezka, false)
    }
}

fn pasuje_ktorys(wzorce: &[Wzorzec], sciezka: &str) -> bool {
    wzorce.iter().any(|w| w.pasuje(sciezka))
}

static WZ_METADANE_STATIC: LazyLock<Vec<Wzorzec>> = LazyLock::new(|| {
    METADANE
        .iter()
        .map(|w| Wzorzec::nowy(w, false).expect("wzorzec metadanych"))
        .collect()
});

pub(crate) fn wz_metadane() -> &'static [Wzorzec] {
    WZ_METADANE_STATIC.as_slice()
}

fn pasuje_metadane(sciezka: &str) -> bool {
    pasuje_ktorys(wz_metadane(), sciezka)
}

/// Proste wzorce `.gitignore` (nazwy, `*`, ścieżki z `/`); komentarze, puste linie i negacje pomijane.
pub(crate) fn wzorce_gitignore(tekst: &str) -> Result<Vec<Wzorzec>, Blad> {
    let mut wynik = Vec::new();
    for linia in linie(tekst) {
        let linia = system::py_strip(linia);
        if !linia.is_empty() && !linia.starts_with('#') && !linia.starts_with('!') {
            wynik.push(Wzorzec::nowy(linia, true)?);
        }
    }
    Ok(wynik)
}

// ---------------------------------------------------------------- wyrażenia regularne z konfiguracji

#[derive(Debug, Clone)]
struct Warunek {
    wstecz: bool,
    zaprzeczony: bool,
    regex: Regex,
}

impl Warunek {
    fn spelniony(&self, tekst: &str, pozycja: usize) -> bool {
        let ok = if self.wstecz {
            self.regex.is_match(&tekst[..pozycja])
        } else {
            self.regex.is_match(&tekst[pozycja..])
        };
        if self.zaprzeczony { !ok } else { ok }
    }
}

#[derive(Debug, Clone)]
struct Wyrazenie {
    rdzen: Regex,
    poczatek: Vec<Warunek>,
    koniec: Vec<Warunek>,
}

fn znajdz_koniec_grupy(znaki: &[char], start: usize) -> Option<usize> {
    let mut glebokosc = 0usize;
    let mut w_klasie = false;
    let mut i = start;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if w_klasie {
            if c == ']' {
                w_klasie = false;
            }
        } else if c == '[' {
            w_klasie = true;
        } else if c == '(' {
            glebokosc += 1;
        } else if c == ')' {
            glebokosc = glebokosc.saturating_sub(1);
            if glebokosc == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

struct Wyodrebnione {
    rdzen: String,
    poczatek: Vec<(bool, bool, String)>,
    koniec: Vec<(bool, bool, String)>,
}

fn podziel_wyrazenie(wz: &str) -> Result<Wyodrebnione, String> {
    let znaki: Vec<char> = wz.chars().collect();
    let mut spans: Vec<(usize, usize, bool, bool, String)> = Vec::new();
    let mut glebokosc = 0usize;
    let mut w_klasie = false;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if w_klasie {
            if c == ']' {
                w_klasie = false;
            }
            i += 1;
            continue;
        }
        if c == '[' {
            w_klasie = true;
            i += 1;
            continue;
        }
        if c == '(' {
            if glebokosc == 0 && znaki.get(i + 1) == Some(&'?') {
                let (wstecz, zaprzeczony, prefiks) = match (znaki.get(i + 2).copied(), znaki.get(i + 3).copied()) {
                    (Some('<'), Some('!')) => (true, true, 4),
                    (Some('<'), Some('=')) => (true, false, 4),
                    (Some('!'), _) => (false, true, 3),
                    (Some('='), _) => (false, false, 3),
                    _ => (false, false, 0),
                };
                if prefiks > 0 {
                    let Some(koniec) = znajdz_koniec_grupy(&znaki, i) else {
                        return Err("unterminated subpattern".to_owned());
                    };
                    let inner: String = znaki[i + prefiks..koniec].iter().collect();
                    spans.push((i, koniec + 1, wstecz, zaprzeczony, inner));
                    i = koniec + 1;
                    continue;
                }
            }
            glebokosc += 1;
            i += 1;
            continue;
        }
        if c == ')' {
            glebokosc = glebokosc.saturating_sub(1);
            i += 1;
            continue;
        }
        i += 1;
    }
    if spans.is_empty() {
        return Ok(Wyodrebnione {
            rdzen: wz.to_owned(),
            poczatek: Vec::new(),
            koniec: Vec::new(),
        });
    }
    // Prefiks to ciąg lookaroundów od początku wzorca (każdy zaczyna się tam, gdzie skończył się poprzedni).
    let mut wiodacy_koniec = 0usize;
    let mut poczatek = Vec::new();
    for span in &spans {
        if span.0 == wiodacy_koniec {
            wiodacy_koniec = span.1;
            poczatek.push((span.2, span.3, span.4.clone()));
        } else {
            break;
        }
    }
    let mut koncowy_poczatek = znaki.len();
    let mut koniec = Vec::new();
    for span in spans.iter().rev() {
        if span.1 == koncowy_poczatek {
            koncowy_poczatek = span.0;
            koniec.push((span.2, span.3, span.4.clone()));
        } else {
            break;
        }
    }
    koniec.reverse();
    let pozostale: Vec<&(usize, usize, bool, bool, String)> = spans
        .iter()
        .filter(|span| span.0 >= wiodacy_koniec && span.1 <= koncowy_poczatek)
        .collect();
    if !pozostale.is_empty() {
        return Err("look-around w środku wzorca nie jest obsługiwany".to_owned());
    }
    if wiodacy_koniec > koncowy_poczatek {
        return Ok(Wyodrebnione {
            rdzen: String::new(),
            poczatek,
            koniec,
        });
    }
    let rdzen: String = znaki[wiodacy_koniec..koncowy_poczatek].iter().collect();
    Ok(Wyodrebnione {
        rdzen,
        poczatek,
        koniec,
    })
}

fn warunek(wstecz: bool, zaprzeczony: bool, inner: &str) -> Result<Warunek, String> {
    let wzor = if wstecz {
        format!("(?:{inner})\\z")
    } else {
        format!("\\A(?:{inner})")
    };
    let regex = Regex::new(&wzor).map_err(|e| e.to_string())?;
    Ok(Warunek {
        wstecz,
        zaprzeczony,
        regex,
    })
}

impl Wyrazenie {
    fn nowy(wz: &str) -> Result<Wyrazenie, String> {
        let czesci = podziel_wyrazenie(wz)?;
        let rdzen = Regex::new(&czesci.rdzen).map_err(|e| e.to_string())?;
        let mut poczatek = Vec::new();
        for (wstecz, zaprzeczony, inner) in &czesci.poczatek {
            poczatek.push(warunek(*wstecz, *zaprzeczony, inner)?);
        }
        let mut koniec = Vec::new();
        for (wstecz, zaprzeczony, inner) in &czesci.koniec {
            koniec.push(warunek(*wstecz, *zaprzeczony, inner)?);
        }
        Ok(Wyrazenie {
            rdzen,
            poczatek,
            koniec,
        })
    }

    fn szukaj(&self, tekst: &str) -> Option<(usize, String)> {
        for m in self.rdzen.find_iter(tekst) {
            let (start, koniec) = (m.start(), m.end());
            if self.poczatek.iter().all(|w| w.spelniony(tekst, start))
                && self.koniec.iter().all(|w| w.spelniony(tekst, koniec))
            {
                return Some((start, tekst[start..koniec].to_owned()));
            }
        }
        None
    }
}

// ---------------------------------------------------------------- konfiguracja strony

#[derive(Debug, Clone)]
pub(crate) struct Konfiguracja {
    pub domena: String,
    pub katalog_na_serwerze: String,
    pub zrodlo: String,
    pub chronione: Vec<String>,
    pub kopie_na_serwerze: i64,
    pub z_buildu: Vec<String>,
    pub zakazane_sciezki: Vec<String>,
    pub zakazane_wzorce: Vec<String>,
    pub wymagane_teksty: Vec<(String, String)>,
    pub wartosc: Value,
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let koncowka = format!(" at line {} column {}", e.line(), e.column());
        let surowy = pelny.strip_suffix(&koncowka).unwrap_or(&pelny);
        let komunikat = match surowy {
            "EOF while parsing a value" | "expected value" => "Expecting value",
            "key must be a string" | "EOF while parsing an object" => {
                "Expecting property name enclosed in double quotes"
            }
            "trailing characters" => "Extra data",
            "EOF while parsing a string" => "Unterminated string starting at",
            inne => inne,
        };
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn zgodny_typ(v: &Value, typ: &str) -> bool {
    match typ {
        "str" => v.is_string(),
        "list" => v.is_array(),
        "dict" => v.is_object(),
        "int" => v.as_i64().is_some() || v.as_u64().is_some(),
        _ => false,
    }
}

fn wartosc_i64(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_u64().map(|u| u.min(i64::MAX as u64) as i64))
}

fn pole_str(mapa: &Map<String, Value>, klucz: &str) -> Result<String, Blad> {
    pole_wartosci(mapa, klucz)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("{klucz}: oczekiwany tekst")))
}

fn pole_wartosci<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    mapa.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned()))
}

impl Konfiguracja {
    pub(crate) fn z_wartosci(v: &Value) -> Result<Konfiguracja, Blad> {
        let mapa = v
            .as_object()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, ".strona.json: oczekiwany obiekt JSON"))?;
        let tekst = |klucz: &str| pole_str(mapa, klucz);
        let lista = |klucz: &str| -> Vec<String> {
            mapa.get(klucz)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let wymagane = mapa
            .get("wymagane_teksty")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let kopie = pole_wartosci(mapa, "kopie_na_serwerze")?
            .as_i64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "kopie_na_serwerze: oczekiwana liczba"))?;
        Ok(Konfiguracja {
            domena: tekst("domena")?,
            katalog_na_serwerze: tekst("katalog_na_serwerze")?,
            zrodlo: tekst("zrodlo")?,
            chronione: lista("chronione"),
            kopie_na_serwerze: kopie,
            z_buildu: lista("z_buildu"),
            zakazane_sciezki: lista("zakazane_sciezki"),
            zakazane_wzorce: lista("zakazane_wzorce"),
            wymagane_teksty: wymagane,
            wartosc: v.clone(),
        })
    }
}

pub(crate) fn wczytaj_konfiguracje(tekst: &str) -> Result<Konfiguracja, Blad> {
    let k = match parsuj_json(tekst) {
        Ok(v) => v,
        Err(e) => return Err(odmowa(format!(".strona.json nie jest poprawnym JSON: {e}"))),
    };
    let Value::Object(k) = k else {
        return Err(odmowa(".strona.json: oczekiwany obiekt JSON"));
    };
    let mut bledy: Vec<String> = Vec::new();
    for x in k.keys() {
        if !KLUCZE.iter().any(|(klucz, _)| *klucz == x) {
            bledy.push(format!("nieznany klucz {}", system::repr_napisu(x)));
        }
    }
    for (klucz, typ) in KLUCZE {
        match k.get(klucz) {
            None => bledy.push(format!("brak klucza {}", system::repr_napisu(klucz))),
            Some(v) if !zgodny_typ(v, typ) => {
                bledy.push(format!("{} ma zły typ (oczekiwany {typ})", system::repr_napisu(klucz)));
            }
            Some(_) => {}
        }
    }
    if !bledy.is_empty() {
        return Err(odmowa(format!(".strona.json: {}", bledy.join("; "))));
    }
    let domena = k.get("domena").and_then(Value::as_str).unwrap_or_default().to_owned();
    if !DOMENA_RE.is_match(&domena) {
        bledy.push(format!("domena {} niepoprawna", system::repr_napisu(&domena)));
    }
    let kat = k
        .get("katalog_na_serwerze")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if !BEZPIECZNA_RE.is_match(&kat) || kat.split('/').any(|c| c == "." || c == "..") {
        bledy.push(format!(
            "katalog_na_serwerze {}: tylko ścieżka względem katalogu domowego, bez „..” i znaków specjalnych",
            system::repr_napisu(&kat)
        ));
    }
    let kopie = k.get("kopie_na_serwerze").and_then(wartosc_i64).unwrap_or(0);
    if kopie < 1 {
        bledy.push("kopie_na_serwerze musi być ≥ 1".to_owned());
    }
    let chronione_wart = k
        .get("chronione")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut chronione = Vec::new();
    for w in &chronione_wart {
        let tekst_w = match w {
            Value::String(s) => s,
            inne => {
                bledy.push(format!("chronione: zły wzorzec {}", repr_wartosci(inne)));
                continue;
            }
        };
        if tekst_w.trim_matches('/').is_empty()
            || tekst_w != system::py_strip(tekst_w)
            || tekst_w.starts_with('!')
            || tekst_w.contains('\n')
        {
            bledy.push(format!("chronione: zły wzorzec {}", system::repr_napisu(tekst_w)));
        } else {
            chronione.push(tekst_w.clone());
        }
    }
    let z_buildu_wart = k.get("z_buildu").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut z_buildu = Vec::new();
    for w in &z_buildu_wart {
        let tekst_w = match w {
            Value::String(s) => s,
            inne => {
                bledy.push(format!(
                    "z_buildu: {} musi być nazwą wpisu w korzeniu strony (nie metadaną)",
                    repr_wartosci(inne)
                ));
                continue;
            }
        };
        if !BEZPIECZNA_RE.is_match(tekst_w)
            || tekst_w.contains('/')
            || tekst_w == "."
            || tekst_w == ".."
            || pasuje_metadane(tekst_w)
        {
            bledy.push(format!(
                "z_buildu: {} musi być nazwą wpisu w korzeniu strony (nie metadaną)",
                system::repr_napisu(tekst_w)
            ));
        } else {
            z_buildu.push(tekst_w.clone());
        }
    }
    let zakazane_sciezki_wart = k
        .get("zakazane_sciezki")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut zakazane_sciezki = Vec::new();
    for w in &zakazane_sciezki_wart {
        let tekst_w = match w {
            Value::String(s) => s,
            inne => {
                bledy.push(format!("zakazane_sciezki: zła ścieżka {}", repr_wartosci(inne)));
                continue;
            }
        };
        if tekst_w.trim_matches('/').is_empty() {
            bledy.push(format!(
                "zakazane_sciezki: zła ścieżka {}",
                system::repr_napisu(tekst_w)
            ));
        } else {
            zakazane_sciezki.push(tekst_w.clone());
        }
    }
    let zakazane_wzorce_wart = k
        .get("zakazane_wzorce")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut zakazane_wzorce = Vec::new();
    for w in &zakazane_wzorce_wart {
        let tekst_w = match w {
            Value::String(s) => s,
            inne => {
                bledy.push(format!(
                    "zakazane_wzorce: {} nie jest wyrażeniem regularnym (first argument must be string or compiled pattern)",
                    repr_wartosci(inne)
                ));
                continue;
            }
        };
        match Wyrazenie::nowy(tekst_w) {
            Ok(_) => zakazane_wzorce.push(tekst_w.clone()),
            Err(e) => bledy.push(format!(
                "zakazane_wzorce: {} nie jest wyrażeniem regularnym ({e})",
                system::repr_napisu(tekst_w)
            )),
        }
    }
    let wymagane_wart = k
        .get("wymagane_teksty")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut wymagane_teksty = Vec::new();
    for (plik, tekst_) in &wymagane_wart {
        match tekst_ {
            Value::String(s) if !s.is_empty() => wymagane_teksty.push((plik.clone(), s.clone())),
            _ => bledy.push(format!(
                "wymagane_teksty[{}]: oczekiwany niepusty tekst",
                system::repr_napisu(plik)
            )),
        }
    }
    if !bledy.is_empty() {
        return Err(odmowa(format!(".strona.json: {}", bledy.join("; "))));
    }
    Ok(Konfiguracja {
        domena,
        katalog_na_serwerze: kat,
        zrodlo: k.get("zrodlo").and_then(Value::as_str).unwrap_or_default().to_owned(),
        chronione,
        kopie_na_serwerze: kopie,
        z_buildu,
        zakazane_sciezki,
        zakazane_wzorce,
        wymagane_teksty,
        wartosc: Value::Object(k),
    })
}

// ---------------------------------------------------------------- git

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plik {
    pub sha256: String,
    pub rozmiar: i64,
    pub sha_git: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlikDrzewa {
    pub tryb: String,
    pub sha: String,
    pub rozmiar: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct Stan {
    pub repo: PathBuf,
    pub konf: Konfiguracja,
    pub rev: String,
    pub odcisk: String,
    pub pliki: Vec<(String, Plik)>,
    pub pominiete_chronione: Vec<String>,
    pub rozmiar: i64,
}

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

struct PlikWejscia {
    sciezka: PathBuf,
}

impl Drop for PlikWejscia {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sciezka);
    }
}

fn plik_wejscia(dane: &[u8]) -> Result<(PlikWejscia, File), Blad> {
    let katalog = std::env::temp_dir();
    for _ in 0..1000 {
        let nr = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let sciezka = katalog.join(format!("jarvo-wgraj-{}-{nr}.tmp", std::process::id()));
        let mut opcje = OpenOptions::new();
        opcje.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&sciezka) {
            Ok(mut plik) => {
                if let Err(e) = plik.write_all(dane) {
                    let _ = fs::remove_file(&sciezka);
                    return Err(Blad::systemu(e, &sciezka));
                }
                if let Err(e) = plik.seek(SeekFrom::Start(0)) {
                    let _ = fs::remove_file(&sciezka);
                    return Err(Blad::systemu(e, &sciezka));
                }
                return Ok((PlikWejscia { sciezka }, plik));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &sciezka)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "nie można utworzyć pliku tymczasowego",
    ))
}

fn uruchom_proces(
    cmd: &mut Command,
    wejscie: Option<&[u8]>,
    limit: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<WynikUruchomienia>, Blad> {
    let _guard: Option<PlikWejscia>;
    if let Some(dane) = wejscie {
        let (guard, plik) = plik_wejscia(dane)?;
        cmd.stdin(Stdio::from(plik));
        _guard = Some(guard);
    } else {
        cmd.stdin(Stdio::null());
        _guard = None;
    }
    let wynik = proces::wynik::<Blad>(
        cmd,
        limit,
        false,
        None,
        &mut || sprawdz_przerwanie(przerwanie),
        &mut proces::spij,
    )?;
    match wynik {
        Ok(Some(out)) => Ok(Some(WynikUruchomienia {
            kod: proces::kod(out.status),
            stdout: out.stdout,
            stderr: out.stderr,
        })),
        Ok(None) => Ok(None),
        Err(e) => Err(Blad::systemu(e, Path::new(cmd.get_program()))),
    }
}

fn uruchom_bez_limitu(
    cmd: &mut Command,
    wejscie: Option<&[u8]>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikUruchomienia, Blad> {
    match uruchom_proces(cmd, wejscie, Duration::MAX, przerwanie)? {
        Some(wynik) => Ok(wynik),
        None => Err(Blad::bez_sciezki(io::Error::new(
            io::ErrorKind::TimedOut,
            "proces przekroczył limit czasu",
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WynikGit {
    Tekst(String),
    Proces(WynikUruchomienia),
}

pub(crate) fn git(
    repo: &Path,
    args: &[String],
    wejscie: Option<&[u8]>,
    tekst: bool,
    sprawdz: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikGit, Blad> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo.as_os_str());
    for arg in args {
        cmd.arg(arg);
    }
    let wynik = uruchom_bez_limitu(&mut cmd, wejscie, przerwanie)?;
    if sprawdz && wynik.kod != 0 {
        let stderr_tekst = String::from_utf8_lossy(&wynik.stderr);
        let stderr = system::py_strip(&stderr_tekst);
        return Err(odmowa(format!("git {}: {stderr}", args.join(" "))));
    }
    if tekst {
        Ok(WynikGit::Tekst(String::from_utf8_lossy(&wynik.stdout).into_owned()))
    } else {
        Ok(WynikGit::Proces(wynik))
    }
}

fn args_git(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

fn git_wynik(
    repo: &Path,
    args: &[&str],
    sprawdz: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikUruchomienia, Blad> {
    match git(repo, &args_git(args), None, false, sprawdz, przerwanie)? {
        WynikGit::Proces(wynik) => Ok(wynik),
        WynikGit::Tekst(_) => unreachable!(),
    }
}

fn git_tekst(
    repo: &Path,
    args: &[&str],
    sprawdz: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    match git(repo, &args_git(args), None, true, sprawdz, przerwanie)? {
        WynikGit::Tekst(tekst) => Ok(tekst),
        WynikGit::Proces(_) => unreachable!(),
    }
}

fn dekoduj_scisly(bajty: Vec<u8>) -> Result<String, Blad> {
    match String::from_utf8(bajty) {
        Ok(tekst) => Ok(tekst),
        Err(e) => {
            let utf = e.utf8_error();
            let bajty = e.into_bytes();
            Err(Blad::utf8(&bajty, utf))
        }
    }
}

fn rev_commit(repo: &Path, rev: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    let arg = format!("{rev}^{{commit}}");
    let wynik = git_wynik(
        repo,
        &["rev-parse", "--verify", "--quiet", arg.as_str()],
        false,
        przerwanie,
    )?;
    if wynik.kod != 0 {
        return Err(odmowa(format!(
            "Nie ma wersji {} w repo {}",
            system::repr_napisu(rev),
            tekst_sciezki(repo)
        )));
    }
    let tekst = dekoduj_scisly(wynik.stdout)?;
    Ok(system::py_strip(&tekst).to_owned())
}

pub(crate) fn odcisk_wersji(repo: &Path, rev: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    let arg = format!("{rev}^{{tree}}");
    let out = git_tekst(repo, &["rev-parse", arg.as_str()], true, przerwanie)?;
    Ok(system::py_strip(&out).to_owned())
}

pub(crate) fn pliki_wersji(
    repo: &Path,
    rev: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, PlikDrzewa)>, Blad> {
    let out = git_tekst(
        repo,
        &["ls-tree", "-r", "-z", "--long", "--full-tree", rev],
        true,
        przerwanie,
    )?;
    let mut wynik = Vec::new();
    for wpis in out.split('\0') {
        if wpis.is_empty() {
            continue;
        }
        let (meta, sciezka) = wpis
            .split_once('\t')
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "zły wpis ls-tree"))?;
        let czesci: Vec<&str> = meta.split_whitespace().collect();
        if czesci.len() != 4 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły wpis ls-tree"));
        }
        let tryb = czesci[0].to_owned();
        let typ = czesci[1];
        let sha = if typ == "blob" {
            czesci[2].to_owned()
        } else {
            typ.to_owned()
        };
        let rozmiar = if czesci[3] == "-" {
            0
        } else {
            json::parsuj::<i64>(czesci[3]).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "invalid literal for int() with base 10: {}",
                        system::repr_napisu(czesci[3])
                    ),
                )
            })?
        };
        wynik.push((sciezka.to_owned(), PlikDrzewa { tryb, sha, rozmiar }));
    }
    Ok(wynik)
}

/// Zawartość obiektów git jednym procesem `git cat-file --batch` na całą serię.
pub(crate) struct Bloby {
    dziecko: Option<Child>,
    wejscie: Option<ChildStdin>,
    odbiornik: Option<mpsc::Receiver<io::Result<Vec<u8>>>>,
    bufor: VecDeque<u8>,
    watek: Option<thread::JoinHandle<()>>,
    zamkniete: bool,
}

impl std::fmt::Debug for Bloby {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bloby").field("zamkniete", &self.zamkniete).finish()
    }
}

impl Bloby {
    pub(crate) fn nowy(repo: &Path) -> Result<Bloby, Blad> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(repo.as_os_str()).args(["cat-file", "--batch"]);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new("git")))?;
        let wejscie = dziecko
            .stdin
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "git cat-file: brak potoku wejścia"))?;
        let mut wyjscie = dziecko
            .stdout
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "git cat-file: brak potoku wyjścia"))?;
        let (nadawca, odbiornik) = mpsc::channel();
        let watek = thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match wyjscie.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if nadawca.send(Ok(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        let _ = nadawca.send(Err(e));
                        break;
                    }
                }
            }
        });
        Ok(Bloby {
            dziecko: Some(dziecko),
            wejscie: Some(wejscie),
            odbiornik: Some(odbiornik),
            bufor: VecDeque::new(),
            watek: Some(watek),
            zamkniete: false,
        })
    }

    fn doloz(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, Blad> {
        let odbiornik = match self.odbiornik.as_ref() {
            Some(o) => o,
            None => return Ok(false),
        };
        loop {
            sprawdz_przerwanie(przerwanie)?;
            match odbiornik.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok(dane)) => {
                    self.bufor.extend(dane);
                    return Ok(true);
                }
                Ok(Err(e)) => return Err(Blad::systemu(e, Path::new("git"))),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
            }
        }
    }

    fn czytaj_linie(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<u8>, Blad> {
        loop {
            if let Some(pozycja) = self.bufor.iter().position(|&b| b == b'\n') {
                let mut linia = Vec::with_capacity(pozycja);
                for _ in 0..pozycja {
                    if let Some(b) = self.bufor.pop_front() {
                        linia.push(b);
                    }
                }
                self.bufor.pop_front();
                return Ok(linia);
            }
            if !self.doloz(przerwanie)? {
                return Ok(self.bufor.drain(..).collect());
            }
        }
    }

    fn czytaj_dokladnie(
        &mut self,
        ile: usize,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<u8>, Blad> {
        while self.bufor.len() < ile {
            if !self.doloz(przerwanie)? {
                break;
            }
        }
        let n = ile.min(self.bufor.len());
        let mut dane = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(b) = self.bufor.pop_front() {
                dane.push(b);
            }
        }
        Ok(dane)
    }

    pub(crate) fn czytaj(&mut self, sha: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<u8>, Blad> {
        let wejscie = self
            .wejscie
            .as_mut()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "I/O operation on closed file"))?;
        wejscie
            .write_all(sha.as_bytes())
            .and_then(|_| wejscie.write_all(b"\n"))
            .and_then(|_| wejscie.flush())
            .map_err(|e| Blad::systemu(e, Path::new("git")))?;
        let naglowek = self.czytaj_linie(przerwanie)?;
        let tekst = String::from_utf8_lossy(&naglowek);
        let czesci: Vec<&str> = tekst.split_whitespace().collect();
        if czesci.len() != 3 {
            return Err(odmowa(format!("git cat-file: brak obiektu {sha}")));
        }
        let rozmiar: usize = czesci[2].parse().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "invalid literal for int() with base 10: {}",
                    system::repr_napisu(czesci[2])
                ),
            )
        })?;
        let dane = self.czytaj_dokladnie(rozmiar, przerwanie)?;
        let _ = self.czytaj_dokladnie(1, przerwanie)?;
        Ok(dane)
    }

    pub(crate) fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        if self.zamkniete {
            return Ok(());
        }
        self.wejscie.take();
        let mut wynik = Ok(());
        if let Some(mut dziecko) = self.dziecko.take() {
            loop {
                if let Err(blad) = sprawdz_przerwanie(przerwanie) {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    wynik = Err(blad);
                    break;
                }
                match dziecko.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if let Err(blad) = jarvo_fundament::sen_z_przerwaniem(0.01, przerwanie) {
                            let _ = dziecko.kill();
                            let _ = dziecko.wait();
                            wynik = Err(blad);
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = dziecko.kill();
                        let _ = dziecko.wait();
                        wynik = Err(Blad::systemu(e, Path::new("git")));
                        break;
                    }
                }
            }
        }
        if let Some(watek) = self.watek.take() {
            let _ = watek.join();
        }
        self.odbiornik = None;
        self.bufor.clear();
        self.zamkniete = true;
        wynik
    }
}

impl Drop for Bloby {
    fn drop(&mut self) {
        if self.zamkniete {
            return;
        }
        self.wejscie.take();
        if let Some(mut dziecko) = self.dziecko.take() {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
        }
        if let Some(watek) = self.watek.take() {
            let _ = watek.join();
        }
        self.odbiornik = None;
        self.bufor.clear();
        self.zamkniete = true;
    }
}

fn zawiera_bajty(dane: &[u8], szukane: &[u8]) -> bool {
    szukane.is_empty() || dane.windows(szukane.len()).any(|okno| okno == szukane)
}

#[derive(Debug)]
struct WynikSprawdzenia {
    konf: Konfiguracja,
    pliki: Vec<(String, Plik)>,
    pominiete: Vec<String>,
}

// ---------------------------------------------------------------- sprawdz (lokalnie)

pub(crate) fn sprawdz(
    repo: &Path,
    rev: &str,
    czyste: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Stan, Blad> {
    let repo = system::realpath(repo.as_os_str()).map_err(Blad::bez_sciezki)?;
    if !repo.join(".git").exists() {
        return Err(odmowa(format!("{} nie jest repo git strony", tekst_sciezki(&repo))));
    }
    if czyste {
        let brud = system::py_strip(&git_tekst(&repo, &["status", "--porcelain"], true, przerwanie)?).to_owned();
        if !brud.is_empty() {
            return Err(odmowa(format!(
                "Repo ma niezatwierdzone zmiany; najpierw commit albo przywrócenie:\n{brud}"
            )));
        }
    }
    let commit = rev_commit(&repo, rev, przerwanie)?;
    let mut drzewo = pliki_wersji(&repo, &commit, przerwanie)?;
    let strona_sha = drzewo
        .iter()
        .find(|(p, _)| p == ".strona.json")
        .map(|(_, d)| d.sha.clone())
        .ok_or_else(|| odmowa(format!("Brak .strona.json w wersji {rev}")))?;
    let gitignore_sha = drzewo
        .iter()
        .find(|(p, _)| p == ".gitignore")
        .map(|(_, d)| d.sha.clone());
    drzewo.sort_by(|a, b| a.0.cmp(&b.0));
    let mut bloby = Bloby::nowy(&repo)?;
    let wynik = (|| -> Result<WynikSprawdzenia, Blad> {
        let strona_dane = bloby.czytaj(&strona_sha, przerwanie)?;
        let konf = wczytaj_konfiguracje(&String::from_utf8_lossy(&strona_dane))?;
        let sekrety = match &gitignore_sha {
            Some(sha) => {
                let dane = bloby.czytaj(sha, przerwanie)?;
                wzorce_gitignore(&String::from_utf8_lossy(&dane))?
            }
            None => Vec::new(),
        };
        let chronione: Vec<Wzorzec> = konf
            .chronione
            .iter()
            .map(|w| Wzorzec::nowy(w, false))
            .collect::<Result<Vec<_>, _>>()?;
        let wyrazenia: Vec<Wyrazenie> = konf
            .zakazane_wzorce
            .iter()
            .map(|w| Wyrazenie::nowy(w).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut bledy: Vec<String> = Vec::new();
        let mut pominiete: Vec<String> = Vec::new();
        let mut pliki: Vec<(String, Plik)> = Vec::new();
        for (sciezka, d) in &drzewo {
            if pasuje_metadane(sciezka) {
                continue;
            }
            if pasuje_ktorys(&sekrety, sciezka) {
                bledy.push(format!(
                    "śledzony sekret {sciezka} (pasuje do .gitignore): usuń go z repo (`git rm --cached {}`) i zmień ten sekret",
                    shlex_quote(sciezka)
                ));
                continue;
            }
            if pasuje_ktorys(&chronione, sciezka) {
                pominiete.push(sciezka.clone());
                continue;
            }
            if d.tryb == "120000" {
                bledy.push(format!("{sciezka}: dowiązanie symboliczne, nie wgrywamy dowiązań"));
                continue;
            }
            if d.tryb == "160000" || d.sha == "commit" {
                bledy.push(format!("{sciezka}: submoduł, nie wgrywamy submodułów"));
                continue;
            }
            for pref in &konf.zakazane_sciezki {
                if sciezka.starts_with(pref.trim_start_matches('/')) {
                    bledy.push(format!("{sciezka}: zakazana ścieżka ({pref})"));
                }
            }
            let dane = bloby.czytaj(&d.sha, przerwanie)?;
            let mala = sciezka.to_lowercase();
            if !wyrazenia.is_empty() && ROZSZERZENIA_TEKSTU.iter().any(|e| mala.ends_with(e)) {
                let tekst = String::from_utf8_lossy(&dane);
                for (wz, wyr) in konf.zakazane_wzorce.iter().zip(wyrazenia.iter()) {
                    if let Some((start, dopasowanie)) = wyr.szukaj(&tekst) {
                        let linia = tekst.as_bytes()[..start].iter().filter(|&&b| b == b'\n').count() + 1;
                        let krotki: String = dopasowanie.chars().take(80).collect();
                        bledy.push(format!(
                            "{sciezka}:{linia}: zakazany wzorzec {} ({})",
                            system::repr_napisu(wz),
                            system::repr_napisu(&krotki)
                        ));
                    }
                }
            }
            pliki.push((
                sciezka.clone(),
                Plik {
                    sha256: skrot::sha256_hex(&dane),
                    rozmiar: d.rozmiar,
                    sha_git: d.sha.clone(),
                },
            ));
            if let Some((_, wym)) = konf.wymagane_teksty.iter().find(|(p, _)| p == sciezka)
                && !zawiera_bajty(&dane, wym.as_bytes())
            {
                bledy.push(format!(
                    "{sciezka}: brak wymaganego tekstu {}",
                    system::repr_napisu(wym)
                ));
            }
        }
        for (plik, _) in &konf.wymagane_teksty {
            if !pliki.iter().any(|(p, _)| p == plik) {
                bledy.push(format!("{plik}: wymagany plik nie jest w zbiorze do wgrania"));
            }
        }
        if !bledy.is_empty() {
            return Err(odmowa(format!(
                "Wersja {rev} nie nadaje się do wgrania ({}):\n- {}",
                bledy.len(),
                bledy.join("\n- ")
            )));
        }
        Ok(WynikSprawdzenia { konf, pliki, pominiete })
    })();
    let zamkniecie = bloby.zamknij(przerwanie);
    let WynikSprawdzenia { konf, pliki, pominiete } = match zamkniecie {
        Err(blad) => return Err(blad),
        Ok(()) => wynik?,
    };
    let odcisk = odcisk_wersji(&repo, &commit, przerwanie)?;
    let rozmiar = pliki.iter().map(|(_, p)| p.rozmiar).sum::<i64>();
    Ok(Stan {
        repo,
        konf,
        rev: commit,
        odcisk,
        pliki,
        pominiete_chronione: pominiete,
        rozmiar,
    })
}

fn ustaw_prawa(p: &Path, katalog: bool) -> Result<(), Blad> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tryb = if katalog { 0o755 } else { 0o644 };
        fs::set_permissions(p, fs::Permissions::from_mode(tryb)).map_err(|e| Blad::systemu(e, p))
    }
    #[cfg(windows)]
    {
        let _ = katalog;
        let mut prawa = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?.permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "Windows: sam atrybut tylko do odczytu"
        )]
        prawa.set_readonly(false);
        fs::set_permissions(p, prawa).map_err(|e| Blad::systemu(e, p))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (p, katalog);
        Ok(())
    }
}

pub(crate) fn eksportuj_pliki(
    repo: &Path,
    pliki: &[(String, Plik)],
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let mut bloby = Bloby::nowy(repo)?;
    let wynik = (|| -> Result<HashSet<PathBuf>, Blad> {
        let mut katalogi: HashSet<PathBuf> = HashSet::new();
        katalogi.insert(cel.to_path_buf());
        for (sciezka, plik) in pliki {
            sprawdz_przerwanie(przerwanie)?;
            let plik_sciezka = cel.join(sciezka);
            if let Some(rodzic) = plik_sciezka.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
                let mut k = Some(rodzic);
                while let Some(p) = k {
                    if !p.starts_with(cel) {
                        break;
                    }
                    katalogi.insert(p.to_path_buf());
                    if p == cel {
                        break;
                    }
                    k = p.parent();
                }
            }
            let dane = bloby.czytaj(&plik.sha_git, przerwanie)?;
            fs::write(&plik_sciezka, dane).map_err(|e| Blad::systemu(e, &plik_sciezka))?;
            ustaw_prawa(&plik_sciezka, false)?;
        }
        Ok(katalogi)
    })();
    let zamkniecie = bloby.zamknij(przerwanie);
    let katalogi = match zamkniecie {
        Err(blad) => return Err(blad),
        Ok(()) => wynik?,
    };
    for katalog in katalogi {
        ustaw_prawa(&katalog, true)?;
    }
    Ok(())
}

pub(crate) fn eksportuj(
    repo: &Path,
    stan: &Stan,
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    eksportuj_pliki(repo, &stan.pliki, cel, przerwanie)
}

// ---------------------------------------------------------------- połączenie z serwerem

/// Jedno połączenie OpenSSH (ControlMaster) na przebieg; jedna próba logowania, bez ponawiania. Polecenia przez
/// gniazdo mają `ProxyCommand=false`, więc gdy połączenie główne padnie, ssh nie spróbuje zalogować się drugi raz.
#[derive(Debug, Clone)]
pub(crate) struct PolaczenieSSH {
    pub host: String,
    pub katalog: Option<PathBuf>,
    pub gniazdo: Option<PathBuf>,
}

impl PolaczenieSSH {
    pub(crate) fn nowe(host: String) -> Self {
        PolaczenieSSH {
            host,
            katalog: None,
            gniazdo: None,
        }
    }

    fn klient(&self) -> Result<Vec<String>, Blad> {
        let gniazdo = self.gniazdo.as_ref().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "expected str, bytes or os.PathLike object, not NoneType",
            )
        })?;
        Ok(vec![
            "ssh".to_owned(),
            "-S".to_owned(),
            tekst_sciezki(gniazdo),
            "-o".to_owned(),
            "ControlMaster=no".to_owned(),
            "-o".to_owned(),
            "ProxyCommand=false".to_owned(),
            "-o".to_owned(),
            "BatchMode=yes".to_owned(),
            "-o".to_owned(),
            "LogLevel=ERROR".to_owned(),
            "-T".to_owned(),
        ])
    }

    fn usun_katalog_ignoruj(&self) {
        if let Some(katalog) = &self.katalog {
            let _ = fs::remove_dir_all(katalog);
        }
    }
}

fn utworz_katalog_tmp(prefix: &str, baza: &Path) -> Result<PathBuf, Blad> {
    for _ in 0..1000 {
        let nr = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let p = baza.join(format!("{prefix}{}-{nr}", std::process::id()));
        match fs::create_dir(&p) {
            Ok(()) => {
                przenosne::chron(&p, Some(true))?;
                return Ok(p);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &p)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "nie można utworzyć katalogu tymczasowego",
    ))
}

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy(prefix: &str) -> Result<Self, Blad> {
        let sciezka = utworz_katalog_tmp(prefix, &std::env::temp_dir())?;
        Ok(KatalogTymczasowy { sciezka })
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

impl Polaczenie for PolaczenieSSH {
    fn potrzebne(&self) -> Result<Vec<String>, Blad> {
        Ok(vec!["ssh".to_owned(), "rsync".to_owned()])
    }

    fn otworz(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        let baza = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let katalog = utworz_katalog_tmp("jarvo-ssh-", &baza)?;
        let gniazdo = katalog.join("s");
        self.katalog = Some(katalog.clone());
        self.gniazdo = Some(gniazdo.clone());
        let mut cmd = Command::new("ssh");
        let control_path = format!("ControlPath={}", tekst_sciezki(&gniazdo));
        cmd.args([
            "-o",
            "ControlMaster=yes",
            "-o",
            control_path.as_str(),
            "-o",
            "ControlPersist=no",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "ConnectTimeout=15",
            "-o",
            "BatchMode=yes",
            "-o",
            "LogLevel=ERROR",
            "-fN",
            self.host.as_str(),
        ]);
        let wynik = match uruchom_proces(&mut cmd, None, Duration::from_secs(90), przerwanie) {
            Ok(Some(w)) => w,
            Ok(None) => {
                self.usun_katalog_ignoruj();
                self.katalog = None;
                self.gniazdo = None;
                return Err(Blad::bez_sciezki(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Command 'ssh' timed out after 90 seconds",
                )));
            }
            Err(e) => {
                self.usun_katalog_ignoruj();
                self.katalog = None;
                self.gniazdo = None;
                return Err(e);
            }
        };
        if wynik.kod != 0 {
            self.usun_katalog_ignoruj();
            self.katalog = None;
            self.gniazdo = None;
            let stderr = proces::tekst(&wynik.stderr);
            let szczegol = system::py_strip(&stderr);
            let szczegol = if szczegol.is_empty() {
                format!("kod {}", wynik.kod)
            } else {
                szczegol.to_owned()
            };
            return Err(odmowa(format!(
                "Nie udało się połączyć z {} (jedna próba, bez ponawiania: kolejne nieudane logowania \
                 blokują IP dla wszystkich stron). Sprawdź klucz i ~/.ssh/config, zanim spróbujesz znowu. \
                 ssh: {szczegol}",
                self.host
            )));
        }
        Ok(())
    }

    fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        let mut blad = None;
        if let Some(gniazdo) = &self.gniazdo {
            let mut cmd = Command::new("ssh");
            let gniazdo_tekst = tekst_sciezki(gniazdo);
            cmd.args(["-S", gniazdo_tekst.as_str(), "-O", "exit", self.host.as_str()]);
            match uruchom_proces(&mut cmd, None, Duration::from_secs(30), przerwanie) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    blad = Some(Blad::bez_sciezki(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Command 'ssh' timed out after 30 seconds",
                    )));
                }
                Err(e) => blad = Some(e),
            }
        }
        self.usun_katalog_ignoruj();
        self.katalog = None;
        self.gniazdo = None;
        blad.map_or(Ok(()), Err)
    }

    fn uruchom(
        &mut self,
        skrypt: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<WynikUruchomienia, Blad> {
        if self.gniazdo.is_none() {
            return Err(odmowa("Połączenie z serwerem nie jest otwarte"));
        }
        let klient = self.klient()?;
        let mut cmd = Command::new(&klient[0]);
        cmd.args(&klient[1..]);
        cmd.arg(&self.host).arg("sh -s");
        uruchom_bez_limitu(&mut cmd, Some(skrypt.as_bytes()), przerwanie)
    }

    fn rsync_opcje(&self) -> Result<Vec<String>, Blad> {
        let klient = self.klient()?;
        let cytowane: Vec<String> = klient.iter().map(|x| shlex_quote(x)).collect();
        Ok(vec!["-e".to_owned(), cytowane.join(" ")])
    }

    fn rsync_cel(&self, katalog: &str) -> Result<String, Blad> {
        Ok(format!("{}:{katalog}/", self.host))
    }

    fn opis(&self) -> Result<String, Blad> {
        Ok(self.host.clone())
    }
}

pub(crate) fn wymagane_programy<P: Polaczenie + ?Sized>(pol: &P) -> Result<(), Blad> {
    let mut potrzebne = vec!["git".to_owned()];
    potrzebne.extend(pol.potrzebne()?);
    let brak: Vec<String> = potrzebne
        .into_iter()
        .filter(|p| przenosne::program(OsStr::new(p), None).is_none())
        .collect();
    if !brak.is_empty() {
        return Err(odmowa(format!(
            "Brak programów: {}. Wgrywanie stron potrzebuje git, ssh i rsync \
             (na Windows ich nie ma: wgrywa Jarvo z serwera albo z Linuksa/macOS).",
            brak.join(", ")
        )));
    }
    Ok(())
}

/// Wynik pracy na serwerze nie zależy od zamknięcia połączenia: nieudane zamknięcie jest tylko uwagą.
fn z_polaczeniem<T, P: Polaczenie + ?Sized>(
    pol: &mut P,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    f: impl FnOnce(&mut P, &mut Vec<String>, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad>,
) -> Result<T, Blad> {
    pol.otworz(przerwanie)?;
    let wynik = f(pol, info, przerwanie);
    // po Ctrl+C połączenie też trzeba zamknąć: przerwane zamknięcie zostawia zalogowane `ssh` w tle (limit 30 s)
    let zamkniecie = match &wynik {
        Ok(_) => pol.zamknij(przerwanie),
        Err(_) => pol.zamknij(&mut || Ok(())),
    };
    let wynik = wynik?;
    match zamkniecie {
        // Ctrl+C w trakcie zamykania przerywa całe polecenie
        Err(e) if matches!(&e, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted) => Err(e),
        Err(e) => {
            info.push(format!("Uwaga: połączenie z serwerem nie zamknęło się poprawnie: {e}"));
            Ok(wynik)
        }
        Ok(()) => Ok(wynik),
    }
}

fn odescapuj(nazwa: &str) -> String {
    let mut wynik = String::new();
    let mut znaki = nazwa.chars().peekable();
    while let Some(c) = znaki.next() {
        if c == '\\' {
            if let Some(&nastepny) = znaki.peek() {
                znaki.next();
                match nastepny {
                    'n' => wynik.push('\n'),
                    '\\' => wynik.push('\\'),
                    'r' => wynik.push('\r'),
                    _ => wynik.push(nastepny),
                }
            } else {
                wynik.push('\\');
            }
        } else {
            wynik.push(c);
        }
    }
    wynik
}

fn shlex_bezpieczny(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
}

fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    if s.chars().all(shlex_bezpieczny) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

pub(crate) fn lista_zdalna<P: Polaczenie + ?Sized>(
    pol: &mut P,
    katalog: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Map<String, Value>, Blad> {
    let skrypt = format!(
        "set -e\n{SUMA}\ncd -- {} 2>/dev/null || exit 7\nfind . -type f -exec $S {{}} +\n\
         echo '@@DOWIAZANIA@@'\nfind . -type l -print\n",
        shlex_quote(katalog)
    );
    let r = pol.uruchom(&skrypt, przerwanie)?;
    if r.kod == 7 {
        return Err(odmowa(format!(
            "Katalog {katalog} nie istnieje na serwerze ({}); sprawdź katalog_na_serwerze",
            pol.opis()?
        )));
    }
    if r.kod != 0 {
        return Err(odmowa(format!(
            "Lista plików na serwerze nie powiodła się: {}",
            system::py_strip(&String::from_utf8_lossy(&r.stderr))
        )));
    }
    let tekst = String::from_utf8_lossy(&r.stdout);
    let mut wynik = Map::new();
    let mut linki = false;
    for linia in tekst.split('\n') {
        if linia.is_empty() {
            continue;
        }
        if linia == "@@DOWIAZANIA@@" {
            linki = true;
            continue;
        }
        if linki {
            wynik.insert(
                linia.strip_prefix("./").unwrap_or(linia).to_owned(),
                Value::String("->dowiazanie".to_owned()),
            );
            continue;
        }
        let (esc, bez) = match linia.strip_prefix('\\') {
            Some(reszta) => (true, reszta),
            None => (false, linia),
        };
        let (suma, nazwa) = if linia.contains("  ") {
            match bez.split_once("  ") {
                Some((a, b)) => (a.to_owned(), b.to_owned()),
                None => (linia.to_owned(), String::new()),
            }
        } else {
            (linia.to_owned(), String::new())
        };
        let nazwa = if esc { odescapuj(&nazwa) } else { nazwa };
        let nazwa = nazwa.strip_prefix("./").unwrap_or(&nazwa);
        wynik.insert(nazwa.to_owned(), Value::String(suma));
    }
    Ok(wynik)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Porownanie {
    pub dodane: Vec<String>,
    pub zmienione: Vec<String>,
    pub usuniete: Vec<String>,
    pub bez_zmian: i64,
}

impl Porownanie {
    pub(crate) fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert(
            "dodane".to_owned(),
            Value::Array(self.dodane.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert(
            "zmienione".to_owned(),
            Value::Array(self.zmienione.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert(
            "usuniete".to_owned(),
            Value::Array(self.usuniete.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert("bez_zmian".to_owned(), Value::Number(self.bez_zmian.into()));
        Value::Object(mapa)
    }
}

pub(crate) fn porownaj(stan: &Stan, zdalne: &Map<String, Value>) -> Result<Porownanie, Blad> {
    let chronione: Vec<Wzorzec> = stan
        .konf
        .chronione
        .iter()
        .map(|w| Wzorzec::nowy(w, false))
        .collect::<Result<Vec<_>, _>>()?;
    let mut dodane = Vec::new();
    let mut zmienione = Vec::new();
    for (sciezka, plik) in &stan.pliki {
        match zdalne.get(sciezka) {
            None => dodane.push(sciezka.clone()),
            Some(Value::String(suma)) if suma == &plik.sha256 => {}
            Some(_) => zmienione.push(sciezka.clone()),
        }
    }
    dodane.sort();
    zmienione.sort();
    let znane: HashSet<&str> = stan.pliki.iter().map(|(p, _)| p.as_str()).collect();
    let mut usuniete: Vec<String> = zdalne
        .keys()
        .filter(|p| !znane.contains(p.as_str()) && !pasuje_ktorys(&chronione, p) && !pasuje_metadane(p))
        .cloned()
        .collect();
    usuniete.sort();
    let bez_zmian = stan.pliki.len() as i64 - dodane.len() as i64 - zmienione.len() as i64;
    Ok(Porownanie {
        dodane,
        zmienione,
        usuniete,
        bez_zmian,
    })
}

// ---------------------------------------------------------------- blokada floty i dziennik

pub(crate) fn zajmij_blokade<E: Otoczenie>(
    env: &E,
    czekaj: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<przenosne::Blokada, Blad> {
    let katalog = profiles__sciezki::stan(env)?;
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let sciezka = katalog.join("wgrywanie.lock");
    let zamek = Zamek::new(&sciezka, false);
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match zamek.zajmij(przerwanie) {
            Ok(b) => return Ok(b),
            Err(b) if przenosne::zajety(&b) => {
                if start.elapsed().as_secs_f64() >= czekaj {
                    return Err(odmowa(format!(
                        "Inne wgrywanie trwa (blokada {}); po {czekaj:.0} s odmawiam. \
                         Jedno wgrywanie naraz w całej flocie.",
                        tekst_sciezki(&sciezka)
                    )));
                }
                jarvo_fundament::sen_z_przerwaniem(0.2, przerwanie)?;
            }
            Err(b) => return Err(b),
        }
    }
}

fn z_blokada<T, E: Otoczenie>(
    env: &E,
    czekaj: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad>,
) -> Result<T, Blad> {
    let blokada = zajmij_blokade(env, czekaj, przerwanie)?;
    let wynik = f(przerwanie);
    drop(blokada);
    wynik
}

fn czas_lokalny_iso() -> String {
    let tekst = jarvo_logika_instalacji::hermes::teraz();
    if tekst.len() >= 6 && tekst.as_bytes()[tekst.len() - 3] == b':' {
        let mut wynik = tekst;
        wynik.remove(wynik.len() - 3);
        wynik
    } else {
        tekst
    }
}

fn znacznik_czasu() -> String {
    let tekst = jarvo_logika_instalacji::hermes::teraz();
    let cyfry: String = tekst.chars().take(19).filter(|c| c.is_ascii_digit()).collect();
    if cyfry.len() == 14 {
        format!("{}-{}", &cyfry[..8], &cyfry[8..])
    } else {
        cyfry
    }
}

/// Bez pytania o sygnał: właśnie po Ctrl+C w połowie wgrywania wpis jest potrzebny.
fn zapisz_dziennik<E: Otoczenie>(raport: &Value, env: &E) -> Result<(), Blad> {
    let katalog = profiles__sciezki::stan(env)?;
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let mut mapa = Map::new();
    mapa.insert("czas".to_owned(), Value::String(czas_lokalny_iso()));
    if let Value::Object(dane) = raport {
        for (k, v) in dane {
            mapa.insert(k.clone(), v.clone());
        }
    }
    let linia = format!("{}\n", dumps(&Value::Object(mapa), false, false, None));
    let linia = if cfg!(windows) {
        linia.replace('\n', "\r\n")
    } else {
        linia
    };
    let plik = katalog.join("wgrywanie.jsonl");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&plik)
        .map_err(|e| Blad::systemu(e, &plik))?;
    f.write_all(linia.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
    Ok(())
}

// ---------------------------------------------------------------- polecenia

fn skrot(lista: &[String]) -> Vec<String> {
    let mut wynik: Vec<String> = lista.iter().take(POKAZ_MAX).cloned().collect();
    if lista.len() > POKAZ_MAX {
        wynik.push(format!("… i {} więcej", lista.len() - POKAZ_MAX));
    }
    wynik
}

fn ostrzez_chronione(stan: &Stan, info: &mut Vec<String>) {
    if !stan.pominiete_chronione.is_empty() {
        info.push(format!(
            "Uwaga: {} śledzonych plików pasuje do `chronione`; nie wysyłam ich i nie porównuję: {}",
            stan.pominiete_chronione.len(),
            skrot(&stan.pominiete_chronione).join(", ")
        ));
    }
}

fn podsumowanie_map(stan: &Stan) -> Map<String, Value> {
    let mut mapa = Map::new();
    mapa.insert("domena".to_owned(), Value::String(stan.konf.domena.clone()));
    mapa.insert(
        "katalog".to_owned(),
        Value::String(stan.konf.katalog_na_serwerze.clone()),
    );
    mapa.insert("rev".to_owned(), Value::String(stan.rev.clone()));
    mapa.insert("odcisk".to_owned(), Value::String(stan.odcisk.clone()));
    mapa.insert("pliki".to_owned(), Value::Number((stan.pliki.len() as i64).into()));
    mapa.insert("rozmiar".to_owned(), Value::Number(stan.rozmiar.into()));
    mapa.insert(
        "pominiete_chronione".to_owned(),
        Value::Array(stan.pominiete_chronione.iter().cloned().map(Value::String).collect()),
    );
    mapa
}

fn ostatni_tag(
    repo: &Path,
    poza: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, Blad> {
    let out = git_tekst(
        repo,
        &["tag", "--list", "wgranie-*", "zywo-*", "--sort=-creatordate"],
        true,
        przerwanie,
    )?;
    for t in system::py_split(&out) {
        if t != poza {
            return Ok(Some(t.to_owned()));
        }
    }
    Ok(None)
}

fn origin_main(repo: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<String>, Blad> {
    git_tekst(
        repo,
        &[
            "fetch",
            "--quiet",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
        true,
        przerwanie,
    )?;
    let r = git_wynik(
        repo,
        &["rev-parse", "--verify", "--quiet", "refs/remotes/origin/main"],
        false,
        przerwanie,
    )?;
    let tekst = dekoduj_scisly(r.stdout)?;
    let tekst = system::py_strip(&tekst);
    Ok(if tekst.is_empty() { None } else { Some(tekst.to_owned()) })
}

fn przodek(repo: &Path, a: &str, b: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, Blad> {
    let r = git_wynik(repo, &["merge-base", "--is-ancestor", a, b], false, przerwanie)?;
    Ok(r.kod == 0)
}

fn sprawdz_main(
    repo: &Path,
    rev: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, Blad> {
    let main = origin_main(repo, przerwanie)?;
    if let Some(main) = &main
        && !przodek(repo, rev, main, przerwanie)?
        && !przodek(repo, main, rev, przerwanie)?
    {
        let rev12: String = rev.chars().take(12).collect();
        let main12: String = main.chars().take(12).collect();
        return Err(odmowa(format!(
            "Wersja {rev12} nie jest ani na main, ani jej przewinięciem (origin/main {main12}). \
             Najpierw dołącz zmiany z main do tej wersji; nie wgrywam wersji, której main nie może przyjąć."
        )));
    }
    Ok(main)
}

fn przewin_main(repo: &Path, rev: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    let main = origin_main(repo, przerwanie)?;
    let stan = if let Some(main) = &main
        && przodek(repo, rev, main, przerwanie)?
    {
        "już na main".to_owned()
    } else {
        if let Some(main) = &main
            && !przodek(repo, main, rev, przerwanie)?
        {
            let main12: String = main.chars().take(12).collect();
            let rev12: String = rev.chars().take(12).collect();
            return Err(odmowa(format!(
                "origin/main ({main12}) rozjechał się z wgraną wersją {rev12}; nie przewijam main"
            )));
        }
        let cel = format!("{rev}:refs/heads/main");
        git_tekst(repo, &["push", "--quiet", "origin", cel.as_str()], true, przerwanie)?;
        "przewinięty".to_owned()
    };
    let lokalny = git_wynik(
        repo,
        &["rev-parse", "--verify", "--quiet", "refs/heads/main"],
        false,
        przerwanie,
    )?;
    let lokalny = system::py_strip(&dekoduj_scisly(lokalny.stdout)?).to_owned();
    if !lokalny.is_empty() && lokalny != rev && przodek(repo, &lokalny, rev, przerwanie)? {
        let biezaca = git_wynik(repo, &["symbolic-ref", "--quiet", "HEAD"], false, przerwanie)?;
        let biezaca = system::py_strip(&dekoduj_scisly(biezaca.stdout)?).to_owned();
        if biezaca == "refs/heads/main" {
            git_tekst(repo, &["merge", "--quiet", "--ff-only", rev], true, przerwanie)?;
        } else {
            git_tekst(
                repo,
                &["update-ref", "refs/heads/main", rev, lokalny.as_str()],
                true,
                przerwanie,
            )?;
        }
    }
    Ok(stan)
}

fn skrypt_kopii(kat: &str, kopie_kat: &str, nazwa: &str, zostaw: i64) -> String {
    let k = shlex_quote(kat);
    let d = shlex_quote(kopie_kat);
    let n = shlex_quote(nazwa);
    format!(
        "set -e\numask 077\n[ -d {k} ] || {{ echo 'brak katalogu {kat}' >&2; exit 7; }}\nmkdir -p {d}\n\
         tar -czf {d}/.{n}.tmp -C {k} .\nmv {d}/.{n}.tmp {d}/{n}\n\
         ls -1 {d} | grep -E '^[0-9]{{8}}-[0-9]{{6}}\\.tar\\.gz$' | sort -r | tail -n +{} \
         | while read -r f; do rm -f -- {d}/\"$f\"; echo \"$f\"; done\n",
        zostaw + 1
    )
}

/// Wgranie z wpisem w dzienniku także po błędzie: wpis ma wtedy to, co było już wiadomo (np. nazwę kopii), i przyczynę.
#[allow(clippy::too_many_arguments)] // 9 argumentów: repo, wersja, odcisk, cofany tag, połączenie, czekaj, środowisko, komunikaty i przerwanie.
fn wdroz_z_dziennikiem<P: Polaczenie + ?Sized, E: Otoczenie>(
    repo: &Path,
    rev: &str,
    odcisk: &str,
    cofniecie_do: Option<&str>,
    pol: &mut P,
    czekaj: f64,
    env: &E,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, i32), Blad> {
    let mut raport = Map::new();
    let wynik = wdroz(repo, rev, odcisk, pol, czekaj, env, info, &mut raport, przerwanie);
    if let Some(tag) = cofniecie_do {
        raport.insert("cofniecie_do".to_owned(), Value::String(tag.to_owned()));
    }
    if let Err(blad) = &wynik {
        raport.insert("repo".to_owned(), Value::String(tekst_sciezki(repo)));
        raport.insert("odcisk".to_owned(), Value::String(odcisk.to_owned()));
        raport.insert("wynik".to_owned(), Value::String("blad".to_owned()));
        raport.insert("blad".to_owned(), Value::String(blad.to_string()));
    }
    let raport = Value::Object(raport);
    // sam brak wpisu nie zmienia wyniku: po udanym wgraniu strona już stoi na serwerze
    if let Err(e) = zapisz_dziennik(&raport, env) {
        info.push(format!("Uwaga: nie zapisałem tego w dzienniku wgrywania: {e}"));
    }
    wynik.map(|kod| (raport, kod))
}

#[allow(clippy::too_many_arguments)] // 9 argumentów: repo, wersja, odcisk, połączenie, czekaj, środowisko, komunikaty, raport i przerwanie.
fn wdroz<P: Polaczenie + ?Sized, E: Otoczenie>(
    repo: &Path,
    rev: &str,
    odcisk: &str,
    pol: &mut P,
    czekaj: f64,
    env: &E,
    info: &mut Vec<String>,
    raport: &mut Map<String, Value>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, Blad> {
    let start = Instant::now();
    let repo = system::realpath(repo.as_os_str()).map_err(Blad::bez_sciezki)?;
    let commit = rev_commit(&repo, rev, przerwanie)?;
    let drzewo_odcisk = odcisk_wersji(&repo, &commit, przerwanie)?;
    if drzewo_odcisk != odcisk {
        return Err(odmowa(format!(
            "Odcisk {odcisk} nie jest odciskiem wersji {rev} ({drzewo_odcisk}). Wgranie \
             dotyczy dokładnie planowanych plików: zrób nowy plan."
        )));
    }
    wymagane_programy(pol)?;
    z_blokada(env, czekaj, przerwanie, |przerwanie| {
        let stan = sprawdz(&repo, &commit, true, przerwanie)?;
        ostrzez_chronione(&stan, info);
        let konf = stan.konf.clone();
        sprawdz_main(&repo, &commit, przerwanie)?;
        let mut znacznik = znacznik_czasu();
        loop {
            let tag = format!("wgranie-{znacznik}");
            let out = git_tekst(&repo, &["tag", "--list", tag.as_str()], true, przerwanie)?;
            if system::py_strip(&out).is_empty() {
                break;
            }
            jarvo_fundament::sen_z_przerwaniem(1.0, przerwanie)?;
            znacznik = znacznik_czasu();
        }
        let kopia = format!("{znacznik}.tar.gz");
        let kat = konf.katalog_na_serwerze.clone();
        let kopie_kat = format!("kopie-stron/{}", konf.domena);
        let serwer = pol.opis()?;
        let kopia_sciezka = format!("~/{kopie_kat}/{kopia}");
        raport.insert("domena".to_owned(), Value::String(konf.domena.clone()));
        raport.insert("rev".to_owned(), Value::String(commit.clone()));
        raport.insert("odcisk".to_owned(), Value::String(odcisk.to_owned()));
        raport.insert("serwer".to_owned(), Value::String(serwer));
        let tmp = KatalogTymczasowy::nowy("jarvo-wgraj-")?;
        let eksport = tmp.sciezka.join("public_html");
        fs::create_dir(&eksport).map_err(|e| Blad::systemu(e, &eksport))?;
        eksportuj_pliki(&repo, &stan.pliki, &eksport, przerwanie)?;
        let (po, rsync_kod, rsync_stderr) = z_polaczeniem(pol, info, przerwanie, |pol, info, przerwanie| {
            let przed = porownaj(&stan, &lista_zdalna(pol, &kat, przerwanie)?)?;
            let mut liczby = Map::new();
            liczby.insert("pliki".to_owned(), Value::Number((stan.pliki.len() as i64).into()));
            liczby.insert("dodane".to_owned(), Value::Number((przed.dodane.len() as i64).into()));
            liczby.insert(
                "zmienione".to_owned(),
                Value::Number((przed.zmienione.len() as i64).into()),
            );
            liczby.insert(
                "usuniete".to_owned(),
                Value::Number((przed.usuniete.len() as i64).into()),
            );
            liczby.insert("bez_zmian".to_owned(), Value::Number(przed.bez_zmian.into()));
            raport.insert("liczby".to_owned(), Value::Object(liczby));
            info.push(format!("Kopia na serwerze: {kopia_sciezka}"));
            let skrypt = skrypt_kopii(&kat, &kopie_kat, &kopia, konf.kopie_na_serwerze);
            let r = pol.uruchom(&skrypt, przerwanie)?;
            if r.kod != 0 {
                return Err(odmowa(format!(
                    "Kopia strony na serwerze nie powiodła się; nic nie wgrałem. {}",
                    system::py_strip(&String::from_utf8_lossy(&r.stderr))
                )));
            }
            raport.insert("kopia".to_owned(), Value::String(kopia_sciezka.clone()));
            let stdout = dekoduj_scisly(r.stdout)?;
            let usuniete_kopie: Vec<Value> = system::py_split(&stdout)
                .filter(|x| KOPIA_RE.is_match(x))
                .map(|x| Value::String(x.to_owned()))
                .collect();
            raport.insert("usuniete_kopie".to_owned(), Value::Array(usuniete_kopie));
            info.push(format!(
                "Wgrywanie {} plików na {}:{}",
                stan.pliki.len(),
                pol.opis()?,
                kat
            ));
            let filtry: Vec<String> = METADANE
                .iter()
                .copied()
                .chain(konf.chronione.iter().map(String::as_str))
                .map(|w| format!("--filter=- {w}"))
                .collect();
            let mut cmd = Command::new("rsync");
            cmd.args(["-rlt", "--checksum", "--delete"]);
            for f in &filtry {
                cmd.arg(f);
            }
            for o in pol.rsync_opcje()? {
                cmd.arg(o);
            }
            cmd.arg(format!("{}/", tekst_sciezki(&eksport)));
            cmd.arg(pol.rsync_cel(&kat)?);
            let r = uruchom_bez_limitu(&mut cmd, None, przerwanie)?;
            raport.insert("rsync_kod".to_owned(), Value::Number(r.kod.into()));
            let stderr = proces::tekst(&r.stderr);
            let po = porownaj(&stan, &lista_zdalna(pol, &kat, przerwanie)?)?;
            Ok((po, r.kod, stderr))
        })?;
        let mut roznice: Vec<String> = po.dodane.iter().chain(po.zmienione.iter()).cloned().collect();
        roznice.sort();
        roznice.dedup();
        raport.insert(
            "czas_s".to_owned(),
            Number::from_f64(zaokraglij(start.elapsed().as_secs_f64(), 1)).map_or(Value::Null, Value::Number),
        );
        if rsync_kod != 0 || !roznice.is_empty() || !po.usuniete.is_empty() {
            let tag = ostatni_tag(&repo, "", przerwanie)?;
            raport.insert("wynik".to_owned(), Value::String("blad".to_owned()));
            let stderr = system::py_strip(&rsync_stderr);
            let koncowka: String = stderr
                .chars()
                .rev()
                .take(2000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            raport.insert("rsync_blad".to_owned(), Value::String(koncowka));
            raport.insert(
                "niezgodne".to_owned(),
                Value::Array(roznice.iter().cloned().map(Value::String).collect()),
            );
            raport.insert(
                "nadmiarowe".to_owned(),
                Value::Array(po.usuniete.iter().cloned().map(Value::String).collect()),
            );
            let cofnij = match &tag {
                Some(tag) => {
                    let drzewo_tag = odcisk_wersji(&repo, tag, przerwanie)?;
                    Some(format!(
                        "jarvo skrypt wgraj cofnij {} --do {tag} --odcisk {drzewo_tag}",
                        shlex_quote(&tekst_sciezki(&repo))
                    ))
                }
                None => None,
            };
            raport.insert("cofnij".to_owned(), cofnij.clone().map_or(Value::Null, Value::String));
            info.push(format!(
                "Weryfikacja nie przeszła: {} niezgodnych, {} nadmiarowych plików, rsync kod {rsync_kod}. \
                 Nie taguję. Kopia sprzed wgrania: {kopia_sciezka}.",
                roznice.len(),
                po.usuniete.len()
            ));
            if let Some(c) = &cofnij {
                info.push(format!("Cofnięcie: {c}"));
            }
            return Ok(KOD_WERYFIKACJI);
        }
        let tag = format!("wgranie-{znacznik}");
        raport.insert("wynik".to_owned(), Value::String("ok".to_owned()));
        raport.insert("tag".to_owned(), Value::String(tag.clone()));
        let git_wynik = (|| -> Result<(), Blad> {
            git_tekst(&repo, &["tag", tag.as_str(), commit.as_str()], true, przerwanie)?;
            let cel = format!("refs/tags/{tag}");
            git_tekst(&repo, &["push", "--quiet", "origin", cel.as_str()], true, przerwanie)?;
            let main = przewin_main(&repo, &commit, przerwanie)?;
            raport.insert("main".to_owned(), Value::String(main));
            Ok(())
        })();
        if let Err(blad) = git_wynik {
            if jest_odmowa(&blad) {
                let tekst = blad.to_string();
                raport.insert("blad_git".to_owned(), Value::String(tekst.clone()));
                info.push(format!("Strona wgrana i sprawdzona, ale git się nie domknął: {tekst}"));
                return Ok(1);
            }
            return Err(blad);
        }
        Ok(0)
    })
}

pub(crate) fn cmd_sprawdz(
    repo: &str,
    wersja: &str,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let stan = sprawdz(Path::new(repo), wersja, true, przerwanie)?;
    ostrzez_chronione(&stan, info);
    Ok(Value::Object(podsumowanie_map(&stan)))
}

pub(crate) fn cmd_plan<P: Polaczenie + ?Sized>(
    repo: &str,
    wersja: &str,
    pol: &mut P,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let stan = sprawdz(Path::new(repo), wersja, true, przerwanie)?;
    ostrzez_chronione(&stan, info);
    wymagane_programy(pol)?;
    let zdalne = z_polaczeniem(pol, info, przerwanie, |pol, _, przerwanie| {
        lista_zdalna(pol, &stan.konf.katalog_na_serwerze, przerwanie)
    })?;
    let roznice = porownaj(&stan, &zdalne)?;
    let mut mapa = podsumowanie_map(&stan);
    if let Value::Object(dane) = roznice.do_wartosci() {
        for (k, v) in dane {
            mapa.insert(k, v);
        }
    }
    let wersja_arg = if wersja == "HEAD" {
        String::new()
    } else {
        format!(" --wersja {}", shlex_quote(wersja))
    };
    mapa.insert(
        "polecenie".to_owned(),
        Value::String(format!(
            "jarvo skrypt wgraj wgraj {} --odcisk {}{}",
            shlex_quote(&tekst_sciezki(&stan.repo)),
            stan.odcisk,
            wersja_arg
        )),
    );
    Ok(Value::Object(mapa))
}

#[allow(clippy::too_many_arguments)] // 8 argumentów: repo, wersja, odcisk, połączenie, czekaj, środowisko, komunikaty i przerwanie.
pub(crate) fn cmd_wgraj<P: Polaczenie + ?Sized, E: Otoczenie>(
    repo: &str,
    wersja: &str,
    odcisk: &str,
    pol: &mut P,
    czekaj: f64,
    env: &E,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, i32), Blad> {
    wdroz_z_dziennikiem(
        Path::new(repo),
        wersja,
        odcisk,
        None,
        pol,
        czekaj,
        env,
        info,
        przerwanie,
    )
}

#[allow(clippy::too_many_arguments)] // 8 argumentów: repo, tag, odcisk, połączenie, czekaj, środowisko, komunikaty i przerwanie.
pub(crate) fn cmd_cofnij<P: Polaczenie + ?Sized, E: Otoczenie>(
    repo: &str,
    do_tag: &str,
    odcisk: &str,
    pol: &mut P,
    czekaj: f64,
    env: &E,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, i32), Blad> {
    let repo_p = system::realpath(Path::new(repo).as_os_str()).map_err(Blad::bez_sciezki)?;
    let tag_arg = format!("refs/tags/{do_tag}");
    let tag = git_wynik(
        &repo_p,
        &["rev-parse", "--verify", "--quiet", tag_arg.as_str()],
        false,
        przerwanie,
    )?;
    if tag.kod != 0 {
        return Err(odmowa(format!("Nie ma tagu {}", system::repr_napisu(do_tag))));
    }
    let drzewo = odcisk_wersji(&repo_p, &tag_arg, przerwanie)?;
    if drzewo != odcisk {
        return Err(odmowa(format!(
            "Odcisk {odcisk} nie jest odciskiem {do_tag} ({drzewo}); cofnięcie dotyczy dokładnie tych plików"
        )));
    }
    let brud = system::py_strip(&git_tekst(&repo_p, &["status", "--porcelain"], true, przerwanie)?).to_owned();
    if !brud.is_empty() {
        return Err(odmowa(format!(
            "Repo ma niezatwierdzone zmiany; najpierw commit albo przywrócenie:\n{brud}"
        )));
    }
    let main = origin_main(&repo_p, przerwanie)?;
    let Some(main) = main else {
        return Err(odmowa("Brak origin/main; cofnięcie tworzy commit na main"));
    };
    let rev = if odcisk_wersji(&repo_p, &main, przerwanie)? == drzewo {
        info.push(format!("main ma już drzewo {do_tag}; wgrywam main ponownie"));
        main.clone()
    } else {
        let msg = format!("Cofnięcie do {do_tag}");
        let out = git_tekst(
            &repo_p,
            &["commit-tree", drzewo.as_str(), "-p", main.as_str(), "-m", msg.as_str()],
            true,
            przerwanie,
        )?;
        let rev = system::py_strip(&out).to_owned();
        let krotki: String = rev.chars().take(12).collect();
        info.push(format!("Commit cofnięcia {krotki} (drzewo {do_tag}) na main"));
        rev
    };
    wdroz_z_dziennikiem(&repo_p, &rev, odcisk, Some(do_tag), pol, czekaj, env, info, przerwanie)
}

fn podziel_na_dwie(linia: &str) -> Option<(&str, &str)> {
    let bez = linia.trim_start_matches(system::py_isspace);
    let koniec = bez.find(system::py_isspace)?;
    let pierwsza = &bez[..koniec];
    let reszta = bez[koniec..].trim_start_matches(system::py_isspace);
    Some((pierwsza, reszta))
}

pub(crate) fn cmd_kopie<P: Polaczenie + ?Sized>(
    repo: &str,
    pol: &mut P,
    info: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let repo_p = system::realpath(Path::new(repo).as_os_str()).map_err(Blad::bez_sciezki)?;
    let konf = wczytaj_konfiguracje(&git_tekst(&repo_p, &["show", "HEAD:.strona.json"], true, przerwanie)?)?;
    wymagane_programy(pol)?;
    let d = shlex_quote(&format!("kopie-stron/{}", konf.domena));
    let skrypt =
        format!("for f in {d}/*.tar.gz; do [ -f \"$f\" ] && echo \"$(wc -c <\"$f\")\" ${{f##*/}}; done; true\n");
    let r = z_polaczeniem(pol, info, przerwanie, |pol, _, przerwanie| {
        pol.uruchom(&skrypt, przerwanie)
    })?;
    if r.kod != 0 {
        return Err(odmowa(format!(
            "Lista kopii nie powiodła się: {}",
            system::py_strip(&String::from_utf8_lossy(&r.stderr))
        )));
    }
    let tekst = dekoduj_scisly(r.stdout)?;
    let mut kopie: Vec<(String, i64, String)> = Vec::new();
    for linia in linie(&tekst) {
        let (rozmiar, nazwa) = podziel_na_dwie(linia)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "not enough values to unpack (expected 2, got 1)"))?;
        if KOPIA_RE.is_match(nazwa) {
            let rozmiar_i = json::parsuj::<i64>(rozmiar).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "invalid literal for int() with base 10: {}",
                        system::repr_napisu(rozmiar)
                    ),
                )
            })?;
            kopie.push((
                nazwa.to_owned(),
                rozmiar_i,
                format!("~/kopie-stron/{}/{}", konf.domena, nazwa),
            ));
        }
    }
    kopie.sort_by(|a, b| b.0.cmp(&a.0));
    let lista: Vec<Value> = kopie
        .into_iter()
        .map(|(nazwa, rozmiar, sciezka)| {
            let mut m = Map::new();
            m.insert("nazwa".to_owned(), Value::String(nazwa));
            m.insert("rozmiar".to_owned(), Value::Number(rozmiar.into()));
            m.insert("sciezka".to_owned(), Value::String(sciezka));
            Value::Object(m)
        })
        .collect();
    let mut wynik = Map::new();
    wynik.insert("domena".to_owned(), Value::String(konf.domena));
    wynik.insert("kopie".to_owned(), Value::Array(lista));
    Ok(Value::Object(wynik))
}

fn kopiuj_zawartosc(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let mut src = File::open(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let mut dst = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(cel)
        .map_err(|e| Blad::systemu(e, cel))?;
    io::copy(&mut src, &mut dst).map_err(|e| Blad::systemu(e, cel))?;
    Ok(())
}

fn usun_drzewo(p: &Path) -> Result<(), Blad> {
    if przenosne::jest_dowiazaniem(p) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Cannot call rmtree on a symbolic link",
        ));
    }
    fs::remove_dir_all(p).map_err(|e| Blad::systemu(e, p))
}

fn kopiuj_drzewo(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let meta = fs::metadata(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    if !meta.is_dir() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zrodlo nie jest katalogiem"));
    }
    fs::create_dir(cel).map_err(|e| Blad::systemu(e, cel))?;
    let wpisy = fs::read_dir(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, zrodlo))?;
        let z = wpis.path();
        let c = cel.join(wpis.file_name());
        let m = fs::metadata(&z).map_err(|e| Blad::systemu(e, &z))?;
        if m.is_dir() {
            kopiuj_drzewo(&z, &c)?;
        } else if m.is_file() {
            fs::copy(&z, &c).map_err(|e| Blad::systemu2(e, &z, &c))?;
        }
    }
    let _ = fs::set_permissions(cel, meta.permissions());
    Ok(())
}

pub(crate) fn cmd_z_buildu(
    repo: &str,
    build_arg: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let repo_p = system::realpath(Path::new(repo).as_os_str()).map_err(Blad::bez_sciezki)?;
    let konf_tekst = przenosne::czytaj_tekst(&repo_p.join(".strona.json"), Kodowanie::Utf8, 10)?;
    let konf = wczytaj_konfiguracje(&konf_tekst)?;
    if konf.z_buildu.is_empty() {
        return Err(odmowa(
            "z_buildu jest puste: ta strona jest robiona ręcznie, nie podmieniam niczego",
        ));
    }
    let build = system::realpath(Path::new(build_arg).as_os_str()).map_err(Blad::bez_sciezki)?;
    if !build.is_dir() {
        return Err(odmowa(format!("Nie ma katalogu builda {}", tekst_sciezki(&build))));
    }
    let mut podmienione = Vec::new();
    let mut usuniete = Vec::new();
    for wpis in &konf.z_buildu {
        let cel = repo_p.join(wpis);
        let zrodlo = build.join(wpis);
        if cel.is_dir() && !przenosne::jest_dowiazaniem(&cel) {
            fs::remove_dir_all(&cel).map_err(|e| Blad::systemu(e, &cel))?;
        } else if cel.exists() || przenosne::jest_dowiazaniem(&cel) {
            if przenosne::jest_dowiazaniem(&cel) {
                przenosne::usun_dowiazanie(&cel)?;
            } else {
                fs::remove_file(&cel).map_err(|e| Blad::systemu(e, &cel))?;
            }
        }
        if zrodlo.is_dir() {
            kopiuj_drzewo(&zrodlo, &cel)?;
            podmienione.push(Value::String(wpis.clone()));
        } else if zrodlo.is_file() {
            fs::copy(&zrodlo, &cel).map_err(|e| Blad::systemu2(e, &zrodlo, &cel))?;
            podmienione.push(Value::String(wpis.clone()));
        } else {
            usuniete.push(Value::String(wpis.clone()));
        }
    }
    let mut pominiete: Vec<String> = Vec::new();
    let wpisy = fs::read_dir(&build).map_err(|e| Blad::systemu(e, &build))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, &build))?;
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !konf.z_buildu.contains(&nazwa) {
            pominiete.push(nazwa);
        }
    }
    pominiete.sort();
    let status_tekst = git_tekst(&repo_p, &["status", "--short"], true, przerwanie)?;
    let status: Vec<Value> = linie(&status_tekst)
        .into_iter()
        .map(|l| Value::String(l.to_owned()))
        .collect();
    let mut wynik = Map::new();
    wynik.insert("domena".to_owned(), Value::String(konf.domena));
    wynik.insert("podmienione".to_owned(), Value::Array(podmienione));
    wynik.insert("usuniete".to_owned(), Value::Array(usuniete));
    wynik.insert(
        "pominiete_z_buildu".to_owned(),
        Value::Array(pominiete.into_iter().map(Value::String).collect()),
    );
    wynik.insert("status".to_owned(), Value::Array(status));
    Ok(Value::Object(wynik))
}

#[cfg(unix)]
fn utworz_dowiazanie(link: &Path, cel: &str) -> io::Result<()> {
    std::os::unix::fs::symlink(cel, link)
}

#[cfg(windows)]
fn utworz_dowiazanie(link: &Path, cel: &str) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(cel, link)
}

#[cfg(not(any(unix, windows)))]
fn utworz_dowiazanie(_link: &Path, _cel: &str) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "brak dowiązań"))
}

pub(crate) fn cmd_podglad<E: Otoczenie>(
    repo: &str,
    wersja: &str,
    robocze: bool,
    env: &E,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let repo_p = system::realpath(Path::new(repo).as_os_str()).map_err(Blad::bez_sciezki)?;
    let baza = match env.zmienna("JARVO_PODGLAD_DIR") {
        Some(s) => system::pathlib(s.as_os_str()),
        None => {
            let jarvo = profiles__sciezki::jarvo(env)?;
            zlacz_wiele(&system::pathlib(jarvo.as_os_str()), &["workspaces", "podglad"])
        }
    };
    let url = match env.zmienna("JARVO_PODGLAD_URL") {
        Some(s) => s.to_string_lossy().into_owned(),
        None => "http://localhost:8090/".to_owned(),
    };
    let (wynik, cel) = if robocze {
        let konf = wczytaj_konfiguracje(&przenosne::czytaj_tekst(
            &repo_p.join(".strona.json"),
            Kodowanie::Utf8,
            10,
        )?)?;
        let chronione: Vec<Wzorzec> = konf
            .chronione
            .iter()
            .map(|w| Wzorzec::nowy(w, false))
            .collect::<Result<Vec<_>, _>>()?;
        let gitignore = repo_p.join(".gitignore");
        let sekrety = if gitignore.is_file() {
            let tekst = przenosne::czytaj_tekst(&gitignore, Kodowanie::Utf8, 10)?;
            wzorce_gitignore(&tekst)?
        } else {
            Vec::new()
        };
        let wyjscie = git_tekst(
            &repo_p,
            &["ls-files", "-z", "-co", "--exclude-standard"],
            true,
            przerwanie,
        )?;
        let mut pliki: Vec<String> = Vec::new();
        for p in wyjscie.split('\0') {
            if p.is_empty() {
                continue;
            }
            if !repo_p.join(p).is_file() {
                continue;
            }
            if pasuje_metadane(p) || pasuje_ktorys(&chronione, p) || pasuje_ktorys(&sekrety, p) {
                continue;
            }
            pliki.push(p.to_owned());
        }
        let cel = baza.join(&konf.domena);
        if cel.exists() {
            usun_drzewo(&cel)?;
        }
        for p in &pliki {
            let docel = cel.join(p);
            if let Some(rodzic) = docel.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
            }
            kopiuj_zawartosc(&repo_p.join(p), &docel)?;
        }
        let mut m = Map::new();
        m.insert("domena".to_owned(), Value::String(konf.domena));
        m.insert("wersja".to_owned(), Value::String("robocze".to_owned()));
        m.insert("pliki".to_owned(), Value::Number((pliki.len() as i64).into()));
        (Value::Object(m), cel)
    } else {
        let stan = sprawdz(&repo_p, wersja, false, przerwanie)?;
        let cel = baza.join(&stan.konf.domena);
        if cel.exists() {
            usun_drzewo(&cel)?;
        }
        fs::create_dir_all(&cel).map_err(|e| Blad::systemu(e, &cel))?;
        eksportuj_pliki(&repo_p, &stan.pliki, &cel, przerwanie)?;
        let mut m = Map::new();
        m.insert("domena".to_owned(), Value::String(stan.konf.domena));
        m.insert("wersja".to_owned(), Value::String(stan.rev));
        m.insert("odcisk".to_owned(), Value::String(stan.odcisk));
        m.insert("pliki".to_owned(), Value::Number((stan.pliki.len() as i64).into()));
        (Value::Object(m), cel)
    };
    fs::create_dir_all(&cel).map_err(|e| Blad::systemu(e, &cel))?;
    let link = baza.join("aktualny");
    let tmp = baza.join(".aktualny.tmp");
    if przenosne::jest_dowiazaniem(&tmp) {
        przenosne::usun_dowiazanie(&tmp)?;
    } else if tmp.exists() {
        fs::remove_file(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
    }
    let nazwa = nazwa_path(&cel);
    utworz_dowiazanie(&tmp, &nazwa).map_err(|e| Blad::systemu(e, &tmp))?;
    przenosne::zamien(&tmp, &link).map_err(|e| Blad::systemu2(e, &tmp, &link))?;
    let mut wynik = wynik;
    if let Value::Object(m) = &mut wynik {
        m.insert("katalog".to_owned(), Value::String(tekst_sciezki(&cel)));
        m.insert("url".to_owned(), Value::String(url));
    }
    Ok(wynik)
}

fn tekst_wyniku(polecenie: &str, w: &Value) -> String {
    let tekst = |klucz: &str| w.get(klucz).and_then(Value::as_str).unwrap_or_default().to_owned();
    let liczba = |klucz: &str| w.get(klucz).and_then(Value::as_i64).unwrap_or(0);
    let lista = |klucz: &str| -> Vec<String> {
        w.get(klucz)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default()
    };
    match polecenie {
        "sprawdz" => format!(
            "Strona {} → {}\nWersja {}\nOdcisk: {}\nPliki do wgrania: {} ({} B)",
            tekst("domena"),
            tekst("katalog"),
            tekst("rev"),
            tekst("odcisk"),
            liczba("pliki"),
            liczba("rozmiar")
        ),
        "plan" => {
            let mut linie_out = vec![
                format!("Strona {} → {}", tekst("domena"), tekst("katalog")),
                format!("Wersja {}", tekst("rev")),
                format!("Odcisk: {}", tekst("odcisk")),
                format!(
                    "Pliki: {} ({} B); dodane {}, zmienione {}, usunięte {}, bez zmian {}",
                    liczba("pliki"),
                    liczba("rozmiar"),
                    lista("dodane").len(),
                    lista("zmienione").len(),
                    lista("usuniete").len(),
                    liczba("bez_zmian")
                ),
            ];
            for (nazwa, znak) in [("dodane", "+"), ("zmienione", "~"), ("usuniete", "-")] {
                linie_out.extend(skrot(&lista(nazwa)).into_iter().map(|p| format!("  {znak} {p}")));
            }
            linie_out.push(format!("Po zgodzie właściciela na ten odcisk: {}", tekst("polecenie")));
            linie_out.join("\n")
        }
        "kopie" => {
            let kopie = w.get("kopie").and_then(Value::as_array).cloned().unwrap_or_default();
            let mut linie_out = vec![format!("Kopie {} na serwerze: {}", tekst("domena"), kopie.len())];
            for k in &kopie {
                linie_out.push(format!(
                    "  {} ({} B)",
                    k.get("sciezka").and_then(Value::as_str).unwrap_or_default(),
                    k.get("rozmiar").and_then(Value::as_i64).unwrap_or(0)
                ));
            }
            linie_out.join("\n")
        }
        "z-buildu" => {
            let join = |klucz: &str| {
                let l = lista(klucz);
                if l.is_empty() { "–".to_owned() } else { l.join(", ") }
            };
            let mut linie_out = vec![
                format!("Podmienione z builda: {}", join("podmienione")),
                format!("Usunięte (brak w buildzie): {}", join("usuniete")),
                format!(
                    "Pominięte wpisy builda (spoza z_buildu): {}",
                    join("pominiete_z_buildu")
                ),
                "git status --short:".to_owned(),
            ];
            linie_out.extend(lista("status").into_iter().map(|s| format!("  {s}")));
            linie_out.join("\n")
        }
        "podglad" => format!(
            "Podgląd {} ({}): {}\n{}",
            tekst("domena"),
            tekst("wersja"),
            tekst("katalog"),
            tekst("url")
        ),
        _ => dumps(w, false, false, Some(2)),
    }
}

// ---------------------------------------------------------------- CLI

#[derive(Debug)]
pub enum WynikCli {
    Zakonczony { kod: i32, wyjscie: String, bledy: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

const UZYCIE_GLOWNE: &str = "usage: jarvo skrypt wgraj [-h] [--json] [--host HOST]\n                          {sprawdz,plan,wgraj,podglad,cofnij,kopie,z-buildu}\n                          ...";
const UZYCIE_SPRAWDZ: &str = "usage: jarvo skrypt wgraj sprawdz [-h] [--wersja WERSJA] repo";
const UZYCIE_PLAN: &str = "usage: jarvo skrypt wgraj plan [-h] [--wersja WERSJA] repo";
const UZYCIE_WGRAJ: &str = "usage: jarvo skrypt wgraj wgraj [-h] [--wersja WERSJA] --odcisk ODCISK\n                                [--czekaj CZEKAJ]\n                                repo";
const UZYCIE_COFNIJ: &str = "usage: jarvo skrypt wgraj cofnij [-h] --do DO --odcisk ODCISK\n                                 [--czekaj CZEKAJ]\n                                 repo";
const UZYCIE_KOPIE: &str = "usage: jarvo skrypt wgraj kopie [-h] repo";
const UZYCIE_ZBUDLDU: &str = "usage: jarvo skrypt wgraj z-buildu [-h] --build BUILD repo";
const UZYCIE_PODGLAD: &str = "usage: jarvo skrypt wgraj podglad [-h] [--wersja WERSJA] [--robocze] repo";

const POMOC_GLOWNA: &str = concat!(
    "usage: jarvo skrypt wgraj [-h] [--json] [--host HOST]\n",
    "                          {sprawdz,plan,wgraj,podglad,cofnij,kopie,z-buildu}\n",
    "                          ...\n",
    "\n",
    "Wgrywanie stron na hosting przez SSH, za zgodą właściciela.\n",
    "\n",
    "positional arguments:\n",
    "  {sprawdz,plan,wgraj,podglad,cofnij,kopie,z-buildu}\n",
    "\n",
    "options:\n",
    "  -h, --help            show this help message and exit\n",
    "  --json                wynik jako JSON\n",
    "  --host HOST           alias hosta z ~/.ssh/config (domyślnie seohost)\n"
);

const POMOC_SPRAWDZ: &str = concat!(
    "usage: jarvo skrypt wgraj sprawdz [-h] [--wersja WERSJA] repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help       show this help message and exit\n",
    "  --wersja WERSJA\n"
);
const POMOC_PLAN: &str = concat!(
    "usage: jarvo skrypt wgraj plan [-h] [--wersja WERSJA] repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help       show this help message and exit\n",
    "  --wersja WERSJA\n"
);
const POMOC_WGRAJ: &str = concat!(
    "usage: jarvo skrypt wgraj wgraj [-h] [--wersja WERSJA] --odcisk ODCISK\n                                [--czekaj CZEKAJ]\n",
    "                                repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help       show this help message and exit\n",
    "  --wersja WERSJA\n",
    "  --odcisk ODCISK\n",
    "  --czekaj CZEKAJ  ile sekund czekać na inne wgrywanie\n"
);
const POMOC_COFNIJ: &str = concat!(
    "usage: jarvo skrypt wgraj cofnij [-h] --do DO --odcisk ODCISK\n                                 [--czekaj CZEKAJ]\n                                 repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help       show this help message and exit\n",
    "  --do DO\n",
    "  --odcisk ODCISK\n",
    "  --czekaj CZEKAJ\n"
);
const POMOC_KOPIE: &str = concat!(
    "usage: jarvo skrypt wgraj kopie [-h] repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help  show this help message and exit\n"
);
const POMOC_ZBUDLDU: &str = concat!(
    "usage: jarvo skrypt wgraj z-buildu [-h] --build BUILD repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help     show this help message and exit\n",
    "  --build BUILD\n"
);
const POMOC_PODGLAD: &str = concat!(
    "usage: jarvo skrypt wgraj podglad [-h] [--wersja WERSJA] [--robocze] repo\n",
    "\n",
    "positional arguments:\n",
    "  repo\n",
    "\n",
    "options:\n",
    "  -h, --help       show this help message and exit\n",
    "  --wersja WERSJA\n",
    "  --robocze        drzewo robocze zamiast wersji\n"
);

fn usage_dla(polecenie: Option<&str>) -> &'static str {
    match polecenie {
        None => UZYCIE_GLOWNE,
        Some("sprawdz") => UZYCIE_SPRAWDZ,
        Some("plan") => UZYCIE_PLAN,
        Some("wgraj") => UZYCIE_WGRAJ,
        Some("cofnij") => UZYCIE_COFNIJ,
        Some("kopie") => UZYCIE_KOPIE,
        Some("z-buildu") => UZYCIE_ZBUDLDU,
        Some("podglad") => UZYCIE_PODGLAD,
        _ => UZYCIE_GLOWNE,
    }
}

fn pomoc_dla(polecenie: Option<&str>) -> &'static str {
    match polecenie {
        None => POMOC_GLOWNA,
        Some("sprawdz") => POMOC_SPRAWDZ,
        Some("plan") => POMOC_PLAN,
        Some("wgraj") => POMOC_WGRAJ,
        Some("cofnij") => POMOC_COFNIJ,
        Some("kopie") => POMOC_KOPIE,
        Some("z-buildu") => POMOC_ZBUDLDU,
        Some("podglad") => POMOC_PODGLAD,
        _ => POMOC_GLOWNA,
    }
}

enum Parsowanie {
    Uruchom(Argumenty),
    Pomoc(String),
    Blad(String),
}

#[derive(Debug, Clone)]
struct Argumenty {
    json: bool,
    host: String,
    polecenie: String,
    repo: String,
    wersja: String,
    odcisk: String,
    czekaj: f64,
    do_tag: String,
    build: String,
    robocze: bool,
}

fn blad_cli(polecenie: Option<&str>, komunikat: &str) -> Parsowanie {
    let prog = match polecenie {
        Some(p) => format!("jarvo skrypt wgraj {p}"),
        None => "jarvo skrypt wgraj".to_owned(),
    };
    Parsowanie::Blad(format!("{}\n{prog}: error: {komunikat}\n", usage_dla(polecenie)))
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String], host_domyslny: &str) -> Parsowanie {
    let mut i = 0usize;
    let mut json = false;
    let mut host = host_domyslny.to_owned();
    let mut nieznane: Vec<String> = Vec::new();
    let mut polecenie: Option<String> = None;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" || arg == "--help" {
            return Parsowanie::Pomoc(POMOC_GLOWNA.to_owned());
        }
        if let Some(bez) = arg.strip_prefix("--") {
            let (nazwa, wbud) = match bez.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (bez, None),
            };
            match nazwa {
                "help" => {
                    if let Some(v) = wbud {
                        return blad_cli(
                            None,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(v)
                            ),
                        );
                    }
                    return Parsowanie::Pomoc(POMOC_GLOWNA.to_owned());
                }
                "json" => {
                    if let Some(v) = wbud {
                        return blad_cli(
                            None,
                            &format!("argument --json: ignored explicit argument {}", system::repr_napisu(v)),
                        );
                    }
                    json = true;
                }
                "host" => {
                    let wartosc = match wbud {
                        Some(v) => v.to_owned(),
                        None => match argv.get(i + 1) {
                            Some(n) if !wyglada_na_opcje(n) => {
                                i += 1;
                                n.clone()
                            }
                            _ => return blad_cli(None, "argument --host: expected one argument"),
                        },
                    };
                    host = wartosc;
                }
                _ => nieznane.push(arg.clone()),
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            nieznane.push(arg.clone());
            i += 1;
            continue;
        }
        if !matches!(
            arg.as_str(),
            "sprawdz" | "plan" | "wgraj" | "podglad" | "cofnij" | "kopie" | "z-buildu"
        ) {
            return blad_cli(
                None,
                &format!(
                    "argument polecenie: invalid choice: {} (choose from 'sprawdz', 'plan', 'wgraj', 'podglad', 'cofnij', 'kopie', 'z-buildu')",
                    system::repr_napisu(arg)
                ),
            );
        }
        polecenie = Some(arg.clone());
        i += 1;
        break;
    }
    let Some(polecenie) = polecenie else {
        return blad_cli(None, "the following arguments are required: polecenie");
    };
    let mut repo: Option<String> = None;
    let mut wersja = "HEAD".to_owned();
    let mut odcisk: Option<String> = None;
    let mut czekaj = 600.0f64;
    let mut do_tag: Option<String> = None;
    let mut build: Option<String> = None;
    let mut robocze = false;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" || arg == "--help" {
            return Parsowanie::Pomoc(pomoc_dla(Some(&polecenie)).to_owned());
        }
        if let Some(bez) = arg.strip_prefix("--") {
            let (nazwa, wbud) = match bez.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (bez, None),
            };
            let czy_wersja =
                matches!(polecenie.as_str(), "sprawdz" | "plan" | "wgraj" | "podglad") && nazwa == "wersja";
            let czy_odcisk = matches!(polecenie.as_str(), "wgraj" | "cofnij") && nazwa == "odcisk";
            let czy_czekaj = matches!(polecenie.as_str(), "wgraj" | "cofnij") && nazwa == "czekaj";
            let czy_robocze = polecenie == "podglad" && nazwa == "robocze";
            let czy_do = polecenie == "cofnij" && nazwa == "do";
            let czy_build = polecenie == "z-buildu" && nazwa == "build";
            if czy_wersja || czy_odcisk || czy_czekaj || czy_do || czy_build {
                let wartosc = match wbud {
                    Some(v) => v.to_owned(),
                    None => match argv.get(i + 1) {
                        Some(n) if !wyglada_na_opcje(n) => {
                            i += 1;
                            n.clone()
                        }
                        _ => {
                            return blad_cli(Some(&polecenie), &format!("argument --{nazwa}: expected one argument"));
                        }
                    },
                };
                if czy_wersja {
                    wersja = wartosc;
                } else if czy_odcisk {
                    odcisk = Some(wartosc);
                } else if czy_czekaj {
                    match json::parsuj::<f64>(&wartosc) {
                        Some(v) => czekaj = v,
                        None => {
                            return blad_cli(
                                Some(&polecenie),
                                &format!(
                                    "argument --czekaj: invalid float value: {}",
                                    system::repr_napisu(&wartosc)
                                ),
                            );
                        }
                    }
                } else if czy_do {
                    do_tag = Some(wartosc);
                } else if czy_build {
                    build = Some(wartosc);
                }
            } else if czy_robocze {
                if let Some(v) = wbud {
                    return blad_cli(
                        Some(&polecenie),
                        &format!(
                            "argument --robocze: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ),
                    );
                }
                robocze = true;
            } else {
                nieznane.push(arg.clone());
            }
        } else if arg.starts_with('-') && arg != "-" {
            nieznane.push(arg.clone());
        } else if repo.is_none() {
            repo = Some(arg.clone());
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    let Some(repo) = repo else {
        return blad_cli(Some(&polecenie), "the following arguments are required: repo");
    };
    match polecenie.as_str() {
        "wgraj" if odcisk.is_none() => {
            return blad_cli(Some(&polecenie), "the following arguments are required: --odcisk");
        }
        "cofnij" => {
            let mut brak = Vec::new();
            if do_tag.is_none() {
                brak.push("--do");
            }
            if odcisk.is_none() {
                brak.push("--odcisk");
            }
            if !brak.is_empty() {
                return blad_cli(
                    Some(&polecenie),
                    &format!("the following arguments are required: {}", brak.join(", ")),
                );
            }
        }
        "z-buildu" if build.is_none() => {
            return blad_cli(Some(&polecenie), "the following arguments are required: --build");
        }
        _ => {}
    }
    if !nieznane.is_empty() {
        return blad_cli(None, &format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    Parsowanie::Uruchom(Argumenty {
        json,
        host,
        polecenie,
        repo,
        wersja,
        odcisk: odcisk.unwrap_or_default(),
        czekaj,
        do_tag: do_tag.unwrap_or_default(),
        build: build.unwrap_or_default(),
        robocze,
    })
}

pub fn main_cli<E: Otoczenie>(
    argv: &[String],
    env: &E,
    pol: Option<&mut dyn Polaczenie>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, Blad> {
    let host_domyslny = env
        .zmienna("JARVO_WGRAJ_HOST")
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| HOST_DOMYSLNY.to_owned());
    let a = match parsuj_argumenty(argv, &host_domyslny) {
        Parsowanie::Pomoc(tekst) => return Ok(WynikCli::Pomoc { tekst }),
        Parsowanie::Blad(tekst) => return Ok(WynikCli::Blad { tekst }),
        Parsowanie::Uruchom(a) => a,
    };
    let mut domyslne = PolaczenieSSH::nowe(a.host.clone());
    let pol_ref: &mut dyn Polaczenie = match pol {
        Some(p) => p,
        None => &mut domyslne,
    };
    let mut info: Vec<String> = Vec::new();
    let wynik = match a.polecenie.as_str() {
        "sprawdz" => cmd_sprawdz(&a.repo, &a.wersja, &mut info, przerwanie).map(|v| (v, 0)),
        "plan" => cmd_plan(&a.repo, &a.wersja, pol_ref, &mut info, przerwanie).map(|v| (v, 0)),
        "wgraj" => cmd_wgraj(
            &a.repo, &a.wersja, &a.odcisk, pol_ref, a.czekaj, env, &mut info, przerwanie,
        ),
        "cofnij" => cmd_cofnij(
            &a.repo, &a.do_tag, &a.odcisk, pol_ref, a.czekaj, env, &mut info, przerwanie,
        ),
        "kopie" => cmd_kopie(&a.repo, pol_ref, &mut info, przerwanie).map(|v| (v, 0)),
        "z-buildu" => cmd_z_buildu(&a.repo, &a.build, przerwanie).map(|v| (v, 0)),
        "podglad" => cmd_podglad(&a.repo, &a.wersja, a.robocze, env, przerwanie).map(|v| (v, 0)),
        _ => unreachable!(),
    };
    let (wynik, kod) = match wynik {
        Ok(w) => w,
        Err(blad) if jest_odmowa(&blad) => {
            let tekst = blad.to_string();
            let wyjscie = if a.json {
                let mut m = Map::new();
                m.insert("blad".to_owned(), Value::String(tekst.clone()));
                format!("{}\n", dumps(&Value::Object(m), false, false, None))
            } else {
                String::new()
            };
            let mut bledy = String::new();
            for l in info {
                bledy.push_str(&l);
                bledy.push('\n');
            }
            bledy.push_str(&format!("Odmowa: {tekst}\n"));
            return Ok(WynikCli::Zakonczony { kod: 1, wyjscie, bledy });
        }
        Err(blad) => return Err(blad),
    };
    let mut bledy = String::new();
    for l in info {
        bledy.push_str(&l);
        bledy.push('\n');
    }
    let wyjscie = if a.json || matches!(a.polecenie.as_str(), "wgraj" | "cofnij") {
        let wciecie = if a.json { None } else { Some(2) };
        format!("{}\n", dumps(&wynik, false, false, wciecie))
    } else {
        format!("{}\n", tekst_wyniku(&a.polecenie, &wynik))
    };
    Ok(WynikCli::Zakonczony { kod, wyjscie, bledy })
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};
    use std::io;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn srodowisko(stan: &Path, jarvo: &Path) -> HashMap<String, OsString> {
        let mut env = HashMap::new();
        env.insert("JARVO_STATE_DIR".to_owned(), stan.as_os_str().to_owned());
        env.insert("JARVO_PODGLAD_DIR".to_owned(), jarvo.as_os_str().to_owned());
        env
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn git_test(repo: &Path, args: &[&str], wejscie: Option<&[u8]>) -> String {
        let mut przerwanie = bez_przerwania();
        match git(repo, &args_git(args), wejscie, true, true, &mut przerwanie).unwrap() {
            WynikGit::Tekst(tekst) => tekst,
            WynikGit::Proces(_) => unreachable!(),
        }
    }

    #[test]
    fn wzorce_granice_poza_pytest() {
        let wz = Wzorzec::nowy("[a-c]?.txt", false).unwrap();
        assert!(wz.pasuje("x/b2.txt"));
        assert!(!wz.pasuje("x/d2.txt"));
        let gitignore = wzorce_gitignore("  # komentarz\r\n!wyklucz\r\n /root/plik \r\n[abc\r\n").unwrap();
        assert_eq!(gitignore.len(), 2);
        assert!(gitignore[0].pasuje("root/plik"));
        assert!(!gitignore[0].pasuje("x/root/plik"));
        assert!(gitignore[1].pasuje("katalog/[abc"));
        assert!(!gitignore[1].pasuje("katalog/abc"));
    }

    #[test]
    fn konfiguracja_odmowy_i_lookaround_granice() {
        let zly_json = wczytaj_konfiguracje("{").unwrap_err();
        assert!(matches!(
            zly_json,
            Blad::Komunikat {
                rodzaj: Rodzaj::Odmowa,
                ..
            }
        ));
        let braki = wczytaj_konfiguracje("{}").unwrap_err().to_string();
        assert!(braki.contains("brak klucza 'domena'"));
        let zle = wczytaj_konfiguracje(
            r#"{"domena":"Przyklad","katalog_na_serwerze":"../x","zrodlo":"t","chronione":["!x","/","a\nb"],
                "kopie_na_serwerze":0,"z_buildu":[".strona.json","a/b"],"zakazane_sciezki":["/"],
                "zakazane_wzorce":["["],"wymagane_teksty":{"index.html":""}}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(zle.contains("domena 'Przyklad' niepoprawna"));
        assert!(zle.contains("katalog_na_serwerze"));
        assert!(zle.contains("kopie_na_serwerze musi być ≥ 1"));
        assert!(zle.contains("chronione: zły wzorzec '!x'"));
        assert!(zle.contains("z_buildu: '.strona.json'"));
        assert!(zle.contains("zakazane_sciezki: zła ścieżka '/'"));
        assert!(zle.contains("zakazane_wzorce: '[' nie jest wyrażeniem regularnym"));
        assert!(zle.contains("wymagane_teksty['index.html']: oczekiwany niepusty tekst"));
        let nieznany = wczytaj_konfiguracje(
            r#"{"domena":"przyklad.pl","katalog_na_serwerze":"a/b","zrodlo":"t","chronione":[],
                "kopie_na_serwerze":1,"z_buildu":[],"zakazane_sciezki":[],
                "zakazane_wzorce":[],"wymagane_teksty":{},"inny":1}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(nieznany.contains("nieznany klucz 'inny'"));
        let konf = wczytaj_konfiguracje(
            r#"{"domena":"przyklad.pl","katalog_na_serwerze":"a/b","zrodlo":"t","chronione":[],
                "kopie_na_serwerze":1,"z_buildu":[],"zakazane_sciezki":[],
                "zakazane_wzorce":[],"wymagane_teksty":{}}"#,
        )
        .unwrap();
        assert_eq!(
            konf.wartosc
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec![
                "domena",
                "katalog_na_serwerze",
                "zrodlo",
                "chronione",
                "kopie_na_serwerze",
                "z_buildu",
                "zakazane_sciezki",
                "zakazane_wzorce",
                "wymagane_teksty",
            ]
        );
        let koncowy = Wyrazenie::nowy(r"foo(?=bar)").unwrap();
        assert!(koncowy.szukaj("foobar").is_some());
        assert!(koncowy.szukaj("foobaz").is_none());
        let wiodacy = Wyrazenie::nowy(r"(?=foobar)foo").unwrap();
        assert!(wiodacy.szukaj("foobar").is_some());
        assert!(wiodacy.szukaj("barfoo").is_none());
        assert!(Wyrazenie::nowy(r"a(?=b)c").is_err());
    }

    #[test]
    fn lista_zdalna_granice() {
        struct PolTest {
            kod: i32,
            stdout: Vec<u8>,
        }
        impl Polaczenie for PolTest {
            fn potrzebne(&self) -> Result<Vec<String>, Blad> {
                Ok(vec!["rsync".to_owned()])
            }
            fn otworz(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
                Ok(())
            }
            fn zamknij(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
                Ok(())
            }
            fn uruchom(&mut self, _: &str, _: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikUruchomienia, Blad> {
                Ok(WynikUruchomienia {
                    kod: self.kod,
                    stdout: self.stdout.clone(),
                    stderr: Vec::new(),
                })
            }
            fn rsync_opcje(&self) -> Result<Vec<String>, Blad> {
                Ok(Vec::new())
            }
            fn rsync_cel(&self, k: &str) -> Result<String, Blad> {
                Ok(k.to_owned())
            }
            fn opis(&self) -> Result<String, Blad> {
                Ok("test".to_owned())
            }
        }
        let mut pol = PolTest {
            kod: 0,
            stdout: b"abc  ./index.html\n\\abc  ./a\\nb.txt\n@@DOWIAZANIA@@\n./link\n".to_vec(),
        };
        let mut przerwanie = bez_przerwania();
        let mapa = lista_zdalna(&mut pol, "k", &mut przerwanie).unwrap();
        assert_eq!(mapa.get("index.html"), Some(&Value::String("abc".to_owned())));
        assert_eq!(mapa.get("a\nb.txt"), Some(&Value::String("abc".to_owned())));
        assert_eq!(mapa.get("link"), Some(&Value::String("->dowiazanie".to_owned())));
        let mut blad = PolTest {
            kod: 7,
            stdout: Vec::new(),
        };
        let blad = lista_zdalna(&mut blad, "k", &mut przerwanie).unwrap_err().to_string();
        assert!(blad.contains("Katalog k nie istnieje"));
    }

    /// Serwer, który podaje listę plików, a kopię albo zamknięcie połączenia kończy podanym błędem.
    struct Serwer {
        kopia: io::ErrorKind,
        zamkniecie: Option<io::ErrorKind>,
    }

    impl Polaczenie for Serwer {
        fn potrzebne(&self) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }
        fn otworz(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            Ok(())
        }
        fn zamknij(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            self.zamkniecie
                .map_or(Ok(()), |k| Err(Blad::bez_sciezki(io::Error::new(k, "zamknięcie ssh"))))
        }
        fn uruchom(&mut self, skrypt: &str, _: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikUruchomienia, Blad> {
            if !skrypt.contains("@@DOWIAZANIA@@") {
                return Err(Blad::bez_sciezki(io::Error::new(self.kopia, "zerwane połączenie")));
            }
            Ok(WynikUruchomienia {
                kod: 0,
                stdout: b"abc  ./stary.html\n@@DOWIAZANIA@@\n".to_vec(),
                stderr: Vec::new(),
            })
        }
        fn rsync_opcje(&self) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }
        fn rsync_cel(&self, k: &str) -> Result<String, Blad> {
            Ok(k.to_owned())
        }
        fn opis(&self) -> Result<String, Blad> {
            Ok("atrapa".to_owned())
        }
    }

    fn strona(t: &Katalog) -> String {
        let repo = t.sciezka().join("strona");
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join("index.html"), "<p>nowa</p>").unwrap();
        fs::write(
            repo.join(".strona.json"),
            r#"{"domena":"przyklad.pl","katalog_na_serwerze":"a/b","zrodlo":"t","chronione":[],
                "kopie_na_serwerze":1,"z_buildu":[],"zakazane_sciezki":[],
                "zakazane_wzorce":[],"wymagane_teksty":{}}"#,
        )
        .unwrap();
        let origin = tekst_sciezki(&t.sciezka().join("origin.git"));
        git_test(&repo, &["init", "-q", "--bare", &origin], None);
        git_test(&repo, &["init", "-q", "-b", "main"], None);
        git_test(&repo, &["add", "-A"], None);
        git_test(
            &repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "strona",
            ],
            None,
        );
        git_test(&repo, &["remote", "add", "origin", &origin], None);
        git_test(&repo, &["push", "-q", "origin", "main"], None);
        tekst_sciezki(&repo)
    }

    #[test]
    fn nieudane_wgranie_i_cofniecie_zostaja_w_dzienniku() {
        let t = Katalog::nowy();
        let env = srodowisko(&t.sciezka().join("stan"), &t.sciezka().join("jarvo"));
        let repo = strona(&t);
        git_test(Path::new(&repo), &["tag", "wgranie-20260101-000000"], None);
        let mut bez = bez_przerwania();
        let mut info = Vec::new();
        let plan = cmd_sprawdz(&repo, "HEAD", &mut info, &mut bez).unwrap();
        let odcisk = plan["odcisk"].as_str().unwrap();
        let mut serwer = Serwer {
            kopia: io::ErrorKind::BrokenPipe,
            zamkniecie: None,
        };
        let blad = cmd_wgraj(&repo, "HEAD", odcisk, &mut serwer, 1.0, &env, &mut info, &mut bez).unwrap_err();
        assert!(blad.to_string().contains("zerwane połączenie"), "{blad}");
        // Ctrl+C w trakcie kopii: wpis zostaje, choć sygnał dalej jest zgłaszany
        serwer.kopia = io::ErrorKind::Interrupted;
        cmd_cofnij(
            &repo,
            "wgranie-20260101-000000",
            odcisk,
            &mut serwer,
            1.0,
            &env,
            &mut info,
            &mut bez,
        )
        .unwrap_err();
        cmd_wgraj(&repo, "HEAD", "zły-odcisk", &mut serwer, 1.0, &env, &mut info, &mut bez).unwrap_err();
        let dziennik = fs::read_to_string(t.sciezka().join("stan/wgrywanie.jsonl")).unwrap_or_default();
        let wpisy: Vec<Value> = dziennik.lines().map(|l| json::loads(l).unwrap()).collect();
        assert_eq!(wpisy.len(), 3, "{dziennik}");
        assert!(wpisy.iter().all(|w| w["wynik"] == "blad"), "{dziennik}");
        assert_eq!(wpisy[0]["domena"], "przyklad.pl");
        assert_eq!(wpisy[0]["odcisk"], odcisk);
        assert!(wpisy[0]["blad"].as_str().unwrap().contains("zerwane połączenie"));
        assert!(
            wpisy[0].get("kopia").is_none(),
            "kopia się nie zrobiła, więc wpis jej nie obiecuje"
        );
        assert_eq!(wpisy[1]["cofniecie_do"], "wgranie-20260101-000000");
        assert!(wpisy[2]["blad"].as_str().unwrap().contains("nie jest odciskiem wersji"));
        assert_eq!(wpisy[2]["repo"], repo);
    }

    /// „Serwer” w katalogu obok: rsync wgrywa naprawdę, a lista plików i kopia idą z miejsca.
    struct SerwerObok(PathBuf);

    impl Polaczenie for SerwerObok {
        fn potrzebne(&self) -> Result<Vec<String>, Blad> {
            Ok(vec!["rsync".to_owned()])
        }
        fn otworz(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            Ok(())
        }
        fn zamknij(&mut self, _: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            Ok(())
        }
        fn uruchom(&mut self, skrypt: &str, _: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikUruchomienia, Blad> {
            let mut stdout = Vec::new();
            if skrypt.contains("@@DOWIAZANIA@@") {
                if let Ok(tresc) = fs::read(self.0.join("index.html")) {
                    stdout = format!("{}  ./index.html\n", jarvo_fundament::skrot::sha256_hex(&tresc)).into_bytes();
                }
                stdout.extend(b"@@DOWIAZANIA@@\n");
            }
            Ok(WynikUruchomienia {
                kod: 0,
                stdout,
                stderr: Vec::new(),
            })
        }
        fn rsync_opcje(&self) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }
        fn rsync_cel(&self, _: &str) -> Result<String, Blad> {
            Ok(tekst_sciezki(&self.0))
        }
        fn opis(&self) -> Result<String, Blad> {
            Ok("obok".to_owned())
        }
    }

    #[test]
    fn udane_wgranie_bez_dziennika_jest_udane() {
        if jarvo_fundament::przenosne::program(std::ffi::OsStr::new("rsync"), None).is_none() {
            return;
        }
        let t = Katalog::nowy();
        let env = srodowisko(&t.sciezka().join("stan"), &t.sciezka().join("jarvo"));
        let repo = strona(&t);
        let mut bez = bez_przerwania();
        let mut info = Vec::new();
        let plan = cmd_sprawdz(&repo, "HEAD", &mut info, &mut bez).unwrap();
        let odcisk = plan["odcisk"].as_str().unwrap();
        let mut serwer = SerwerObok(t.sciezka().join("serwer"));
        fs::create_dir(&serwer.0).unwrap();
        // katalog w miejscu dziennika: wpisu nie da się dopisać
        fs::create_dir_all(t.sciezka().join("stan/wgrywanie.jsonl")).unwrap();
        let (raport, kod) = cmd_wgraj(&repo, "HEAD", odcisk, &mut serwer, 1.0, &env, &mut info, &mut bez).unwrap();
        assert_eq!(kod, 0, "{raport} {info:?}");
        assert_eq!(raport["wynik"], "ok");
        assert_eq!(fs::read_to_string(serwer.0.join("index.html")).unwrap(), "<p>nowa</p>");
        assert!(info.iter().any(|l| l.contains("dzienniku wgrywania")), "{info:?}");
    }

    #[test]
    fn blad_zamkniecia_polaczenia_nie_zmienia_wyniku() {
        let t = Katalog::nowy();
        let repo = strona(&t);
        let mut bez = bez_przerwania();
        let mut info = Vec::new();
        let mut serwer = Serwer {
            kopia: io::ErrorKind::BrokenPipe,
            zamkniecie: Some(io::ErrorKind::TimedOut),
        };
        let plan = cmd_plan(&repo, "HEAD", &mut serwer, &mut info, &mut bez).unwrap();
        assert_eq!(plan["usuniete"][0], "stary.html");
        assert!(info.iter().any(|l| l.contains("zamknięcie ssh")), "{info:?}");
        // gdy padła sama praca, widać jej przyczynę, a nie błąd zamknięcia
        let env = srodowisko(&t.sciezka().join("stan"), &t.sciezka().join("jarvo"));
        let odcisk = plan["odcisk"].as_str().unwrap();
        let blad = cmd_wgraj(&repo, "HEAD", odcisk, &mut serwer, 1.0, &env, &mut info, &mut bez).unwrap_err();
        assert!(blad.to_string().contains("zerwane połączenie"), "{blad}");
        // Ctrl+C w trakcie zamykania dalej przerywa
        serwer.zamkniecie = Some(io::ErrorKind::Interrupted);
        assert!(cmd_plan(&repo, "HEAD", &mut serwer, &mut info, &mut bez).is_err());
    }

    #[test]
    fn blokada_przerwanie_i_zwolnienie() {
        let t = Katalog::nowy();
        let stan = t.sciezka().join("stan");
        let env = srodowisko(&stan, &t.sciezka().join("jarvo"));
        fs::create_dir_all(&stan).unwrap();
        let zamek = Zamek::new(&stan.join("wgrywanie.lock"), false);
        let trzymana = zamek.zajmij(&mut bez_przerwania()).unwrap();
        let blad = z_blokada(
            &env,
            10.0,
            &mut || Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano")),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(matches!(
            blad,
            Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
        drop(trzymana);
        let mut uruchomiona = false;
        let mut bez = bez_przerwania();
        let wynik = z_blokada(&env, 0.05, &mut bez, |_| {
            uruchomiona = true;
            Ok(7)
        })
        .unwrap();
        assert_eq!(wynik, 7);
        assert!(uruchomiona);
    }

    #[test]
    fn bloby_jeden_proces_i_zamkniecie() {
        if przenosne::program(OsStr::new("git"), None).is_none() {
            return;
        }
        let t = Katalog::nowy();
        let repo = t.sciezka().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git_test(&repo, &["init", "-q"], None);
        let sha1 = system::py_strip(&git_test(
            &repo,
            &["hash-object", "-w", "--stdin"],
            Some(b"pierwszy\n".as_slice()),
        ))
        .to_owned();
        let sha2 = system::py_strip(&git_test(
            &repo,
            &["hash-object", "-w", "--stdin"],
            Some(b"drugi\n".as_slice()),
        ))
        .to_owned();
        let mut bloby = Bloby::nowy(&repo).unwrap();
        let mut przerwanie = bez_przerwania();
        assert_eq!(bloby.czytaj(&sha1, &mut przerwanie).unwrap(), b"pierwszy\n".as_slice());
        let braki = bloby.czytaj(&"0".repeat(40), &mut przerwanie).unwrap_err();
        assert!(braki.to_string().contains("brak obiektu"));
        assert_eq!(bloby.czytaj(&sha2, &mut przerwanie).unwrap(), b"drugi\n".as_slice());
        bloby.zamknij(&mut przerwanie).unwrap();
        assert!(bloby.zamknij(&mut przerwanie).is_ok());
        assert!(bloby.czytaj(&sha1, &mut przerwanie).is_err());
    }

    #[test]
    fn bloby_przerwanie_odczytu() {
        if przenosne::program(OsStr::new("git"), None).is_none() {
            return;
        }
        let t = Katalog::nowy();
        let repo = t.sciezka().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git_test(&repo, &["init", "-q"], None);
        let sha = system::py_strip(&git_test(
            &repo,
            &["hash-object", "-w", "--stdin"],
            Some(b"x\n".as_slice()),
        ))
        .to_owned();
        let mut bloby = Bloby::nowy(&repo).unwrap();
        let blad = bloby
            .czytaj(&sha, &mut || {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            })
            .unwrap_err();
        assert!(matches!(
            blad,
            Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
        let mut bez = bez_przerwania();
        bloby.zamknij(&mut bez).unwrap();
    }

    #[test]
    fn cli_pomoc_i_bledy() {
        let t = Katalog::nowy();
        let env = srodowisko(&t.sciezka().join("stan"), &t.sciezka().join("jarvo"));
        let mut przerwanie = bez_przerwania();
        let args = |lista: &[&str]| lista.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let pomoc = main_cli(&args(&["--help"]), &env, None, &mut przerwanie).unwrap();
        match pomoc {
            WynikCli::Pomoc { tekst } => {
                assert!(tekst.starts_with("usage: jarvo skrypt wgraj"));
                assert!(tekst.contains("z-buildu"));
            }
            _ => panic!("oczekiwano pomocy"),
        }
        let blad = main_cli(&args(&[]), &env, None, &mut przerwanie).unwrap();
        match blad {
            WynikCli::Blad { tekst } => {
                assert!(tekst.ends_with("jarvo skrypt wgraj: error: the following arguments are required: polecenie\n"))
            }
            _ => panic!("oczekiwano błędu"),
        }
        let blad = main_cli(&args(&["wgraj", "x"]), &env, None, &mut przerwanie).unwrap();
        match blad {
            WynikCli::Blad { tekst } => assert!(tekst.contains("required: --odcisk")),
            _ => panic!("oczekiwano błędu"),
        }
        let blad = main_cli(
            &args(&["wgraj", "x", "--odcisk", "abc", "--czekaj", "zły"]),
            &env,
            None,
            &mut przerwanie,
        )
        .unwrap();
        match blad {
            WynikCli::Blad { tekst } => assert!(tekst.contains("invalid float value: 'zły'")),
            _ => panic!("oczekiwano błędu"),
        }
        let blad = main_cli(&args(&["cofnij", "x"]), &env, None, &mut przerwanie).unwrap();
        match blad {
            WynikCli::Blad { tekst } => assert!(tekst.contains("required: --do, --odcisk")),
            _ => panic!("oczekiwano błędu"),
        }
        let pomoc = main_cli(&args(&["wgraj", "--help"]), &env, None, &mut przerwanie).unwrap();
        match pomoc {
            WynikCli::Pomoc { tekst } => assert!(tekst.starts_with("usage: jarvo skrypt wgraj wgraj")),
            _ => panic!("oczekiwano pomocy"),
        }
    }
}
