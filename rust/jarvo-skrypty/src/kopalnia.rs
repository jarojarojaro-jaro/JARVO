//! Natywne wejście `jarvo skrypt kopalnia`: materiał do porannego briefu (gotowy moduł rdzenia `profiles_kopalnia`).
//!
//! Implementuje traity `profiles_kopalnia::Sciezki` i `Briefy` bez Pythona: katalogi z `profiles__sciezki`,
//! sesje zwykłych rozmów z `profiles__sciezki::sesje_zwyklej_rozmowy` i wzorzec wiersza briefu z `profiles_briefy`.

use crate::ios_ci::{wypisz};
use std::collections::HashSet;
use std::io::{self};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles__sciezki::{self, BladDzieci, DzieciSesji};
use jarvo_narzedzia::profiles_briefy;
use jarvo_narzedzia::profiles_kopalnia as rdzen;

struct Sciezki;

struct DzieciBazy<'a> {
    baza: &'a rdzen::Baza,
}

impl DzieciSesji<Blad> for DzieciBazy<'_> {
    fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, BladDzieci<Blad>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let znaki = vec!["?"; ids.len()].join(",");
        let sql = format!("SELECT id FROM sessions WHERE parent_session_id IN ({znaki})");
        let parametry: Vec<rdzen::Parametr> = ids.iter().cloned().map(rdzen::Parametr::Tekst).collect();
        let mut nic = || -> io::Result<()> { Ok(()) };
        match self.baza.zapytanie_z_przerwaniem(&sql, &parametry, &mut nic) {
            Ok(wiersze) => Ok(wiersze
                .into_iter()
                .filter_map(|wiersz| wiersz.into_iter().next())
                .map(|v| tekst_pythona(&v))
                .collect()),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite,
                ..
            }) => Err(BladDzieci::Sqlite),
            Err(blad) => Err(BladDzieci::Inne(blad)),
        }
    }
}

impl rdzen::Sciezki for Sciezki {
    fn dane(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::dane(&Proces)
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::skarbiec(&Proces)
    }

    fn sesje_zwyklej_rozmowy(&self, dane: &Path, baza: &rdzen::Baza) -> Result<HashSet<String>, Blad> {
        let mut dzieci = DzieciBazy { baza };
        let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
        profiles__sciezki::sesje_zwyklej_rozmowy::<Blad>(dane, &Proces, Some(&mut dzieci), &mut przerwanie)
    }
}

static WIERSZ_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(profiles_briefy::WZOR_WIERSZ).expect("wzór wiersza briefu"));

struct Briefy;

impl rdzen::Briefy for Briefy {
    fn folder(&self) -> Result<String, Blad> {
        Ok(profiles_briefy::FOLDER.to_owned())
    }

    fn wiersz(&self, linia: &str) -> Result<Option<rdzen::WierszBriefu>, Blad> {
        let Some(dopasowanie) = WIERSZ_RE.captures(linia) else {
            return Ok(None);
        };
        let grupa = |i: usize| dopasowanie.get(i).map_or_else(String::new, |g| g.as_str().to_owned());
        Ok(Some(rdzen::WierszBriefu {
            numer: grupa(1),
            decyzja: grupa(2),
            odpowiedz: grupa(3),
            co_zrobione: grupa(5),
        }))
    }
}

const POMOC: &str = "Kopalnia pomysłów: dane do porannego briefu bez modelu (JSON): wiadomości właściciela i zmienione notatki
skarbca z 48 h, własne skille floty, wcześniejsze pomysły z briefów z odpowiedziami.

    jarvo skrypt kopalnia
";

/// Uruchamia `jarvo skrypt kopalnia` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    if argv.iter().any(|a| a == "-h" || a == "--help") {
        wypisz(false, POMOC);
        return 0;
    }
    let sciezki = Sciezki;
    let briefy = Briefy;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(&sciezki, &briefy, &mut przerwanie) {
        Ok(wynik) => {
            wypisz(false, &wynik.wyjscie);
            wypisz(true, &wynik.bledy);
            wynik.kod
        }
        Err(blad) => {
            wypisz(true, &format!("{blad}\n"));
            1
        }
    }
}
