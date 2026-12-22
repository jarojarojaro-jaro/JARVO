//! Operacje zgód w styku `proba-natywny` (cienki przekaz do `crate::zgoda`).

use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::{blad_wartosci, liczba_f64_opcjonalna, logiczna, tekst, tekst_opcjonalny, Blad, Stan};

fn blad_zgody(blad: crate::zgoda::BladZgody) -> Blad {
    match blad {
        crate::zgoda::BladZgody::RozstrzygnietaProsba => {
            ("RozstrzygnietaProsba".to_owned(), String::new())
        }
        crate::zgoda::BladZgody::NieaktualnaProsba => {
            ("NieaktualnaProsba".to_owned(), String::new())
        }
        crate::zgoda::BladZgody::Wartosc(tekst) => ("ValueError".to_owned(), tekst),
        crate::zgoda::BladZgody::Io(tekst) => ("OSError".to_owned(), tekst),
    }
}

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    _stan: &std::sync::Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "zgoda_z_tresci" => {
            let body = tekst_opcjonalny(w, "body")?;
            let mut lista: Vec<String> = crate::zgoda::zgoda_z_tresci(body).into_iter().collect();
            lista.sort();
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }
        "prosba_platnosci" => {
            let tresc = tekst_opcjonalny(w, "tekst")?;
            Ok(match crate::zgoda::prosba_platnosci(tresc) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "niezgodna_platnosc" => {
            let kwota = tekst(w, "kwota")?;
            let etykieta = tekst(w, "etykieta")?;
            Ok(Value::Bool(crate::zgoda::niezgodna_platnosc(kwota, etykieta)))
        }
        "zapisz_zgode_platnosci" => {
            let dane = Path::new(tekst(w, "dane")?);
            let kwota = tekst(w, "kwota")?;
            let odbiorca = tekst(w, "odbiorca")?;
            let zrodlo = tekst(w, "zrodlo")?;
            let teraz = liczba_f64_opcjonalna(w, "teraz")?;
            let prosba_at = liczba_f64_opcjonalna(w, "prosba_at")?;
            let adresat = tekst_opcjonalny(w, "adresat")?.unwrap_or("");
            let odmowa = logiczna(w, "odmowa", false);
            match crate::zgoda::zapisz_zgode_platnosci(
                dane, kwota, odbiorca, zrodlo, teraz, prosba_at, adresat, odmowa,
            ) {
                Ok(m) => Ok(Value::Object(m)),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "zgoda_ze_zrodla" => {
            let dane = Path::new(tekst(w, "dane")?);
            let zrodlo = tekst(w, "zrodlo")?;
            match crate::zgoda::zgoda_ze_zrodla(dane, zrodlo) {
                Ok(Some(m)) => Ok(Value::Object(m)),
                Ok(None) => Ok(Value::Null),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "zgoda_platnosci" => {
            let dane = Path::new(tekst(w, "dane")?);
            let strona = tekst_opcjonalny(w, "strona")?;
            let teraz = liczba_f64_opcjonalna(w, "teraz")?;
            Ok(match crate::zgoda::zgoda_platnosci(dane, strona, teraz) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "zuzyj_zgode_platnosci" => {
            let dane = Path::new(tekst(w, "dane")?);
            let ident = tekst(w, "ident")?;
            let strona = tekst_opcjonalny(w, "strona")?;
            let kto = tekst_opcjonalny(w, "kto")?.unwrap_or("");
            let teraz = liczba_f64_opcjonalna(w, "teraz")?;
            match crate::zgoda::zuzyj_zgode_platnosci(dane, ident, strona, kto, teraz) {
                Ok(v) => Ok(Value::Bool(v)),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "blokada_sejfu" => {
            let dane = Path::new(tekst(w, "dane")?);
            let adres = tekst(w, "adres")?;
            let teraz = liczba_f64_opcjonalna(w, "teraz")?;
            Ok(Value::Bool(match teraz {
                Some(t) => crate::zgoda::blokada_sejfu_o(dane, adres, t),
                None => crate::zgoda::blokada_sejfu(dane, adres),
            }))
        }
        "zgoda_utrwal_katalog" => {
            let plik = Path::new(tekst(w, "plik")?);
            match crate::zgoda::utrwal_katalog(plik) {
                Ok(()) => Ok(Value::Null),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "zgoda_awaria_utrwal" => {
            let awaria = logiczna(w, "awaria", false);
            crate::zgoda::AWARIA_UTRWAL_KATALOGU.store(awaria, Ordering::SeqCst);
            Ok(json!(null))
        }
        "utrwal_katalog" => {
            let plik = Path::new(tekst(w, "plik")?);
            match crate::zgoda::utrwal_katalog(plik) {
                Ok(()) => Ok(Value::Null),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err((rodzaj, tekst)) => {
            if rodzaj == "ValueError" && tekst.is_empty() {
                Err(blad_wartosci("zgoda"))
            } else {
                Err((rodzaj, tekst))
            }
        }
    }
}
