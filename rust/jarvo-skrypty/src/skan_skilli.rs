//! Natywne wejście `skan_skilli.py`: skan skilli zewnętrznych przed wpięciem do profili floty.
//!
//! Cała logika skanera (wzorce tekstu i kodu, kontrole strukturalne, skaner Hermesa w jego Pythonie) jest w
//! `jarvo_build::skan`. Tutaj jest tylko wejście CLI `skan_skilli.py` z identycznym stdout, stderr i kodem wyjścia.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::skan::{self, Ustalenie};
use jarvo_build::util::{BladBudowy, Env, as_posix};
use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::sciezka::{nazwa_path, wzgledna, zlacz};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::system;
use serde_json::{Map, Value, json};

const OPIS_CLI: &str = r#"Skan skilli zewnętrznych, zanim trafią do profili floty (wywołuje go scripts/build.py).

Trzy warstwy:
  1. skaner Hermesa `tools/skills_guard.py` z obrazu (gdy jest --hermes-src): wstrzyknięcia, eksfiltracja,
     trwałe zmiany konfiguracji, binaria, symlinki,
  2. kontrole strukturalne za getsentry/skills `skill-scanner` (Apache-2.0): hooki w nagłówku, `!`polecenie``,
     pliki testów, skrypty cyklu życia npm, tekst w metadanych PNG, nagłówek YAML,
  3. wzorce za affaan-m/ECC `build-pi-core.js` (MIT): pobierz-i-uruchom (curl|sh, npx -y, npx pkg@wersja),
     sekrety, ukryte znaki Unicode, a także wzorce wstrzyknięć i niebezpiecznego kodu z getsentry.

Ustalenie `critical`/`high` blokuje build, chyba że jest na liście wyjątków `vendor/skan-wyjatki.yaml`.
Wyjątek jest przypięty do źródła i commitu: po zmianie `rev` w locku ustalenie wraca jako błąd i trzeba
je przejrzeć na nowo. `medium`/`low` to ostrzeżenia w raporcie.
Ścieżki plików w ustaleniach są względne i z „/”, a wzorce (wyjątki, pliki testów) rozróżniają wielkość liter na
każdym systemie: ten sam skill daje ten sam wynik na Linuksie, macOS i Windows.

Ręcznie (np. przed dodaniem nowego źródła do locka):
  python3 scripts/skan_skilli.py <katalog skilla albo katalog z wieloma skillami> [--hermes-src <checkout>] [--json]
"#;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn waga(regula: &str) -> i64 {
    skan::WAGI
        .iter()
        .find(|(nazwa, _)| *nazwa == regula)
        .map(|(_, wartosc)| i64::from(*wartosc))
        .unwrap_or(1)
}

fn env_procesu() -> Env {
    let pary: Vec<(String, String)> = std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Env::z_par(&pary)
}

fn nazwa_skill_md(nazwa: &str) -> bool {
    if cfg!(windows) {
        nazwa.to_lowercase() == "skill.md"
    } else {
        nazwa == "SKILL.md"
    }
}

fn zbierz_skill_md(katalog: &Path, out: &mut Vec<PathBuf>) {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return;
    };
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let sciezka = zlacz(katalog, nazwa.as_str());
        if nazwa_skill_md(&nazwa) {
            out.push(
                sciezka
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(".")),
            );
        }
        if let Ok(meta) = fs::symlink_metadata(&sciezka)
            && meta.is_dir()
        {
            zbierz_skill_md(&sciezka, out);
        }
    }
}

fn znajdz_skille(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if root.is_dir() {
        zbierz_skill_md(root, &mut out);
    }
    out.sort_by(|a, b| system::normcase(a.as_os_str()).cmp(&system::normcase(b.as_os_str())));
    out.dedup();
    out
}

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

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    pomoc: Option<&str>,
    domyslna: Value,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": domyslna
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "skan_skilli.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "katalog",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": "katalog skilla (z SKILL.md) albo katalog z wieloma skillami",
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
                    akcja_opcji(
                        &["--hermes-src"],
                        "hermes_src",
                        Some("checkout Hermesa (skaner skills_guard)"),
                        Value::Null
                    ),
                    akcja_flaga(&["--json"], "json")
                ]
            }
        ]
    })
}

/// Uruchamia `skan_skilli.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let katalog_arg = pola.get("katalog").and_then(Value::as_str).unwrap_or("");
    let root = system::pathlib(OsStr::new(katalog_arg));
    let skill_md = zlacz(&root, "SKILL.md");
    let skille: Vec<PathBuf> = if skill_md.is_file() {
        vec![root.clone()]
    } else {
        znajdz_skille(&root)
    };
    let hermes: Option<PathBuf> = pola
        .get("hermes_src")
        .and_then(Value::as_str)
        .filter(|tekst| !tekst.is_empty())
        .map(|tekst| system::pathlib(OsStr::new(tekst)));
    let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    let env = env_procesu();
    let mut wyniki: Vec<(String, Vec<Ustalenie>)> = Vec::with_capacity(skille.len());
    for s in &skille {
        let klucz = if s == &root {
            nazwa_path(s)
        } else {
            match wzgledna(s, &root) {
                Ok(rel) => as_posix(&rel),
                Err(blad) => {
                    wypisz_blad(&blad);
                    return 1;
                }
            }
        };
        let ustalenia = match skan::skanuj(&env, s, hermes.as_deref()) {
            Ok(ustalenia) => ustalenia,
            Err(BladBudowy::SystemExit(komunikat)) => {
                wypisz_stderr(&format!("{komunikat}\n"));
                return 1;
            }
            Err(BladBudowy::Rdzen(blad)) => {
                wypisz_blad(&blad);
                return 1;
            }
        };
        wyniki.push((klucz, ustalenia));
    }
    let blokuje = wyniki
        .iter()
        .flat_map(|(_, lista)| lista.iter())
        .any(|u| waga(u.waga.as_str()) >= i64::from(skan::BLOKUJE));
    if json_flag {
        let mut mapa = Map::new();
        for (klucz, lista) in &wyniki {
            mapa.insert(
                klucz.clone(),
                Value::Array(lista.iter().map(Ustalenie::do_wartosci).collect()),
            );
        }
        wypisz_stdout(&format!(
            "{}\n",
            dumps(&Value::Object(mapa), false, false, Some(1))
        ));
    } else {
        let mut out = String::new();
        for (klucz, lista) in &wyniki {
            if lista.is_empty() {
                continue;
            }
            out.push_str(&format!("== {klucz}\n"));
            let mut posortowane: Vec<&Ustalenie> = lista.iter().collect();
            posortowane.sort_by_key(|u| -waga(u.waga.as_str()));
            for u in posortowane {
                out.push_str("  ");
                out.push_str(&skan::opis_ustalenia(u));
                out.push('\n');
            }
        }
        let n = wyniki
            .iter()
            .flat_map(|(_, lista)| lista.iter())
            .filter(|u| waga(u.waga.as_str()) >= i64::from(skan::BLOKUJE))
            .count();
        let total: usize = wyniki.iter().map(|(_, lista)| lista.len()).sum();
        out.push_str(&format!(
            "Skilli: {}, ustaleń: {total}, w tym high/critical: {n}\n",
            skille.len()
        ));
        wypisz_stdout(&out);
    }
    if blokuje { 1 } else { 0 }
}
