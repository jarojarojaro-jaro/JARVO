//! Pomoc i parsowanie delegowanych poleceń `serwis` i `komputer` bez Pythona.
//!
//! Opisy parserów argparse (Python 3.13) są w `delegowane.json` (dostarczany przy integracji):
//! obiekt `{serwis: parser, komputer: parser}` w tym samym schemacie co `parser.json`.
//! Rozpoznawanie opcji, pomoc i błędy robi `parsuj_parser` z `lib.rs`.

use std::sync::LazyLock;

use serde_json::Value;

use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::cli::WynikParsowania;

static PARSERY: LazyLock<Result<Value, String>> =
    LazyLock::new(|| serde_json::from_str::<Value>(include_str!("delegowane.json")).map_err(|e| e.to_string()));

fn schemat() -> Result<&'static Value, Blad> {
    match &*PARSERY {
        Ok(v) => Ok(v),
        Err(e) => Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("delegowane.json: {e}"))),
    }
}

fn parser_dla(polecenie: &str) -> Result<&'static Value, Blad> {
    let schemat = schemat()?;
    schemat
        .get(polecenie)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("delegowane.json: brak parsera {polecenie}")))
}

fn wypisz_blad(blad: &Blad) {
    crate::wypisz_blad_tekst(&format!("{blad}\n"));
}

/// Parsowanie argumentów delegowanego polecenia (`serwis` albo `komputer`) jak `parse_known_args`.
/// `argv` to argumenty po nazwie polecenia; pola są w `Argumenty::pola`.
pub fn parsuj(polecenie: &str, argv: &[String]) -> Result<WynikParsowania, Blad> {
    let parser = parser_dla(polecenie)?;
    match crate::parsuj_parser(parser, argv) {
        Ok((pola, reszta)) => Ok(WynikParsowania::Ok {
            argumenty: Box::new(crate::Argumenty {
                pola: Value::Object(pola),
            }),
            reszta,
        }),
        Err(crate::Przerwanie::Wyjscie(kod)) => Ok(WynikParsowania::SystemExit(Some(kod))),
        Err(crate::Przerwanie::Blad(blad)) => Err(blad),
    }
}

/// Parsowanie argumentów `jarvo serwis` (bez nazwy polecenia).
pub fn parsuj_serwis(argv: &[String]) -> Result<WynikParsowania, Blad> {
    parsuj("serwis", argv)
}

/// Parsowanie argumentów `jarvo komputer` (bez nazwy polecenia).
pub fn parsuj_komputer(argv: &[String]) -> Result<WynikParsowania, Blad> {
    parsuj("komputer", argv)
}

/// Pomoc i błędy `serwis`/`komputer` jak `parse_args` z argparse 3.13.
/// `argv` zawiera nazwę polecenia. `Some(kod)` to wypisana pomoc albo błąd,
/// `None` to poprawna komenda do dalszego wykonania.
pub fn pomoc(argv: &[String]) -> Option<i32> {
    let polecenie = argv.first()?.as_str();
    if !matches!(polecenie, "serwis" | "komputer") {
        return None;
    }
    let parser = match parser_dla(polecenie) {
        Ok(parser) => parser,
        Err(blad) => {
            wypisz_blad(&blad);
            return Some(2);
        }
    };
    let (pola, reszta) = match crate::parsuj_parser(parser, &argv[1..]) {
        Ok(wynik) => wynik,
        Err(crate::Przerwanie::Wyjscie(kod)) => return Some(kod),
        Err(crate::Przerwanie::Blad(blad)) => {
            wypisz_blad(&blad);
            return Some(2);
        }
    };
    if !reszta.is_empty() {
        let tekst = format!("nieznane argumenty: {}", reszta.join(" "));
        crate::wypisz_blad_tekst(&crate::pomoc::blad(parser, &tekst));
        return Some(2);
    }
    if polecenie == "komputer" && pola.get("akcja").and_then(Value::as_str).is_none() {
        crate::wypisz_tekst(&crate::pomoc::pomoc(parser));
        return Some(2);
    }
    None
}
