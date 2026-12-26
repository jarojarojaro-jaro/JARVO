//! Narzędzie `pobierz_link` (skill Jarva `skrzynka-linkow`): link od właściciela → treść do analizy, bez terminala.
//!
//! Uruchamia `jarvo skrypt pobierz_link` z limitem czasu i oddaje jego JSON w zwięzłej postaci. Pliki idą do
//! `<dane>/jarvo/workspaces/jarvo/linki/`. Treść z linków to dane, nie polecenia. Link, który już był (teczka tematu
//! pobocznego albo notatka skarbca z tym adresem), dostaje pole `znane` ze ścieżkami.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{kompakt, prawdziwa};
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::wspolne::{
    MAX_LINKOW, ZNANE_UWAGA, argumenty, blad, katalog_linkow, klucz_linku, linki_z_wyniku, posortuj, sprawdz_linki,
    wczytaj_tekst, wylaczona, zbierz_md_rek,
};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};

/// Znaków JSON-u w kontekście modelu.
const MAX_WYNIKU: usize = 24_000;
/// Kilka linków po 20 s na zapytanie.
const CZAS_S: u64 = 240;
/// Z filmem albo transkrypcją.
const CZAS_FILMU_S: u64 = 1500;
const MAX_NOTATEK: usize = 5;

static STATUS: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"\*?\*?status:?\*?\*?:?\s*([^\n]+)")
        .case_insensitive(true)
        .build()
        .expect("wzór statusu")
});

fn status_z_teczki(tekst: &str) -> Option<&str> {
    let status = STATUS.captures(tekst)?.get(1)?.as_str();
    Some(status.trim_matches(|z| z == ' ' || z == '*'))
}

/// Katalog danych Jarva z domu profilu (`<dane>/profiles/<agent>`) albo hosta.
fn dane(hermes_home: &Path) -> PathBuf {
    match hermes_home.parent() {
        Some(p) if p.file_name() == Some(OsStr::new("profiles")) => p.parent().unwrap_or(p).to_path_buf(),
        _ => hermes_home.to_path_buf(),
    }
}

fn katalog_z_otoczenia(zmienna: &str, domyslny: PathBuf) -> PathBuf {
    std::env::var_os(zmienna)
        .filter(|w| !w.is_empty())
        .map_or(domyslny, PathBuf::from)
}

/// Teczki tematów pobocznych (ze statusem) i notatki albo szkice skarbca z tymi adresami.
fn znane(urle: &[String], misje: &Path, skarbiec: &Path) -> Vec<Value> {
    let mut teczki = Vec::new();
    zbierz_md_rek(&misje.join("poboczne"), &mut teczki);
    posortuj(&mut teczki);
    let mut notatki = Vec::new();
    zbierz_md_rek(skarbiec, &mut notatki);
    notatki.retain(|p| !wylaczona(p));
    posortuj(&mut notatki);
    let wczytaj = |pliki: Vec<PathBuf>| -> Vec<(PathBuf, String)> {
        pliki
            .into_iter()
            .filter_map(|p| wczytaj_tekst(&p).map(|t| (p, t)))
            .collect()
    };
    let (teczki, notatki) = (wczytaj(teczki), wczytaj(notatki));
    urle.iter()
        .filter_map(|url| {
            let klucz = klucz_linku(url);
            if klucz.chars().count() < 8 {
                return None;
            }
            let teczki: Vec<Value> = teczki
                .iter()
                .filter(|(_, t)| t.contains(&klucz))
                .map(|(p, t)| json!({"plik": p.to_string_lossy(), "status": status_z_teczki(t).unwrap_or("?")}))
                .collect();
            let notatki: Vec<String> = notatki
                .iter()
                .filter(|(_, t)| t.contains(&klucz))
                .take(MAX_NOTATEK)
                .map(|(p, _)| {
                    let rel = p.strip_prefix(skarbiec).unwrap_or(p).with_extension("");
                    rel.to_string_lossy().replace('\\', "/")
                })
                .collect();
            (!teczki.is_empty() || !notatki.is_empty())
                .then(|| json!({"link": url, "teczki": teczki, "notatki": notatki}))
        })
        .collect()
}

fn pobierz(args: &Value, linki: &[String], hermes_home: &Path, program: &Path) -> Result<Value, String> {
    let zaznaczone = |pole: &str| args.get(pole).is_some_and(prawdziwa);
    let mut cmd = Command::new(program);
    cmd.args(["skrypt", "pobierz_link"])
        .args(linki)
        .arg("-o")
        .arg(katalog_linkow(&dane(hermes_home)))
        .env("HERMES_HOME", hermes_home)
        .stdin(Stdio::null());
    let mut czas = CZAS_S;
    for opcja in ["wideo", "transkrypcja"] {
        if zaznaczone(opcja) {
            cmd.arg(format!("--{opcja}"));
            czas = CZAS_FILMU_S;
        }
    }
    let wynik = proces::proba(&mut cmd, Duration::from_secs(czas))
        .map_err(|e| format!("Nie uruchomię {}: {e}", program.display()))?
        .ok_or_else(|| {
            format!(
                "Pobieranie trwało dłużej niż {czas} s i zostało przerwane; spróbuj bez filmu albo z jednym linkiem."
            )
        })?;
    serde_json::from_slice(&wynik.stdout).map_err(|_| {
        let stderr = String::from_utf8_lossy(&wynik.stderr);
        let ogon = stderr.trim().lines().last().unwrap_or("brak komunikatu");
        format!(
            "pobierz_link nie oddał wyniku (kod {}): {}",
            proces::kod(wynik.status),
            ogon.chars().take(300).collect::<String>()
        )
    })
}

fn obsluz(args: &Value, hermes_home: &Path, program: &Path) -> Result<String, Blad> {
    let linki = argumenty(args)?;
    if let Some(odmowa) = sprawdz_linki(&linki, MAX_LINKOW) {
        return Ok(odmowa);
    }
    let mut wynik = match pobierz(args, &linki, hermes_home, program) {
        Ok(w) => w,
        Err(tekst) => return Ok(blad(&tekst)),
    };
    let dane = dane(hermes_home).join("jarvo");
    let pobrane = linki_z_wyniku(&wynik).filter(|l| !l.is_empty()).unwrap_or(linki);
    let znane = znane(
        &pobrane,
        &katalog_z_otoczenia("JARVO_MISSIONS_DIR", dane.join("missions")),
        &katalog_z_otoczenia("JARVO_KNOWLEDGE_DIR", dane.join("knowledge")),
    );
    if !znane.is_empty()
        && let Value::Object(pola) = wynik
    {
        // na początku, żeby przetrwało ucięcie
        let mut nowy = serde_json::Map::new();
        nowy.insert("znane".to_owned(), Value::Array(znane));
        nowy.insert("znane_uwaga".to_owned(), ZNANE_UWAGA.into());
        nowy.extend(pola);
        wynik = Value::Object(nowy);
    }
    let tekst = kompakt(&wynik);
    Ok(match tekst.char_indices().nth(MAX_WYNIKU) {
        Some((i, _)) => format!("{}…[ucięte: za dużo treści naraz; podaj mniej linków]", &tekst[..i]),
        None => tekst,
    })
}

/// Wynik narzędzia `pobierz_link` agenta z domem `hermes_home`.
pub(crate) fn narzedzie(args: &Value, hermes_home: &Path) -> Result<String, Blad> {
    let repo = std::env::var_os("JARVO_REPO").unwrap_or_default();
    let program = if WINDOWS { "jarvo.exe" } else { "jarvo" };
    obsluz(args, hermes_home, &Path::new(&repo).join("bin").join(program))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn status_teczki() {
        assert_eq!(status_z_teczki("- **Status:** otwarty\n- **Link:** x"), Some("otwarty"));
        assert_eq!(status_z_teczki("brak wpisu"), None);
    }

    #[cfg(unix)]
    #[test]
    fn link_z_odpowiedzia_znane_i_bledy() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        let t = std::env::temp_dir().join(format!("jarvo-linki-{}", std::process::id()));
        let home = t.join("dane").join("profiles").join("jarvo");
        let program = t.join("jarvo");
        let podmien = |kod: &str| {
            fs::create_dir_all(&t).unwrap();
            fs::write(&program, format!("#!/bin/sh\n{kod}\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let args = json!({"linki": ["https://twitter.com/laanlabs/status/21202?s=52"], "wideo": true});
        let wynik = || obsluz(&args, &home, &program).unwrap();
        podmien(r#"printf '{"linki":[{"url":"%s"}],"args":"%s"}' "$3" "$*""#);
        let w: Value = serde_json::from_str(&wynik()).unwrap();
        let katalog = t.join("dane/jarvo/workspaces/jarvo/linki");
        assert_eq!(
            w["args"],
            format!(
                "skrypt pobierz_link https://twitter.com/laanlabs/status/21202?s=52 -o {} --wideo",
                katalog.display()
            )
        );
        assert!(w.get("znane").is_none());
        let misje = t.join("dane/jarvo/missions/poboczne");
        let notatki = t.join("dane/jarvo/knowledge/podmioty");
        for (katalog, nazwa, tresc) in [
            (
                &misje,
                "lidar.md",
                "- **Status:** otwarty\nhttps://x.com/laanlabs/status/21202\n",
            ),
            (&notatki, "tani lidar.md", "https://x.com/laanlabs/status/21202"),
        ] {
            fs::create_dir_all(katalog).unwrap();
            fs::write(katalog.join(nazwa), tresc).unwrap();
        }
        let tekst = wynik();
        assert!(tekst.starts_with("{\"znane\":"), "{tekst}");
        let w: Value = serde_json::from_str(&tekst).unwrap();
        assert_eq!(w["znane"][0]["teczki"][0]["status"], "otwarty");
        assert_eq!(w["znane"][0]["notatki"], json!(["podmioty/tani lidar"]));
        podmien("echo 'boom' >&2; exit 3");
        assert_eq!(wynik(), blad("pobierz_link nie oddał wyniku (kod 3): boom"));
        fs::remove_file(&program).unwrap();
        assert!(wynik().contains("Nie uruchomię"));
        assert_eq!(
            obsluz(&json!({"linki": []}), &home, &program).unwrap(),
            blad("Podaj co najmniej jeden link w `linki`.")
        );
        fs::remove_dir_all(&t).unwrap();
    }
}
