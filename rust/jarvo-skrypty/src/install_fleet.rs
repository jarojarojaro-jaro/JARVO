//! Natywne wejście skryptu `install_fleet.py`: instalacja albo aktualizacja floty Jarva z buildu.
//!
//! CLI (argparse 3.13) jest tutaj; cała logika instalacji jest w `jarvo_install_fleet::wykonaj`.
//! Moduł wypisuje identyczny stdout, stderr i kod wyjścia jak `scripts/install_fleet.py`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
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

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    domyslna: Value,
    pomoc: &str,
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
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_flagi(flagi: &[&str], dest: &str, pomoc: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "install_fleet.py",
        "opis": "Instalacja albo aktualizacja floty Jarva z buildu (docs/NATYWNIE.md S07).",
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(
                    &["--dane"],
                    "dane",
                    "str",
                    Value::Null,
                    "HERMES_HOME instalacji (domyślnie układ natywny)"
                ),
                akcja_opcji(
                    &["--build"],
                    "build",
                    "str",
                    Value::Null,
                    "wynik scripts/build.py (domyślnie układ natywny)"
                ),
                akcja_opcji(
                    &["--repo"],
                    "repo",
                    "str",
                    Value::Null,
                    "kod Jarva (domyślnie repo tego skryptu)"
                ),
                akcja_opcji(
                    &["--sekrety"],
                    "sekrety",
                    "str",
                    Value::Null,
                    "opcjonalny katalog sekretów (host.env i <agent>.env)"
                ),
                akcja_flagi(
                    &["--bez-sekretow"],
                    "bez_sekretow",
                    "bez katalogu sekretów (natywnie są w .env w <dane>)"
                ),
                akcja_opcji(
                    &["--narzedzia"],
                    "narzedzia",
                    "str",
                    Value::Null,
                    "narzędzia floty instalowane w locie (domyślnie <program>/narzedzia-floty)"
                ),
                akcja_opcji(
                    &["--hermes-python"],
                    "hermes_python",
                    "str",
                    Value::Null,
                    "Python venvu Hermesa (domyślnie ten, który uruchamia skrypt)"
                ),
                akcja_flagi(
                    &["--first-run"],
                    "first_run",
                    "pierwsza instalacja: model floty w hoście, tablica kanban"
                ),
                akcja_flagi(
                    &["--resume-cron"],
                    "resume_cron",
                    "wznawia rutyny Jarva"
                ),
                akcja_flagi(
                    &["--no-restart"],
                    "no_restart",
                    "opcja zgodności: ten skrypt nigdy nie restartuje (mówi, czy trzeba)"
                ),
                akcja_opcji(
                    &["--podsumowanie"],
                    "podsumowanie",
                    "str",
                    Value::Null,
                    "plik JSON z wynikiem (agenci, wtyczki, czy restart)"
                ),
                akcja_opcji(
                    &["--czekaj-na-skarbiec"],
                    "czekaj_na_skarbiec",
                    "float",
                    json!(300.0),
                    "ile sekund czekać na koniec kompilacji skarbca przed zasiewem"
                ),
                akcja_opcji(
                    &["--ustawienia-profili"],
                    "ustawienia_profili",
                    "str",
                    Value::Null,
                    "JSON z kluczami configu profili zależnymi od instalacji (natywnie: jarvo/flota.py)"
                ),
            ]
        }]
    })
}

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

fn wypisz_traceback(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn env_procesu() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog kodu Jarva (odpowiednik `SKRYPTY.parent` z `scripts/install_fleet.py`): `JARVO_REPO`, obok binarki
/// albo w bieżącym katalogu.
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

/// Uruchamia `install_fleet.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(_)) => {}
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_traceback(&blad);
            return 1;
        }
    }
    let app = katalog_repo();
    let env = env_procesu();
    let mut log = |linia: &str| -> Result<(), Blad> {
        wypisz_stdout(&format!("{linia}\n"));
        Ok(())
    };
    match jarvo_install_fleet::wykonaj(&app, argv, &env, &mut log) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_traceback(&blad);
            1
        }
    }
}
