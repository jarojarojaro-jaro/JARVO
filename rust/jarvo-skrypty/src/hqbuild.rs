//! Natywne wejście skryptu `hqbuild.py`: budowa pluginu dashboardu Jarvo HQ.
//!
//! CLI (argparse 3.13, opis surowy) jest tutaj; budowa pluginu jest w `jarvo_build::hqbuild::build_plugin`,
//! a wczytanie floty w `jarvo_build::fleet::load_fleet`. Moduł wypisuje identyczny stdout, stderr i kod
//! wyjścia jak `scripts/hqbuild.py`.

use crate::evals_wyniki::{akcja_pomocy, wypisz_stderr, wypisz_stdout};
use crate::install_fleet::{env_procesu, katalog_repo, wypisz_traceback, zrealizuj};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::fleet;
use jarvo_build::hqbuild;
use jarvo_build::util::{BladBudowy, Env};
use jarvo_fundament::blad::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;
use serde_json::{Value, json};

const OPIS_CLI: &str = r#"Build Jarvo HQ (pluginu dashboardu Hermesa).

    python3 scripts/hqbuild.py --out build/plugins/jarvo-hq     # plugin (wołane też przez scripts/build.py)

Plugin: <out>/dashboard/{manifest.json, plugin_api.py, hq_core.py, przenosne.py, sciezki.py, ochrona.py, edytor.py,
animacja.py, rozmowy.py, czytnik.py, wzmianki.py, kontekst.py, agenci.py, brama.py, strumien.py, przebiegi.py, scalanie.py,
budzenia.py, prace.py, obserwator.py, silnik.py, trasy_rozmow.py, komendy.py, aplikacja.py, podpowiedzi.py, glos.py, mozg.py,
trasy_aplikacji.py, pomiar.py, fleet.json, logowanie.html, dzwieki/, dist/index.js, dist/zasoby/, dist/fonts/}. Pakiet
i loader mają końce linii „\n” także na Windows (te same bajty na każdym systemie).
Pakiet aplikacji to sklejone hq/web/src/*.js (w kolejności nazw) w jednym IIFE, z htm (Apache-2.0) na początku; trafia do
dist/zasoby/app-<sha256[:12]>.js (z bliźniakiem .gz), style do app-<h>.css, kroje aplikacji do zasoby/kroje/.
dist/index.js to mały loader (≤ 4 KB, dashboard serwuje go na każdej stronie): rejestruje zakładkę /jarvo i dopiero
na niej wczytuje pakiet przez trasę /api/plugins/jarvo-hq/zasoby/ (cache na rok, gzip), z osłoną błędów.
"#;

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "hqbuild.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                {
                    "flagi": ["--out"],
                    "dest": "out",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": "katalog pluginu (np. build/plugins/jarvo-hq)",
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }
            ]
        }]
    })
}

/// Uruchamia `hqbuild.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_traceback(&blad);
            return 1;
        }
    };
    let out_arg = match pola.get("out").and_then(Value::as_str) {
        Some(tekst) if !tekst.is_empty() => tekst.to_owned(),
        _ => {
            wypisz_stderr("usage: hqbuild.py [-h] [--out OUT]\nhqbuild.py: error: podaj --out\n");
            return 2;
        }
    };
    let app = katalog_repo();
    let env_par = env_procesu();
    let env = Env::z_par(&env_par);
    let mut log_bledy = |linia: &str| -> Result<(), Blad> {
        wypisz_stderr(&format!("{linia}\n"));
        Ok(())
    };
    let fleet = match fleet::load_fleet(&app, &env, None, None, &mut log_bledy) {
        Ok(fleet) => fleet,
        Err(BladBudowy::SystemExit(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            return 1;
        }
        Err(BladBudowy::Rdzen(blad)) => {
            wypisz_traceback(&blad);
            return 1;
        }
    };
    let out = PathBuf::from(out_arg.as_str());
    match hqbuild::build_plugin(&app, &env, &out, &fleet) {
        Ok(dash) => {
            wypisz_stdout(&format!("✓ plugin Jarvo HQ: {}\n", dash.display()));
            0
        }
        Err(BladBudowy::SystemExit(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Err(BladBudowy::Rdzen(blad)) => {
            wypisz_traceback(&blad);
            1
        }
    }
}
