//! Czyste funkcje edytora filmów (hq/web/src) uruchamiane w node. Dane i oczekiwania są po stronie Rusta.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;

use jarvo_fundament::przenosne;
use jarvo_fundament::testowe::Katalog;
use serde_json::Value;

/// Wynik `kod`, czyli treści funkcji JS z argumentem `dane`, która widzi funkcje z `pliki`; `None`, gdy nie ma node.
pub(super) fn w_node(pliki: &[&str], kod: &str, dane: Value) -> Option<Value> {
    let Some(program) = przenosne::program(OsStr::new("node"), None) else {
        eprintln!("test pominięty: brak node");
        return None;
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let zrodla = repo.join("hq/web/src");
    let mut js = String::new();
    for plik in pliki {
        js += &fs::read_to_string(zrodla.join(plik)).unwrap();
        js.push('\n');
    }
    js += &format!("console.log(JSON.stringify(((dane) => {{\n{kod}\n}})({dane})));\n");

    let t = Katalog::nowy();
    let proba = t.sciezka().join("proba.cjs");
    fs::write(&proba, js).unwrap();
    let w = Command::new(program)
        .arg(&proba)
        .env_remove("NODE_OPTIONS")
        .output()
        .unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
    Some(serde_json::from_slice(&w.stdout).unwrap())
}
