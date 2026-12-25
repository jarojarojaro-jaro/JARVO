//! Strażnik źródeł: klucze i tokeny powstają z generatora systemu (`getrandom`), nie z ziarna tablic `HashMap`.
//! Wyniku nie da się odróżnić testem, więc pilnujemy źródła.

use std::fs;
use std::path::Path;

/// Pliki, w których `RandomState` nie tworzy żadnego sekretu.
const WYJATKI: [&str; 2] = [
    // nazwa pliku tymczasowego; zajętą odrzuca `create_new`
    "jarvo-fundament/src/przenosne.rs",
    // nazwa pliku stanu tam, gdzie nie ma /dev/urandom
    "jarvo-narzedzia-inne/src/straz_omp.rs",
];

fn przejrzyj(katalog: &Path, korzen: &Path, winni: &mut Vec<String>) {
    for wpis in fs::read_dir(katalog).unwrap().flatten() {
        let p = wpis.path();
        if p.is_dir() {
            if wpis.file_name() != "target" && wpis.file_name() != "tests" {
                przejrzyj(&p, korzen, winni);
            }
            continue;
        }
        let nazwa = p.strip_prefix(korzen).unwrap().to_string_lossy().replace('\\', "/");
        if nazwa.ends_with(".rs")
            && !WYJATKI.contains(&nazwa.as_str())
            && fs::read_to_string(&p).unwrap().contains("RandomState")
        {
            winni.push(nazwa);
        }
    }
}

#[test]
fn sekrety_nie_powstaja_z_random_state() {
    let korzen = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut winni = Vec::new();
    przejrzyj(korzen, korzen, &mut winni);
    assert!(winni.is_empty(), "RandomState zamiast getrandom: {winni:?}");
}
