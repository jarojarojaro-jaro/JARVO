//! Baza wiedzy sesji omp (Operator, Kernel) dla tego samego silnika co skarbiec Jarva (docs/WIEDZA.md §4c).
//!
//! Baza jest osobna i tylko do czytania: indeks i wektory leżą w stanie sesji, a notatki pisze sam agent sesji.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_logika_wiedzy::mozg_sesji::{self, Konfig, NIEAKTUALNE, Znalezione};
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::jezyk;
use jarvo_skarbiec::skarbiec::Skarbiec;
use jarvo_skarbiec::wektory::Osadzacz;

use crate::szukanie::{self, Szukanie, rdzenie};
use crate::{dopytanie, doslownie, przed, szkic, tematy};

/// Konfiguracja `panel.wiedza` sesji `klucz` z `konfig/sesje.json` obok katalogu stanu; `None`: nie ma takiej bazy.
pub(crate) fn konfig(stan: &Path, klucz: &str) -> Result<Option<Konfig>, Blad> {
    let Some(jarvo) = stan.parent() else {
        return Ok(None);
    };
    let plik = jarvo.join("konfig").join("sesje.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) else {
        return Ok(None);
    };
    let sesje: Value = serde_json::from_str(&tekst).unwrap_or(Value::Null);
    let wpis = &sesje[klucz];
    let skrzynka = mozg_sesji::sciezka(wpis.get("skrzynka"), None)?;
    mozg_sesji::konfig(wpis["panel"].get("wiedza"), skrzynka.as_deref(), klucz)
}

pub(crate) fn skarbiec(cfg: &Konfig) -> Result<Skarbiec, Blad> {
    std::fs::create_dir_all(&cfg.stan).map_err(|e| Blad::systemu(e, &cfg.stan))?;
    Skarbiec::nowy_z_pominem(&cfg.katalog, &cfg.stan, cfg.pomin.clone())
}

/// Notatka zastąpiona albo wycofana nie wraca do rozmowy.
pub(crate) fn aktualna(n: &Value) -> bool {
    !n["status"].as_str().is_some_and(|s| NIEAKTUALNE.contains(&s))
}

/// Szukanie przed turą, takie jak u Jarva: słowa, wektory, dopytanie i główny temat, jeśli baza ma `tematy/`.
/// `jarvo`: skarbiec instalacji, z którego jest język właściciela (tak samo w `linie_notatek`).
pub fn szukaj(
    ix: &mut Indeks,
    q: &str,
    poprzednie: &[String],
    limit: usize,
    wektory: Option<&dyn Osadzacz>,
    jarvo: Option<&Skarbiec>,
) -> Result<Znalezione, Blad> {
    let opcje = Szukanie {
        limit,
        wektory,
        wlasna_baza: true,
        ..Default::default()
    };
    let (notatki, temat) = dopytanie::szukaj(ix, q, poprzednie, &opcje, "")?;
    let temat = temat.map(|mut t| {
        t.en = jarvo.is_some_and(jezyk::angielski);
        (t.rel.clone(), tematy::blok_przypomnienia(&t, q))
    });
    Ok(Znalezione {
        dokladnych: notatki.len(),
        notatki,
        temat,
    })
}

pub fn linie_notatek(
    ix: &Indeks,
    notatki: &[Value],
    q: &str,
    poprzednie: &[String],
    dokladnych: usize,
    znakow: usize,
    jarvo: Option<&Skarbiec>,
) -> Result<Vec<String>, Blad> {
    let mut slowa: HashSet<String> = rdzenie(q);
    slowa.extend(poprzednie.iter().flat_map(|p| rdzenie(p)));
    let terminy = szukanie::terminy_notatek(ix, notatki)?;
    let angielski = jarvo.is_some_and(jezyk::angielski);
    Ok(przed::linie_notatek(
        &ix.sk, notatki, &terminy, &slowa, dokladnych, znakow, angielski,
    ))
}

/// Zdania właściciela z rozmowy z tą sesją i z Jarvem, z datą; baza sesji zna tylko to, co agent sam do niej wpisał.
pub fn slowa_wlasciciela(
    ix: &Indeks,
    klucz: &str,
    q: &str,
    poprzednie: &[String],
    notatki: &[Value],
    jarvo: &Skarbiec,
) -> Result<Vec<String>, Blad> {
    let mut wspolny = Indeks::nowy(jarvo.clone())?;
    let sesja = szkic::mozg_sesji(klucz);
    let pytanie = doslownie::Pytanie {
        tekst: q,
        poprzednie,
        rozmowy_z: &[&sesja, doslownie::JARVO],
        tlo: false,
    };
    let zdania = wspolny.baza().map(|db| {
        doslownie::odswiez(db, &jarvo.stan, false);
        doslownie::znajdz(db, &jarvo.stan, &pytanie, || {
            przed::do_porownania(&ix.sk, notatki, None)
        })
    });
    wspolny.zamknij();
    Ok(doslownie::blok(&zdania?, jezyk::angielski(jarvo)))
}

/// Skarbiec instalacji (`<jarvo>/knowledge`), jeśli jest.
pub fn skarbiec_jarva(jarvo: &Path) -> Option<Skarbiec> {
    let root: PathBuf = jarvo.join("knowledge");
    Skarbiec::nowy(&root, &jarvo.join("state")).ok()
}
