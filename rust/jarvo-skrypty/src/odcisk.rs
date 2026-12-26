//! Natywne wejście `jarvo skrypt odcisk`: odcisk wersji plików pod zgodę A2.
//!
//! Logika odcisku jest w `jarvo_narzedzia::scripts_odcisk`, argumenty parsuje
//! `jarvo_argumenty::parsuj_skrypt`. Ten moduł wypisuje te same teksty na stdout i stderr oraz
//! zwraca kod wyjścia jak oryginalny skrypt; `prog` to `jarvo skrypt odcisk`.

use crate::evals_wyniki::{akcja_pomocy, wypisz_stderr, wypisz_stdout};
use std::ffi::OsStr;
use std::io::{self};
use std::path::PathBuf;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::scripts_odcisk as rdzen;
use jarvo_fundament::system;
use serde_json::{Value, json};

pub(crate) fn nazwa_wyjatku(blad: &Blad) -> String {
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

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt odcisk",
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

/// Uruchamia `jarvo skrypt odcisk` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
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
    let sprawdz = pola.get("sprawdz").and_then(Value::as_str);
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let (wynik, n) = match rdzen::odcisk_z_przerwaniem(&sciezki, &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => return wypisz_blad_odcisku(blad),
    };
    if let Some(sprawdz) = sprawdz {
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
            "✗ odcisk {wynik} ≠ „{sprawdz}” ze zgody: pliki zmieniły się po zgodzie, potrzebna nowa zgoda\n"
        ));
        return 1;
    }
    wypisz_stdout(&format!("odcisk: {wynik} ({n} plików)\n"));
    0
}

#[cfg(test)]
mod testy {
    use super::{rdzen, uruchom};

    #[test]
    fn pusty_odcisk_ze_zgody_nie_jest_zgoda() {
        let kat = tempfile::tempdir().unwrap();
        let plik = kat.path().join("strona.html");
        std::fs::write(&plik, "<p>wersja po zgodzie</p>").unwrap();
        let plik = plik.to_string_lossy().into_owned();
        let arg = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(uruchom(&arg(&[&plik])), 0, "bez --sprawdz skrypt tylko wypisuje odcisk");
        assert_eq!(uruchom(&arg(&[&plik, "--sprawdz", ""])), 1, "pusta zgoda niczego nie potwierdza");
        assert_eq!(uruchom(&arg(&[&plik, "--sprawdz", "   "])), 1);
        assert_eq!(uruchom(&arg(&[&plik, "--sprawdz", "000000000000"])), 1);
        // zgoda przepisana ręcznie: wielkie litery i spacje wokół to ten sam odcisk
        let (odcisk, _) = rdzen::odcisk_z_przerwaniem(&[plik.clone().into()], &mut || Ok(())).unwrap();
        let ze_zgody = format!("  {}  ", odcisk.to_uppercase());
        assert_eq!(uruchom(&arg(&[&plik, "--sprawdz", &ze_zgody])), 0);
    }
}
