//! Natywne wejście `search_fanout.py`: argparse i wynik „brak wyszukiwarki” (bez paczki ddgs).
//!
//! Natywny program nie ma interpretera Pythona ani paczki `ddgs`, więc — tak jak oryginał bez tej
//! paczki — po sparsowaniu argumentów wypisuje JSON z radą `web_search` i zwraca kod 2.

use std::io::{self, Write};

use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json::dumps;

const BEZ_WYSZUKIWARKI: &str = "brak wyszukiwarki dla search_fanout.py: nie ma paczki ddgs w tym Pythonie; szukaj narzędziem web_search (Hermes sam wybiera najlepszą dostępną wyszukiwarkę)";
const OPIS_CLI: &str = r#"Jedno zapytanie → wiele kategorii i języków, deduplikacja URL-i, wynik JSON.

    python3 search_fanout.py "zapytanie" [--lang pl] [--lang en] [--category general --category news]
                            [--time day|week|month|year] [--limit 20]

Wyszukiwarka (docs/NATYWNIE.md U01, decyzja I14 „najlepsza dostępna”):
- DuckDuckGo przez paczkę ddgs, gdy jest w Pythonie skryptu (kategorie general i news; inne szukają jak general);
- bez paczki ddgs: kod 2 i rada, żeby szukać narzędziem web_search (Hermes sam wybiera najlepszą dostępną wyszukiwarkę).
Wynik: {"query", "wyszukiwarka", "results": [...], "errors": [...]}.
"#;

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
        "surowy_opis": true,
        "prog": "search_fanout.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "query",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--lang"],
                        "lang",
                        "_StoreAction",
                        "str",
                        None,
                        json!([]),
                        None
                    ),
                    akcja_opcji(
                        &["--category"],
                        "category",
                        "_StoreAction",
                        "str",
                        None,
                        json!([]),
                        None
                    ),
                    akcja_opcji(
                        &["--time"],
                        "time_range",
                        "_StoreAction",
                        "str",
                        Some(&["day", "week", "month", "year"][..]),
                        Value::Null,
                        None
                    ),
                    akcja_opcji(
                        &["--limit"],
                        "limit",
                        "_StoreAction",
                        "int",
                        None,
                        json!(25),
                        None
                    )
                ]
            }
        ]
    })
}

/// Uruchamia `search_fanout.py` z argumentami bez nazwy programu (`sys.argv[1:]`); zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "{blad}");
            let _ = err.flush();
            return 1;
        }
    };
    let query = pola
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut wynik = Map::new();
    wynik.insert("query".to_owned(), Value::String(query.to_owned()));
    wynik.insert(
        "error".to_owned(),
        Value::String(BEZ_WYSZUKIWARKI.to_owned()),
    );
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{}", dumps(&Value::Object(wynik), false, false, None));
    let _ = out.flush();
    2
}
