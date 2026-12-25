//! Testy cargo czytają też pliki spoza `rust/`, więc `scripts/testy.py` ma je puścić także po zmianie tych plików:
//! inaczej `komplet` bierze zielony wynik sprzed zmiany.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

/// Pliki, które noga rdzen `noga` uznaje za swoje.
fn dotyczace(noga: &str, pliki: &[&str]) -> Vec<String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let wynik = Command::new("python3")
        .args([
            "-c",
            "import sys; sys.path.insert(0, 'scripts'); import testy; \
             [print(p) for p in testy.dotyczace('rdzen', sys.argv[1], sys.argv[2:])]",
            noga,
        ])
        .args(pliki)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
    String::from_utf8(wynik.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn zmiana_pliku_czytanego_przez_testy_uruchamia_testy_cargo() {
    let czytane = [
        "rust/jarvo/src/main.rs",
        // manifest i profile: porownanie.rs, manifest.rs, venvy.rs, yaml.rs, aplikacja/testy.rs, main_wiedzy.rs
        "vendor/natywne.yaml",
        "profiles/jarvo-web/config.yaml",
        "profiles/jarvo/skills/fleet/onboarding-interview/references/USER.template.md",
        "wiedza/SCHEMA.md",
        // bez_pythona.rs czyta nazwy plików .py całego repo
        "profiles/jarvo/scripts/nowy.py",
        "hq/web/nowy.py",
        // rejestr/testy.rs, hq_wzmianki.rs, wtyczka_hermesa.rs, hak_python.rs i ten test
        "tests/data/hermes_state_schema.sql",
        "tests/data/wzmianki.json",
        "komputer/plugin/__init__.py",
        "scripts/hooks/python-tylko-w-dol",
        "scripts/testy.py",
        // sposób budowania i puszczania testów
        "scripts/pamiec_cargo.py",
    ];
    assert_eq!(dotyczace("L64", &czytane), czytane);
    assert!(dotyczace("L64", &["docs/HQ.md", "README.md", "install.ps1"]).is_empty());
    // sposób budowania jest inny na każdym systemie, a treść tych plików wszędzie ta sama
    for noga in ["W64", "WARM", "MARM", "LARM"] {
        assert_eq!(
            dotyczace(noga, &["rust/x.rs", "scripts/pamiec_cargo.py", "vendor/natywne.yaml"]),
            ["rust/x.rs", "scripts/pamiec_cargo.py"],
            "{noga}"
        );
    }
}
