//! Zapis wartości pól strony animacji do `parametry.json` obok niej. Schemat pól i ich sprawdzenie są w `linki`.

use std::fs;
use std::path::Path;

use jarvo_fundament::json::dumps;
use jarvo_wideo::edytor::zamien;
use serde_json::{Map, Value};

use crate::linki::{self, PARAMETRY, schemat, wartosc};

#[derive(Debug)]
pub(crate) enum BladAnim {
    Param(String),
    Wewnetrzny,
}

impl From<linki::BladAnim> for BladAnim {
    fn from(e: linki::BladAnim) -> Self {
        match e {
            // zły tekst zamiast liczby w samym pliku to błąd serwera, nie wartości z edytora
            linki::BladAnim::Param(m) if !m.starts_with("could not convert string to float") => Self::Param(m),
            _ => Self::Wewnetrzny,
        }
    }
}

pub(crate) fn zapisz(anim: &Path, wartosci: &Value) -> Result<(), BladAnim> {
    let rodzic = anim.parent().unwrap_or_else(|| Path::new("."));
    let f = rodzic.join(PARAMETRY);
    let tekst = fs::read_to_string(&f).map_err(|_| BladAnim::Wewnetrzny)?;
    let mut data: Value = serde_json::from_str(&tekst).map_err(|_| BladAnim::Wewnetrzny)?;
    let pola = schemat(&data)?;
    let Some(wartosci) = wartosci.as_object().filter(|w| !w.is_empty()) else {
        return Err(BladAnim::Param("brak wartości do zapisania".to_owned()));
    };
    let pole = |k: &str| {
        let pola = pola.as_array().into_iter().flatten();
        pola.filter_map(Value::as_object).find(|p| p["klucz"] == k)
    };
    let mut nieznane: Vec<&str> = wartosci
        .keys()
        .map(String::as_str)
        .filter(|k| pole(k).is_none())
        .collect();
    nieznane.sort_unstable();
    if !nieznane.is_empty() {
        return Err(BladAnim::Param(format!("nieznane pola: {}", nieznane.join(", "))));
    }
    let mut nowe: Map<String, Value> = Map::new();
    for (k, v) in wartosci {
        if let Some(p) = pole(k) {
            nowe.insert(k.clone(), wartosc(p, Some(v))?);
        }
    }
    for s in data["pola"].as_array_mut().into_iter().flatten() {
        if let Some(w) = s["klucz"].as_str().and_then(|k| nowe.get(k)) {
            s["wartosc"] = w.clone();
        }
    }
    let nazwa = jarvo_fundament::sciezka::nazwa_path(&f);
    let tmp = rodzic.join(format!(".{nazwa}.part"));
    let tresc = format!("{}\n", dumps(&data, false, false, Some(1)));
    fs::write(&tmp, tresc.as_bytes()).map_err(|_| BladAnim::Wewnetrzny)?;
    zamien(&tmp, &f).map_err(|_| {
        let _ = fs::remove_file(&tmp);
        BladAnim::Wewnetrzny
    })?;
    schemat(&data)?;
    Ok(())
}
