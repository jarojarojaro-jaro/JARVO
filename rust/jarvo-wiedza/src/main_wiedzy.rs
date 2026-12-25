//! CLI skarbca wiedzy (`wiedza/wiedza.py` od linii 4303 do końca) natywnie.
//!
//! Polecenia porządkowe (`archiwizuj`, `przenies`, `streszczenie`, `napraw-huby`) korzystają z
//! `crate::porzadki`, zasiew z `crate::zasiew::zasiej`, wyszukiwanie z `crate::szukanie`,
//! szkice i orzeczenia z `crate::zapisy`, a indeks, lint, status, graf i pamięć ze wspólnej
//! skrzyni `jarvo_skarbiec` (graf przez `crate::panel`). Model jest wołany wyłącznie przez
//! przekazany styk `hermes("model", [system, user, max_tokens])` na wątku wołającego.

pub(crate) use jarvo_fundament::wspolne::{poczatek_niedomknietego_napisu, str_or_empty};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc;

use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki};
use jarvo_fundament::system::{self, py_split, py_strip};

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::skarbiec::{Blokada, PROFIL_TOZSAMOSCI, Skarbiec, WEKTORY_CZAS_ZAPISU_S};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::narzedzia::WEKTORY_CZAS_NARZEDZIA_S;
use crate::szukanie::{self, SILNIK, SILNIKI, Szukanie};
use crate::zapisy::{self, KLUCZE_WATKI};

const PROG: &str = "jarvo skrypt wiedza";
const MAX_TOKENS_MODEL: u64 = 2000;

use crate::kompilacja::SYSTEM_KLUCZE;

fn wartosc_str(v: Option<&Value>) -> String {
    v.map(tekst_pythona).unwrap_or_default()
}

fn lista_napisow(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn liczba_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn liczba_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn skroc_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn scal_biale(s: &str) -> String {
    py_split(s).collect::<Vec<_>>().join(" ")
}

fn lista_z_przecinkow(s: &str) -> Vec<Value> {
    s.split(',')
        .map(py_strip)
        .filter(|x| !x.is_empty())
        .map(|x| Value::String(x.to_owned()))
        .collect()
}

fn sciezka_value(p: Option<&Path>) -> Value {
    match p {
        Some(p) => Value::String(tekst_sciezki(p)),
        None => Value::Null,
    }
}

fn limit_usize(n: i64) -> usize {
    if n <= 0 {
        0
    } else {
        usize::try_from(n).unwrap_or(usize::MAX)
    }
}

fn drukuj_wynik(pola: &Map<String, Value>) {
    let tekst = pola
        .iter()
        .map(|(k, v)| format!("{k}: {}", tekst_pythona(v)))
        .collect::<Vec<_>>()
        .join(" · ");
    println!("✓ {tekst}");
}

fn czy_value_error(e: &Blad) -> bool {
    matches!(
        e,
        Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }
    )
}

pub(crate) fn czy_brak_pliku(e: &Blad) -> bool {
    match e {
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::NotFound,
        Blad::Komunikat {
            rodzaj: Rodzaj::BrakPliku,
            ..
        } => true,
        _ => false,
    }
}

fn lapany_czytaj(e: &Blad) -> bool {
    czy_value_error(e) || czy_brak_pliku(e)
}

fn lapany_porzadki(e: &Blad) -> bool {
    match e {
        Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::ZlaWartosc
                | Rodzaj::System
                | Rodzaj::Runtime
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
        ),
    }
}

fn lapany_ocena(e: &Blad) -> bool {
    match e {
        Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(rodzaj, Rodzaj::ZlaWartosc),
    }
}

// ------------------------------------------------------------------------------------------------ JSON i model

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

fn parsuj_json_pythona(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    serde_json::from_str(tekst).map_err(|e| blad_json_pythona(e, tekst))
}

fn wywolaj_model(system_tekst: &str, user: &str, max_tokens: u64, hermes: &crate::Hermes<'_>) -> Result<String, Blad> {
    let wynik = hermes("model", json!([system_tekst, user, max_tokens]))?;
    match wynik {
        Value::Object(m) if m.contains_key("blad_typ") => {
            let rodzaj = match m["blad_typ"].as_str() {
                Some("TimeoutError") => Rodzaj::Timeout,
                Some("ValueError") => Rodzaj::ZlaWartosc,
                Some("TypeError") => Rodzaj::ZlyTyp,
                Some("OSError") => Rodzaj::System,
                _ => Rodzaj::Runtime,
            };
            Err(Blad::komunikat(rodzaj, tekst_pythona(&m["blad_tekst"])))
        }
        Value::String(s) => Ok(s),
        Value::Null => Ok(String::new()),
        v if !prawdziwa(&v) => Ok(String::new()),
        v => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'strip'", typ_pythona(&v)),
        )),
    }
}

// ------------------------------------------------------------------------------------------------ cofnij i schemat

pub(crate) fn cofnij_skarbca(sk: &Skarbiec) -> String {
    if !sk.root.join(".git").exists() {
        return "skarbiec nie ma punktów zapisu (brak git)".to_owned();
    }
    let r = sk.git(&["log", "-1", "--format=%s"]);
    let ostatni = match &r {
        Some(o) if o.status.success() => {
            let tekst = String::from_utf8_lossy(&o.stdout);
            let przyciety = py_strip(&tekst);
            if przyciety.is_empty() {
                "?".to_owned()
            } else {
                przyciety.to_owned()
            }
        }
        _ => "?".to_owned(),
    };
    let r = sk.git(&["revert", "--no-edit", "HEAD"]);
    let sukces = r.as_ref().is_some_and(|o| o.status.success());
    if !sukces {
        let tekst = match &r {
            Some(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
                let surowy = if !stderr.is_empty() { stderr } else { stdout };
                py_strip(&surowy).to_owned()
            }
            None => "brak git".to_owned(),
        };
        return format!("nie udało się cofnąć: {tekst}");
    }
    format!("cofnięto punkt zapisu: {ostatni}")
}

fn domyslny_schema() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1).take(8) {
            for rel in ["wiedza/SCHEMA.md", "SCHEMA.md", "app/wiedza/SCHEMA.md"] {
                let p = przodek.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors().take(8) {
            for rel in ["wiedza/SCHEMA.md", "SCHEMA.md"] {
                let p = przodek.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("wiedza")
        .join("SCHEMA.md");
    if p.is_file() {
        return Some(p);
    }
    None
}

// ------------------------------------------------------------------------------------------------ parser argumentów

#[derive(Debug, Default)]
struct Opcje {
    skarbiec: Option<String>,
    stan: Option<String>,
    cmd: String,
    fleet: Option<String>,
    docs: Option<String>,
    repo: Option<String>,
    schema: Option<String>,
    bledy: Option<String>,
    tozsamosc: Option<String>,
    profile: Option<String>,
    sciezki: Vec<String>,
    powod: Option<String>,
    zastapiona_przez: String,
    sciezka: Option<String>,
    folder: Option<String>,
    hub: Option<String>,
    plik: Option<String>,
    tekst: Option<String>,
    profil: Option<String>,
    agent: Option<String>,
    pelny: bool,
    zapytanie: Option<String>,
    limit: i64,
    zrodla: bool,
    silnik: String,
    json: bool,
    typ: Option<String>,
    tytul: Option<String>,
    tresc: Option<String>,
    zrodlo: Option<String>,
    tagi: String,
    linki: String,
    skad: String,
    sygnatura: Vec<String>,
    polacz_z: String,
    kogo: Option<String>,
    strict: bool,
    pomin_tozsamosc: bool,
    watki: i64,
}

const UZYCIE_GLOWNE: &str = "jarvo skrypt wiedza [-h] [--skarbiec SKARBIEC] [--stan STAN] {zasiej,archiwizuj,przenies,streszczenie,napraw-huby,pamiec,indeksuj,szukaj,czytaj,zapisz,orzeczenie,lint,graf,cofnij,status,ocena,klucze} ...";

fn uzycie_polecenia(cmd: &str) -> &'static str {
    match cmd {
        "zasiej" => {
            "jarvo skrypt wiedza zasiej [-h] [--fleet FLEET] [--docs DOCS] [--repo REPO] [--schema SCHEMA] [--bledy BLEDY] [--tozsamosc TOZSAMOSC] [--profile PROFILE]"
        }
        "archiwizuj" => {
            "jarvo skrypt wiedza archiwizuj [-h] sciezki [sciezki ...] --powod POWOD [--zastapiona-przez ZASTAPIONA_PRZEZ]"
        }
        "przenies" => "jarvo skrypt wiedza przenies [-h] sciezka folder",
        "streszczenie" => "jarvo skrypt wiedza streszczenie [-h] (--plik PLIK | --tekst TEKST) hub",
        "napraw-huby" => "jarvo skrypt wiedza napraw-huby [-h]",
        "pamiec" => "jarvo skrypt wiedza pamiec [-h] [--profil PROFIL] [--agent AGENT]",
        "indeksuj" => "jarvo skrypt wiedza indeksuj [-h] [--pelny]",
        "szukaj" => {
            "jarvo skrypt wiedza szukaj [-h] [--limit LIMIT] [--folder FOLDER] [--agent AGENT] [--zrodla] [--silnik {wektory,hybryda,slowa}] [--json] zapytanie"
        }
        "czytaj" => "jarvo skrypt wiedza czytaj [-h] [--json] sciezka",
        "zapisz" => {
            "jarvo skrypt wiedza zapisz [-h] --typ TYP --tytul TYTUL [--tresc TRESC] --zrodlo ZRODLO [--agent AGENT] [--tagi TAGI] [--linki LINKI] [--skad SKAD] [--sygnatura SYGNATURA] [--polacz-z TEMAT]"
        }
        "orzeczenie" => "jarvo skrypt wiedza orzeczenie [-h] --kogo KOGO --tresc TRESC [--zrodlo ZRODLO]",
        "lint" => "jarvo skrypt wiedza lint [-h] [--json] [--strict]",
        "graf" => "jarvo skrypt wiedza graf [-h]",
        "cofnij" => "jarvo skrypt wiedza cofnij [-h]",
        "status" => "jarvo skrypt wiedza status [-h] [--json]",
        "ocena" => {
            "jarvo skrypt wiedza ocena [-h] [--limit LIMIT] [--silnik {wektory,hybryda,slowa}] [--pomin-tozsamosc] [--agent AGENT] [--json] plik"
        }
        "klucze" => "jarvo skrypt wiedza klucze [-h] [--limit LIMIT] [--watki WATKI] [--profil PROFIL]",
        _ => UZYCIE_GLOWNE,
    }
}

fn blad_argumentow(cmd: Option<&str>, wiadomosc: &str) -> i32 {
    let uzycie = match cmd {
        Some(c) => uzycie_polecenia(c),
        None => UZYCIE_GLOWNE,
    };
    eprintln!("usage: {uzycie}");
    match cmd {
        Some(c) => eprintln!("{PROG} {c}: error: {wiadomosc}"),
        None => eprintln!("{PROG}: error: {wiadomosc}"),
    }
    2
}

fn pomoc_glowna() -> &'static str {
    r#"usage: jarvo skrypt wiedza [-h] [--skarbiec SKARBIEC] [--stan STAN]
                 {zasiej,archiwizuj,przenies,streszczenie,napraw-huby,pamiec,indeksuj,szukaj,czytaj,zapisz,orzeczenie,lint,graf,cofnij,status,ocena,klucze}
                 ...

Skarbiec wiedzy floty Jarvo (docs/WIEDZA.md)

positional arguments:
  {zasiej,archiwizuj,przenies,streszczenie,napraw-huby,pamiec,indeksuj,szukaj,czytaj,zapisz,orzeczenie,lint,graf,cofnij,status,ocena,klucze}
    zasiej              katalogi, huby, INDEX, LOG, orzeczenia, docs repo, git init
    archiwizuj          notatki albo katalogi do archiwum/ (linki do następcy albo do archiwum)
    przenies            notatka do innego folderu (ten sam tytuł), linki przepisane
    streszczenie        blok STRESZCZENIE huba (do 1500 znaków)
    napraw-huby         linia `- hub:` każdej notatki wskazuje hub jej folderu (naprawa po przenosinach)
    pamiec              lustro pamięci Hermesa (po treści plików): notatki Jarva i szkice nowych wpisów
    indeksuj            indeks FTS5 + INDEX.md + listy hubów
    szukaj              wyszukiwanie
    czytaj              cała notatka
    zapisz              szkic do skrzynki
    orzeczenie          jedna datowana linia korekty od człowieka
    lint                raport LINT.md
    graf                węzły i linki jako JSON
    cofnij              cofa ostatni punkt zapisu git
    status
    ocena               trafność przypomnień na zestawie pytań: hit@5, MRR, czas (to samo szukanie co wtyczka)
    klucze              klucze notatek, które ich nie mają: pytania i słowa od modelu zadania jarvo_wiedza (Python z Hermesem, jak kompilacja; `jarvo wiedza klucze`)

options:
  -h, --help            show this help message and exit
  --skarbiec SKARBIEC   katalog skarbca (JARVO_KNOWLEDGE_DIR)
  --stan STAN           katalog na indeks (JARVO_STATE_DIR, domyślnie <skarbiec>/../state)
"#
}

fn pomoc_polecenia(cmd: &str) -> String {
    let uzycie = uzycie_polecenia(cmd);
    let opis = match cmd {
        "zasiej" => "katalogi, huby, INDEX, LOG, orzeczenia, docs repo, git init",
        "archiwizuj" => "notatki albo katalogi do archiwum/ (linki do następcy albo do archiwum)",
        "przenies" => "notatka do innego folderu (ten sam tytuł), linki przepisane",
        "streszczenie" => "blok STRESZCZENIE huba (do 1500 znaków)",
        "napraw-huby" => "linia `- hub:` każdej notatki wskazuje hub jej folderu (naprawa po przenosinach)",
        "pamiec" => "lustro pamięci Hermesa (po treści plików): notatki Jarva i szkice nowych wpisów",
        "indeksuj" => "indeks FTS5 + INDEX.md + listy hubów",
        "szukaj" => "wyszukiwanie",
        "czytaj" => "cała notatka",
        "zapisz" => "szkic do skrzynki",
        "orzeczenie" => "jedna datowana linia korekty od człowieka",
        "lint" => "raport LINT.md",
        "graf" => "węzły i linki jako JSON",
        "cofnij" => "cofa ostatni punkt zapisu git",
        "status" => "liczby (także wektory, stan usługi i notatki z kluczami)",
        "ocena" => "trafność przypomnień na zestawie pytań: hit@5, MRR, czas (to samo szukanie co wtyczka)",
        "klucze" => "klucze notatek, które ich nie mają: pytania i słowa od modelu zadania jarvo_wiedza",
        _ => "",
    };
    let mut out =
        format!("usage: {uzycie}\n\n{opis}\n\noptions:\n  -h, --help            show this help message and exit\n");
    let dodatkowe = match cmd {
        "zasiej" => concat!(
            "  --fleet FLEET         fleet.json z buildu (agenci, skille, skrypty)\n",
            "  --docs DOCS           katalog docs/ repo → zrodla/jarvo-repo/\n",
            "  --repo REPO           wiedza/repo z buildu (pliki profili, materiały skilli, spis źródeł) → zrodla/jarvo-repo/\n",
            "  --schema SCHEMA       SCHEMA.md do skopiowania\n",
            "  --bledy BLEDY         wiedza/bledy z repo: notatki księgi błędów do bledy/ (tylko nowe, istniejących nie rusza, usunięta nie wraca)\n",
            "  --tozsamosc TOZSAMOSC tożsamość Jarva z buildu (build/wiedza/tozsamosc: SOUL, ZASADY, KRYTYCZNE, MAPA) → jarvo/; domyślnie katalog `tozsamosc` obok --repo\n",
            "  --profile PROFILE     katalog profili Hermesa (<dane>/profiles): lustra pamięci; domyślnie <skarbiec>/../../profiles\n"
        ),
        "archiwizuj" => concat!(
            "  sciezki               \n",
            "  --powod POWOD         \n",
            "  --zastapiona-przez ZASTAPIONA_PRZEZ\n                        notatka-następca: linki i stara ścieżka prowadzą do niej\n"
        ),
        "przenies" => "  sciezka\n  folder\n",
        "streszczenie" => concat!(
            "  hub                   ścieżka huba albo folder (user, agenci/jarvo-web)\n",
            "  --plik PLIK           \n",
            "  --tekst TEKST         \n"
        ),
        "pamiec" => concat!(
            "  --profil PROFIL       katalog profilu (domyślnie <skarbiec>/../../profiles/jarvo)\n",
            "  --agent AGENT         \n"
        ),
        "indeksuj" => "  --pelny\n",
        "szukaj" => concat!(
            "  zapytanie             \n",
            "  --limit LIMIT         \n",
            "  --folder FOLDER       \n",
            "  --agent AGENT         \n",
            "  --zrodla              także zrodla/ i skrzynka/\n",
            "  --silnik {wektory,hybryda,slowa}\n",
            "                        hybryda (domyślnie: RRF słów i wektorów), wektory albo slowa\n",
            "  --json                \n"
        ),
        "czytaj" => "  sciezka\n  --json\n",
        "zapisz" => concat!(
            "  --typ TYP             \n",
            "  --tytul TYTUL         \n",
            "  --tresc TRESC         treść (albo na stdin)\n",
            "  --zrodlo ZRODLO       \n",
            "  --agent AGENT         \n",
            "  --tagi TAGI           \n",
            "  --linki LINKI         \n",
            "  --skad SKAD           \n",
            "  --sygnatura SYGNATURA typ blad: dosłowny fragment komunikatu albo /wyrażenie/ (można kilka razy)\n",
            "  --polacz-z TEMAT      typ temat: „połącz X z Y” (tytuł = X, tu Y: temat, ścieżka notatki albo nazwa)\n"
        ),
        "orzeczenie" => concat!(
            "  --kogo KOGO           wszyscy | <agent> | marki/<marka>\n",
            "  --tresc TRESC         \n",
            "  --zrodlo ZRODLO       \n"
        ),
        "lint" => "  --json\n  --strict              kod 1 przy błędach\n",
        "status" => "  --json\n",
        "ocena" => concat!(
            "  plik                  JSON: [{\"pytanie\": \"...\", \"wzor\": [\"ścieżka notatki\", ...]}]\n",
            "  --limit LIMIT         ile notatek przypomnienia (k w hit@k)\n",
            "  --silnik {wektory,hybryda,slowa}\n",
            "                        hybryda (domyślnie: RRF słów i wektorów), wektory, slowa (BM25); bez usługi wektorów zawsze slowa\n",
            "  --pomin-tozsamosc     jak przypomnienie Jarva: bez notatek tożsamości (ma je w prompcie)\n",
            "  --agent AGENT         jak przypomnienie tego agenta: bez jego notatek tożsamości, w zakresie jego marki (zestaw samowiedzy)\n",
            "  --json                \n"
        ),
        "klucze" => concat!(
            "  --limit LIMIT         najwyżej tyle notatek w tym przebiegu (domyślnie wszystkie brakujące)\n",
            "  --watki WATKI         wywołań modelu naraz\n",
            "  --profil PROFIL       profil z modelem zadania jarvo_wiedza (domyślnie jarvo)\n"
        ),
        _ => "",
    };
    out.push_str(dodatkowe);
    out
}

fn wartosc_opcji(tokens: &[String], i: &mut usize, jawna: Option<&str>, cmd: &str, nazwa: &str) -> Result<String, i32> {
    if let Some(v) = jawna {
        return Ok(v.to_owned());
    }
    if *i + 1 < tokens.len() {
        *i += 1;
        return Ok(tokens[*i].clone());
    }
    Err(blad_argumentow(
        Some(cmd),
        &format!("argument {nazwa}: expected one argument"),
    ))
}

fn flaga_opcji(jawna: Option<&str>, cmd: &str, nazwa: &str) -> Result<(), i32> {
    if let Some(v) = jawna {
        return Err(blad_argumentow(
            Some(cmd),
            &format!("argument {nazwa}: ignored explicit argument {}", system::repr_napisu(v)),
        ));
    }
    Ok(())
}

fn wartosc_int(v: &str, cmd: &str, nazwa: &str) -> Result<i64, i32> {
    match parsuj::<i64>(v) {
        Some(n) => Ok(n),
        None => Err(blad_argumentow(
            Some(cmd),
            &format!("argument {nazwa}: invalid int value: {}", system::repr_napisu(v)),
        )),
    }
}

fn wartosc_wyboru(v: &str, cmd: &str, nazwa: &str, wybory: &[&str]) -> Result<String, i32> {
    if wybory.contains(&v) {
        return Ok(v.to_owned());
    }
    let lista = wybory.iter().map(|x| format!("'{}'", x)).collect::<Vec<_>>().join(", ");
    Err(blad_argumentow(
        Some(cmd),
        &format!(
            "argument {nazwa}: invalid choice: {} (choose from {lista})",
            system::repr_napisu(v)
        ),
    ))
}

fn parsuj_opcje(argv: &[String]) -> Result<Opcje, i32> {
    let mut o = Opcje {
        limit: 5,
        silnik: SILNIK.to_owned(),
        ..Default::default()
    };
    let mut i = 0usize;
    let mut po_dd = false;
    while i < argv.len() {
        let a = &argv[i];
        if !po_dd && a == "--" {
            po_dd = true;
            i += 1;
            continue;
        }
        if !po_dd && (a == "-h" || a == "--help") {
            print!("{}", pomoc_glowna());
            return Err(0);
        }
        if !po_dd && a == "--skarbiec" {
            if i + 1 >= argv.len() {
                return Err(blad_argumentow(None, "argument --skarbiec: expected one argument"));
            }
            i += 1;
            o.skarbiec = Some(argv[i].clone());
            i += 1;
            continue;
        }
        if !po_dd && let Some(v) = a.strip_prefix("--skarbiec=") {
            o.skarbiec = Some(v.to_owned());
            i += 1;
            continue;
        }
        if !po_dd && a == "--stan" {
            if i + 1 >= argv.len() {
                return Err(blad_argumentow(None, "argument --stan: expected one argument"));
            }
            i += 1;
            o.stan = Some(argv[i].clone());
            i += 1;
            continue;
        }
        if !po_dd && let Some(v) = a.strip_prefix("--stan=") {
            o.stan = Some(v.to_owned());
            i += 1;
            continue;
        }
        if !po_dd && a.starts_with('-') && a != "-" {
            return Err(blad_argumentow(None, &format!("unrecognized arguments: {a}")));
        }
        o.cmd = a.clone();
        i += 1;
        break;
    }
    if o.cmd.is_empty() {
        return Err(blad_argumentow(None, "the following arguments are required: cmd"));
    }
    let znane = [
        "zasiej",
        "archiwizuj",
        "przenies",
        "streszczenie",
        "napraw-huby",
        "pamiec",
        "indeksuj",
        "szukaj",
        "czytaj",
        "zapisz",
        "orzeczenie",
        "lint",
        "graf",
        "cofnij",
        "status",
        "ocena",
        "klucze",
    ];
    if !znane.contains(&o.cmd.as_str()) {
        let lista = znane.iter().map(|x| format!("'{x}'")).collect::<Vec<_>>().join(", ");
        return Err(blad_argumentow(
            None,
            &format!(
                "argument cmd: invalid choice: {} (choose from {lista})",
                system::repr_napisu(&o.cmd)
            ),
        ));
    }
    match o.cmd.as_str() {
        "pamiec" => o.agent = Some(PROFIL_TOZSAMOSCI.to_owned()),
        "ocena" => o.agent = Some(String::new()),
        "zapisz" => o.agent = Some(String::new()),
        "orzeczenie" => o.zrodlo = Some("człowiek".to_owned()),
        "klucze" => {
            o.limit = 0;
            o.watki = KLUCZE_WATKI as i64;
            let profil = std::env::var("JARVO_WIEDZA_PROFIL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| PROFIL_TOZSAMOSCI.to_owned());
            o.profil = Some(profil);
        }
        _ => {}
    }
    parsuj_polecenie(&mut o, &argv[i..])?;
    Ok(o)
}

fn parsuj_polecenie(o: &mut Opcje, tokens: &[String]) -> Result<(), i32> {
    let cmd = o.cmd.clone();
    let mut poz: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut po_dd = false;
    while i < tokens.len() {
        let a = &tokens[i];
        if !po_dd && a == "--" {
            po_dd = true;
            i += 1;
            continue;
        }
        if !po_dd && (a == "-h" || a == "--help") {
            print!("{}", pomoc_polecenia(&cmd));
            return Err(0);
        }
        if !po_dd && a.starts_with("--") && a.len() > 2 {
            let (nazwa, jawna) = match a.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (a.as_str(), None),
            };
            match (cmd.as_str(), nazwa) {
                ("zasiej", "--fleet") => {
                    o.fleet = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--docs") => {
                    o.docs = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--repo") => {
                    o.repo = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--schema") => {
                    o.schema = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--bledy") => {
                    o.bledy = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--tozsamosc") => {
                    o.tozsamosc = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zasiej", "--profile") => {
                    o.profile = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("archiwizuj", "--powod") => {
                    o.powod = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("archiwizuj", "--zastapiona-przez") => {
                    o.zastapiona_przez = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                }
                ("streszczenie", "--plik") => {
                    if o.tekst.is_some() {
                        return Err(blad_argumentow(
                            Some(&cmd),
                            "argument --plik: not allowed with argument --tekst",
                        ));
                    }
                    o.plik = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("streszczenie", "--tekst") => {
                    if o.plik.is_some() {
                        return Err(blad_argumentow(
                            Some(&cmd),
                            "argument --tekst: not allowed with argument --plik",
                        ));
                    }
                    o.tekst = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("pamiec", "--profil") => {
                    o.profil = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("pamiec", "--agent") => {
                    o.agent = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("indeksuj", "--pelny") => {
                    flaga_opcji(jawna, &cmd, nazwa)?;
                    o.pelny = true;
                }
                ("szukaj", "--limit") | ("ocena", "--limit") | ("klucze", "--limit") => {
                    let v = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                    o.limit = wartosc_int(&v, &cmd, nazwa)?;
                }
                ("szukaj", "--folder") => {
                    o.folder = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("szukaj", "--agent") | ("zapisz", "--agent") | ("ocena", "--agent") => {
                    o.agent = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("szukaj", "--zrodla") => {
                    flaga_opcji(jawna, &cmd, nazwa)?;
                    o.zrodla = true;
                }
                ("szukaj", "--silnik") | ("ocena", "--silnik") => {
                    let v = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                    o.silnik = wartosc_wyboru(&v, &cmd, nazwa, &SILNIKI)?;
                }
                ("szukaj", "--json")
                | ("czytaj", "--json")
                | ("lint", "--json")
                | ("status", "--json")
                | ("ocena", "--json") => {
                    flaga_opcji(jawna, &cmd, nazwa)?;
                    o.json = true;
                }
                ("zapisz", "--typ") => {
                    o.typ = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zapisz", "--tytul") => {
                    o.tytul = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zapisz", "--tresc") => {
                    o.tresc = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zapisz", "--zrodlo") | ("orzeczenie", "--zrodlo") => {
                    o.zrodlo = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("zapisz", "--tagi") => {
                    o.tagi = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                }
                ("zapisz", "--linki") => {
                    o.linki = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                }
                ("zapisz", "--skad") => {
                    o.skad = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                }
                ("zapisz", "--sygnatura") => {
                    let v = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                    o.sygnatura.push(v);
                }
                ("zapisz", "--polacz-z") => {
                    o.polacz_z = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                }
                ("orzeczenie", "--kogo") => {
                    o.kogo = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("orzeczenie", "--tresc") => {
                    o.tresc = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                ("lint", "--strict") => {
                    flaga_opcji(jawna, &cmd, nazwa)?;
                    o.strict = true;
                }
                ("ocena", "--pomin-tozsamosc") => {
                    flaga_opcji(jawna, &cmd, nazwa)?;
                    o.pomin_tozsamosc = true;
                }
                ("klucze", "--watki") => {
                    let v = wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?;
                    o.watki = wartosc_int(&v, &cmd, nazwa)?;
                }
                ("klucze", "--profil") => {
                    o.profil = Some(wartosc_opcji(tokens, &mut i, jawna, &cmd, nazwa)?);
                }
                _ => {
                    return Err(blad_argumentow(Some(&cmd), &format!("unrecognized arguments: {a}")));
                }
            }
            i += 1;
            continue;
        }
        if !po_dd && a.starts_with('-') && a.len() > 1 && a != "-" {
            return Err(blad_argumentow(Some(&cmd), &format!("unrecognized arguments: {a}")));
        }
        poz.push(a.clone());
        i += 1;
    }
    match cmd.as_str() {
        "zasiej" | "napraw-huby" | "indeksuj" | "lint" | "graf" | "cofnij" | "status" | "klucze" => {
            if !poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz.join(" ")),
                ));
            }
        }
        "pamiec" => {
            if !poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz.join(" ")),
                ));
            }
        }
        "archiwizuj" => {
            if poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "the following arguments are required: sciezki",
                ));
            }
            if o.powod.is_none() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "the following arguments are required: --powod",
                ));
            }
            o.sciezki = poz;
        }
        "przenies" => {
            if poz.len() < 2 {
                let brak = if poz.is_empty() { "sciezka, folder" } else { "folder" };
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("the following arguments are required: {brak}"),
                ));
            }
            if poz.len() > 2 {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz[2..].join(" ")),
                ));
            }
            o.sciezka = Some(poz.remove(0));
            o.folder = Some(poz.remove(0));
        }
        "streszczenie" => {
            if o.plik.is_none() && o.tekst.is_none() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "one of the arguments --plik --tekst is required",
                ));
            }
            if poz.is_empty() {
                return Err(blad_argumentow(Some(&cmd), "the following arguments are required: hub"));
            }
            if poz.len() > 1 {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz[1..].join(" ")),
                ));
            }
            o.hub = Some(poz.remove(0));
        }
        "czytaj" => {
            if poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "the following arguments are required: sciezka",
                ));
            }
            if poz.len() > 1 {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz[1..].join(" ")),
                ));
            }
            o.sciezka = Some(poz.remove(0));
        }
        "szukaj" => {
            if poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "the following arguments are required: zapytanie",
                ));
            }
            if poz.len() > 1 {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz[1..].join(" ")),
                ));
            }
            o.zapytanie = Some(poz.remove(0));
        }
        "ocena" => {
            if poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    "the following arguments are required: plik",
                ));
            }
            if poz.len() > 1 {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz[1..].join(" ")),
                ));
            }
            o.plik = Some(poz.remove(0));
        }
        "zapisz" => {
            if !poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz.join(" ")),
                ));
            }
            let mut brak: Vec<&str> = Vec::new();
            if o.typ.is_none() {
                brak.push("--typ");
            }
            if o.tytul.is_none() {
                brak.push("--tytul");
            }
            if o.zrodlo.is_none() {
                brak.push("--zrodlo");
            }
            if !brak.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("the following arguments are required: {}", brak.join(", ")),
                ));
            }
        }
        "orzeczenie" => {
            if !poz.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("unrecognized arguments: {}", poz.join(" ")),
                ));
            }
            let mut brak: Vec<&str> = Vec::new();
            if o.kogo.is_none() {
                brak.push("--kogo");
            }
            if o.tresc.is_none() {
                brak.push("--tresc");
            }
            if !brak.is_empty() {
                return Err(blad_argumentow(
                    Some(&cmd),
                    &format!("the following arguments are required: {}", brak.join(", ")),
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ polecenia

/// Zasiew przy aktualizacji czeka na koniec kompilacji; ręczne indeksowanie krótko, jak `jarvo wiedza indeksuj`.
const ZASIEW_CZEKA_S: f64 = 600.0;
const INDEKS_CZEKA_S: f64 = 30.0;

/// Zasiew i indeksowanie piszą te same pliki co kompilacja, więc biorą ten sam zamek skarbca. Zajęty skarbiec to
/// komunikat i kod 1, a nie zapis obok drugiego procesu.
fn pod_zamkiem(sk: &Skarbiec, czekaj_s: f64, polecenie: impl FnOnce() -> Result<i32, Blad>) -> Result<i32, Blad> {
    let mut blokada = Blokada::nowa(&sk.stan, czekaj_s);
    if !blokada.wez()? {
        eprintln!("Skarbiec zajęty ({}): spróbuj za chwilę.", blokada.powod());
        return Ok(1);
    }
    let wynik = polecenie();
    blokada.zwolnij()?;
    wynik
}

fn cmd_zasiej(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let fleet = match o.fleet.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => {
            let tekst = przenosne::czytaj_tekst(Path::new(p), Kodowanie::Utf8, 1)?;
            Some(parsuj_json_pythona(&tekst)?)
        }
        None => None,
    };
    let repo = o.repo.as_deref().filter(|s| !s.is_empty()).map(PathBuf::from);
    let toz = if let Some(t) = o.tozsamosc.as_deref().filter(|s| !s.is_empty()) {
        Some(PathBuf::from(t))
    } else {
        repo.as_deref().map(|r| rodzic_pathlib(r).join("tozsamosc"))
    };
    let profile = match o.profile.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => rodzic_pathlib(&rodzic_pathlib(&sk.root)).join("profiles"),
    };
    let docs = o.docs.as_deref().filter(|s| !s.is_empty()).map(PathBuf::from);
    let bledy = o.bledy.as_deref().filter(|s| !s.is_empty()).map(PathBuf::from);
    let schema = match o.schema.as_deref() {
        Some(s) if !s.is_empty() => Some(PathBuf::from(s)),
        Some(_) => None,
        None => domyslny_schema(),
    };
    let mut args = Map::new();
    args.insert("fleet".to_owned(), fleet.unwrap_or(Value::Null));
    args.insert("docs".to_owned(), sciezka_value(docs.as_deref()));
    args.insert("schema".to_owned(), sciezka_value(schema.as_deref()));
    args.insert("repo".to_owned(), sciezka_value(repo.as_deref()));
    args.insert("bledy".to_owned(), sciezka_value(bledy.as_deref()));
    args.insert("tozsamosc".to_owned(), sciezka_value(toz.as_deref()));
    args.insert("profile".to_owned(), Value::String(tekst_sciezki(&profile)));
    let r = crate::zasiew::zasiej(sk, &Value::Object(args))?;
    let mut ix = Indeks::nowy(sk.clone())?;
    let wynik = (|| -> Result<i32, Blad> {
        let mut ostrzezenia = |t: &str| eprintln!("{t}");
        ix.odswiez(true, &mut ostrzezenia)?;
        let n = indeks::zbuduj_index(sk, &mut ix)?;
        let _ = indeks::odswiez_listy_hubow(sk, &mut ix)?;
        ix.odswiez(false, &mut ostrzezenia)?;
        crate::doslownie::odswiez(ix.baza()?, &sk.stan, true);
        let _ = sk.punkt_zapisu("zasiew skarbca: indeks");
        let archiwum = lista_napisow(r.get("archiwum"));
        let archiwum_tekst = if archiwum.is_empty() {
            "nic".to_owned()
        } else {
            archiwum.join(", ")
        };
        println!(
            "✓ zasiew: {} hubów folderów, {} hubów agentów, {} skilli zmienionych, {} docs, księga błędów {} nowych albo wymienionych, tożsamość {} notatek, pamięć {} nowych wpisów, do archiwum: {}, indeks {} notatek, git: {}",
            wartosc_str(r.get("huby")),
            wartosc_str(r.get("agenci")),
            wartosc_str(r.get("skille")),
            wartosc_str(r.get("docs")),
            wartosc_str(r.get("bledy")),
            wartosc_str(r.get("tozsamosc")),
            wartosc_str(r.get("pamiec")),
            archiwum_tekst,
            n,
            if r.get("git").is_some_and(prawdziwa) {
                "tak"
            } else {
                "nie"
            }
        );
        let klient = KlientWektorow::nowy(&sk.stan, Some(WEKTORY_CZAS_ZAPISU_S));
        let w = ix.odswiez_wektory(&klient, None, 0.0)?;
        println!("{}", indeks::opis_wektorow(&w));
        Ok(0)
    })();
    ix.zamknij();
    wynik
}

fn cmd_archiwizuj(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let powod = o.powod.clone().unwrap_or_default();
    let opis = format!(
        "archiwum: {} ({})",
        o.sciezki.join(", "),
        skroc_chars(&scal_biale(&powod), 120)
    );
    let wynik = crate::porzadki::porzadki(
        sk,
        "archiwum",
        &opis,
        |sk| crate::porzadki::archiwizuj(sk, &o.sciezki, &powod, &o.zastapiona_przez),
        60.0,
    );
    match wynik {
        Ok(w) => {
            drukuj_wynik(&w.pola);
            Ok(0)
        }
        Err(e) if lapany_porzadki(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_przenies(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let sciezka = o.sciezka.clone().unwrap_or_default();
    let folder = o.folder.clone().unwrap_or_default();
    let opis = format!("przeniesienie: {sciezka} → {folder}/");
    let wynik = crate::porzadki::porzadki(
        sk,
        "przeniesienie",
        &opis,
        |sk| crate::porzadki::przenies(sk, &sciezka, &folder),
        60.0,
    );
    match wynik {
        Ok(w) => {
            drukuj_wynik(&w.pola);
            Ok(0)
        }
        Err(e) if lapany_porzadki(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_streszczenie(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let hub = o.hub.clone().unwrap_or_default();
    let tekst = if let Some(plik) = o.plik.as_deref() {
        if !plik.is_empty() {
            match przenosne::czytaj_tekst(Path::new(plik), Kodowanie::Utf8, 1) {
                Ok(t) => t,
                Err(e) if lapany_porzadki(&e) => {
                    eprintln!("✗ {e}");
                    return Ok(3);
                }
                Err(e) => return Err(e),
            }
        } else {
            String::new()
        }
    } else if let Some(t) = &o.tekst {
        t.clone()
    } else {
        String::new()
    };
    let opis = format!("streszczenie huba {hub}");
    let wynik = crate::porzadki::porzadki(
        sk,
        "streszczenie",
        &opis,
        |sk| {
            let rel = crate::porzadki::streszczenie(sk, &hub, &tekst)?;
            let mut pola = Map::new();
            pola.insert("hub".to_owned(), Value::String(rel));
            Ok(crate::porzadki::WynikPorzadkow { pola, mapa: Vec::new() })
        },
        60.0,
    );
    match wynik {
        Ok(w) => {
            drukuj_wynik(&w.pola);
            Ok(0)
        }
        Err(e) if lapany_porzadki(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_napraw_huby(sk: &Skarbiec, _o: &Opcje) -> Result<i32, Blad> {
    let wynik = crate::porzadki::porzadki(
        sk,
        "naprawa",
        "naprawa linii hub w notatkach",
        crate::porzadki::napraw_huby,
        60.0,
    );
    match wynik {
        Ok(mut w) => {
            let notatki = w
                .pola
                .remove("notatki")
                .and_then(|v| match v {
                    Value::Array(a) => Some(a),
                    _ => None,
                })
                .unwrap_or_default();
            if notatki.is_empty() {
                println!();
            } else {
                for n in notatki {
                    println!("  - {}", tekst_pythona(&n));
                }
            }
            drukuj_wynik(&w.pola);
            Ok(0)
        }
        Err(e) if lapany_porzadki(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_pamiec(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let agent = o.agent.clone().unwrap_or_else(|| PROFIL_TOZSAMOSCI.to_owned());
    let profil = match o.profil.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => rodzic_pathlib(&rodzic_pathlib(&sk.root)).join("profiles").join(&agent),
    };
    let wynik = jarvo_skarbiec::pamiec::synchronizuj_pamiec(sk, &profil, &agent, "")?;
    let zmienione = lista_napisow(wynik.get("zmienione"));
    let notatki = lista_napisow(wynik.get("notatki"));
    let wpisy = wynik.get("wpisow").map(tekst_pythona).unwrap_or_else(|| "0".to_owned());
    let zajete = wynik.get("zajete").is_some_and(prawdziwa);
    println!(
        "✓ pamięć {agent}: zmienione {}, {wpisy} nowych wpisów do kompilacji, notatki: {}{}",
        if zmienione.is_empty() {
            "nic".to_owned()
        } else {
            zmienione.join(", ")
        },
        if notatki.is_empty() {
            "bez zmian".to_owned()
        } else {
            notatki.join(", ")
        },
        if zajete {
            " (stan zajęty, spróbuj za chwilę)"
        } else {
            ""
        }
    );
    Ok(0)
}

fn cmd_klucze(sk: &Skarbiec, o: &Opcje, hermes: &crate::Hermes<'_>) -> Result<i32, Blad> {
    let limit = limit_usize(o.limit);
    let watki = limit_usize(o.watki);
    let sk_roboczy = sk.clone();
    let mut polecenie = SYSTEM_KLUCZE.to_owned();
    if jarvo_skarbiec::jezyk::angielski(sk) {
        polecenie.push_str(" Właściciel pisze po angielsku: \"pytania\" i \"slowa\" podaj po angielsku.");
    }
    let (req_tx, req_rx) = mpsc::channel::<(String, String)>();
    let (resp_tx, resp_rx) = mpsc::channel::<Result<String, Blad>>();
    let wynik = std::thread::scope(|s| -> Result<Value, Blad> {
        let handle = s.spawn(move || -> Result<Value, Blad> {
            let kanal = Mutex::new((req_tx, resp_rx));
            let model = |system_tekst: &str, user: &str| -> Result<String, Blad> {
                let guard = kanal.lock().unwrap_or_else(|e| e.into_inner());
                let (tx, rx) = &*guard;
                if tx.send((system_tekst.to_owned(), user.to_owned())).is_err() {
                    return Err(Blad::komunikat(Rodzaj::System, "brak odbiorcy modelu"));
                }
                match rx.recv() {
                    Ok(odp) => odp,
                    Err(_) => Err(Blad::komunikat(Rodzaj::System, "brak odpowiedzi modelu")),
                }
            };
            let mut wypisz = |linia: &str| {
                println!("{linia}");
                let _ = io::stdout().flush();
            };
            zapisy::nadrob_klucze(&sk_roboczy, &model, &polecenie, limit, watki, &mut wypisz)
        });
        while let Ok((system_tekst, user)) = req_rx.recv() {
            let odp = wywolaj_model(&system_tekst, &user, MAX_TOKENS_MODEL, hermes);
            let _ = resp_tx.send(odp);
        }
        match handle.join() {
            Ok(wynik) => wynik,
            Err(_) => Err(Blad::komunikat(Rodzaj::Runtime, "wątek kluczy zakończył się paniką")),
        }
    })?;
    let ma_bledy = wynik
        .get("bledy")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    let niezapisane = wynik.get("niezapisane").is_some_and(prawdziwa);
    Ok(if ma_bledy || niezapisane { 1 } else { 0 })
}

fn cmd_indeksuj(sk: &Skarbiec, ix: &mut Indeks, o: &Opcje) -> Result<i32, Blad> {
    let mut ostrzezenia = |t: &str| eprintln!("{t}");
    let r = ix.odswiez(o.pelny, &mut ostrzezenia)?;
    let n = indeks::zbuduj_index(sk, ix)?;
    let h = indeks::odswiez_listy_hubow(sk, ix)?;
    ix.odswiez(false, &mut ostrzezenia)?;
    if let Err(e) = ix.porzadkuj_fts() {
        eprintln!("wiedza: porządki indeksu FTS5 nieudane: {e}");
    }
    println!(
        "✓ indeks: {} plików ({} nowych, {} zmienionych, {} usuniętych), INDEX.md: {} notatek, huby odświeżone: {}",
        wartosc_str(r.get("pliki")),
        wartosc_str(r.get("nowe")),
        wartosc_str(r.get("zmienione")),
        wartosc_str(r.get("usuniete")),
        n,
        h
    );
    crate::doslownie::odswiez(ix.baza()?, &sk.stan, true);
    let klient = KlientWektorow::nowy(&sk.stan, Some(WEKTORY_CZAS_ZAPISU_S));
    let w = ix.odswiez_wektory(&klient, None, 0.0)?;
    println!("{}", indeks::opis_wektorow(&w));
    Ok(0)
}

fn cmd_szukaj(sk: &Skarbiec, ix: &mut Indeks, o: &Opcje) -> Result<i32, Blad> {
    let mut ostrzezenia = |t: &str| eprintln!("{t}");
    ix.odswiez(false, &mut ostrzezenia)?;
    let klient = KlientWektorow::nowy(&sk.stan, Some(WEKTORY_CZAS_NARZEDZIA_S));
    let opcje = Szukanie {
        limit: limit_usize(o.limit),
        folder: o.folder.as_deref(),
        agent: o.agent.as_deref(),
        zrodla: o.zrodla,
        zakres: &[],
        wektory: Some(&klient),
        silnik: Some(o.silnik.as_str()),
        wlasna_baza: false,
    };
    let wyn = szukanie::szukaj(ix, o.zapytanie.as_deref().unwrap_or(""), opcje)?;
    if o.json {
        println!("{}", dumps(&Value::Array(wyn), false, false, Some(1)));
    } else {
        if wyn.is_empty() {
            println!("(nic nie znaleziono)");
        }
        for r in &wyn {
            let sciezka = r.get("sciezka").and_then(Value::as_str).unwrap_or("");
            let tytul = r.get("tytul").and_then(Value::as_str).unwrap_or("");
            let streszczenie = r.get("streszczenie").and_then(Value::as_str).unwrap_or("");
            let mut linia = format!("- {sciezka} · {tytul}");
            if !streszczenie.is_empty() {
                linia.push_str(&format!(" · {}", skroc_chars(streszczenie, 110)));
            }
            println!("{linia}");
        }
        crate::doslownie::odswiez(ix.baza()?, &sk.stan, false);
        let pytanie = crate::doslownie::Pytanie {
            tekst: o.zapytanie.as_deref().unwrap_or(""),
            poprzednie: &[],
            rozmowy_z: &[],
            tlo: true,
        };
        let zdania = crate::doslownie::znajdz(ix.baza()?, &sk.stan, &pytanie, Vec::new);
        for linia in crate::doslownie::blok(&zdania, jarvo_skarbiec::jezyk::angielski(sk)) {
            println!("{linia}");
        }
    }
    Ok(0)
}

fn cmd_czytaj(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let sciezka = o.sciezka.as_deref().unwrap_or("");
    let n = match sk.wczytaj(sciezka) {
        Ok(n) => n,
        Err(e) if lapany_czytaj(&e) => {
            eprintln!("✗ {e}");
            return Ok(2);
        }
        Err(e) => return Err(e),
    };
    if o.json {
        let mut m = Map::new();
        m.insert("sciezka".to_owned(), Value::String(n.sciezka.clone()));
        m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
        m.insert("fm".to_owned(), Value::Object(n.fm.clone()));
        m.insert("tresc".to_owned(), Value::String(n.tresc.clone()));
        println!("{}", dumps(&Value::Object(m), false, false, Some(1)));
    } else {
        let p = sk.plik(sciezka)?;
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)?;
        println!("{tekst}");
    }
    Ok(0)
}

fn cmd_zapisz(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let tresc = match &o.tresc {
        Some(t) => t.clone(),
        None => {
            let mut s = String::new();
            io::stdin().read_to_string(&mut s).map_err(Blad::bez_sciezki)?;
            przenosne::nowe_linie(&s).into_owned()
        }
    };
    let typ = o.typ.clone().unwrap_or_default();
    let tytul = o.tytul.clone().unwrap_or_default();
    let zrodlo = o.zrodlo.clone().unwrap_or_default();
    let agent = o.agent.clone().unwrap_or_default();
    let mut args = Map::new();
    args.insert("typ".to_owned(), Value::String(typ));
    args.insert("tytul".to_owned(), Value::String(tytul));
    args.insert("tresc".to_owned(), Value::String(tresc));
    args.insert("zrodlo".to_owned(), Value::String(zrodlo));
    args.insert("agent".to_owned(), Value::String(agent));
    args.insert("tagi".to_owned(), Value::Array(lista_z_przecinkow(&o.tagi)));
    args.insert("linki".to_owned(), Value::Array(lista_z_przecinkow(&o.linki)));
    args.insert("skad".to_owned(), Value::String(o.skad.clone()));
    args.insert(
        "sygnatury_bledu".to_owned(),
        Value::Array(o.sygnatura.iter().cloned().map(Value::String).collect()),
    );
    args.insert("polacz_z".to_owned(), Value::String(o.polacz_z.clone()));
    match zapisy::zapisz_szkic(sk, &Value::Object(args)) {
        Ok(rel) => {
            println!("✓ szkic: {rel}");
            Ok(0)
        }
        Err(e) if czy_value_error(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_orzeczenie(sk: &Skarbiec, o: &Opcje) -> Result<i32, Blad> {
    let kogo = o.kogo.clone().unwrap_or_default();
    let tresc = o.tresc.clone().unwrap_or_default();
    let zrodlo = o.zrodlo.clone().unwrap_or_else(|| "człowiek".to_owned());
    match zapisy::dodaj_orzeczenie(sk, &kogo, &tresc, &zrodlo) {
        Ok(linia) => {
            println!("✓ orzeczenie: {linia}");
            Ok(0)
        }
        Err(e) if czy_value_error(&e) => {
            eprintln!("✗ {e}");
            Ok(3)
        }
        Err(e) => Err(e),
    }
}

fn cmd_lint(sk: &Skarbiec, ix: &mut Indeks, o: &Opcje) -> Result<i32, Blad> {
    let r = jarvo_skarbiec::lint::lint(sk, ix)?;
    if o.json {
        println!("{}", dumps(&r, false, false, Some(1)));
    } else {
        let bledy_lista = r.get("bledy").and_then(Value::as_array);
        let bledy_ile = bledy_lista.map_or(0, |a| a.len());
        let ostrzezenia = r.get("ostrzezenia").and_then(Value::as_array).map_or(0, |a| a.len());
        let informacje = r.get("informacje").and_then(Value::as_array).map_or(0, |a| a.len());
        println!(
            "lint: {} notatek · błędy: {} · ostrzeżenia: {} · informacje: {} → LINT.md",
            wartosc_str(r.get("notatek")),
            bledy_ile,
            ostrzezenia,
            informacje
        );
        if let Some(lista) = bledy_lista {
            for b in lista.iter().take(20) {
                println!("  ✗ {}", tekst_pythona(b));
            }
        }
    }
    let ma_bledy = r.get("bledy").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    Ok(if o.strict && ma_bledy { 1 } else { 0 })
}

fn cmd_graf(_sk: &Skarbiec, ix: &mut Indeks, _o: &Opcje, hermes: &crate::Hermes<'_>) -> Result<i32, Blad> {
    let mut ostrzezenia = |t: &str| eprintln!("{t}");
    ix.odswiez(false, &mut ostrzezenia)?;
    let graf = crate::panel::panel(ix, None, "graph", &Value::Object(Map::new()), hermes)?;
    println!("{}", dumps(&graf, false, false, None));
    Ok(0)
}

fn cmd_cofnij(sk: &Skarbiec, _o: &Opcje) -> Result<i32, Blad> {
    println!("{}", cofnij_skarbca(sk));
    Ok(0)
}

fn print_status(r: &Value) {
    let skarbiec = wartosc_str(r.get("skarbiec"));
    let wg = r.get("wg_folderu").and_then(Value::as_object);
    let notatek: i64 = wg.map(|m| m.values().map(|v| liczba_i64(Some(v))).sum()).unwrap_or(0);
    let linki = wartosc_str(r.get("linki"));
    let szkice = wartosc_str(r.get("szkice"));
    let odrzucone = wartosc_str(r.get("odrzucone"));
    let git = r.get("git").is_some_and(prawdziwa);
    let ostatni_raw = r.get("ostatni_wpis").and_then(Value::as_str).unwrap_or("");
    let ostatni = if ostatni_raw.is_empty() { "-" } else { ostatni_raw };
    println!(
        "skarbiec: {skarbiec} · notatek: {notatek} · linków: {linki} · szkiców: {szkice} · odrzuconych: {odrzucone} · git: {} · ostatni wpis: {ostatni}",
        if git { "tak" } else { "nie" }
    );
    if let Some(raport) = r.get("kompilacja").and_then(|v| v.get("raport"))
        && let Some(Value::Array(bledy)) = raport.get("bledy_opis")
    {
        for blad in bledy {
            println!("  ostatnia kompilacja: {}", tekst_pythona(blad));
        }
    }
    if let Some(m) = wg {
        let mut pary: Vec<(&String, &Value)> = m.iter().collect();
        pary.sort_by(|a, b| a.0.cmp(b.0));
        for (f, n) in pary {
            println!("  {:<12} {}", f, tekst_pythona(n));
        }
    }
    if let Some(wek) = r.get("wektory") {
        let wektorow = wartosc_str(wek.get("wektorow"));
        let notatek_w = wartosc_str(wek.get("notatek"));
        let usluga = wek.get("usluga").is_some_and(prawdziwa);
        let opis = if usluga {
            format!("działa ({})", wartosc_str(wek.get("model")))
        } else {
            format!("nie działa ({}; przypomnienia słowami)", wartosc_str(wek.get("powod")))
        };
        println!("wektory: {wektorow}/{notatek_w} notatek · usługa: {opis}");
    }
    if let Some(kl) = r.get("klucze") {
        let z = liczba_i64(kl.get("z_kluczami"));
        let n = liczba_i64(kl.get("notatek"));
        let mut linia = format!("klucze: {z}/{n} notatek wyszukiwalnych");
        if z < n {
            linia.push_str(" (brakujące: jarvo wiedza klucze)");
        }
        println!("{linia}");
    }
    if let Some(t) = r.get("tematy") {
        println!("{}", jarvo_skarbiec::tematy::opis_licznika(t));
    }
}

fn cmd_status(sk: &Skarbiec, ix: &mut Indeks, o: &Opcje) -> Result<i32, Blad> {
    let mut ostrzezenia = |t: &str| eprintln!("{t}");
    let r = indeks::status(sk, ix, &mut ostrzezenia)?;
    if o.json {
        println!("{}", dumps(&r, false, false, Some(1)));
    } else {
        print_status(&r);
    }
    Ok(0)
}

fn print_ocena(r: &Value) {
    let pytan = wartosc_str(r.get("pytan"));
    let k = wartosc_str(r.get("k"));
    let trafione = wartosc_str(r.get("trafione"));
    let hit = liczba_f64(r.get("hit_at_k"));
    let mrr = liczba_f64(r.get("mrr"));
    let ms_mediana = wartosc_str(r.get("ms_mediana"));
    let ms_max = wartosc_str(r.get("ms_max"));
    let mut silniki: Vec<(String, String)> = r
        .get("silniki")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(s, n)| (s.clone(), tekst_pythona(n))).collect())
        .unwrap_or_default();
    silniki.sort_by(|a, b| a.0.cmp(&b.0));
    let silniki_tekst = silniki
        .iter()
        .map(|(s, n)| format!("{s} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    let hit_txt = format!("{hit:.3}");
    let mrr_txt = format!("{mrr:.3}");
    println!(
        "ocena: {pytan} pytań · hit@{k}: {trafione}/{pytan} ({hit_txt}) · MRR {mrr_txt} · ms: mediana {ms_mediana}, max {ms_max} · silnik: {silniki_tekst}"
    );
    if let Some(Value::Array(pytania)) = r.get("pytania") {
        for p in pytania {
            let pozycja = liczba_i64(p.get("pozycja"));
            if pozycja == 0 {
                let pytanie = p.get("pytanie").and_then(Value::as_str).unwrap_or("");
                let pytanie = skroc_chars(pytanie, 80);
                let wyniki = lista_napisow(p.get("wyniki"));
                let wyniki_tekst = if wyniki.is_empty() {
                    "(nic)".to_owned()
                } else {
                    wyniki.join(", ")
                };
                println!("  ✗ {pytanie} → {wyniki_tekst}");
            }
        }
    }
}

fn cmd_ocena(sk: &Skarbiec, ix: &mut Indeks, o: &Opcje) -> Result<i32, Blad> {
    let wynik = (|| -> Result<i32, Blad> {
        let wektory = if o.silnik == "slowa" {
            None
        } else {
            Some(KlientWektorow::nowy(&sk.stan, None))
        };
        let meta = zapisy::meta_agentow(&sk.stan)?;
        let agent = o.agent.clone().unwrap_or_default();
        let (marka, orzeczenia) = if agent.is_empty() {
            (String::new(), String::new())
        } else {
            match meta.get(agent.as_str()) {
                Some(Value::Object(m)) => (str_or_empty(m.get("marka")), str_or_empty(m.get("orzeczenia"))),
                _ => (String::new(), String::new()),
            }
        };
        let zakres = if agent.is_empty() {
            Vec::new()
        } else {
            szukanie::zakres_marki(&marka, &agent, &orzeczenia)?
        };
        let plik = o.plik.as_deref().unwrap_or("");
        let tekst = przenosne::czytaj_tekst(Path::new(plik), Kodowanie::Utf8, 1)?;
        let zestaw_val = parsuj_json_pythona(&tekst)?;
        let zestaw: &[Value] = match &zestaw_val {
            Value::Array(a) => a.as_slice(),
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "zestaw to lista [{\"pytanie\": \"...\", \"wzor\": [\"ścieżka notatki\", ...]}]",
                ));
            }
        };
        let pomin = if !agent.is_empty() {
            agent.clone()
        } else if o.pomin_tozsamosc {
            PROFIL_TOZSAMOSCI.to_owned()
        } else {
            String::new()
        };
        let opcje = Szukanie {
            limit: limit_usize(o.limit),
            wektory: wektory.as_ref().map(|k| k as &dyn jarvo_skarbiec::wektory::Osadzacz),
            silnik: Some(o.silnik.as_str()),
            zakres: &zakres,
            ..Default::default()
        };
        let r = szukanie::ocena(ix, zestaw, opcje, &pomin)?;
        if o.json {
            println!("{}", dumps(&r, false, false, Some(1)));
        } else {
            print_ocena(&r);
        }
        Ok(0)
    })();
    match wynik {
        Ok(k) => Ok(k),
        Err(e) if lapany_ocena(&e) => {
            eprintln!("✗ {e}");
            Ok(2)
        }
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------------------------------------ wejście

/// Wykonuje polecenie `wiedza.py` (`argv` bez nazwy programu). Zwraca kod wyjścia albo błąd
/// nieobsłużony w oryginale; wyjście i błędy trafiają na stdout/stderr tak jak w Pythonie.
pub fn uruchom(argv: &[String], hermes: &crate::Hermes<'_>) -> Result<i32, Blad> {
    let opcje = match parsuj_opcje(argv) {
        Ok(o) => o,
        Err(kod) => return Ok(kod),
    };
    let root = match opcje.skarbiec.as_deref() {
        Some(s) => PathBuf::from(s),
        None => crate::porzadki::domyslny_skarbiec(),
    };
    let root_abs = system::realpath(root.as_os_str()).unwrap_or_else(|_| root.clone());
    let stan = match opcje.stan.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => match std::env::var("JARVO_STATE_DIR").ok().filter(|s| !s.is_empty()) {
            Some(s) => PathBuf::from(s),
            None => rodzic_pathlib(&root_abs).join("state"),
        },
    };
    let sk = Skarbiec::nowy(&root, &stan)?;
    if opcje.cmd == "zasiej" {
        return pod_zamkiem(&sk, ZASIEW_CZEKA_S, || cmd_zasiej(&sk, &opcje));
    }
    if !sk.root.is_dir() {
        eprintln!("✗ brak skarbca {} (najpierw `zasiej`)", tekst_sciezki(&sk.root));
        return Ok(2);
    }
    match opcje.cmd.as_str() {
        "archiwizuj" => cmd_archiwizuj(&sk, &opcje),
        "przenies" => cmd_przenies(&sk, &opcje),
        "streszczenie" => cmd_streszczenie(&sk, &opcje),
        "napraw-huby" => cmd_napraw_huby(&sk, &opcje),
        "pamiec" => cmd_pamiec(&sk, &opcje),
        "klucze" => cmd_klucze(&sk, &opcje, hermes),
        _ => {
            let mut ix = Indeks::nowy(sk.clone())?;
            let wynik = match opcje.cmd.as_str() {
                "indeksuj" => pod_zamkiem(&sk, INDEKS_CZEKA_S, || cmd_indeksuj(&sk, &mut ix, &opcje)),
                "szukaj" => cmd_szukaj(&sk, &mut ix, &opcje),
                "czytaj" => cmd_czytaj(&sk, &opcje),
                "zapisz" => cmd_zapisz(&sk, &opcje),
                "orzeczenie" => cmd_orzeczenie(&sk, &opcje),
                "lint" => cmd_lint(&sk, &mut ix, &opcje),
                "graf" => cmd_graf(&sk, &mut ix, &opcje, hermes),
                "cofnij" => cmd_cofnij(&sk, &opcje),
                "status" => cmd_status(&sk, &mut ix, &opcje),
                "ocena" => cmd_ocena(&sk, &mut ix, &opcje),
                _ => Ok(2),
            };
            ix.zamknij();
            wynik
        }
    }
}

#[cfg(test)]
mod testy_zamka {
    use super::*;
    use std::fs;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn zasiew_i_indeks_nie_pisza_obok_kompilacji() {
        let kat = Katalog::nowy();
        let (root, stan) = (kat.sciezka().join("knowledge"), kat.sciezka().join("state"));
        fs::create_dir_all(&root).unwrap();
        let sk = Skarbiec::nowy(&root, &stan).unwrap();
        let mut kompilacja = Blokada::nowa(&stan, 0.0);
        assert!(kompilacja.wez().unwrap());
        let mut ruszylo = false;
        assert_eq!(pod_zamkiem(&sk, 0.0, || { ruszylo = true; Ok(0) }).unwrap(), 1);
        assert!(!ruszylo, "polecenie nie rusza, gdy skarbiec trzyma kompilacja");
        kompilacja.zwolnij().unwrap();
        assert_eq!(pod_zamkiem(&sk, 0.0, || Ok(7)).unwrap(), 7);
        // zamek wraca po poleceniu, także nieudanym
        assert!(pod_zamkiem(&sk, 0.0, || Err(Blad::komunikat(Rodzaj::Runtime, "x"))).is_err());
        assert_eq!(pod_zamkiem(&sk, 0.0, || Ok(0)).unwrap(), 0);
    }
}
