//! Okna i nazwy kont z `hq/plugin/limity.py` potrzebne w `sesje_omp` (`_procent`, `OKNA`, `NAZWY`).

use serde_json::{Map, Value};

/// Okna konta w kolejności pokazywania.
pub(crate) const OKNA: [&str; 2] = ["5h", "7d"];

/// Nazwy dostawców w panelu i w linii modelu.
pub(crate) const NAZWY: [(&str, &str); 10] = [
    ("anthropic", "Claude"),
    ("commandcode", "Command Code"),
    ("openai-codex", "ChatGPT"),
    ("google-antigravity", "Antigravity"),
    ("openrouter", "OpenRouter"),
    ("openai", "OpenAI"),
    ("deepseek", "DeepSeek"),
    ("xai", "Grok"),
    ("gemini", "Gemini"),
    ("nous", "Nous Portal"),
];

/// Mapa `NAZWY` jako obiekt JSON.
pub(crate) fn nazwy_json() -> Value {
    let mut mapa = Map::new();
    for (k, v) in NAZWY {
        mapa.insert(k.to_owned(), Value::String(v.to_owned()));
    }
    Value::Object(mapa)
}

/// `isinstance(x, (int, float))` z Pythona: bool też jest liczbą (1/0).
fn liczba_py(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

/// `_procent(amount)`: procent zużycia okna (0..100, zaokrąglony do 0,1) z `usedFraction` albo `used`/`limit`.
pub(crate) fn procent(amount: &Value) -> Option<f64> {
    let mapa = amount.as_object()?;
    if let Some(frakcja) = mapa.get("usedFraction").and_then(liczba_py) {
        return Some(round1(frakcja.clamp(0.0, 1.0) * 100.0));
    }
    let uzyte = mapa.get("used").and_then(liczba_py)?;
    let limit = mapa.get("limit").and_then(liczba_py)?;
    if limit > 0.0 {
        return Some(round1((uzyte / limit).clamp(0.0, 1.0) * 100.0));
    }
    None
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn procent_z_frakcji_i_liczb() {
        assert_eq!(procent(&json!({"usedFraction": 0.456})), Some(45.6));
        assert_eq!(procent(&json!({"usedFraction": 2})), Some(100.0));
        assert_eq!(procent(&json!({"used": 3, "limit": 4})), Some(75.0));
        assert_eq!(procent(&json!({"used": 3, "limit": 0})), None);
        assert_eq!(procent(&json!({})), None);
    }
}
