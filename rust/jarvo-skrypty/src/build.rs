//! Natywne wejście skryptu `build.py`: budowa dystrybucji floty Jarva bez Pythona.
//!
//! CLI (argparse 3.13, opis surowy) i wypisanie wyników są tutaj; cała logika budowy jest w
//! `jarvo_build::wykonaj`. Moduł wypisuje identyczny stdout, stderr i kod wyjścia jak `scripts/build.py`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;
use serde_json::{Value, json};

const OPIS_CLI: &str = r#"Buduje gotowe dystrybucje profili Hermesa z tego repo.

    python scripts/build.py --dane <HERMES_HOME> --hermes-src <checkout Hermesa> --out <root>/build
        [--repo-dir <kod Jarva>] [--bin-dir <program>/bin-floty] [--tools-dir <program>/narzedzia-floty] [--py <python>]
        [--system windows|macos|linux] [--node-modules <narzędzia npm>] [--chrome <Google Chrome z systemu>]

Wynik: build/
  profiles/<agent>/   dystrybucja gotowa do `hermes profile install` / `update`
  host/config.yaml    config profilu hosta (default): gateway, kanban
  host/srodowisko.json  zmienne bramy z buildu: HERMES_LOCAL_STT_COMMAND
  plugins/            jarvo-hq, jarvo-wiedza, jarvo-komputer, jarvo-przegladarka (browser_vault_new_login w każdym profilu,
                      komputer/przegladarka_plugin), jarvo-zgody (tryby zgód, zgody/),
                      jarvo-sesje (skrzynki sesji zewnętrznych „… gpu”, sesje/; host i każdy profil), jarvo-styl
                      oraz jarvo-pulpit (narzędzie `pulpit` na ekranie serwera Linux, pulpit/; profile z `pulpit: true`)
  BUILD.json          manifest (commit repo, źródła skilli, agenci, układ i ścieżki)

Build używa wyłącznie układu natywnego (docs/NATYWNIE.md S06): bierze ścieżki instalacji (`--dane` i katalogi programu,
zawsze z „/”) i wartości zależne od systemu: silnik przeglądarki, polecenia STT i TTS bramy, serwery MCP z Node (P06),
zakazy dla katalogu danych w każdej pisowni, wtyczkę zgód i tryb zgód profilu czatu.

Kroki dla każdego aktywnego agenta z fleet.yaml:
  1. kopia profiles/<agent>/ (bez plików roboczych),
  2. SOUL.md: wstawienie wspólnego protokołu (i skrótu floty dla Jarva),
  3. profile.yaml z opisem z fleet.yaml (routing kanbana, roster),
  4. config.yaml: podstawienie tokenów @@...@@ (modele, katalogi, strefa czasowa) i wartości układu,
  5. skille zewnętrzne z vendor/skills.lock.yaml (+ licencje, + DESCRIPTION.md kategorii); każdy przechodzi
     skan bezpieczeństwa (scripts/skan_skilli.py): high/critical bez wyjątku z vendor/skan-wyjatki.yaml
     zatrzymuje build; wspólne skille Jarva (shared/skills) dostają tokeny jak skille własne; klony źródeł w --cache
     są rzadkie (jeden commit, tylko katalogi skilli z locka i licencje), klony spoza locka build usuwa, a źródła
     z --bez-zrodla (lekka instalacja) pomija,
  6. dla Jarva: skill `roster` generowany z fleet.yaml,
  7. cron/jobs.yaml → cron/jobs.json (przez API crona Hermesa, stałe ID zadań).

Nakładka prywatna (JARVO_NAKLADKA, docs/FLEET.md „Agenci biznesowi”): jej agenci (fleet.yaml, profiles/, evals/,
skills.lock.yaml) przechodzą te same kroki co agenci repo; jej wzorce.md dochodzą na koniec wzorców misji Jarva,
skille jej specjalistów do skills.external_dirs generalisty, a ścieżka i commit nakładki do BUILD.json (`nakladka`).
"#;

const OPCJE: [&str; 18] = [
    "--out",
    "--hermes-src",
    "--cache",
    "--local-src",
    "--env-file",
    "--wybor-modelu",
    "--uklad",
    "--system",
    "--dane",
    "--repo-dir",
    "--runtime-build-dir",
    "--bin-dir",
    "--tools-dir",
    "--py",
    "--node-modules",
    "--chrome",
    "--agent",
    "--bez-zrodla",
];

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
    wybory: Option<&[&str]>,
    metavar: Option<&str>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": metavar,
        "wybory": wybory,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "build.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--out"], "out", "str", None, None, Value::Null, None),
                akcja_opcji(
                    &["--hermes-src"],
                    "hermes_src",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("checkout Hermesa (skille 'hermes' + API crona)")
                ),
                akcja_opcji(
                    &["--cache"],
                    "cache",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("cache klonów źródeł skilli (domyślnie <out>/.cache)")
                ),
                akcja_opcji(
                    &["--local-src"],
                    "local_src",
                    "str",
                    None,
                    None,
                    json!([]),
                    Some("nazwa=ścieżka: użyj lokalnego klonu źródła (musi być na commicie z locka)")
                ),
                akcja_opcji(
                    &["--env-file"],
                    "env_file",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("plik z ustawieniami JARVO_*")
                ),
                akcja_opcji(
                    &["--wybor-modelu"],
                    "wybor_modelu",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("dostawca wybrany w aplikacji (<dane>/jarvo/state/dostawca-modeli.json, hq/plugin/mozg.py)")
                ),
                akcja_opcji(
                    &["--uklad"],
                    "uklad",
                    "str",
                    Some(&["natywny"][..]),
                    None,
                    Value::String("natywny".to_owned()),
                    Some("układ instalacji (wyłącznie natywny; flaga zostaje dla zgodności)")
                ),
                akcja_opcji(
                    &["--system"],
                    "system",
                    "str",
                    Some(&["windows", "macos", "linux"][..]),
                    None,
                    Value::Null,
                    Some("system docelowy instalacji (domyślnie ten komputer)")
                ),
                akcja_opcji(
                    &["--dane"],
                    "dane",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("HERMES_HOME instalacji, @@DATA_DIR@@ (domyślnie <root>/dane z jarvo/sciezki.py)")
                ),
                akcja_opcji(
                    &["--repo-dir"],
                    "repo_dir",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("kod Jarva widziany przez flotę, @@REPO_DIR@@ (domyślnie to repo)")
                ),
                akcja_opcji(
                    &["--runtime-build-dir"],
                    "runtime_build_dir",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("ścieżka, pod którą build będzie widoczny w działającej instalacji, @@BUILD_DIR@@ (external_dirs prawej ręki; domyślnie --out)")
                ),
                akcja_opcji(
                    &["--bin-dir"],
                    "bin_dir",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("programy floty, @@BIN_DIR@@ (domyślnie <root>/program/bin-floty)")
                ),
                akcja_opcji(
                    &["--tools-dir"],
                    "tools_dir",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("instalacje narzędzi floty w locie, @@TOOLS_DIR@@ (domyślnie <root>/program/narzedzia-floty)")
                ),
                akcja_opcji(
                    &["--py"],
                    "py",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("Python skryptów floty w poleceniach skilli, @@PY@@ (domyślnie Python tego buildu)")
                ),
                akcja_opcji(
                    &["--node-modules"],
                    "node_modules",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("narzędzia npm floty (infra/node) dla serwerów MCP z Node (domyślnie pierwszy katalog NODE_PATH przy budowie na tym komputerze, inaczej <root>/program/node-floty/node_modules)")
                ),
                akcja_opcji(
                    &["--chrome"],
                    "chrome",
                    "str",
                    None,
                    None,
                    Value::Null,
                    Some("Google Chrome z systemu dla browser.executable_path (domyślnie CHROME_PATH przy budowie na tym komputerze)")
                ),
                akcja_opcji(
                    &["--agent"],
                    "agent",
                    "str",
                    None,
                    None,
                    json!([]),
                    Some("buduj tylko wskazanych agentów")
                ),
                akcja_opcji(
                    &["--bez-zrodla"],
                    "bez_zrodla",
                    "str",
                    None,
                    Some("ŹRÓDŁO"),
                    json!([]),
                    Some("lekka instalacja: bez skilli z tego źródła vendor/skills.lock.yaml (sekcja `lekka` vendor/natywne.yaml, zrodla_skilli dodatków); klon źródła znika z cache")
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

/// Katalog kodu Jarva (odpowiednik `fl.REPO_ROOT` z `scripts/fleetlib.py`): `JARVO_REPO`, obok binarki albo w bieżącym.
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

fn rozwin_skroty(argv: &[String]) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::with_capacity(argv.len());
    let mut po_dwukropku = false;
    for arg in argv {
        if po_dwukropku {
            wynik.push(arg.clone());
            continue;
        }
        if arg.as_str() == "--" {
            po_dwukropku = true;
            wynik.push(arg.clone());
            continue;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wartosc) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg.as_str(), None),
            };
            if OPCJE.contains(&nazwa) {
                wynik.push(arg.clone());
            } else {
                let mut pasujace: Vec<&str> = Vec::new();
                for opcja in OPCJE {
                    if opcja.starts_with(nazwa) {
                        pasujace.push(opcja);
                    }
                }
                if pasujace.len() == 1 {
                    let pelna = pasujace[0];
                    match wartosc {
                        Some(v) => wynik.push(format!("{pelna}={v}")),
                        None => wynik.push(pelna.to_owned()),
                    }
                } else {
                    wynik.push(arg.clone());
                }
            }
        } else {
            wynik.push(arg.clone());
        }
    }
    wynik
}

fn wyglada_normalnie(linia: &str) -> bool {
    linia.starts_with('✓')
        || linia.starts_with('!')
        || linia.starts_with("  !")
        || linia.starts_with("  usunięty klon")
        || linia.starts_with("Modele:")
        || linia.starts_with("Dostawca z aplikacji:")
        || linia.starts_with("Dostawcy spoza Hermesa:")
        || linia.starts_with("Układ natywny")
        || linia.starts_with("Bez źródeł")
        || linia.starts_with("Build gotowy")
}

/// Uruchamia `build.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_traceback(&blad);
            return 1;
        }
    };
    let _ = pola;
    let app = katalog_repo();
    let env = env_procesu();
    let argumenty = rozwin_skroty(argv);
    let mut linie: Vec<String> = Vec::new();
    let wynik = {
        let mut log = |linia: &str| -> Result<(), Blad> {
            linie.push(linia.to_owned());
            Ok(())
        };
        jarvo_build::wykonaj(&app, &argumenty, &env, &mut log)
    };
    match wynik {
        Ok(0) => {
            for linia in &linie {
                wypisz_stdout(&format!("{linia}\n"));
            }
            0
        }
        Ok(2) => {
            for linia in &linie {
                wypisz_stderr(&format!("{linia}\n"));
            }
            2
        }
        Ok(kod) => {
            let granica = linie
                .iter()
                .rposition(|linia| wyglada_normalnie(linia))
                .map(|i| i + 1)
                .unwrap_or(0);
            for linia in &linie[..granica] {
                wypisz_stdout(&format!("{linia}\n"));
            }
            let koniec = granica.min(linie.len().saturating_sub(1));
            for linia in &linie[koniec..] {
                wypisz_stderr(&format!("{linia}\n"));
            }
            kod
        }
        Err(blad) => {
            wypisz_traceback(&blad);
            1
        }
    }
}
