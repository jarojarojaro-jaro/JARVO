//! Łącznik Hermesa (`komputer/plugin/__init__.py`) z prawdziwym `jarvo-komputer wtyczka`.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

/// Model potrafi podać w argumentach połówkę znaku („\ud83d”), której nie ma w UTF-8. Hak przed narzędziem nie może
/// się na niej wywrócić, a program wtyczki dostaje w tym miejscu znak zapytania.
#[test]
fn polowka_znaku_w_argumentach_nie_wywraca_wtyczki() {
    let wtyczka = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../komputer/plugin/__init__.py");
    let wynik = Command::new("python3")
        .args([
            "-c",
            r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("wtyczka", sys.argv[1])
w = importlib.util.module_from_spec(spec)
spec.loader.exec_module(w)
print(w._poczta_zamiast_telefonu(tool_name="mcp__phone__act", args={"text": "ok \ud83d"}, session_id="s"))
print(w._drzewo([]))
w._MOST.zamknij()
"#,
        ])
        .arg(wtyczka)
        .env("JARVO_KOMPUTER_BIN", env!("CARGO_BIN_EXE_jarvo-komputer"))
        .output()
        .unwrap();
    assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
    assert_eq!(String::from_utf8_lossy(&wynik.stdout), "None\n[]\n");
}
