//! Parsowanie JSON z komunikatami błędów jak `json.loads` Pythona (`JSONDecodeError`).

use serde_json::Value;

use jarvo_fundament::blad::Blad;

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

/// `json.loads(tekst)` z błędem `JSONDecodeError` w formacie Pythona.
pub fn parsuj(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    serde_json::from_str(tekst).map_err(|e| blad_json_pythona(e, tekst))
}
