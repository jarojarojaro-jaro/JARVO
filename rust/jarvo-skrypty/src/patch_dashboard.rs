//! Natywne wejście skryptu `patch_dashboard.py`: branding dashboardu Hermesa.
//!
//! CLI (argparse 3.13) jest tutaj; łatanie kopii dista jest w `jarvo_branding::patch` (ścieżka natywna
//! `--web <dist> --natywnie`). Moduł wypisuje identyczny stdout, stderr i kod wyjścia jak
//! `branding/patch_dashboard.py`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;
use serde_json::{Value, json};

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "patch_dashboard.py",
        "opis": "Branding Jarvo w dashboardzie Hermesa.",
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "brand",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": "katalog brandingu (favicon, powloka.json, powloka.js, i18n/pl.json)",
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    {
                        "flagi": ["--web"],
                        "dest": "web",
                        "nargs": null,
                        "metavar": "DIST",
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "łatany katalog dista (kopia web_dist); bez plików Pythona Hermesa",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    },
                    {
                        "flagi": ["--natywnie"],
                        "dest": "natywnie",
                        "nargs": "0",
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "instalacja natywna: także grupa „natywnie” z powloka.json (bez aktualizacji Hermesa z panelu)",
                        "dzieci": [],
                        "akcja": "_StoreTrueAction",
                        "typ": "str",
                        "domyslna": false
                    }
                ]
            }
        ]
    })
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_traceback(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog kodu Jarva (dla `patch`): `JARVO_REPO`, obok binarki albo w bieżącym katalogu.
fn katalog_repo() -> PathBuf {
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        korzenie.push(PathBuf::from(repo));
    }
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in &korzenie {
        if korzen.join("fleet.yaml").is_file()
            || korzen.join("scripts").join("build.py").is_file()
            || korzen.join("branding").join("powloka.json").is_file()
        {
            return zrealizuj(korzen);
        }
    }
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return zrealizuj(&PathBuf::from(repo));
    }
    zrealizuj(Path::new("."))
}

fn uruchom_latke(app: &Path, dist: &Path, brand: &Path) -> i32 {
    match jarvo_branding::patch(app, dist, brand) {
        Ok(()) => 0,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Hermes,
            ..
        }) => 1,
        Err(blad) => {
            wypisz_traceback(&blad);
            1
        }
    }
}

/// Uruchamia `patch_dashboard.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_traceback(&blad);
            return 1;
        }
    };
    let brand_arg = pola.get("brand").and_then(Value::as_str).unwrap_or("");
    let brand = PathBuf::from(brand_arg);
    let app = katalog_repo();
    let web_arg = pola
        .get("web")
        .and_then(Value::as_str)
        .filter(|tekst| !tekst.is_empty());
    if let Some(web) = web_arg {
        let dist = PathBuf::from(web);
        return uruchom_latke(&app, &dist, &brand);
    }
    let hermes = match std::env::var_os("JARVO_HERMES_DIR").filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => {
            wypisz_stderr(
                "Wymagany argument --web <dist> albo zmienna JARVO_HERMES_DIR=<katalog>.\n",
            );
            return 1;
        }
    };
    let web = hermes.join("hermes_cli").join("web_dist");
    uruchom_latke(&app, &web, &brand)
}
