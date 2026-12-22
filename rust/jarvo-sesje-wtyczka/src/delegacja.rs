//! Zapis pełnych celów i kontekstów podagentów (`jarvo-cele.json`, port z `sesje/plugin/__init__.py`).

use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use regex::Regex;
use serde_json::{Map, Value};

pub const PLIK_CELOW_DELEGACJI: &str = "jarvo-cele.json";

static DELEG_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Adeleg_[0-9a-f]{6,32}\z").expect("wzorzec deleg_id"));

/// Sprawdza identyfikator delegacji (`deleg_[0-9a-f]{6,32}`).
pub fn poprawny_id_delegacji(did: &str) -> bool {
    DELEG_ID_RE.is_match(did)
}

fn jako_obiekt(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => serde_json::from_str(s).ok().filter(Value::is_object),
        Value::Object(_) => Some(v.clone()),
        _ => None,
    }
}

fn pole_str(obj: &Map<String, Value>, klucz: &str) -> String {
    match obj.get(klucz) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

/// Buduje treść JSON i zapisuje atomowo `jarvo-cele.json` w katalogu delegacji.
/// Zwraca ścieżkę zapisanego pliku albo `None`, gdy wejście jest niepełne, ID błędne albo brak katalogu.
pub fn zapisz_cele_delegacji<F>(args: &Value, result: &Value, mut live_root: F) -> Option<PathBuf>
where
    F: FnMut() -> Option<PathBuf>,
{
    let dane = jako_obiekt(result)?;
    let args = jako_obiekt(args)?;
    let dane_map = dane.as_object()?;
    let args_map = args.as_object()?;

    let did = pole_str(dane_map, "delegation_id");
    if !poprawny_id_delegacji(&did) {
        return None;
    }
    let katalog = live_root()?.join(did);
    if !katalog.is_dir() {
        return None;
    }

    let zadania: Vec<&Value> = match args_map.get("tasks") {
        Some(Value::Array(arr)) => arr.iter().collect(),
        _ => vec![&args],
    };
    let mut cele = Vec::new();
    for z in zadania {
        if let Value::Object(obj) = z {
            let mut wpis = Map::new();
            wpis.insert("cel".to_owned(), Value::String(pole_str(obj, "goal")));
            wpis.insert("kontekst".to_owned(), Value::String(pole_str(obj, "context")));
            cele.push(Value::Object(wpis));
        }
    }
    if cele.is_empty() {
        return None;
    }

    let mut payload = Map::new();
    payload.insert("zadania".to_owned(), Value::Array(cele));
    let tresc = serde_json::to_string(&Value::Object(payload)).ok()?;
    let plik = katalog.join(PLIK_CELOW_DELEGACJI);
    let tmp = plik.with_extension("tmp");
    fs::write(&tmp, tresc.as_bytes()).ok()?;
    fs::rename(&tmp, &plik).ok()?;
    Some(plik)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn zapisuje_cele_atomowo_i_odrzuca_zle_id() {
        let dir = std::env::temp_dir().join(format!("jarvo-sesje-cele-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("deleg_177dbd37")).unwrap();

        let args = json!({"tasks": [{"goal": "pierwszy", "context": "k1"}, {"goal": "drugi"}]});
        let wynik = json!({"status": "dispatched", "delegation_id": "deleg_177dbd37"});
        let p = zapisz_cele_delegacji(&args, &Value::String(wynik.to_string()), || Some(dir.clone()));
        assert_eq!(p, Some(dir.join("deleg_177dbd37").join(PLIK_CELOW_DELEGACJI)));
        let zapis: Value = serde_json::from_str(&fs::read_to_string(p.unwrap()).unwrap()).unwrap();
        assert_eq!(zapis["zadania"][0]["cel"], "pierwszy");
        assert_eq!(zapis["zadania"][0]["kontekst"], "k1");
        assert_eq!(zapis["zadania"][1]["cel"], "drugi");
        assert_eq!(zapis["zadania"][1]["kontekst"], "");

        assert!(zapisz_cele_delegacji(&args, &json!({"delegation_id": "deleg_zle"}), || Some(dir.clone())).is_none());
        assert!(
            zapisz_cele_delegacji(&args, &json!({"delegation_id": "deleg_aaaaaa11"}), || Some(dir.clone())).is_none()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
