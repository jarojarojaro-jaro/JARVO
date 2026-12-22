//! Osadzenie zasobów instalatora w binarce `jarvo` (dystrybucja jednoplikowa).
//!
//! Gdy przy kompilacji ustawione są `JARVO_PAKIET` (bezwzględna ścieżka do archiwum tar.gz bez prefiksu)
//! i `JARVO_PAKIET_SHA` (40 znaków hex commita), binarka dostaje `cfg(jarvo_pakiet)`, a `src/pakiet.rs`
//! włącza archiwum przez `include_bytes!` i SHA przez `env!`. Bez tych zmiennych binarka działa jak dotąd.

use std::path::Path;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(jarvo_pakiet)");
    println!("cargo:rerun-if-env-changed=JARVO_PAKIET");
    println!("cargo:rerun-if-env-changed=JARVO_PAKIET_SHA");

    let pakiet = std::env::var("JARVO_PAKIET").ok().filter(|v| !v.is_empty());
    let sha = std::env::var("JARVO_PAKIET_SHA").ok().filter(|v| !v.is_empty());
    let (pakiet, sha) = match (pakiet, sha) {
        (None, None) => return,
        (Some(_), None) => panic!("JARVO_PAKIET jest ustawione, a brakuje JARVO_PAKIET_SHA"),
        (None, Some(_)) => panic!("JARVO_PAKIET_SHA jest ustawione, a brakuje JARVO_PAKIET"),
        (Some(pakiet), Some(sha)) => (pakiet, sha),
    };
    let sciezka = Path::new(&pakiet);
    if !sciezka.is_absolute() {
        panic!("JARVO_PAKIET ma być bezwzględną ścieżką do tar.gz, jest {pakiet:?}");
    }
    if !sciezka.is_file() {
        panic!("JARVO_PAKIET: brak pliku {pakiet:?}");
    }
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        panic!("JARVO_PAKIET_SHA ma być 40 znakami hex commita, jest {sha:?}");
    }
    println!("cargo:rerun-if-changed={pakiet}");
    println!("cargo:rustc-env=JARVO_PAKIET={pakiet}");
    println!("cargo:rustc-env=JARVO_PAKIET_SHA={sha}");
    println!("cargo:rustc-cfg=jarvo_pakiet");
}
