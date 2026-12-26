//! Proces Pythona Hermesa przy budowie floty: jeden wybór interpretera z jego checkoutu/venvu i importu jego repo
//! (`PYTHONPATH`), wspólny dla API crona, skanera skilli i metadanych wzorców zgód. Proces dostaje środowisko
//! budowy (`util::Env`), nie stan globalny.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

use jarvo_fundament::proces::tekst as tekst_procesu;
use jarvo_fundament::system;
use jarvo_logika_instalacji::srodowisko;

use crate::util::{self, BladBudowy, Env, Wynik, jako_tekst, wyjscie};

/// Kod Pythona czytający z `approval.detection.patterns` tylko metadane do JSON: opisy `DANGEROUS_PATTERNS`
/// (bez wyrażeń), klucze `_REMOVED_PATTERN_KEY_ALIASES` i nazwy z listami `_READ_TOOL_EXEC_FLAGS`.
pub(crate) const METADANE_WZORCOW: &str = r#"
import json
from approval.detection import patterns as d
print(json.dumps({
    "dangerous_patterns": [opis for _, opis in d.DANGEROUS_PATTERNS],
    "removed_pattern_key_aliases": list(getattr(d, "_REMOVED_PATTERN_KEY_ALIASES", {})),
    "manual_only": sorted(getattr(d, "SMART_MANUAL_ONLY_DESCRIPTIONS", ())),
    "inne": [getattr(d, n) for n in sorted(dir(d)) if n.endswith("_DESCRIPTION") and isinstance(getattr(d, n), str)],
    "read_tool_exec_flags": [[n, list(fl)] for n, fl in getattr(d, "_READ_TOOL_EXEC_FLAGS", {}).items()],
}))
"#;

/// Uruchamia kod w Pythonie Hermesa w środowisku budowy `env` (z `jarvo_build::wykonaj`, nie ze stanu
/// globalnego). Interpreter to `JARVO_HERMES_PYTHON` z `env` (istniejący plik z pełną ścieżką), a bez niego Python
/// venvu checkoutu (`srodowisko::hermes_python`); nigdy Python z PATH. Proces dostaje wyłącznie pary z `env` oraz
/// jawnie ustawiony `PYTHONPATH` z checkoutem Hermesa na początku (jak w oryginale) i `-P -X utf8`; `przygotuj`
/// ustawia argumenty i zmienne konkretnego wywołania.
pub(crate) fn uruchom_python_hermesa(
    env: &Env,
    hermes_src: &Path,
    kod: &str,
    kontekst: &str,
    przygotuj: impl FnOnce(&mut Command),
) -> Wynik<Output> {
    let python = wybierz_python_hermesa(env, hermes_src, kontekst)?;
    let mut cmd = polecenie_hermesa(env, hermes_src, &python, kod);
    przygotuj(&mut cmd);
    util::wyjscie_w_limicie(&mut cmd, util::CZAS_PROCESU).map_err(|e| {
        BladBudowy::SystemExit(format!(
            "{kontekst}: Python Hermesa nie działa ({}): {e}",
            python.display()
        ))
    })
}

/// Polecenie procesu Hermesa: po `env_clear` tylko pary z `env`, jawny `PYTHONPATH` z checkoutem Hermesa
/// i `-P -X utf8 -c <kod>`.
fn polecenie_hermesa(env: &Env, hermes_src: &Path, python: &Path, kod: &str) -> Command {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let stare = env.get("PYTHONPATH").unwrap_or("");
    let mut cmd = Command::new(python);
    cmd.env_clear();
    for (klucz, wartosc) in env.iter() {
        cmd.env(klucz, wartosc);
    }
    cmd.env(
        "PYTHONPATH",
        format!("{}{separator}{stare}", hermes_src.to_string_lossy()),
    );
    cmd.args(["-P", "-X", "utf8", "-c", kod]);
    cmd
}

fn wybierz_python_hermesa(env: &Env, hermes_src: &Path, kontekst: &str) -> Wynik<PathBuf> {
    if let Some(py) = env.get("JARVO_HERMES_PYTHON").filter(|v| !v.is_empty()) {
        let sciezka = PathBuf::from(py);
        if sciezka.is_file() && sciezka.is_absolute() {
            return Ok(sciezka);
        }
        return wyjscie(format!(
            "{kontekst}: Python Hermesa z JARVO_HERMES_PYTHON musi być istniejącym plikiem z pełną ścieżką, nie nazwą z PATH ({})",
            sciezka.display()
        ));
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
/// klucze `_REMOVED_PATTERN_KEY_ALIASES`, opisy `SMART_MANUAL_ONLY_DESCRIPTIONS`, stałe `*_DESCRIPTION`, dwa stałe klucze bramy, a na końcu flagi `_READ_TOOL_EXEC_FLAGS`
/// (narzędzia w kolejności, flagi posortowane); duplikaty usuwa, zostawiając pierwsze wystąpienie.
pub(crate) fn klucze_z_metadanych(dane: &Value) -> Vec<String> {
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
    if let Some(Value::Array(lista)) = dane.get("manual_only") {
        for opis in lista {
            dodaj(jako_tekst(opis));
        }
    }
    if let Some(Value::Array(lista)) = dane.get("inne") {
        for opis in lista {
            dodaj(jako_tekst(opis));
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
pub(crate) fn klucze_wzorcow(env: &Env, hermes_src: Option<&Path>) -> Wynik<Vec<String>> {
    let Some(src) = hermes_src else {
        return Ok(Vec::new());
    };
    let wynik = uruchom_python_hermesa(env, src, METADANE_WZORCOW, "Wzorce zgód Hermesa", |_| {})?;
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
    use std::collections::HashMap;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use serde_json::json;

    static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

    struct KatalogTymczasowy(PathBuf);

    impl Drop for KatalogTymczasowy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn katalog_tymczasowy() -> KatalogTymczasowy {
        let n = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let katalog = std::env::temp_dir().join(format!("jarvo-build-hermes-{}-{n}", std::process::id()));
        fs::create_dir(&katalog).expect("katalog tymczasowy testu");
        KatalogTymczasowy(katalog)
    }

    fn zmienne_polecenia(cmd: &Command) -> HashMap<String, String> {
        cmd.get_envs()
            .filter_map(|(k, v)| v.map(|v| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())))
            .collect()
    }

    #[test]
    fn wybor_pythona_i_srodowisko_z_env_obcy_pythonpath() {
        let tmp = katalog_tymczasowy();
        let hermes_src = tmp.0.join("hermes");
        fs::create_dir_all(&hermes_src).unwrap();
        let python = tmp.0.join("bin").join("python");
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        let python_tekst = python.to_string_lossy().into_owned();
        let env = Env::z_par(&[
            ("JARVO_HERMES_PYTHON".to_owned(), python_tekst.clone()),
            ("PYTHONPATH".to_owned(), "/obcy/pythonpath".to_owned()),
            ("PATH".to_owned(), "/nie/ma".to_owned()),
            ("INNA".to_owned(), "wartosc".to_owned()),
        ]);
        let wybrany = wybierz_python_hermesa(&env, &hermes_src, "test").unwrap();
        assert_eq!(wybrany, python);
        let cmd = polecenie_hermesa(&env, &hermes_src, &wybrany, "print(1)");
        assert_eq!(cmd.get_program(), python.as_os_str());
        let argumenty: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            argumenty,
            vec![
                "-P".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                "-c".to_owned(),
                "print(1)".to_owned(),
            ]
        );
        let zmienne = zmienne_polecenia(&cmd);
        assert_eq!(zmienne.len(), 4);
        let separator = if cfg!(windows) { ';' } else { ':' };
        let oczekiwany_pythonpath = format!("{}{separator}/obcy/pythonpath", hermes_src.to_string_lossy());
        assert_eq!(
            zmienne.get("PYTHONPATH").map(String::as_str),
            Some(oczekiwany_pythonpath.as_str())
        );
        assert_eq!(
            zmienne.get("JARVO_HERMES_PYTHON").map(String::as_str),
            Some(python_tekst.as_str())
        );
        assert_eq!(zmienne.get("PATH").map(String::as_str), Some("/nie/ma"));
        assert_eq!(zmienne.get("INNA").map(String::as_str), Some("wartosc"));
        assert!(!zmienne.contains_key("PYTHONHOME"));

        let bez_pythonpath = Env::z_par(&[("JARVO_HERMES_PYTHON".to_owned(), python_tekst.clone())]);
        let cmd = polecenie_hermesa(&bez_pythonpath, &hermes_src, &wybrany, "kod");
        let zmienne = zmienne_polecenia(&cmd);
        let tylko_hermes = format!("{}{separator}", hermes_src.to_string_lossy());
        assert_eq!(
            zmienne.get("PYTHONPATH").map(String::as_str),
            Some(tylko_hermes.as_str())
        );
        assert_eq!(zmienne.len(), 2);
    }

    #[test]
    fn python_hermesa_z_env_musi_byc_plikiem_z_pelnej_sciezki() {
        let tmp = katalog_tymczasowy();
        let hermes_src = tmp.0.join("hermes");
        fs::create_dir_all(&hermes_src).unwrap();
        let katalog = tmp.0.join("katalog");
        fs::create_dir_all(&katalog).unwrap();
        let brak = tmp.0.join("brak-pythona");
        let zle = [
            "python3".to_owned(),
            katalog.to_string_lossy().into_owned(),
            brak.to_string_lossy().into_owned(),
        ];
        for sciezka in zle {
            let env = Env::z_par(&[("JARVO_HERMES_PYTHON".to_owned(), sciezka.clone())]);
            let wynik = wybierz_python_hermesa(&env, &hermes_src, "test");
            assert!(matches!(&wynik, Err(BladBudowy::SystemExit(_))), "{sciezka}: {wynik:?}");
        }
    }

    #[test]
    fn python_hermesa_bez_env_z_venvu_checkoutu() {
        let tmp = katalog_tymczasowy();
        let hermes_src = tmp.0.join("hermes");
        let venv = srodowisko::hermes_python(&hermes_src);
        fs::create_dir_all(venv.parent().unwrap()).unwrap();
        fs::write(&venv, b"").unwrap();
        let env = Env::z_par(&[("PYTHONPATH".to_owned(), "/obcy".to_owned())]);
        let wybrany = wybierz_python_hermesa(&env, &hermes_src, "test").unwrap();
        assert_eq!(wybrany, venv);
    }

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
            vec!["recursive delete", "shell command via -c/-lc flag", "execute_code",]
        );
    }
}
