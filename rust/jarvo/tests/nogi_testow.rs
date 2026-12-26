//! Testy cargo czytają też pliki spoza `rust/`, więc `scripts/testy.py` ma je puścić także po zmianie tych plików:
//! inaczej `komplet` bierze zielony wynik sprzed zmiany.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Wiersze, które wypisał `program` z zaimportowanym `scripts/testy.py`.
fn testy_py(program: &str, argumenty: &[&str]) -> Vec<String> {
    let wynik = Command::new("python3")
        .arg("-c")
        .arg(format!(
            "import sys; sys.path.insert(0, 'scripts'); import testy; {program}"
        ))
        .args(argumenty)
        .current_dir(repo())
        .output()
        .unwrap();
    assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
    String::from_utf8(wynik.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Pliki, które noga rdzen `noga` uznaje za swoje.
fn dotyczace(noga: &str, pliki: &[&str]) -> Vec<String> {
    let program = "[print(p) for p in testy.dotyczace('rdzen', sys.argv[1], sys.argv[2:])]";
    testy_py(program, &[&[noga], pliki].concat())
}

/// Push samych opisów nie ma nóg do puszczenia, a nowy przebieg na gałęzi `rust` przerywa ten, który buduje programy.
/// Każdy inny plik dalej uruchamia rdzen.yml, więc obie listy muszą być te same.
#[test]
fn push_samych_opisow_nie_uruchamia_budowy() {
    let workflow = fs::read_to_string(repo().join(".github/workflows/rdzen.yml")).unwrap();
    let (_, dalej) = workflow
        .split_once("paths-ignore: [")
        .expect("push z samym docs/ przerywa budowę");
    let (lista, _) = dalej.split_once(']').unwrap();
    let mut pomijane: Vec<String> = lista
        .split(',')
        .map(|w| w.trim().trim_matches('"').replace("/**", "/*"))
        .collect();
    let mut opisy = testy_py("print('\\n'.join(dict(testy.CZESCI)['opisy'].split()))", &[]);
    pomijane.sort();
    opisy.sort();
    assert_eq!(pomijane, opisy);
    for noga in ["L64", "W64", "WARM", "MARM", "LARM"] {
        let program = "print(*({'opisy'} & testy.NOGI['rdzen'][sys.argv[1]]), sep='\\n', end='')";
        assert!(testy_py(program, &[noga]).is_empty(), "{noga}");
    }
}

#[test]
fn zmiana_pliku_czytanego_przez_testy_uruchamia_testy_cargo() {
    let czytane = [
        "rust/jarvo/src/main.rs",
        // manifest i profile: manifest.rs, venvy.rs, yaml.rs, aplikacja/testy.rs, main_wiedzy.rs
        "vendor/natywne.yaml",
        "profiles/jarvo-web/config.yaml",
        "profiles/jarvo/skills/fleet/onboarding-interview/references/USER.template.md",
        "wiedza/SCHEMA.md",
        // bez_pythona.rs czyta nazwy plików .py całego repo
        "profiles/jarvo/scripts/nowy.py",
        "hq/web/nowy.py",
        // rejestr/testy.rs, hq_wzmianki.rs, wtyczka_hermesa.rs, haki.rs i ten test
        "tests/data/hermes_state_schema.sql",
        "tests/data/wzmianki.json",
        "komputer/plugin/__init__.py",
        "scripts/hooks/python-tylko-w-dol",
        "scripts/hooks/dlug-tylko-w-dol",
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
