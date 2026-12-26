//! Skarbiec wiedzy w instalacji floty: zasiew z `jarvo-wiedza` na plikach builda i lint.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::parsuj_json_pythona;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki};
use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::skarbiec::Skarbiec;
use jarvo_skarbiec::wektory::KlientWektorow;
use jarvo_wiedza::zasiew;

/// Zasiew skarbca z `<build>/wiedza` i kodu Jarva, potem indeks i wektory. Zwraca wiersze dla dziennika instalacji.
pub(crate) fn zasiej(jd: &Path, build: &Path, repo_app: &Path) -> Result<Vec<String>, Blad> {
    let root = jd.join("knowledge");
    let stan = jd.join("state");
    fs::create_dir_all(&root).map_err(|e| Blad::systemu(e, &root))?;
    fs::create_dir_all(&stan).map_err(|e| Blad::systemu(e, &stan))?;
    let sk = Skarbiec::nowy(&root, &stan)?;
    let wiedza = build.join("wiedza");
    let fleet_path = wiedza.join("fleet.json");
    let fleet = parsuj_json_pythona(&przenosne::czytaj_tekst(&fleet_path, Kodowanie::Utf8, 10)?)
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("{}: {e}", fleet_path.display())))?;
    // katalog profili obok danych po rozwiązaniu ścieżki skarbca (dowiązania, krótkie nazwy 8.3)
    let profile = rodzic_pathlib(&rodzic_pathlib(&sk.root)).join("profiles");
    let raport = zasiew::zasiej(
        &sk,
        &json!({
            // wartość innego typu niż słownik to flota bez agentów, a nie powód do przerwania instalacji
            "fleet": fleet.as_object(),
            "repo": tekst_sciezki(&wiedza.join("repo")),
            "tozsamosc": tekst_sciezki(&wiedza.join("tozsamosc")),
            "schema": tekst_sciezki(&repo_app.join("wiedza").join("SCHEMA.md")),
            "bledy": tekst_sciezki(&repo_app.join("wiedza").join("bledy")),
            "docs": tekst_sciezki(&repo_app.join("docs")),
            "profile": tekst_sciezki(&profile),
        }),
    )?;
    let mut ix = Indeks::nowy(sk.clone())?;
    let mut wyjscie: Vec<String> = Vec::new();
    if !fleet.is_object() {
        wyjscie.push(format!(
            "! {} nie jest słownikiem, zasiew bez agentów",
            fleet_path.display()
        ));
    }
    let podsumowanie = zasiew::zaindeksuj(&sk, &mut ix, &raport, &mut |t| wyjscie.push(t.to_owned()))?;
    wyjscie.push(podsumowanie);
    let klient = KlientWektorow::nowy(&sk.stan, Some(120.0));
    let w = ix.odswiez_wektory(&klient, Some(120.0), 0.0)?;
    wyjscie.push(indeks::opis_wektorow(&w));
    ix.zamknij();
    Ok(wyjscie)
}

/// Lint skarbca (`wiedza.py lint --json`): raport z pól `lint`, albo `None`, gdy skarbca nie ma.
pub(crate) fn lint_json(jd: &Path) -> Result<Option<Map<String, Value>>, Blad> {
    let root = jd.join("knowledge");
    let stan = jd.join("state");
    if !root.is_dir() {
        return Ok(None);
    }
    let sk = Skarbiec::nowy(&root, &stan)?;
    let mut ix = Indeks::nowy(sk.clone())?;
    let wynik = jarvo_skarbiec::lint::lint(&sk, &mut ix)?;
    ix.zamknij();
    match wynik {
        Value::Object(m) => Ok(Some(m)),
        _ => Ok(Some(Map::new())),
    }
}
