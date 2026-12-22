//! Natywne wejście skryptu `odcisk.py`: odcisk wersji plików pod zgodę A2.
//!
//! Logika odcisku jest w `jarvo_narzedzia::scripts_odcisk`, argumenty parsuje
//! `jarvo_argumenty::parsuj_skrypt`. Ten moduł wypisuje te same teksty na stdout i stderr oraz
//! zwraca kod wyjścia jak oryginalny skrypt; `prog` to `odcisk.py`.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::scripts_odcisk as rdzen;
use jarvo_fundament::system;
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

#[cfg(unix)]
fn kody_os(s: &OsStr) -> Vec<u32> {
    use std::os::unix::ffi::OsStrExt;

    s.as_bytes()
        .utf8_chunks()
        .flat_map(|czesc| {
            czesc.valid()
                .chars()
                .map(u32::from)
                .chain(czesc.invalid().iter().map(|&b| 0xdc00 + u32::from(b)))
        })
        .collect()
}

#[cfg(windows)]
fn kody_os(s: &OsStr) -> Vec<u32> {
    use std::os::windows::ffi::OsStrExt;

    char::decode_utf16(s.encode_wide())
        .map(|c| match c {
            Ok(c) => u32::from(c),
            Err(e) => u32::from(e.unpaired_surrogate()),
        })
        .collect()
}

fn znak_surowy(kod: u32) -> String {
    if (0xd800..=0xdfff).contains(&kod) {
        format!("\\u{kod:04x}")
    } else {
        char::from_u32(kod).map(|c| c.to_string()).unwrap_or_default()
    }
}

fn komunikat_kodowania(tekst: &OsStr, start: usize, koniec: usize) -> String {
    if koniec == start + 1 {
        let kod = kody_os(tekst).get(start).copied().unwrap_or(0);
        format!(
            "'utf-8' codec can't encode character '{}' in position {start}: surrogates not allowed",
            znak_surowy(kod)
        )
    } else {
        format!(
            "'utf-8' codec can't encode characters in position {start}-{}: surrogates not allowed",
            koniec.saturating_sub(1)
        )
    }
}

fn wypisz_blad_odcisku(blad: rdzen::BladOdcisku) -> i32 {
    match blad {
        rdzen::BladOdcisku::Rdzen(blad) => wypisz_traceback(&blad),
        rdzen::BladOdcisku::Kodowanie { tekst, start, koniec } => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  UnicodeEncodeError: {}\n",
                komunikat_kodowania(&tekst, start, koniec)
            ));
            1
        }
    }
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
        "surowy_opis": true,
        "prog": "odcisk.py",
        "opis": rdzen::DOKUMENTACJA,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "sciezki",
                    "nargs": "+",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": "pliki albo katalogi objęte zgodą",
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
                    {
                        "flagi": ["--sprawdz"],
                        "dest": "sprawdz",
                        "nargs": null,
                        "metavar": "ODCISK",
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "odcisk z zgody: kod 0 = ta sama wersja, 1 = pliki się zmieniły",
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

/// Uruchamia `odcisk.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => return wypisz_traceback(&blad),
    };
    let sciezki: Vec<PathBuf> = pola
        .get("sciezki")
        .and_then(Value::as_array)
        .map(|lista| {
            lista
                .iter()
                .filter_map(Value::as_str)
                .map(|s| system::pathlib(OsStr::new(s)))
                .collect()
        })
        .unwrap_or_default();
    let sprawdz = pola.get("sprawdz").and_then(Value::as_str).unwrap_or("");
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let (wynik, n) = match rdzen::odcisk_z_przerwaniem(&sciezki, &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => return wypisz_blad_odcisku(blad),
    };
    if !sprawdz.is_empty() {
        let porownanie: String = system::py_strip(sprawdz)
            .to_lowercase()
            .chars()
            .take(rdzen::DLUGOSC)
            .collect();
        if wynik == porownanie {
            wypisz_stdout(&format!(
                "✓ odcisk {wynik} zgodny ze zgodą ({n} plików)\n"
            ));
            return 0;
        }
        wypisz_stdout(&format!(
            "✗ odcisk {wynik} ≠ {sprawdz} ze zgody: pliki zmieniły się po zgodzie, potrzebna nowa zgoda\n"
        ));
        return 1;
    }
    wypisz_stdout(&format!("odcisk: {wynik} ({n} plików)\n"));
    0
}
