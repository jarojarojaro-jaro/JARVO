//! Natywne wejście `extract.py`: czysta treść strony + metadane i wpis w rejestrze źródeł.
//!
//! Pobieranie (HTTP i `file:`), tekst HTML (fallback bez trafilatury) oraz rejestr źródeł są w
//! `sources.rs`; ten moduł odtwarza argparse, wynik JSON/czytelny i kody wyjścia oryginału.

use std::io::{self, Write};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::sciezka::rodzic_pathlib;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_strona::html_unescape;
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};

use crate::sources::{self, BladSkryptu, Meta};

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) jarvo-sherlock/1.0";
const TIERS: [&str; 4] = ["A", "B", "C", "D"];
const TYPY: [&str; 4] = ["pierwotne", "wtorne", "dane", "opinia"];

static TITLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("wzorzec tytułu"));

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn akcja_pomocy() -> Value {
    akcja_opcji(
        &["-h", "--help"],
        "help",
        "_HelpAction",
        "str",
        None,
        Value::String("==SUPPRESS==".to_owned()),
        Some("show this help message and exit"),
    )
}

fn akcja_pozycyjna(dest: &str, typ: &str, wymagane: bool, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": null
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    wybory: Option<&[&str]>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let nargs = if matches!(akcja, "_StoreTrueAction" | "_HelpAction") {
        Value::String("0".to_owned())
    } else {
        Value::Null
    };
    let wybory_val = match wybory {
        Some(lista) => json!(lista),
        None => Value::Null,
    };
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": wybory_val,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": typ,
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "extract.py",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("url", "str", true, None)]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--max-chars"],
                        "max_chars",
                        "_StoreAction",
                        "int",
                        None,
                        json!(20000),
                        None
                    ),
                    akcja_opcji(
                        &["--json"],
                        "json",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("wynik jako JSON (domyślnie czytelny tekst)")
                    ),
                    akcja_opcji(
                        &["--tier"],
                        "tier",
                        "_StoreAction",
                        "str",
                        Some(&TIERS[..]),
                        Value::Null,
                        Some("ocena wiarygodności (skala z weryfikacja-faktow)")
                    ),
                    akcja_opcji(
                        &["--type"],
                        "type",
                        "_StoreAction",
                        "str",
                        Some(&TYPY[..]),
                        Value::Null,
                        None
                    ),
                    akcja_opcji(
                        &["--rejestr"],
                        "rejestr",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("plik rejestru źródeł (domyślnie $JARVO_REJESTR_ZRODEL albo out/zrodla.json)")
                    ),
                    akcja_opcji(
                        &["--bez-rejestru"],
                        "bez_rejestru",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("tylko odczyt, bez wpisu w rejestrze")
                    )
                ]
            }
        ]
    })
}

fn wyciagnij(url: &str) -> Result<Map<String, Value>, BladSkryptu> {
    let (bajty, charset) = sources::pobierz_surowe(url, UA)?;
    let page = sources::dekoduj_tekst(&bajty, charset.as_deref());
    let title = TITLE_RE.captures(&page).map(|caps| {
        let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        html_unescape(system::py_strip(raw))
    });
    let text = sources::html_na_tekst(&page);
    let mut data = Map::new();
    data.insert("url".to_owned(), Value::String(url.to_owned()));
    data.insert(
        "title".to_owned(),
        title.map_or(Value::Null, Value::String),
    );
    data.insert("author".to_owned(), Value::Null);
    data.insert("date".to_owned(), Value::Null);
    data.insert("sitename".to_owned(), Value::Null);
    data.insert("text".to_owned(), Value::String(text));
    data.insert("degraded".to_owned(), Value::Bool(true));
    Ok(data)
}

fn zarejestruj(
    data: &mut Map<String, Value>,
    rejestr: Option<&str>,
    tier: Option<&str>,
    typ: Option<&str>,
) -> Result<(), BladSkryptu> {
    let path = sources::sciezka_rejestru(rejestr)?;
    let date_raw = match data.get("date").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => String::new(),
    };
    let date_cut: String = date_raw.chars().take(10).collect();
    let date_meta = if date_cut.is_empty() {
        None
    } else {
        Some(date_cut.as_str())
    };
    let meta = Meta {
        tier,
        typ,
        date: date_meta,
        note: None,
    };
    let url = data
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let title = data.get("title").and_then(Value::as_str);
    let text = data
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let entries = sources::add_sources(&path, &[url], title, &meta, Some(&text), true)?;
    let Some(wpis) = entries.into_iter().next() else {
        return Err(BladSkryptu::Nieoczekiwany(Blad::komunikat(
            Rodzaj::Nieosiagalne,
            "brak wpisu rejestru",
        )));
    };
    let id = wpis.get("id").cloned().unwrap_or(Value::Null);
    let rel = wpis.get("tekst").and_then(Value::as_str).unwrap_or_default();
    let plik = system::pathlib(rodzic_pathlib(&path).join(rel).as_os_str());
    data.insert("zrodlo".to_owned(), id);
    data.insert(
        "tekst".to_owned(),
        Value::String(sources::sciezka_posix(&plik)),
    );
    Ok(())
}

fn przetnij(tekst: &str, max_chars: i64) -> String {
    if max_chars >= 0 {
        tekst
            .chars()
            .take(usize::try_from(max_chars).unwrap_or(usize::MAX))
            .collect()
    } else {
        let ile = usize::try_from(max_chars.unsigned_abs()).unwrap_or(usize::MAX);
        let znaki: Vec<char> = tekst.chars().collect();
        let koniec = znaki.len().saturating_sub(ile);
        znaki[..koniec].iter().collect()
    }
}

fn glowny(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(BladSkryptu::Nieoczekiwany(blad)),
    };
    let url = pola
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let max_chars = pola
        .get("max_chars")
        .and_then(Value::as_i64)
        .unwrap_or(20000);
    let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    let tier = pola.get("tier").and_then(Value::as_str);
    let typ = pola.get("type").and_then(Value::as_str);
    let rejestr = pola.get("rejestr").and_then(Value::as_str);
    let bez_rejestru = pola
        .get("bez_rejestru")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut data = match wyciagnij(&url) {
        Ok(data) => data,
        Err(BladSkryptu::Pobranie(komunikat)) => {
            let mut err = Map::new();
            err.insert("url".to_owned(), Value::String(url));
            err.insert(
                "error".to_owned(),
                Value::String(komunikat.chars().take(300).collect()),
            );
            wypisz_stdout(&format!(
                "{}\n",
                dumps(&Value::Object(err), false, false, None)
            ));
            return Ok(1);
        }
        Err(inne) => return Err(inne),
    };
    let pelny = data
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if !bez_rejestru && !system::py_strip(&pelny).is_empty() {
        zarejestruj(&mut data, rejestr, tier, typ)?;
    }
    let pelny = data
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let obciety = przetnij(&pelny, max_chars);
    let dlugosc = pelny.chars().count();
    let truncated = i64::try_from(dlugosc).map_or(true, |n| n > max_chars);
    data.insert("text".to_owned(), Value::String(obciety));
    data.insert("truncated".to_owned(), Value::Bool(truncated));
    if json_flag {
        wypisz_stdout(&format!(
            "{}\n",
            dumps(&Value::Object(data), false, false, Some(1))
        ));
        return Ok(0);
    }
    let mut out = String::new();
    if let Some(zrodlo) = data.get("zrodlo").filter(|v| prawdziwa(v)) {
        let tekst = data
            .get("tekst")
            .map(tekst_pythona)
            .unwrap_or_default();
        out.push_str(&format!(
            "[{}] w rejestrze źródeł; pełny tekst: {tekst}\n",
            tekst_pythona(zrodlo)
        ));
    }
    let tytul = match data.get("title").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => "(bez tytułu)".to_owned(),
    };
    out.push_str(&format!("# {tytul}\n"));
    let data_txt = match data.get("date").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => "nieznana".to_owned(),
    };
    let autor = match data.get("author").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => "—".to_owned(),
    };
    let serwis = match data.get("sitename").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => "—".to_owned(),
    };
    out.push_str(&format!(
        "URL: {url}\nData: {data_txt} | Autor: {autor} | Serwis: {serwis}\n"
    ));
    if data.get("degraded").is_some_and(prawdziwa) {
        out.push_str("UWAGA: ekstrakcja uproszczona (brak trafilatura)\n");
    }
    out.push('\n');
    out.push_str(data.get("text").and_then(Value::as_str).unwrap_or_default());
    out.push('\n');
    if truncated {
        out.push_str("\n[… ucięte, użyj --max-chars]\n");
    }
    wypisz_stdout(&out);
    Ok(0)
}

/// Uruchamia `extract.py` z argumentami bez nazwy programu (`sys.argv[1:]`); zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(BladSkryptu::SystemExit(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Err(BladSkryptu::Pobranie(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Err(BladSkryptu::Nieoczekiwany(blad)) => {
            wypisz_blad(&blad);
            1
        }
    }
}
