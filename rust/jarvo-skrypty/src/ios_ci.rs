//! Natywne wejście skryptu `ios_ci.py` (profil `jarvo-mobile`).
//!
//! Logika, parser argumentów, GitHub API i ocena artefaktu są w `jarvo_narzedzia::profiles_ios_ci`; szablon
//! workflow leży w `profiles/jarvo-mobile/templates/ci/jarvo-ios.yml`. Tutaj tylko wybór adresu API
//! (`GITHUB_API`), wypisanie tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_ios_ci as rdzen;
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog skryptów profilu `jarvo-mobile` w kodzie Jarva (JARVO_REPO, katalog bieżący albo obok programu).
fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-mobile")
            .join("scripts");
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    zrealizuj(Path::new("profiles/jarvo-mobile/scripts"))
}

/// Ścieżka szablonu workflow `templates/ci/jarvo-ios.yml` obok katalogu skryptów.
fn szablon_workflow() -> PathBuf {
    let tu = katalog_skryptow();
    let profil = tu
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("profiles/jarvo-mobile"));
    profil.join("templates").join("ci").join(rdzen::WORKFLOW)
}

fn wypisz(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

/// `print(tekst)` wiązania PyO3: tekst i nowa linia na wybranym strumieniu.
fn wypisz_linie(blad: bool, tekst: &str) {
    wypisz(blad, &format!("{tekst}\n"));
}

fn wypisz_blad(blad: &rdzen::BladIos) {
    match blad {
        rdzen::BladIos::Token(msg) => {
            wypisz(true, &format!("✗ {msg}\n"));
        }
        rdzen::BladIos::Runtime(msg) => {
            wypisz(true, &format!("✗ {msg}\n"));
        }
        rdzen::BladIos::Rdzen(b) => match b {
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst,
            } => {
                if !tekst.is_empty() {
                    wypisz(true, &format!("{tekst}\n"));
                }
            }
            _ => wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  {}: {b}\n",
                    nazwa_wyjatku_rdzenia(b)
                ),
            ),
        },
        rdzen::BladIos::Timeout { argv, timeout } => {
            let lista = argv
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  TimeoutExpired: Command '[{lista}]' timed out after {timeout} seconds\n"
                ),
            );
        }
        rdzen::BladIos::Przerwanie(e) => {
            wypisz(
                true,
                &format!("Traceback (most recent call last):\n  KeyboardInterrupt: {e}\n"),
            );
        }
        rdzen::BladIos::Python => {
            wypisz(
                true,
                "Traceback (most recent call last):\n  RuntimeError: błąd wywołania zwrotnego Pythona\n",
            );
        }
    }
}

/// Uruchamia `ios_ci.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `ios_ci.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let szablon = szablon_workflow();
    let base = std::env::var("GITHUB_API").unwrap_or_else(|_| rdzen::DOMYSLNY_API.to_owned());
    let mut api = rdzen::ApiWlasne { api_base: &base };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argv, "ios_ci.py", &szablon, &mut api, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscia }) => {
            for w in wyjscia {
                wypisz_linie(w.blad, &w.tekst);
            }
            kod
        }
        Ok(rdzen::WynikMain::Wyjscie { kod, tekst, blad }) => {
            wypisz(blad, &tekst);
            kod
        }
        Ok(rdzen::WynikMain::Blad { wyjscia, blad }) => {
            for w in wyjscia {
                wypisz_linie(w.blad, &w.tekst);
            }
            wypisz_blad(&blad);
            1
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
