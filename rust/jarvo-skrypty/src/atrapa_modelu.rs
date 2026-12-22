//! Natywne wejście skryptu `atrapa_modelu.py`: atrapa serwera OpenAI do testów aplikacji Jarvo.
//!
//! Odpowiedzi, strumień i serwer HTTP są w `jarvo_rdzen::scripts_atrapa_modelu`; argumenty
//! parsuje `jarvo_argumenty::parsuj_skrypt`. Ten moduł wypisuje te same teksty na stdout i stderr,
//! obsługuje serwer i zwraca kod wyjścia jak oryginalny skrypt; `prog` to `atrapa_modelu.py`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::scripts_atrapa_modelu as rdzen;
use serde_json::{Value, json};

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::Komunikat { rodzaj, .. } => match rodzaj {
            Rodzaj::Sqlite | Rodzaj::SqliteZajety => "sqlite3.OperationalError".to_owned(),
            Rodzaj::SqliteBaza => "sqlite3.DatabaseError".to_owned(),
            Rodzaj::SqliteIntegralnosc => "sqlite3.IntegrityError".to_owned(),
            Rodzaj::SqliteDane => "sqlite3.DataError".to_owned(),
            Rodzaj::SqliteWewnetrzny => "sqlite3.InternalError".to_owned(),
            Rodzaj::SqliteInterfejs => "sqlite3.InterfaceError".to_owned(),
            Rodzaj::SqlitePamiec => "sqlite3.MemoryError".to_owned(),
            Rodzaj::SqliteProgramowanie => "sqlite3.ProgrammingError".to_owned(),
            _ => nazwa_wyjatku_rdzenia(blad),
        },
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

fn wypisz_traceback(blad: &Blad) -> i32 {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        } => {
            if !tekst.is_empty() {
                wypisz_stderr(&format!("{tekst}\n"));
            }
            1
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        } => tekst.parse::<i32>().unwrap_or(1),
        _ => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku(blad)
            ));
            1
        }
    }
}

fn wypisz_overflow(tekst: &str) -> i32 {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  OverflowError: {tekst}\n"
    ));
    1
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "atrapa_modelu.py",
        "opis": "Atrapa modelu zgodna z OpenAI (tylko testy)",
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    {
                        "flagi": ["--host"],
                        "dest": "host",
                        "nargs": null,
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": "127.0.0.1"
                    },
                    {
                        "flagi": ["--port"],
                        "dest": "port",
                        "nargs": null,
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "int",
                        "domyslna": 9199
                    },
                    {
                        "flagi": ["--dziennik"],
                        "dest": "dziennik",
                        "nargs": null,
                        "metavar": "PLIK",
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "dopisuj każde ciało zapytania jako jedną linię JSON",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    },
                    {
                        "flagi": ["--odpowiedzi"],
                        "dest": "odpowiedzi",
                        "nargs": null,
                        "metavar": "PLIK",
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "JSON {fragment wiadomości: gotowa odpowiedź} (zrzuty ekranu)",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    }
                ]
            }
        ]
    })
}

/// Uruchamia `atrapa_modelu.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => return wypisz_traceback(&blad),
    };
    let host = pola
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("127.0.0.1")
        .to_owned();
    let dziennik = pola
        .get("dziennik")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let odpowiedzi = pola
        .get("odpowiedzi")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let gotowe = match odpowiedzi {
        Some(sciezka) => match rdzen::wczytaj_odpowiedzi(Path::new(sciezka)) {
            Ok(lista) => lista,
            Err(blad) => return wypisz_traceback(&blad),
        },
        None => Vec::new(),
    };
    let port = match pola.get("port") {
        Some(Value::Number(n)) => {
            if let Some(p) = n.as_i64() {
                match rdzen::sprawdz_port(p) {
                    Ok(p) => p,
                    Err(msg) => return wypisz_overflow(msg),
                }
            } else if let Some(u) = n.as_u64() {
                if u <= u64::from(u16::MAX) {
                    u as u16
                } else {
                    return wypisz_overflow(rdzen::BLAD_PORTU);
                }
            } else {
                return wypisz_overflow(rdzen::BLAD_PORTU);
            }
        }
        _ => 9199,
    };
    let odpowiedz: Arc<rdzen::Odpowiadacz> =
        Arc::new(move |wiadomosci: &[Value], model: &str| -> Result<rdzen::Plan, Blad> {
            Ok(rdzen::odpowiedz(wiadomosci, model, &gotowe))
        });
    let serwer = match rdzen::Serwer::nowy(&host, port, dziennik, odpowiedz) {
        Ok(serwer) => serwer,
        Err(blad) => return wypisz_traceback(&blad),
    };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match serwer.serve_forever(&mut przerwanie) {
        Ok(()) => 0,
        Err(blad) => wypisz_traceback(&blad),
    }
}
