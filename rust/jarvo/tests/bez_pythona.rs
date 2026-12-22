//! Strażnik źródeł: nie przepuszcza nowego uruchomienia własnego skryptu Pythona ani sprawdzania
//! istnienia zastąpionego pliku `.py` poza jawną listą wyjątków z powodem.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const POMIJANE_SKRZYNIE: &[&str] = &["jarvo-py", "zgodnosc", "dopisz"];

const ZASTAPIONE_SKRYPTY: &[&str] = &[
    "kolor.py",
    "projekt.py",
    "html_wideo.py",
    "film.py",
    "edytor.py",
    "wiedza.py",
    "wiedza_cli.py",
    "agenci.py",
    "local_ai.py",
    "przy_uzyciu.py",
    "kanal.py",
    "aplikacja.py",
    "urzadzenie.py",
    "node_floty.py",
];

/// Jawna lista wyjątków: `(ścieżka względem rust/, fragment linii, powód)`.
const WYJATKI: &[(&str, &str, &str)] = &[
    (
        "jarvo/src/zaplecze/zgody_cli.rs",
        "python_hermesa(",
        "środowisko i wtyczki Hermesa (sprawdza dostępność Pythona Hermesa)",
    ),
    (
        "jarvo-bin-floty/src/uruchom.rs",
        "Command::new(python.as_str())",
        "programy floty uruchamiają wskazany Python narzędzi (nie własny zastąpiony skrypt)",
    ),
    (
        "jarvo-build/src/build.rs",
        "dest.join(\"scripts\").join(\"projekt.py\").exists()",
        "fallback budowania zasobów profilu jarvo-wideo obok sprawdzenia agent.name == \"jarvo-wideo\"",
    ),
    (
        "jarvo-build/src/cron.rs",
        "hermes::uruchom_python_hermesa(",
        "API crona Hermesa (uruchamiane w Pythonie Hermesa)",
    ),
    (
        "jarvo-build/src/hermes.rs",
        "uruchom_python_hermesa(",
        "wspólny pomocnik uruchamiania Pythona Hermesa (wzorce zgód i API Hermesa)",
    ),
    (
        "jarvo-build/src/hermes.rs",
        "wybierz_python_hermesa(",
        "wybór Pythona Hermesa w pomocniku uruchom_python_hermesa",
    ),
    (
        "jarvo-build/src/hermes.rs",
        "Command::new(python)",
        "realizacja pomocnika uruchom_python_hermesa dla środowiska Hermesa",
    ),
    (
        "jarvo-build/src/skan.rs",
        "hermes::uruchom_python_hermesa(",
        "własny skaner skilli Hermesa (tools/skills_guard.py)",
    ),
    (
        "jarvo-flota/src/flota_adapter.rs",
        "python_hermesa",
        "implementacja traita zwracająca ścieżkę Pythona Hermesa dla buildu floty",
    ),
    (
        "jarvo-local-ai/src/lib.rs",
        "flota::python_hermesa(u)",
        "wyszukanie środowiska Hermesa dla lokalnego AI",
    ),
    (
        "jarvo-logika-instalacji/src/flota.rs",
        "python_hermesa",
        "wspólne wyszukiwanie ścieżki Pythona Hermesa z current.json",
    ),
    (
        "jarvo-logika-instalacji/src/infra_jarvo_tts_matcha.rs",
        "Command::new(&self.python)",
        "cienki styk modelu Matcha TTS (infra/bin/jarvo_tts_matcha_model.py)",
    ),
    (
        "jarvo-logika-instalacji/src/nadzorca.rs",
        "Command::new(python)",
        "pomocnik Hermesa (gateway.systemd_stop_mark) i legacy start.py dla aktualizacji ze starej wersji",
    ),
    (
        "jarvo-logika-instalacji/src/telefon.rs",
        "python_hermesa",
        "wyszukanie Pythona Hermesa dla serwera MCP telefonu",
    ),
    (
        "jarvo-logika-instalacji/src/venvy.rs",
        "Command::new(sciezka_tekst(py))",
        "zakładanie i kontrola zewnętrznych venvów narzędzi Pythona",
    ),
    (
        "jarvo-logika-wiedzy/src/wiedza_cli.rs",
        "python_hermesa(",
        "kompilacja skarbca i klucze wymagają modelu LLM ze środowiska Hermesa",
    ),
    (
        "jarvo-nadzorca/src/wiedza.rs",
        "python_hermesa(",
        "kompilacja skarbca w tle wymaga modelu LLM ze środowiska Hermesa (kom_cli)",
    ),
    (
        "jarvo-narzedzia-inne/src/manimgx.rs",
        "\"jarvo\", \"przy_uzyciu.py\"",
        "fallback dla starszej wersji obok sprawdzenia vendor/natywne.lock.json",
    ),
    (
        "jarvo-narzedzia-profili-1/src/profiles_raport_strona.rs",
        "Command::new(python)",
        "zgodność biblioteczna link_z_procesu (jarvo-skrypty/raport_strona.rs woła jarvo_link w Ruście)",
    ),
    (
        "jarvo-panel/src/aplikacje.rs",
        "Command::new(plan.python.as_os_str())",
        "aplikacje profili agentów z manifestu app/app.json (dowolne skrypty profilu)",
    ),
    (
        "jarvo-panel/src/hermes.rs",
        "Command::new(&python)",
        "wewnętrzny styk hermes.py panelu ze środowiskiem Hermesa",
    ),
    (
        "jarvo-panel/src/media.rs",
        "baza.join(n).join(\"wiedza.py\").is_file()",
        "fallback obok plugin.yaml przy sprawdzaniu wtyczki jarvo-wiedza (zapis przez jarvo_skarbiec)",
    ),
    (
        "jarvo-skrypty/src/cad.rs",
        "Command::new(&py)",
        "zewnętrzny silnik build123d w venv-cad (odczyt wersji pakietu)",
    ),
    (
        "jarvo-skrypty/src/cad.rs",
        "\"jarvo\", \"przy_uzyciu.py\"",
        "fallback dla starszej wersji obok sprawdzenia vendor/natywne.lock.json",
    ),
    (
        "jarvo-skrypty/src/cad_model.rs",
        "Command::new(&py)",
        "zewnętrzny silnik build123d w venv-cad (uruchomienie modelu użytkownika)",
    ),
    (
        "jarvo-skrypty/src/ostrozna.rs",
        "\"jarvo\", \"przy_uzyciu.py\"",
        "fallback dla starszej wersji obok sprawdzenia vendor/natywne.lock.json",
    ),
    (
        "jarvo-skrypty/src/poczekalnia.rs",
        "python_hermesa",
        "styk poczekalni z kodem Hermesa (HERMES_SRC)",
    ),
    (
        "jarvo-skrypty/src/poczekalnia.rs",
        "Command::new(&py)",
        "styk poczekalni z kodem Hermesa (HERMES_SRC)",
    ),
    (
        "jarvo-skrypty/src/swiat.rs",
        "Command::new(python)",
        "cienki styk obrazu Pillow (site/tools/swiat_model.py)",
    ),
    (
        "jarvo-telefon/src/cli.rs",
        "python_hermesa",
        "implementacja traita zwracająca ścieżkę Pythona Hermesa dla MCP telefonu",
    ),
    (
        "jarvo-wideo/src/narzedzia.rs",
        "Command::new(python_s.as_str())",
        "kontrola zewnętrznych venvów narzędzi wideo (mgaudio/earshot/playwright)",
    ),
    (
        "jarvo-wideo/src/projekt.rs",
        "Command::new(py.as_path())",
        "zewnętrzny generator efektów dźwiękowych earshot (venv-earshot)",
    ),
    (
        "jarvo-wideo/src/wideo_lib.rs",
        "Command::new(&python)",
        "zewnętrzny pakiet edge-tts (brak natywnego odpowiednika)",
    ),
];

fn zbierz_rs(katalog: &Path, wynik: &mut Vec<PathBuf>) {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return;
    };
    for wpis in wpisy.flatten() {
        let p = wpis.path();
        if p.is_dir() {
            zbierz_rs(&p, wynik);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            wynik.push(p);
        }
    }
}

fn podejrzane_command_new(linia: &str) -> bool {
    let mut reszta = linia;
    while let Some(idx) = reszta.find("Command::new(") {
        let po = &reszta[idx + "Command::new(".len()..];
        let mut glebokosc = 1usize;
        let mut koniec = po.len();
        for (i, c) in po.char_indices() {
            match c {
                '(' => glebokosc += 1,
                ')' => {
                    glebokosc -= 1;
                    if glebokosc == 0 {
                        koniec = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let arg = &po[..koniec];
        let lower = arg.to_ascii_lowercase();
        if lower.contains("python")
            || lower.contains("sys_executable")
            || lower.contains("py_os")
            || lower == "&py"
            || lower == "py"
            || lower.contains("(py)")
            || lower.contains("py.as_")
        {
            return true;
        }
        reszta = &po[koniec..];
    }
    false
}

fn podejrzane_sprawdzenie_py(linia: &str) -> bool {
    if !(linia.contains(".is_file()") || linia.contains(".exists()")) {
        return false;
    }
    ZASTAPIONE_SKRYPTY.iter().any(|s| {
        let cudz = format!("\"{s}\"");
        linia.contains(&cudz)
    })
}

fn podejrzana_linia(linia: &str) -> bool {
    let t = linia.trim();
    if t.starts_with("//") {
        return false;
    }
    if t.contains("wideo_skrypt") || t.contains("python_hermesa(") || t.contains("uruchom_python_hermesa(") {
        return true;
    }
    if podejrzane_command_new(t) {
        return true;
    }
    podejrzane_sprawdzenie_py(t)
}

#[test]
fn brak_nowych_wywolan_pythona_w_zrodlach() {
    let rust_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("katalog rust/")
        .to_path_buf();
    let mut uzyte: BTreeSet<usize> = BTreeSet::new();
    let mut naruszenia: Vec<String> = Vec::new();

    let mut katalogi: Vec<PathBuf> = fs::read_dir(&rust_root)
        .expect("odczyt rust/")
        .flatten()
        .map(|w| w.path())
        .filter(|p| p.is_dir())
        .collect();
    katalogi.sort();

    for skrzynia in katalogi {
        let nazwa = skrzynia.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if POMIJANE_SKRZYNIE.contains(&nazwa) {
            continue;
        }
        let src = skrzynia.join("src");
        if !src.is_dir() {
            continue;
        }
        let mut pliki = Vec::new();
        zbierz_rs(&src, &mut pliki);
        pliki.sort();
        for plik in pliki {
            let rel = plik
                .strip_prefix(&rust_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let tekst = fs::read_to_string(&plik).expect("odczyt źródła .rs");
            let mut w_testach = false;
            for (nr, linia) in tekst.lines().enumerate() {
                if linia.trim().starts_with("#[cfg(test)]") {
                    w_testach = true;
                }
                if w_testach || !podejrzana_linia(linia) {
                    continue;
                }
                let mut dopasowano = false;
                for (idx, &(w_rel, w_frag, _powod)) in WYJATKI.iter().enumerate() {
                    if rel == w_rel && linia.contains(w_frag) {
                        uzyte.insert(idx);
                        dopasowano = true;
                        break;
                    }
                }
                if !dopasowano {
                    naruszenia.push(format!("{rel}:{}: {}", nr + 1, linia.trim()));
                }
            }
        }
    }

    let mut nieuzyte: Vec<String> = Vec::new();
    for (idx, &(w_rel, w_frag, powod)) in WYJATKI.iter().enumerate() {
        if !uzyte.contains(&idx) {
            nieuzyte.push(format!("{w_rel} [{w_frag}] ({powod})"));
        }
    }

    assert!(
        naruszenia.is_empty(),
        "Znaleziono nowe wywołania/sprawdzenia Pythona poza listą wyjątków:\n{}",
        naruszenia.join("\n")
    );
    assert!(
        nieuzyte.is_empty(),
        "Nieaktualne wpisy na liście wyjątków (usuń je):\n{}",
        nieuzyte.join("\n")
    );
}
