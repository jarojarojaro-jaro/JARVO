//! Atrapa modelu: serwer zgodny z OpenAI Chat Completions do testów aplikacji Jarvo bez klucza dostawcy.
//!
//! Odpowiada przewidywalnie, strumieniem (SSE) albo jednym JSON-em, więc przez prawdziwego Hermesa da się sprawdzić
//! całą drogę wiadomości: strumień tekstu, wywołanie narzędzia i wynik, błąd modelu, zatrzymanie w trakcie.
//! Tylko do testów (piaskownica, CI): nie ma w obrazie żadnego profilu, który by z niej korzystał.
//!
//! Polecenia w treści ostatniej wiadomości właściciela (w nawiasach kwadratowych, reszta tekstu wraca w odpowiedzi):
//! `[narzedzie:NAZWA {"arg": 1}]`, `[wolno]`, `[wolno:<s>]`, `[plik:<ścieżka>]`, `[blad]`, `[dlugo]`.
//! `--odpowiedzi PLIK.json` to mapa fragment wiadomości właściciela → gotowa odpowiedź (Markdown).

use jarvo_fundament::wspolne::obiekt;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, TryLockError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_fundament::{sen_z_przerwaniem, sprawdz_przerwanie};

/// Wywołanie narzędzia w treści wiadomości: `[narzedzie:NAZWA {argumenty}]` (argumenty JSON, mogą być w wielu liniach).
pub(crate) const POLECENIE_NARZEDZIA: &str = r"\[narzedzie:([A-Za-z0-9_.-]+)\s*(\{.*?\})?\]";
/// Tempo odpowiedzi: `[wolno]` albo `[wolno:<s>]`.
pub(crate) const POLECENIE_WOLNO: &str = r"\[wolno(?::(\d+(?:[.,]\d+)?))?\]";
/// Karta pliku: `[plik:<ścieżka>]`.
pub(crate) const POLECENIE_PLIK: &str = r"\[plik:([^\]\n]+)\]";
/// Polecenie do wycięcia z echa: `[wolno]`, `[wolno:5]`, `[plik:/x]`.
pub(crate) const POLECENIE: &str = r"\[[a-z]+(?::[^\]\n]*)?\]";
/// Górny limit czasu strumienia z `[wolno:<s>]`.
pub(crate) const WOLNO_MAKS: f64 = 600.0;
/// Długa odpowiedź z nagłówkami, listą, tabelą i kodem (test renderowania).
pub(crate) const DLUGI_TEKST: &str = "## Plan strony

Zrobię to w trzech krokach:

1. **Treść** — nagłówek, oferta, godziny otwarcia.
2. **Wygląd** — kolory z logo, zdjęcia chleba.
3. **Publikacja** — podgląd, potem domena.

| Sekcja | Stan |
|---|---|
| Oferta | gotowe |
| Kontakt | w toku |

```html
<h1>Piekarnia Złoty Kłos</h1>
```

Daj znać, czy zaczynamy.";

static RE_NARZEDZIE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(POLECENIE_NARZEDZIA)
        .dot_matches_new_line(true)
        .build()
        .unwrap()
});
static RE_WOLNO: LazyLock<Regex> = LazyLock::new(|| Regex::new(POLECENIE_WOLNO).unwrap());
static RE_PLIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(POLECENIE_PLIK).unwrap());
static RE_POLECENIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(POLECENIE).unwrap());
static RE_SLOWA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+\s*|\s+").unwrap());
static RE_ZNAKI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s).:*").unwrap());
static ZAMEK_DZIENNIKA: Mutex<()> = Mutex::new(());

/// Co atrapa „powie”: tekst, wywołanie narzędzia albo celowy błąd dostawcy.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// `[blad]`: HTTP 500 od „dostawcy”.
    Blad,
    /// `[narzedzie:NAZWA {...}]`: wywołanie narzędzia z argumentami.
    Narzedzie { nazwa: String, argumenty: Value },
    /// `[dlugo]`: sam tekst, bez znacznika tempa.
    Tekst { tekst: String },
    /// Zwykła odpowiedź z polem `wolno` i opcjonalnym `wolno_s`.
    TekstWolno {
        tekst: String,
        wolno: bool,
        wolno_s: Option<f64>,
    },
}

impl Plan {
    /// Czy to celowy błąd dostawcy (`[blad]`).
    pub(crate) fn blad(&self) -> bool {
        matches!(self, Plan::Blad)
    }

    /// Tekst odpowiedzi, jeśli plan go ma.
    pub(crate) fn tekst(&self) -> Option<&str> {
        match self {
            Plan::Tekst { tekst } | Plan::TekstWolno { tekst, .. } => Some(tekst),
            Plan::Blad | Plan::Narzedzie { .. } => None,
        }
    }
}

/// Funkcja odpowiedzi serwera: wiadomości i model na plan.
pub type Odpowiadacz = dyn Fn(&[Value], &str) -> Result<Plan, Blad> + Send + Sync;

fn pole<'a>(wiadomosc: &'a Value, klucz: &str) -> Option<&'a Value> {
    wiadomosc.as_object().and_then(|m| m.get(klucz))
}

fn tekst_tresci(tresc: &Value) -> String {
    match tresc {
        Value::String(s) => s.clone(),
        Value::Array(lista) => {
            let mut czesci = Vec::new();
            for c in lista {
                if let Value::Object(m) = c
                    && matches!(m.get("type").and_then(Value::as_str), Some("text" | "input_text"))
                {
                    let tekst = m.get("text").map(tekst_pythona).unwrap_or_default();
                    czesci.push(tekst);
                }
            }
            czesci.join(" ")
        }
        _ => String::new(),
    }
}

fn wolno(mut plan: Plan, tekst: &str) -> Plan {
    if let Some(w) = RE_WOLNO.captures(tekst)
        && let Plan::TekstWolno { wolno, wolno_s, .. } = &mut plan
    {
        *wolno = true;
        if let Some(wartosc) = w.get(1) {
            let liczba = wartosc.as_str().replace(',', ".");
            *wolno_s = Some(parsuj::<f64>(&liczba).unwrap_or(WOLNO_MAKS).min(WOLNO_MAKS));
        }
    }
    plan
}

/// Model, który w zadaniu z listy najpierw woła `browser_exec`.
const MODEL_PRZEGLADARKI: &str = "atrapa-przegl";
static RE_ZADANIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bwork kanban task ([A-Za-z0-9_-]+)").expect("wzór zadania z listy"));

/// Pracownik zadania z listy („work kanban task <id>”) kończy je przez `kanban_complete` jak prawdziwy specjalista.
fn pracownik_zadania(wiadomosci: &[Value], prosba: &str, model: &str) -> Option<Plan> {
    let zadanie = RE_ZADANIE.captures(prosba)?.get(1)?.as_str();
    let zakoncz = |podsumowanie: String| Plan::Narzedzie {
        nazwa: "kanban_complete".to_owned(),
        argumenty: json!({"summary": podsumowanie}),
    };
    let ostatnia = wiadomosci.last()?;
    if pole(ostatnia, "role").and_then(Value::as_str) != Some("tool") {
        return Some(if model == MODEL_PRZEGLADARKI {
            Plan::Narzedzie {
                nazwa: "browser_exec".to_owned(),
                argumenty: json!({"code": "print(6 * 7)", "session": "e2e-karta"}),
            }
        } else {
            zakoncz(format!("Test e2e: karta {zadanie} wykonana przez atrapę modelu."))
        });
    }
    let narzedzie = wiadomosci.iter().rev().find_map(|w| w["tool_calls"].as_array()?.last());
    if narzedzie?["function"]["name"] != "browser_exec" {
        return None;
    }
    let wynik = pole(ostatnia, "content").map(tekst_tresci).unwrap_or_default();
    let od = wynik.chars().count().saturating_sub(600);
    Some(zakoncz(format!(
        "browser_exec: {}",
        wynik.chars().skip(od).collect::<String>()
    )))
}

/// Co atrapa „powie” dla wiadomości: tekst, narzędzie, błąd albo tempo z `[wolno:<s>]`.
pub fn odpowiedz(wiadomosci: &[Value], model: &str, gotowe: &[(String, String)]) -> Plan {
    let ostatnia = wiadomosci.last();
    let tekst = wiadomosci
        .iter()
        .rev()
        .find(|w| pole(w, "role").and_then(Value::as_str) == Some("user"))
        .and_then(|w| pole(w, "content"))
        .map(tekst_tresci)
        .unwrap_or_default();
    if let Some(plan) = pracownik_zadania(wiadomosci, &tekst, model) {
        return plan;
    }
    if ostatnia.and_then(|w| pole(w, "role")).and_then(Value::as_str) == Some("tool") {
        let wynik: String = ostatnia
            .and_then(|w| pole(w, "content"))
            .map(tekst_tresci)
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        return wolno(
            Plan::TekstWolno {
                tekst: format!("Narzędzie zwróciło: {wynik}"),
                wolno: false,
                wolno_s: None,
            },
            &tekst,
        );
    }
    if tekst.contains("[blad]") {
        return Plan::Blad;
    }
    if let Some(m) = RE_NARZEDZIE.captures(&tekst) {
        let nazwa = m.get(1).map(|g| g.as_str().to_owned()).unwrap_or_default();
        let argumenty_tekst = m.get(2).map(|g| g.as_str()).filter(|s| !s.is_empty()).unwrap_or("{}");
        let argumenty = jarvo_fundament::json::loads(argumenty_tekst).unwrap_or_else(|_| Value::Object(Map::new()));
        return Plan::Narzedzie { nazwa, argumenty };
    }
    if tekst.contains("[dlugo]") {
        return Plan::Tekst {
            tekst: DLUGI_TEKST.to_owned(),
        };
    }
    if let Some((_, gotowa)) = gotowe
        .iter()
        .find(|(fragment, _)| !fragment.is_empty() && tekst.contains(fragment))
    {
        return wolno(
            Plan::TekstWolno {
                tekst: gotowa.clone(),
                wolno: false,
                wolno_s: None,
            },
            &tekst,
        );
    }
    let bez_polecen = RE_POLECENIE.replace_all(&tekst, "");
    let czysty = system::py_strip(&bez_polecen).to_owned();
    let kawalek: String = czysty.chars().take(400).collect();
    let mut odp = format!(
        "Atrapa ({model}): {}",
        if kawalek.is_empty() { "gotowe." } else { &kawalek }
    );
    for caps in RE_PLIK.captures_iter(&tekst) {
        if let Some(sciezka) = caps.get(1) {
            odp.push_str(&format!("\nPlik: {}", system::py_strip(sciezka.as_str())));
        }
    }
    wolno(
        Plan::TekstWolno {
            tekst: odp,
            wolno: false,
            wolno_s: None,
        },
        &tekst,
    )
}

fn podziel_slowa(tekst: &str) -> Vec<String> {
    RE_SLOWA.find_iter(tekst).map(|m| m.as_str().to_owned()).collect()
}

fn podziel_znaki(tekst: &str) -> Vec<String> {
    RE_ZNAKI.find_iter(tekst).map(|m| m.as_str().to_owned()).collect()
}

fn kawalki_tekstu(tekst: &str, wolno_s: Option<f64>, wolno: bool) -> Result<(Vec<String>, f64), Blad> {
    if let Some(s) = wolno_s.filter(|s| *s != 0.0) {
        let slowa = podziel_slowa(tekst);
        let czesci = if slowa.len() as f64 >= s * 2.0 {
            slowa
        } else {
            podziel_znaki(tekst)
        };
        let pauza = s / czesci.len().max(1) as f64;
        return Ok((czesci, pauza));
    }
    Ok((podziel_slowa(tekst), if wolno { 0.4 } else { 0.02 }))
}

/// Kawałki strumienia i pauza po każdym; `[wolno:<s>]` rozkłada tekst na s sekund, co najmniej 2 kawałki na sekundę.
pub(crate) fn kawalki(plan: &Value) -> Result<(Vec<String>, f64), Blad> {
    let mapa = plan.as_object();
    let tekst = match mapa.and_then(|m| m.get("tekst")) {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => tekst_pythona(inne),
        },
        _ => String::new(),
    };
    let wolno_s = match mapa.and_then(|m| m.get("wolno_s")) {
        Some(v) if prawdziwa(v) => Some(float_json(v)?),
        _ => None,
    };
    let wolno = mapa.and_then(|m| m.get("wolno")).is_some_and(prawdziwa);
    kawalki_tekstu(&tekst, wolno_s, wolno)
}

fn kawalki_planu(plan: &Plan) -> Result<(Vec<String>, f64), Blad> {
    match plan {
        Plan::Tekst { tekst } => kawalki_tekstu(tekst, None, false),
        Plan::TekstWolno { tekst, wolno, wolno_s } => kawalki_tekstu(tekst, *wolno_s, *wolno),
        Plan::Blad | Plan::Narzedzie { .. } => Ok((Vec::new(), 0.02)),
    }
}

/// Argumenty programu `jarvo skrypt atrapa_modelu`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Argumenty {
    pub host: String,
    pub port: i64,
    pub dziennik: Option<String>,
    pub odpowiedzi: Option<String>,
}

/// Wynik parsowania argumentów: uruchomienie serwera, pomoc albo błąd użycia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WynikArgumentow {
    Uruchom(Argumenty),
    Pomoc(String),
    Blad(String),
}

/// Parsuje argumenty w stylu argparse (`--host`, `--port`, `--dziennik`, `--odpowiedzi`, `-h`).
pub(crate) fn parsuj_argumenty(argv: &[String]) -> WynikArgumentow {
    let prog = argv
        .first()
        .and_then(|a| Path::new(a).file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("jarvo skrypt atrapa_modelu");
    let usage = zawin_uzycie(prog);
    let pomoc = pomoc_argumentow(prog);
    let mut host = "127.0.0.1".to_owned();
    let mut port = 9199i64;
    let mut dziennik = None;
    let mut odpowiedzi = None;
    let mut i = 1;
    while i < argv.len() {
        let arg = argv[i].as_str();
        let (nazwa, wartosc) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg, None),
        };
        match nazwa {
            "-h" | "--help" if wartosc.is_none() => return WynikArgumentow::Pomoc(pomoc),
            "--host" => match wez_wartosc_argumentu(argv, &mut i, nazwa, wartosc, &usage, prog) {
                Ok(w) => host = w,
                Err(e) => return e,
            },
            "--port" => match wez_wartosc_argumentu(argv, &mut i, nazwa, wartosc, &usage, prog) {
                Ok(w) => match parsuj_port(&w) {
                    Some(p) => port = p,
                    None => {
                        return WynikArgumentow::Blad(format!(
                            "{usage}\n{prog}: error: argument --port: invalid int value: '{w}'\n"
                        ));
                    }
                },
                Err(e) => return e,
            },
            "--dziennik" => match wez_wartosc_argumentu(argv, &mut i, nazwa, wartosc, &usage, prog) {
                Ok(w) => dziennik = Some(w),
                Err(e) => return e,
            },
            "--odpowiedzi" => match wez_wartosc_argumentu(argv, &mut i, nazwa, wartosc, &usage, prog) {
                Ok(w) => odpowiedzi = Some(w),
                Err(e) => return e,
            },
            _ => {
                return WynikArgumentow::Blad(format!("{usage}\n{prog}: error: unrecognized arguments: {arg}\n"));
            }
        }
        i += 1;
    }
    WynikArgumentow::Uruchom(Argumenty {
        host,
        port,
        dziennik,
        odpowiedzi,
    })
}

fn zawin_uzycie(prog: &str) -> String {
    let szerokosc = 78usize;
    let wciecie = " ".repeat(7 + prog.chars().count() + 1);
    let mut linie = Vec::new();
    let mut linia = format!("usage: {prog}");
    for token in [
        "[-h]",
        "[--host HOST]",
        "[--port PORT]",
        "[--dziennik PLIK]",
        "[--odpowiedzi PLIK]",
    ] {
        if linia.chars().count() + 1 + token.chars().count() <= szerokosc {
            linia.push(' ');
            linia.push_str(token);
        } else {
            linie.push(linia);
            linia = format!("{wciecie}{token}");
        }
    }
    linie.push(linia);
    linie.join("\n")
}

fn pomoc_argumentow(prog: &str) -> String {
    let mut wynik = zawin_uzycie(prog);
    wynik.push_str("\n\nAtrapa modelu zgodna z OpenAI (tylko testy)\n\noptions:\n");
    let opcje: [(&str, &str); 5] = [
        ("-h, --help", "show this help message and exit"),
        ("--host HOST", ""),
        ("--port PORT", ""),
        ("--dziennik PLIK", "dopisuj każde ciało zapytania jako jedną linię JSON"),
        (
            "--odpowiedzi PLIK",
            "JSON {fragment wiadomości: gotowa odpowiedź} (zrzuty ekranu)",
        ),
    ];
    let szerokosc = 78usize;
    let maks = opcje.iter().map(|(o, _)| o.chars().count()).max().unwrap_or(0);
    let kolumna = 2 + maks + 2;
    for (opcja, opis) in opcje {
        let prefiks = format!("  {opcja}");
        if opis.is_empty() {
            wynik.push_str(&prefiks);
            wynik.push('\n');
            continue;
        }
        let odstep = kolumna - prefiks.chars().count();
        let mut pierwsza = true;
        let mut linia = String::new();
        for slowo in opis.split(' ') {
            let dlugosc = if linia.is_empty() {
                slowo.chars().count()
            } else {
                linia.chars().count() + 1 + slowo.chars().count()
            };
            if linia.is_empty() || kolumna + dlugosc <= szerokosc {
                if !linia.is_empty() {
                    linia.push(' ');
                }
                linia.push_str(slowo);
            } else {
                if pierwsza {
                    wynik.push_str(&prefiks);
                    wynik.extend(std::iter::repeat_n(' ', odstep));
                    pierwsza = false;
                } else {
                    wynik.extend(std::iter::repeat_n(' ', kolumna));
                }
                wynik.push_str(&linia);
                wynik.push('\n');
                linia = slowo.to_owned();
            }
        }
        if !linia.is_empty() {
            if pierwsza {
                wynik.push_str(&prefiks);
                wynik.extend(std::iter::repeat_n(' ', odstep));
            } else {
                wynik.extend(std::iter::repeat_n(' ', kolumna));
            }
            wynik.push_str(&linia);
            wynik.push('\n');
        }
    }
    wynik
}

fn wez_wartosc_argumentu(
    argv: &[String],
    i: &mut usize,
    nazwa: &str,
    wartosc: Option<String>,
    usage: &str,
    prog: &str,
) -> Result<String, WynikArgumentow> {
    if let Some(w) = wartosc {
        return Ok(w);
    }
    *i += 1;
    match argv.get(*i) {
        Some(w) => Ok(w.clone()),
        None => Err(WynikArgumentow::Blad(format!(
            "{usage}\n{prog}: error: argument {nazwa}: expected one argument\n"
        ))),
    }
}

/// Port spoza zakresu jak `socket.bind()` w Pythonie: komunikat `OverflowError`.
pub const BLAD_PORTU: &str = "bind(): port must be 0-65535.";

/// Zamienia port z `--port` (albo `Serwer`) na `u16` z zakresu `0..=65535`.
pub fn sprawdz_port(port: i64) -> Result<u16, &'static str> {
    if (0..=65535).contains(&port) {
        Ok(port as u16)
    } else {
        Err(BLAD_PORTU)
    }
}

/// `int()` Pythona dla argumentu `--port`: znak, cyfry i podkreślenia między cyframi.
fn parsuj_port(tekst: &str) -> Option<i64> {
    let s = tekst.trim();
    if s.is_empty() {
        return None;
    }
    let (znak, cyfry) = match s.as_bytes()[0] {
        b'+' => (1i128, &s[1..]),
        b'-' => (-1i128, &s[1..]),
        _ => (1i128, s),
    };
    if cyfry.is_empty() {
        return None;
    }
    let mut wynik = 0i128;
    let mut poprzednia_cyfra = false;
    let mut jakakolwiek = false;
    for c in cyfry.chars() {
        if c == '_' {
            if !poprzednia_cyfra {
                return None;
            }
            poprzednia_cyfra = false;
            continue;
        }
        let cyfra = c.to_digit(10)? as i128;
        wynik = wynik.saturating_mul(10).saturating_add(cyfra);
        poprzednia_cyfra = true;
        jakakolwiek = true;
    }
    if !jakakolwiek || !poprzednia_cyfra {
        return None;
    }
    let wynik = wynik.saturating_mul(znak);
    Some(wynik.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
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

fn poczatek_niedomknietego_napisu(tekst: &str) -> usize {
    let mut w_napisie = false;
    let mut start = 0;
    let mut ucieczka = false;
    for (i, c) in tekst.chars().enumerate() {
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if c == '\\' {
                ucieczka = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
            start = i;
        }
    }
    if w_napisie {
        start
    } else {
        tekst.chars().count().saturating_sub(1)
    }
}

fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> Blad {
    let pelny = e.to_string();
    let ogon = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&ogon).unwrap_or(&pelny);
    let koniec = tekst.chars().count();
    let pozycja = pozycja_bledu(tekst, e.line(), e.column());
    let ostatni = tekst.trim_end().chars().last();
    let (komunikat, pozycja): (String, usize) = match kod {
        "expected value" | "expected ident" | "invalid number" | "number out of range" => {
            ("Expecting value".to_owned(), pozycja)
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pozycja)
        }
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pozycja),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pozycja),
        "trailing characters" => ("Extra data".to_owned(), pozycja),
        "trailing comma" => {
            let znak = tekst.chars().nth(pozycja);
            let komunikat = match znak {
                Some(']') => "Illegal trailing comma before end of array",
                _ => "Illegal trailing comma before end of object",
            };
            (komunikat.to_owned(), pozycja)
        }
        "invalid escape" => ("Invalid \\escape".to_owned(), pozycja),
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pozycja)
        }
        "EOF while parsing a string" => (
            "Unterminated string starting at".to_owned(),
            poczatek_niedomknietego_napisu(tekst),
        ),
        "EOF while parsing a value" => ("Expecting value".to_owned(), koniec),
        "EOF while parsing a list" => {
            let komunikat = match ostatni {
                Some('[' | ',') => "Expecting value",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        "EOF while parsing an object" => {
            let komunikat = match ostatni {
                Some('{') | Some(',') => "Expecting property name enclosed in double quotes",
                Some(':') => "Expecting value",
                Some('"') => "Expecting ':' delimiter",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        _ => (kod.to_owned(), pozycja),
    };
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

/// Gotowe odpowiedzi z pliku JSON (`--odpowiedzi`): fragment wiadomości → odpowiedź (tylko słownik).
pub fn wczytaj_odpowiedzi(sciezka: &Path) -> Result<Vec<(String, String)>, Blad> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst,
            pozycja: 0,
        });
    }
    let dane: Value = jarvo_fundament::json::loads(&tekst).map_err(|e| blad_json_pythona(e, &tekst))?;
    let mut wynik = Vec::new();
    if let Value::Object(mapa) = dane {
        for (klucz, wartosc) in mapa {
            wynik.push((klucz, tekst_pythona(&wartosc)));
        }
    }
    Ok(wynik)
}

fn tekst(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn liczba(n: i64) -> Value {
    Value::Number(n.into())
}

fn dane_models() -> Value {
    obiekt(vec![
        ("object", tekst("list")),
        (
            "data",
            Value::Array(vec![obiekt(vec![
                ("id", tekst("atrapa")),
                ("object", tekst("model")),
                ("owned_by", tekst("jarvo")),
            ])]),
        ),
    ])
}

fn blad_nie_ma() -> Value {
    obiekt(vec![("error", obiekt(vec![("message", tekst("nie ma"))]))])
}

fn blad_zly_json() -> Value {
    obiekt(vec![("error", obiekt(vec![("message", tekst("zły JSON"))]))])
}

fn blad_celowy() -> Value {
    obiekt(vec![(
        "error",
        obiekt(vec![
            ("message", tekst("atrapa: celowy błąd dostawcy")),
            ("type", tekst("server_error")),
        ]),
    )])
}

fn unix_czas() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn ident_nastepny() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("atrapa-{ns}")
}

fn ostatnie_8(s: &str) -> &str {
    s.char_indices().rev().nth(7).map(|(i, _)| &s[i..]).unwrap_or(s)
}

fn powod(kod: u16) -> &'static str {
    match kod {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "",
    }
}

fn przerwany_klient(blad: &io::Error) -> bool {
    matches!(blad.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset)
}

fn format_daty(sekundy: u64) -> String {
    const DNI: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MIESIACE: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let dni = (sekundy / 86_400) as i64;
    let reszta = sekundy % 86_400;
    let godzina = reszta / 3600;
    let minuta = (reszta % 3600) / 60;
    let sekunda = reszta % 60;
    let weekday = ((dni + 3).rem_euclid(7)) as usize;
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DNI[weekday],
        d,
        MIESIACE[(m - 1) as usize],
        y,
        godzina,
        minuta,
        sekunda
    )
}

fn naglowek_daty() -> String {
    let sekundy = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_daty(sekundy)
}

fn wyslij_json<W: Write>(wyjscie: &mut W, kod: u16, dane: &Value, naglowek_serwera: &str) -> Result<bool, Blad> {
    let cialo = dumps(dane, false, false, None);
    let naglowki = format!(
        "HTTP/1.1 {kod} {}\r\nServer: {naglowek_serwera}\r\nDate: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        powod(kod),
        naglowek_daty(),
        cialo.len()
    );
    let wynik = wyjscie
        .write_all(naglowki.as_bytes())
        .and_then(|_| wyjscie.write_all(cialo.as_bytes()))
        .and_then(|_| wyjscie.flush());
    match wynik {
        Ok(()) => Ok(true),
        Err(e) if przerwany_klient(&e) => Ok(false),
        Err(e) => Err(Blad::bez_sciezki(e)),
    }
}

fn cala(ident: &str, model: &str, plan: &Plan) -> Value {
    let wiadomosc = match plan {
        Plan::Narzedzie { nazwa, argumenty } => obiekt(vec![
            ("role", tekst("assistant")),
            ("content", Value::Null),
            (
                "tool_calls",
                Value::Array(vec![obiekt(vec![
                    ("id", tekst(&format!("call_{}", ostatnie_8(ident)))),
                    ("type", tekst("function")),
                    (
                        "function",
                        obiekt(vec![
                            ("name", tekst(nazwa)),
                            ("arguments", tekst(&dumps(argumenty, false, false, None))),
                        ]),
                    ),
                ])]),
            ),
        ]),
        _ => obiekt(vec![
            ("role", tekst("assistant")),
            ("content", plan.tekst().map(tekst).unwrap_or(Value::Null)),
        ]),
    };
    let koniec = if matches!(plan, Plan::Narzedzie { .. }) {
        "tool_calls"
    } else {
        "stop"
    };
    obiekt(vec![
        ("id", tekst(ident)),
        ("object", tekst("chat.completion")),
        ("created", liczba(unix_czas() as i64)),
        ("model", tekst(model)),
        (
            "choices",
            Value::Array(vec![obiekt(vec![
                ("index", liczba(0)),
                ("message", wiadomosc),
                ("finish_reason", tekst(koniec)),
            ])]),
        ),
        (
            "usage",
            obiekt(vec![
                ("prompt_tokens", liczba(10)),
                ("completion_tokens", liczba(10)),
                ("total_tokens", liczba(20)),
            ]),
        ),
    ])
}

fn delta_puste() -> Value {
    Value::Object(Map::new())
}

fn delta_rola() -> Value {
    obiekt(vec![("role", tekst("assistant"))])
}

fn delta_content(czesc: &str) -> Value {
    obiekt(vec![("content", tekst(czesc))])
}

fn delta_tool_calls(ident: &str, nazwa: &str, argumenty: &Value) -> Value {
    obiekt(vec![(
        "tool_calls",
        Value::Array(vec![obiekt(vec![
            ("index", liczba(0)),
            ("id", tekst(&format!("call_{}", ostatnie_8(ident)))),
            ("type", tekst("function")),
            (
                "function",
                obiekt(vec![
                    ("name", tekst(nazwa)),
                    ("arguments", tekst(&dumps(argumenty, false, false, None))),
                ]),
            ),
        ])]),
    )])
}

fn wyslij_chunk<W: Write>(
    wyjscie: &mut W,
    ident: &str,
    model: &str,
    delta: Value,
    koniec: Option<&str>,
) -> io::Result<()> {
    let kawalek = obiekt(vec![
        ("id", tekst(ident)),
        ("object", tekst("chat.completion.chunk")),
        ("created", liczba(unix_czas() as i64)),
        ("model", tekst(model)),
        (
            "choices",
            Value::Array(vec![obiekt(vec![
                ("index", liczba(0)),
                ("delta", delta),
                ("finish_reason", koniec.map(tekst).unwrap_or(Value::Null)),
            ])]),
        ),
    ]);
    let linia = format!("data: {}\n\n", dumps(&kawalek, false, false, None));
    wyjscie.write_all(linia.as_bytes())?;
    wyjscie.flush()
}

fn wyslij_strumien<W: Write>(
    wyjscie: &mut W,
    ident: &str,
    model: &str,
    plan: &Plan,
    naglowek_serwera: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let naglowki = format!(
        "HTTP/1.1 200 OK\r\nServer: {naglowek_serwera}\r\nDate: {}\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        naglowek_daty()
    );
    let wynik = wyjscie.write_all(naglowki.as_bytes()).and_then(|_| wyjscie.flush());
    match wynik {
        Ok(()) => {}
        Err(e) if przerwany_klient(&e) => return Ok(()),
        Err(e) => return Err(Blad::bez_sciezki(e)),
    }
    let wyslij = |wyjscie: &mut W, delta: Value, koniec: Option<&str>| -> Result<bool, Blad> {
        match wyslij_chunk(wyjscie, ident, model, delta, koniec) {
            Ok(()) => Ok(true),
            Err(e) if przerwany_klient(&e) => Ok(false),
            Err(e) => Err(Blad::bez_sciezki(e)),
        }
    };
    if !wyslij(wyjscie, delta_rola(), None)? {
        return Ok(());
    }
    match plan {
        Plan::Narzedzie { nazwa, argumenty } => {
            if !wyslij(wyjscie, delta_tool_calls(ident, nazwa, argumenty), None)? {
                return Ok(());
            }
            if !wyslij(wyjscie, delta_puste(), Some("tool_calls"))? {
                return Ok(());
            }
        }
        _ => {
            let (czesci, pauza) = kawalki_planu(plan)?;
            for czesc in czesci {
                if !wyslij(wyjscie, delta_content(&czesc), None)? {
                    return Ok(());
                }
                sen_z_przerwaniem(pauza, przerwanie)?;
            }
            if !wyslij(wyjscie, delta_puste(), Some("stop"))? {
                return Ok(());
            }
        }
    }
    match wyjscie.write_all(b"data: [DONE]\n\n").and_then(|_| wyjscie.flush()) {
        Ok(()) => Ok(()),
        Err(e) if przerwany_klient(&e) => Ok(()),
        Err(e) => Err(Blad::bez_sciezki(e)),
    }
}

fn parsuj_cialo(cialo: &[u8]) -> Option<Value> {
    if cialo.is_empty() {
        return Some(Value::Object(Map::new()));
    }
    let tekst = std::str::from_utf8(cialo).ok()?;
    jarvo_fundament::json::loads(tekst).ok()
}

fn zajmij_zamek(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<std::sync::MutexGuard<'static, ()>, Blad> {
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match ZAMEK_DZIENNIKA.try_lock() {
            Ok(blokada) => return Ok(blokada),
            Err(TryLockError::Poisoned(b)) => return Ok(b.into_inner()),
            Err(TryLockError::WouldBlock) => sen_z_przerwaniem(0.01, przerwanie)?,
        }
    }
}

fn zapisz(
    dziennik: Option<&Path>,
    zapytanie: &Value,
    sciezka: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let Some(sciezka_pliku) = dziennik.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    let wpis = match zapytanie {
        Value::Object(mapa) => {
            let mut nowa = mapa.clone();
            nowa.insert("_sciezka".to_owned(), Value::String(sciezka.to_owned()));
            Value::Object(nowa)
        }
        inne => inne.clone(),
    };
    let linia = format!("{}\n", dumps(&wpis, false, false, None));
    let _blokada = zajmij_zamek(przerwanie)?;
    let mut opcje = OpenOptions::new();
    opcje.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o600);
    }
    let mut plik = opcje.open(sciezka_pliku).map_err(|e| Blad::systemu(e, sciezka_pliku))?;
    let dane = if cfg!(windows) {
        linia.replace('\n', "\r\n")
    } else {
        linia
    };
    plik.write_all(dane.as_bytes()).map_err(Blad::bez_sciezki)
}

fn czytaj_linie(czytnik: &mut BufReader<TcpStream>) -> Result<Option<String>, Blad> {
    let mut bufor = Vec::new();
    let n = czytnik.read_until(b'\n', &mut bufor).map_err(Blad::bez_sciezki)?;
    if n == 0 {
        return Ok(None);
    }
    while matches!(bufor.last(), Some(b'\n' | b'\r')) {
        bufor.pop();
    }
    let tekst = String::from_utf8(bufor).map_err(|e| Blad::utf8(e.as_bytes(), e.utf8_error()))?;
    Ok(Some(tekst))
}

fn obsluz_polaczenie(
    strumien: TcpStream,
    dziennik: Option<&Path>,
    odpowiedz: &Odpowiadacz,
    naglowek_serwera: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let czytnik = strumien.try_clone().map_err(Blad::bez_sciezki)?;
    let mut czytnik = BufReader::new(czytnik);
    let mut wyjscie = strumien;
    loop {
        sprawdz_przerwanie(przerwanie)?;
        let Some(linia) = czytaj_linie(&mut czytnik)? else {
            break;
        };
        if linia.is_empty() {
            continue;
        }
        let czesci: Vec<&str> = linia.split_whitespace().collect();
        if czesci.len() < 3 {
            break;
        }
        let metoda = czesci[0];
        let sciezka = czesci[1].to_owned();
        let wersja = czesci[2];
        let mut dlugosc = 0usize;
        let mut zamknij = wersja == "HTTP/1.0";
        loop {
            let Some(naglowek) = czytaj_linie(&mut czytnik)? else {
                return Ok(());
            };
            if naglowek.is_empty() {
                break;
            }
            if let Some((nazwa, wartosc)) = naglowek.split_once(':') {
                let nazwa = nazwa.trim().to_ascii_lowercase();
                let wartosc = wartosc.trim();
                if nazwa == "content-length" {
                    dlugosc = wartosc
                        .parse::<usize>()
                        .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły Content-Length: {wartosc}")))?;
                } else if nazwa == "connection" {
                    let wartosc = wartosc.to_ascii_lowercase();
                    if wersja == "HTTP/1.0" {
                        zamknij = !wartosc.contains("keep-alive");
                    } else {
                        zamknij = wartosc.contains("close");
                    }
                }
            }
        }
        let mut cialo = vec![0u8; dlugosc];
        if dlugosc > 0 {
            czytnik.read_exact(&mut cialo).map_err(Blad::bez_sciezki)?;
        }
        let czysta = sciezka.trim_end_matches('/');
        if metoda == "GET" {
            let (dane, kod) = if czysta.ends_with("/models") {
                (dane_models(), 200)
            } else {
                (blad_nie_ma(), 404)
            };
            if !wyslij_json(&mut wyjscie, kod, &dane, naglowek_serwera)? {
                return Ok(());
            }
        } else if metoda == "POST" {
            if czysta.ends_with("/chat/completions") {
                let zapytanie = match parsuj_cialo(&cialo) {
                    Some(z) => z,
                    None => {
                        if !wyslij_json(&mut wyjscie, 400, &blad_zly_json(), naglowek_serwera)? {
                            return Ok(());
                        }
                        if zamknij {
                            break;
                        }
                        continue;
                    }
                };
                zapisz(dziennik, &zapytanie, &sciezka, przerwanie)?;
                let model = zapytanie
                    .as_object()
                    .and_then(|m| m.get("model"))
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "atrapa".to_owned());
                let wiadomosci = zapytanie
                    .as_object()
                    .and_then(|m| m.get("messages"))
                    .filter(|v| prawdziwa(v))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let plan = odpowiedz(&wiadomosci, &model)?;
                if plan.blad() {
                    if !wyslij_json(&mut wyjscie, 500, &blad_celowy(), naglowek_serwera)? {
                        return Ok(());
                    }
                    if zamknij {
                        break;
                    }
                    continue;
                }
                let ident = ident_nastepny();
                let strumien = zapytanie
                    .as_object()
                    .and_then(|m| m.get("stream"))
                    .is_some_and(prawdziwa);
                if strumien {
                    wyslij_strumien(&mut wyjscie, &ident, &model, &plan, naglowek_serwera, przerwanie)?;
                    break;
                }
                let dane = cala(&ident, &model, &plan);
                if !wyslij_json(&mut wyjscie, 200, &dane, naglowek_serwera)? {
                    return Ok(());
                }
            } else if !wyslij_json(&mut wyjscie, 404, &blad_nie_ma(), naglowek_serwera)? {
                return Ok(());
            }
        } else if !wyslij_json(&mut wyjscie, 404, &blad_nie_ma(), naglowek_serwera)? {
            return Ok(());
        }
        if zamknij {
            break;
        }
    }
    Ok(())
}

/// Serwer HTTP/1.1 z wątkiem na połączenie, bez odwrotnego DNS przy starcie.
pub struct Serwer {
    gniazdo: Mutex<Option<TcpListener>>,
    adres: (String, u16),
    dziennik: Option<PathBuf>,
    odpowiedz: Arc<Odpowiadacz>,
    naglowek_serwera: String,
    stop: Arc<AtomicBool>,
    pracuje: Mutex<bool>,
    koniec: Condvar,
}

impl std::fmt::Debug for Serwer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Serwer")
            .field("adres", &self.adres)
            .field("dziennik", &self.dziennik)
            .finish_non_exhaustive()
    }
}

impl Serwer {
    /// Otwiera gniazdo na `host:port` (port 0 = wolny port systemu) i przygotowuje serwer.
    pub fn nowy(host: &str, port: u16, dziennik: Option<PathBuf>, odpowiedz: Arc<Odpowiadacz>) -> Result<Self, Blad> {
        Self::nowy_z_serwerem(host, port, dziennik, odpowiedz, "BaseHTTP/0.6")
    }

    /// Jak `nowy`, z jawnym nagłówkiem `Server` (jak `BaseHTTPRequestHandler.version_string()`).
    pub(crate) fn nowy_z_serwerem(
        host: &str,
        port: u16,
        dziennik: Option<PathBuf>,
        odpowiedz: Arc<Odpowiadacz>,
        naglowek_serwera: &str,
    ) -> Result<Self, Blad> {
        let host_bind = if host.is_empty() { "0.0.0.0" } else { host };
        let gniazdo = TcpListener::bind((host_bind, port)).map_err(Blad::bez_sciezki)?;
        gniazdo.set_nonblocking(true).map_err(Blad::bez_sciezki)?;
        let lokalny = gniazdo.local_addr().map_err(Blad::bez_sciezki)?;
        Ok(Serwer {
            gniazdo: Mutex::new(Some(gniazdo)),
            adres: (lokalny.ip().to_string(), lokalny.port()),
            dziennik,
            odpowiedz,
            naglowek_serwera: naglowek_serwera.to_owned(),
            stop: Arc::new(AtomicBool::new(false)),
            pracuje: Mutex::new(false),
            koniec: Condvar::new(),
        })
    }

    /// Adres nasłuchu `(host, port)` po związaniu (jak `server_address`).
    pub(crate) fn adres(&self) -> (String, u16) {
        self.adres.clone()
    }

    /// Obsługuje połączenia do `shutdown` albo `server_close`; `przerwanie` sprawdzane w każdym obiegu.
    pub fn serve_forever(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        {
            let mut pracuje = self.pracuje.lock().unwrap_or_else(|e| e.into_inner());
            *pracuje = true;
        }
        let wynik = self.petla(przerwanie);
        {
            let mut pracuje = self.pracuje.lock().unwrap_or_else(|e| e.into_inner());
            *pracuje = false;
            self.koniec.notify_all();
        }
        wynik
    }

    fn petla(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        loop {
            sprawdz_przerwanie(przerwanie)?;
            if self.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let przyjete = {
                let gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
                gniazdo.as_ref().map(|g| g.accept())
            };
            match przyjete {
                Some(Ok((strumien, _))) => {
                    let _ = strumien.set_nonblocking(false);
                    let dziennik = self.dziennik.clone();
                    let odpowiedz = Arc::clone(&self.odpowiedz);
                    let naglowek_serwera = self.naglowek_serwera.clone();
                    let stop = Arc::clone(&self.stop);
                    thread::spawn(move || {
                        let mut przerwanie_watku = || {
                            if stop.load(Ordering::Relaxed) {
                                Err(io::Error::new(io::ErrorKind::Interrupted, "zatrzymano"))
                            } else {
                                Ok(())
                            }
                        };
                        let _ = obsluz_polaczenie(
                            strumien,
                            dziennik.as_deref(),
                            &*odpowiedz,
                            &naglowek_serwera,
                            &mut przerwanie_watku,
                        );
                    });
                }
                Some(Err(e)) if e.kind() == io::ErrorKind::WouldBlock => {
                    sen_z_przerwaniem(0.05, przerwanie)?;
                }
                Some(Err(e)) if e.kind() == io::ErrorKind::Interrupted => {
                    sprawdz_przerwanie(przerwanie)?;
                }
                Some(Err(e)) => return Err(Blad::bez_sciezki(e)),
                None => return Ok(()),
            }
        }
    }

    /// Zatrzymuje pętlę `serve_forever` i czeka na jej koniec.
    pub(crate) fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut pracuje = self.pracuje.lock().unwrap_or_else(|e| e.into_inner());
        while *pracuje {
            pracuje = self.koniec.wait(pracuje).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Zamyka gniazdo nasłuchu (jak `server_close`).
    pub(crate) fn server_close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner());
        *gniazdo = None;
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::time::{Duration, Instant};

    use jarvo_fundament::testowe::Katalog;

    fn wiadomosc(role: &str, content: Value) -> Value {
        obiekt(vec![("role", tekst(role)), ("content", content)])
    }

    fn tekst_planu(plan: &Plan) -> String {
        match plan {
            Plan::TekstWolno { tekst, .. } | Plan::Tekst { tekst } => tekst.clone(),
            _ => String::new(),
        }
    }

    fn czytaj_http(polaczenie: &mut TcpStream) -> String {
        let mut dane = Vec::new();
        let mut bufor = [0u8; 4096];
        loop {
            if let Some(pozycja) = dane.windows(4).position(|w| w == b"\r\n\r\n") {
                let naglowki = String::from_utf8_lossy(&dane[..pozycja]);
                let dlugosc = naglowki
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if dane.len() >= pozycja + 4 + dlugosc {
                    return String::from_utf8_lossy(&dane[..pozycja + 4 + dlugosc]).into_owned();
                }
            }
            let n = polaczenie.read(&mut bufor).unwrap();
            assert!(n > 0, "połączenie zamknięte przed odpowiedzią");
            dane.extend_from_slice(&bufor[..n]);
        }
    }

    #[test]
    fn pracownik_zadania_konczy_je_narzedziem() {
        let prosba = json!({"role": "user", "content": [{"type": "text", "text": "[12:00] work kanban task t_ab12."}]});
        let nazwa = |rozmowa: &[Value], model: &str| match odpowiedz(rozmowa, model, &[]) {
            Plan::Narzedzie { nazwa, argumenty } => (nazwa, argumenty["summary"].as_str().unwrap_or("").to_owned()),
            _ => (String::new(), String::new()),
        };
        let (narzedzie, opis) = nazwa(std::slice::from_ref(&prosba), "atrapa");
        assert!(narzedzie == "kanban_complete" && opis.contains("t_ab12 "));
        assert_eq!(
            nazwa(std::slice::from_ref(&prosba), MODEL_PRZEGLADARKI).0,
            "browser_exec"
        );
        let rozmowa = [
            prosba.clone(),
            json!({"role": "assistant", "tool_calls": [{"function": {"name": "browser_exec"}}]}),
            json!({"role": "tool", "content": "42"}),
        ];
        assert_eq!(nazwa(&rozmowa, MODEL_PRZEGLADARKI).1, "browser_exec: 42");
        assert!(
            nazwa(&[prosba, json!({"role": "tool", "content": "{}"})], "atrapa")
                .0
                .is_empty()
        );
    }

    #[test]
    fn odpowiedz_granice_tekstu_i_zlego_json_narzedzia() {
        let dlugi = "ż".repeat(405);
        let plan = odpowiedz(&[wiadomosc("user", tekst(&dlugi))], "m", &[]);
        let odp = tekst_planu(&plan);
        assert!(odp.starts_with("Atrapa (m): "));
        assert_eq!(odp.chars().count(), "Atrapa (m): ".chars().count() + 400);
        let plan = odpowiedz(
            &[
                wiadomosc("user", tekst("x")),
                wiadomosc("tool", tekst(&"x".repeat(305))),
            ],
            "m",
            &[],
        );
        assert!(matches!(&plan, Plan::TekstWolno { .. }));
        assert_eq!(
            tekst_planu(&plan).chars().count(),
            "Narzędzie zwróciło: ".chars().count() + 300
        );
        let plan = odpowiedz(&[wiadomosc("user", tekst("[narzedzie:todo\n{\"a\": 1}]"))], "m", &[]);
        match plan {
            Plan::Narzedzie { nazwa, argumenty } => {
                assert_eq!(nazwa, "todo");
                assert_eq!(argumenty, serde_json::json!({"a": 1}));
            }
            inne => panic!("oczekiwano narzędzia, jest {inne:?}"),
        }
        let plan = odpowiedz(&[wiadomosc("user", tekst("[narzedzie:todo {zly}]"))], "m", &[]);
        match plan {
            Plan::Narzedzie { argumenty, .. } => assert_eq!(argumenty, Value::Object(Map::new())),
            inne => panic!("oczekiwano narzędzia, jest {inne:?}"),
        }
    }

    #[test]
    fn odpowiedz_tresci_wieloczesciowej_i_wolno_zero() {
        let tresc = Value::Array(vec![
            obiekt(vec![("type", tekst("text")), ("text", tekst("pierwszy"))]),
            obiekt(vec![("type", tekst("image_url"))]),
            obiekt(vec![("type", tekst("input_text")), ("text", tekst("drugi"))]),
            Value::Number(7.into()),
        ]);
        let plan = odpowiedz(&[wiadomosc("user", tresc)], "m", &[]);
        assert!(tekst_planu(&plan).ends_with("pierwszy drugi"));
        let plan = odpowiedz(&[wiadomosc("user", tekst("x [wolno:0]"))], "m", &[]);
        match &plan {
            Plan::TekstWolno { wolno, wolno_s, .. } => {
                assert!(*wolno);
                assert_eq!(*wolno_s, Some(0.0));
            }
            inne => panic!("oczekiwano tekstu, jest {inne:?}"),
        }
        let (czesci, pauza) = kawalki_planu(&plan).unwrap();
        assert_eq!(czesci, vec!["Atrapa ", "(m): ", "x"]);
        assert_eq!(pauza, 0.4);
        let (puste, pauza) = kawalki(&Value::Object(Map::new())).unwrap();
        assert!(puste.is_empty());
        assert_eq!(pauza, 0.02);
    }

    #[test]
    fn strumien_przerywany_w_czekaniu() {
        let plan = Plan::TekstWolno {
            tekst: "jeden dwa trzy".to_owned(),
            wolno: false,
            wolno_s: Some(30.0),
        };
        let mut wyjscie = Vec::new();
        let start = Instant::now();
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let wynik = wyslij_strumien(
            &mut wyjscie,
            "atrapa-12345678",
            "m",
            &plan,
            "BaseHTTP/0.6",
            &mut przerwanie,
        );
        let blad = wynik.unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(start.elapsed() < Duration::from_secs(4));
        let tekst = String::from_utf8(wyjscie).unwrap();
        assert!(tekst.contains("data: {\"id\": \"atrapa-12345678\""));
        assert!(!tekst.contains("data: [DONE]"));
    }

    #[test]
    fn serwer_blad_json_dziennik_i_zamkniecie() {
        let katalog = Katalog::nowy();
        let dziennik = katalog.sciezka().join("atrapa.jsonl");
        let odpowiedz = Arc::new(|_: &[Value], _: &str| {
            Ok(Plan::TekstWolno {
                tekst: "ok".to_owned(),
                wolno: false,
                wolno_s: None,
            })
        });
        let serwer = Arc::new(Serwer::nowy("127.0.0.1", 0, Some(dziennik.clone()), odpowiedz).unwrap());
        let port = serwer.adres().1;
        let serwer_watku = Arc::clone(&serwer);
        let watek = thread::spawn(move || serwer_watku.serve_forever(&mut || Ok(())));
        let mut polaczenie = TcpStream::connect(("127.0.0.1", port)).unwrap();
        polaczenie.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let zapytanie = b"POST /chat/completions HTTP/1.1\r\nHost: x\r\nContent-Length: 8\r\n\r\nnie json";
        polaczenie.write_all(zapytanie).unwrap();
        let odpowiedz_tekst = czytaj_http(&mut polaczenie);
        assert!(odpowiedz_tekst.starts_with("HTTP/1.1 400 Bad Request"));
        assert!(odpowiedz_tekst.contains("Server: BaseHTTP/0.6"));
        assert!(odpowiedz_tekst.contains("Date: "));
        assert!(odpowiedz_tekst.contains("zły JSON"));
        assert!(!dziennik.exists());
        let cialo = r#"{"model":"m","_sciezka":"stara","messages":[]}"#;
        let zapytanie = format!(
            "POST /p/test/v1/chat/completions HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{}",
            cialo.len(),
            cialo
        );
        polaczenie.write_all(zapytanie.as_bytes()).unwrap();
        let odpowiedz_tekst = czytaj_http(&mut polaczenie);
        assert!(odpowiedz_tekst.starts_with("HTTP/1.1 200 OK"));
        assert!(odpowiedz_tekst.contains("\"content\": \"ok\""));
        serwer.shutdown();
        watek.join().unwrap().unwrap();
        let linia = std::fs::read_to_string(&dziennik).unwrap();
        assert!(
            linia.starts_with("{\"model\": \"m\", \"_sciezka\": \"/p/test/v1/chat/completions\", \"messages\": []}")
        );
    }

    #[test]
    fn argumenty_i_odpowiedzi_z_pliku() {
        let domyslne = parsuj_argumenty(&["jarvo skrypt atrapa_modelu".to_owned()]);
        assert_eq!(
            domyslne,
            WynikArgumentow::Uruchom(Argumenty {
                host: "127.0.0.1".to_owned(),
                port: 9199,
                dziennik: None,
                odpowiedzi: None,
            })
        );
        let ustawione = parsuj_argumenty(&[
            "jarvo skrypt atrapa_modelu".to_owned(),
            "--host=0.0.0.0".to_owned(),
            "--port".to_owned(),
            "1234".to_owned(),
            "--dziennik".to_owned(),
            "/tmp/d.jsonl".to_owned(),
            "--odpowiedzi=/tmp/o.json".to_owned(),
        ]);
        assert_eq!(
            ustawione,
            WynikArgumentow::Uruchom(Argumenty {
                host: "0.0.0.0".to_owned(),
                port: 1234,
                dziennik: Some("/tmp/d.jsonl".to_owned()),
                odpowiedzi: Some("/tmp/o.json".to_owned()),
            })
        );
        match parsuj_argumenty(&["jarvo skrypt atrapa_modelu".to_owned(), "--help".to_owned()]) {
            WynikArgumentow::Pomoc(tekst) => {
                assert!(tekst.contains("usage: jarvo skrypt atrapa_modelu"));
                assert!(tekst.contains("Atrapa modelu zgodna z OpenAI"));
            }
            inne => panic!("oczekiwano pomocy, jest {inne:?}"),
        }
        match parsuj_argumenty(&[
            "jarvo skrypt atrapa_modelu".to_owned(),
            "--port".to_owned(),
            "zle".to_owned(),
        ]) {
            WynikArgumentow::Blad(tekst) => assert!(tekst.contains("invalid int value")),
            inne => panic!("oczekiwano błędu, jest {inne:?}"),
        }
        match parsuj_argumenty(&["jarvo skrypt atrapa_modelu".to_owned(), "--host".to_owned()]) {
            WynikArgumentow::Blad(tekst) => assert!(tekst.contains("expected one argument")),
            inne => panic!("oczekiwano błędu, jest {inne:?}"),
        }
        match parsuj_argumenty(&[
            "jarvo skrypt atrapa_modelu".to_owned(),
            "--port".to_owned(),
            "70000".to_owned(),
        ]) {
            WynikArgumentow::Uruchom(a) => assert_eq!(a.port, 70000),
            inne => panic!("oczekiwano uruchomienia, jest {inne:?}"),
        }
        assert_eq!(sprawdz_port(-1), Err(BLAD_PORTU));
        assert_eq!(sprawdz_port(70000), Err(BLAD_PORTU));
        assert_eq!(sprawdz_port(0), Ok(0));
        assert_eq!(format_daty(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        let katalog = Katalog::nowy();
        let plik = katalog.sciezka().join("o.json");
        assert!(wczytaj_odpowiedzi(&katalog.sciezka().join("brak.json")).is_err());
        std::fs::write(&plik, "{\"a\": \"b\", \"c\": 2}").unwrap();
        assert_eq!(
            wczytaj_odpowiedzi(&plik).unwrap(),
            vec![("a".to_owned(), "b".to_owned()), ("c".to_owned(), "2".to_owned())]
        );
        std::fs::write(&plik, "[1, 2]").unwrap();
        assert!(wczytaj_odpowiedzi(&plik).unwrap().is_empty());
        std::fs::write(&plik, "{zle").unwrap();
        match wczytaj_odpowiedzi(&plik) {
            Err(Blad::Json { komunikat, pozycja, .. }) => {
                assert_eq!(komunikat, "Expecting property name enclosed in double quotes");
                assert_eq!(pozycja, 1);
            }
            inne => panic!("oczekiwano błędu JSON, jest {inne:?}"),
        }
    }
}
