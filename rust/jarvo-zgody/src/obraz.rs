//! Obraz z narzędzi MCP i ciągłość tury: port `zgody/plugin/obraz.py` i `zgody/plugin/ciaglosc.py`
//! (c69cbc2b, bez zmian do 15860eb5), bez PyO3. Konwersję Pillow i bramkę modelu liczy cienki styk
//! Pythona przez `crate::wywolaj`; decyzje, kolejność sprawdzeń i teksty jak w oryginale.

use std::ffi::OsStr;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system;

use crate::wywolaj;

// ------------------------------------------------------------------------------------------------ obraz z MCP

pub(crate) const PREFIKS_MCP: &str = "mcp__";
pub(crate) const DLUZSZY_BOK: usize = 1280;
pub(crate) const JAKOSC_JPEG: usize = 80;
pub(crate) const MAKS_OBRAZOW: usize = 2;
pub(crate) const MAKS_BAJTOW: u64 = 8 * 1024 * 1024;

static MEDIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^MEDIA:(\S[^\n]*?\.(?:jpe?g|png|webp))[ \t]*$").expect("wzór MEDIA"));

/// Ta sama bramka co zrzut `computer_use` (False = model główny dostaje opis z modelu pomocniczego).
pub(crate) fn obraz_natywny() -> bool {
    match wywolaj("obraz_natywny", json!([])) {
        Value::Bool(b) => b,
        _ => false,
    }
}

/// Plik obrazu jako `data:image/jpeg;base64,...` (dłuższy bok najwyżej `dluzszy_bok`); None, gdy się nie da.
pub(crate) fn jpeg_data_url(sciezka: &str, dluzszy_bok: usize) -> Option<String> {
    let p = system::pathlib(OsStr::new(sciezka));
    let meta = std::fs::metadata(&p).ok()?;
    if !meta.is_file() || meta.len() > MAKS_BAJTOW {
        return None;
    }
    let sciezka = tekst_sciezki(&p);
    match wywolaj("jpeg", json!([sciezka, dluzszy_bok, JAKOSC_JPEG])) {
        Value::String(url) => Some(url),
        _ => None,
    }
}

/// Wynik narzędzia MCP (JSON `{"result": "...MEDIA:<plik>..."}`) jako koperta `_multimodal`; None bez obrazu.
pub(crate) fn koperta(wynik: &Value) -> Option<Value> {
    let wynik_tekst = match wynik {
        Value::String(s) => s,
        _ => return None,
    };
    if !wynik_tekst.contains("MEDIA:") {
        return None;
    }
    let dane: Value = serde_json::from_str(wynik_tekst).ok()?;
    let tekst = match dane.get("result") {
        Some(Value::String(s)) => s,
        _ => return None,
    };
    let mut obrazy: Vec<String> = Vec::new();
    for m in MEDIA.captures_iter(tekst) {
        let Some(sciezka) = m.get(1) else {
            continue;
        };
        let sciezka = system::py_strip(sciezka.as_str());
        if let Some(url) = jpeg_data_url(sciezka, DLUZSZY_BOK) {
            obrazy.push(url);
        }
    }
    if obrazy.is_empty() {
        return None;
    }
    obrazy.truncate(MAKS_OBRAZOW);
    let mut tresc = Vec::with_capacity(1 + obrazy.len());
    tresc.push(json!({"type": "text", "text": tekst}));
    for url in &obrazy {
        tresc.push(json!({"type": "image_url", "image_url": {"url": url}}));
    }
    let liczba = obrazy.len();
    Some(json!({
        "_multimodal": true,
        "content": tresc,
        "text_summary": wynik_tekst,
        "meta": {"jarvo_obraz": liczba, "native_vision": true}
    }))
}

/// Middleware `tool_execution`: wynik narzędzia MCP z obrazem jako koperta `_multimodal` dla modelu z obrazem.
/// Oddaje kopertę albo None (wtedy styk Pythona zwraca wynik bez zmian).
pub(crate) fn obraz_mcp(tool_name: &str, wynik: &Value) -> Option<Value> {
    if !tool_name.starts_with(PREFIKS_MCP) {
        return None;
    }
    let tekst = match wynik {
        Value::String(s) => s,
        _ => return None,
    };
    if !tekst.contains("MEDIA:") {
        return None;
    }
    if !obraz_natywny() {
        return None;
    }
    koperta(wynik)
}

// ------------------------------------------------------------------------------------------------ ciągłość tury

pub(crate) const ZNACZNIK: &str = "_jarvo_ciaglosc";
pub(crate) const OSTATNIE: usize = 5;

/// Decyzja `finish_text_response`: samo rozumowanie w trakcie pracy idzie drabiną pustej odpowiedzi
/// (`samo_rozumowanie` i `w_trakcie_pracy` z `ciaglosc.py`). Słownik: `finish_reason`, `content`,
/// `tool_calls` (bool), `role` (lista ostatnich ról).
pub(crate) fn kontynuuj(dane: &Value) -> bool {
    let Some(obj) = dane.as_object() else {
        return false;
    };
    if obj.get("finish_reason").and_then(Value::as_str) != Some("stop") {
        return false;
    }
    if obj.get("tool_calls").is_some_and(prawdziwa) {
        return false;
    }
    let pusta_tresc = match obj.get("content") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => system::py_strip(s).is_empty(),
        _ => false,
    };
    if !pusta_tresc {
        return false;
    }
    let Some(role) = obj.get("role").and_then(Value::as_array) else {
        return false;
    };
    let poczatek = role.len().saturating_sub(OSTATNIE);
    role[poczatek..]
        .iter()
        .any(|r| matches!(r, Value::String(s) if s == "tool"))
}
