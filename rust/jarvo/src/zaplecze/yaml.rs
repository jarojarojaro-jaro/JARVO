//! Odczyt `plugins.enabled` z `config.yaml` Hermesa wspólnym czytnikiem `jarvo-build` (bez Pythona i PyYAML).
//!
//! Zachowanie jak w `jarvo/zgody_cli.py` z c69cbc2b: błąd składni YAML to `Err("YAMLError")`, a `plugins`
//! będące niepustą wartością inną niż mapa to `Err("AttributeError")` (w Pythonie `.get` na nie-słowniku).

use serde_json::Value;

use jarvo_rdzen::fundament::json::tekst_pythona;

fn prawdziwe(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// Lista wartości `plugins.enabled` z treści `config.yaml`; brak listy albo brak sekcji daje pustą listę.
pub(crate) fn wlaczone_wtyczki(tekst: &str) -> Result<Vec<String>, String> {
    let wartosc = jarvo_build::yaml::parsuj(tekst).map_err(|_| "YAMLError".to_owned())?;
    let Value::Object(cfg) = wartosc else {
        return Ok(Vec::new());
    };
    let plugins = match cfg.get("plugins") {
        Some(v) if prawdziwe(v) => v,
        _ => return Ok(Vec::new()),
    };
    let Value::Object(plugins) = plugins else {
        return Err("AttributeError".to_owned());
    };
    let enabled = match plugins.get("enabled") {
        Some(v) if prawdziwe(v) => v,
        _ => return Ok(Vec::new()),
    };
    let Value::Array(lista) = enabled else {
        return Ok(Vec::new());
    };
    Ok(lista.iter().map(tekst_pythona).collect())
}

#[cfg(test)]
mod testy {
    use super::wlaczone_wtyczki;

    #[test]
    fn czyta_plugins_enabled_z_kotwica_i_merge() {
        let tekst = "baza: &p\n  enabled: [jarvo-zgody, inna]\nplugins:\n  <<: *p\n";
        assert_eq!(
            wlaczone_wtyczki(tekst),
            Ok(vec!["jarvo-zgody".to_owned(), "inna".to_owned()])
        );
    }

    #[test]
    fn flow_i_pythonowe_str() {
        assert_eq!(
            wlaczone_wtyczki("plugins: {enabled: [jarvo-zgody, true, 7, null]}\n"),
            Ok(vec![
                "jarvo-zgody".to_owned(),
                "True".to_owned(),
                "7".to_owned(),
                "None".to_owned()
            ])
        );
    }

    #[test]
    fn bledy_i_puste() {
        assert_eq!(wlaczone_wtyczki("plugins: [a]\n"), Err("AttributeError".to_owned()));
        assert_eq!(wlaczone_wtyczki("plugins:\n  - a\n"), Err("AttributeError".to_owned()));
        assert_eq!(wlaczone_wtyczki("plugins: [\n"), Err("YAMLError".to_owned()));
        assert_eq!(wlaczone_wtyczki("- a\n- b\n"), Ok(Vec::new()));
        assert_eq!(wlaczone_wtyczki("plugins: null\n"), Ok(Vec::new()));
        assert_eq!(wlaczone_wtyczki("plugins: {enabled: tak}\n"), Ok(Vec::new()));
    }
}
