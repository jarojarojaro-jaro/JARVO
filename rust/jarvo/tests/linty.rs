//! Nieużywany kod zatrzymuje testy cargo na GitHubie, a nigdy budowę: ani wydania, ani u użytkownika z własnymi flagami.
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use jarvo_fundament::testowe::Katalog;

/// `cargo check` skrzynki z nieużywanym kodem i lintami tego workspace.
fn sprawdz(katalog: &Path, flagi: Option<&str>, argumenty: &[&str]) -> Output {
    let mut polecenie = Command::new(std::env::var_os("CARGO").expect("CARGO"));
    polecenie
        .args(["check", "--offline"])
        .args(argumenty)
        .current_dir(katalog)
        .env("CARGO_TARGET_DIR", katalog.join("target"))
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS");
    if let Some(flagi) = flagi {
        polecenie.env("RUSTFLAGS", flagi);
    }
    polecenie.output().unwrap()
}

#[test]
fn nieuzywany_kod_zatrzymuje_testy_a_nie_budowe() {
    let rust = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let manifest = fs::read_to_string(rust.join("Cargo.toml"))
        .unwrap()
        .replace("\r\n", "\n");
    let linty = manifest
        .split("\n[")
        .find(|sekcja| sekcja.starts_with("workspace.lints.rust]"))
        .expect("[workspace.lints.rust]");
    let przebieg = fs::read_to_string(rust.join("../.github/workflows/rdzen.yml")).unwrap();
    let (_, krok) = przebieg.split_once("- name: Testy cargo").expect("krok Testy cargo");
    let flagi_testow = krok
        .lines()
        .take_while(|linia| !linia.contains("- name:"))
        .find_map(|linia| linia.trim().strip_prefix("RUSTFLAGS: "))
        .expect("RUSTFLAGS w kroku Testy cargo");

    let katalog = Katalog::nowy();
    let k = katalog.sciezka();
    fs::create_dir(k.join("src")).unwrap();
    fs::write(
        k.join("Cargo.toml"),
        format!(
            "[package]\nname = \"proba\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n\n[workspace]\n\n[{linty}"
        ),
    )
    .unwrap();
    fs::write(k.join("src/lib.rs"), "use std::fs;\nfn martwa() {}\n").unwrap();

    for (flagi, argumenty) in [
        (None, &[][..]),
        (Some("-C debuginfo=0"), &[]),
        (None, &["--config", "target.'cfg(all())'.rustflags=['-Cdebuginfo=0']"]),
    ] {
        let wynik = sprawdz(k, flagi, argumenty);
        let tekst = String::from_utf8_lossy(&wynik.stderr);
        assert!(wynik.status.success(), "{flagi:?} {argumenty:?}: {tekst}");
        assert!(tekst.contains("martwa"), "bez ostrzeżenia: {tekst}");
    }
    let wynik = sprawdz(k, Some(flagi_testow), &[]);
    let tekst = String::from_utf8_lossy(&wynik.stderr);
    assert!(!wynik.status.success(), "{tekst}");
    assert!(
        tekst.contains("error: unused import") && tekst.contains("error: function `martwa` is never used"),
        "{tekst}"
    );
}
