//! Proces Pythona Hermesa przy budowie floty: jeden wybór interpretera z jego checkoutu/venvu i importu jego repo
//! (`PYTHONPATH`), wspólny dla API crona, skanera skilli i metadanych wzorców zgód.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

use jarvo_rdzen::fundament::proces::tekst as tekst_procesu;
use jarvo_rdzen::srodowisko;
use jarvo_rdzen::system;

use crate::util::{BladBudowy, Wynik, jako_tekst, wyjscie};

/// Kod Pythona czytający z `approval.detection.patterns` tylko metadane do JSON: opisy `DANGEROUS_PATTERNS`
/// (bez wyrażeń), klucze `_REMOVED_PATTERN_KEY_ALIASES` i nazwy z listami `_READ_TOOL_EXEC_FLAGS`.
pub const METADANE_WZORCOW: &str = r#"
import json
from approval.detection import patterns as d
print(json.dumps({
    "dangerous_patterns": [opis for _, opis in d.DANGEROUS_PATTERNS],
    "removed_pattern_key_aliases": list(getattr(d, "_REMOVED_PATTERN_KEY_ALIASES", {})),
    "read_tool_exec_flags": [[n, list(fl)] for n, fl in getattr(d, "_READ_TOOL_EXEC_FLAGS", {}).items()],
}))
"#;

/// Uruchamia kod w Pythonie Hermesa. Interpreter to `JARVO_HERMES_PYTHON` z otoczenia, a bez niego Python
/// venvu checkoutu (`srodowisko::hermes_python`); nigdy Python z PATH. `PYTHONPATH` dostaje checkout Hermesa
/// na początku (jak w oryginale), a `przygotuj` ustawia argumenty i zmienne konkretnego wywołania.
pub fn uruchom_python_hermesa(
    hermes_src: &Path,
    kod: &str,
    kontekst: &str,
    przygotuj: impl FnOnce(&mut Command),
) -> Wynik<Output> {
    let python = wybierz_python_hermesa(hermes_src, kontekst)?;
    let separator = if cfg!(windows) { ';' } else { ':' };
    let stare = std::env::var("PYTHONPATH").unwrap_or_default();
    let mut cmd = Command::new(&python);
    cmd.env(
        "PYTHONPATH",
        format!("{}{separator}{stare}", hermes_src.to_string_lossy()),
    );
    cmd.arg("-c").arg(kod);
    przygotuj(&mut cmd);
    cmd.output().map_err(|e| {
        BladBudowy::SystemExit(format!(
            "{kontekst}: Python Hermesa nie działa ({}): {e}",
            python.display()
        ))
    })
}

fn wybierz_python_hermesa(hermes_src: &Path, kontekst: &str) -> Wynik<PathBuf> {
    if let Some(py) = std::env::var_os("JARVO_HERMES_PYTHON").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(py));
    }
    let venv = srodowisko::hermes_python(hermes_src);
    if venv.is_file() {
        return Ok(venv);
    }
    wyjscie(format!(
        "{kontekst}: brak Pythona Hermesa ({}); ustaw JARVO_HERMES_PYTHON albo zainstaluj środowisko Hermesa",
        venv.display()
    ))
}

/// Składa klucze groźnych wzorców z metadanych JSON w kolejności oryginału: opisy `DANGEROUS_PATTERNS`,
/// klucze `_REMOVED_PATTERN_KEY_ALIASES`, dwa stałe klucze bramy, a na końcu flagi `_READ_TOOL_EXEC_FLAGS`
/// (narzędzia w kolejności, flagi posortowane); duplikaty usuwa, zostawiając pierwsze wystąpienie.
pub fn klucze_z_metadanych(dane: &Value) -> Vec<String> {
    let mut klucze: Vec<String> = Vec::new();
    let mut dodaj = |k: String| {
        if !klucze.contains(&k) {
            klucze.push(k);
        }
    };
    if let Some(Value::Array(lista)) = dane.get("dangerous_patterns") {
        for opis in lista {
            dodaj(jako_tekst(opis));
        }
    }
    if let Some(Value::Array(lista)) = dane.get("removed_pattern_key_aliases") {
        for alias in lista {
            dodaj(jako_tekst(alias));
        }
    }
    dodaj("shell command via -c/-lc flag".to_owned());
    dodaj("execute_code".to_owned());
    if let Some(Value::Array(narzedzia)) = dane.get("read_tool_exec_flags") {
        for wpis in narzedzia {
            let Some(para) = wpis.as_array() else {
                continue;
            };
            let (Some(nazwa), Some(flagi)) = (para.first(), para.get(1)) else {
                continue;
            };
            let nazwa = jako_tekst(nazwa);
            let mut flagi: Vec<String> = match flagi {
                Value::Array(lista) => lista.iter().map(jako_tekst).collect(),
                Value::String(s) => s.chars().map(|c| c.to_string()).collect(),
                _ => Vec::new(),
            };
            flagi.sort();
            for flaga in flagi {
                dodaj(format!("arbitrary program execution via {nazwa} {flaga}"));
            }
        }
    }
    klucze
}

/// Klucze groźnych wzorców terminala z `approval/detection/patterns.py` Hermesa przez jego własny Python.
pub fn klucze_wzorcow(hermes_src: Option<&Path>) -> Wynik<Vec<String>> {
    let Some(src) = hermes_src else {
        return Ok(Vec::new());
    };
    let wynik = uruchom_python_hermesa(src, METADANE_WZORCOW, "Wzorce zgód Hermesa", |_| {})?;
    if !wynik.status.success() {
        let stderr = tekst_procesu(&wynik.stderr);
        return wyjscie(format!(
            "Wzorce zgód Hermesa: nie czytam approval/detection/patterns.py:\n{stderr}"
        ));
    }
    let stdout = tekst_procesu(&wynik.stdout);
    let dane: Value = serde_json::from_str(system::py_strip(&stdout)).map_err(|e| {
        BladBudowy::SystemExit(format!(
            "Wzorce zgód Hermesa: nie czytam approval/detection/patterns.py:\nzły JSON metadanych: {e}"
        ))
    })?;
    Ok(klucze_z_metadanych(&dane))
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn klucze_z_metadanych_aliasy_i_kolejnosc() {
        let dane = json!({
            "dangerous_patterns": [
                "script execution via heredoc",
                "recursive delete",
                "script execution via -e/-c flag",
                "recursive delete"
            ],
            "removed_pattern_key_aliases": [
                "python -c",
                "recursive delete",
                "python <<EOF"
            ],
            "read_tool_exec_flags": [
                ["python", ["-m", "-c", "-c"]],
                ["node", ["-p", "-e"]],
                ["python", ["-z", "-a"]]
            ]
        });
        assert_eq!(
            klucze_z_metadanych(&dane),
            vec![
                "script execution via heredoc",
                "recursive delete",
                "script execution via -e/-c flag",
                "python -c",
                "python <<EOF",
                "shell command via -c/-lc flag",
                "execute_code",
                "arbitrary program execution via python -c",
                "arbitrary program execution via python -m",
                "arbitrary program execution via node -e",
                "arbitrary program execution via node -p",
                "arbitrary program execution via python -a",
                "arbitrary program execution via python -z",
            ]
        );
    }

    #[test]
    fn klucze_z_metadanych_brak_aliasow_i_flag() {
        let dane = json!({"dangerous_patterns": ["recursive delete"]});
        assert_eq!(
            klucze_z_metadanych(&dane),
            vec![
                "recursive delete",
                "shell command via -c/-lc flag",
                "execute_code",
            ]
        );
    }
}
