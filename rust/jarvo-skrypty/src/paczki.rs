//! Natywne wejście `paczki.py`: paczka npm przed `npx expo install`
//! (`jarvo_rdzen::profiles_paczki`).
//!
//! Implementuje trait `Zaleznosci` bez Pythona: `mobile_lib` z gotowego modułu rdzenia, szablon JARVO
//! z instalacji, moduły profilu zgodności i rejestr npm. Wypisuje te same teksty na stdout i stderr oraz
//! zwraca kod wyjścia jak oryginalny skrypt (`prog` to `paczki.py`).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::sciezka::{zlacz, zlacz_wiele};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_mobile_lib as ml;
use jarvo_rdzen::profiles_paczki as rdzen;
use serde_json::Value;

/// Moduły z `zgodnosc.UPRAWNIENIA` (kolejność i powtórzenia jak w oryginalnym słowniku).
const MODULY_ZGODNOSCI: [&str; 10] = [
    "expo-camera",
    "expo-image-picker",
    "expo-location",
    "expo-location",
    "expo-notifications",
    "expo-contacts",
    "expo-calendar",
    "expo-audio",
    "expo-local-authentication",
    "expo-tracking-transparency",
];

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn szablon_w(kat: &Path) -> Option<PathBuf> {
    for kandydat in [
        zlacz_wiele(kat, &["profiles", "jarvo-mobile", "templates", "expo-jarvo"]),
        zlacz_wiele(kat, &["templates", "expo-jarvo"]),
    ] {
        if zlacz(&kandydat, "package.json").is_file() {
            return Some(kandydat);
        }
    }
    None
}

fn szukaj_szablonu(kat: &Path) -> Option<PathBuf> {
    szablon_w(kat).or_else(|| szablon_w(&kat.join("app")))
}

/// Szablon `templates/expo-jarvo` z instalacji: `JARVO_REPO`, `HERMES_HOME`, obok binarki albo bieżącego katalogu.
fn szablon() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(repo);
        if let Some(znaleziony) = szukaj_szablonu(&kat) {
            return znaleziony;
        }
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(home);
        for przodek in kat.ancestors() {
            if let Some(znaleziony) = szukaj_szablonu(przodek) {
                return znaleziony;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if let Some(znaleziony) = szukaj_szablonu(przodek) {
                return znaleziony;
            }
        }
    }
    if let Ok(kat) = std::env::current_dir() {
        for przodek in kat.ancestors() {
            if let Some(znaleziony) = szukaj_szablonu(przodek) {
                return znaleziony;
            }
        }
    }
    PathBuf::from("profiles/jarvo-mobile/templates/expo-jarvo")
}

/// Wyjątki łapane przez `rejestr` w oryginale: `ConnectionError`, `Blokada` i `ValueError` (także błędy JSON/UTF-8).
fn lapiety(blad: &Blad) -> bool {
    match blad {
        Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::Polaczenie | Rodzaj::Blokada | Rodzaj::ZlaWartosc
        ),
        Blad::System { .. } => false,
    }
}

fn opcje_ml(pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> ml::Opcje {
    let naglowki: Vec<(String, String)> = naglowki
        .map(|pary| {
            pary.iter()
                .map(|(klucz, wartosc)| ((*klucz).to_owned(), (*wartosc).to_owned()))
                .collect()
        })
        .unwrap_or_default();
    ml::Opcje {
        pamiec_h,
        naglowki,
        ..ml::Opcje::default()
    }
}

struct ZaleznosciNatywne;

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    fn szablon(&mut self) -> Result<PathBuf, Blad> {
        Ok(szablon())
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
        Ok(ml::czytaj_json(p))
    }

    fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad> {
        Ok(MODULY_ZGODNOSCI.iter().map(|modul| (*modul).to_owned()).collect())
    }

    fn dzis(&mut self) -> Result<rdzen::Data, Blad> {
        let d = ml::dzis()?;
        rdzen::Data::nowa(d.rok, d.miesiac, d.dzien)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "invalid date"))
    }

    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<rdzen::WynikJson, Blad> {
        let opcje = opcje_ml(pamiec_h, naglowki);
        let cache = ml::cache_path()?;
        let pauza = ml::pauza_s()?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match ml::json_z(url, &opcje, &cache, pauza, &mut przerwanie) {
            Ok(wartosc) => Ok(rdzen::WynikZewn::Ok(wartosc)),
            Err(blad) if lapiety(&blad) => Ok(rdzen::WynikZewn::Lapiety(blad.to_string())),
            Err(blad) => Err(blad),
        }
    }

    fn pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<rdzen::WynikPobrania, Blad> {
        let opcje = opcje_ml(pamiec_h, naglowki);
        let cache = ml::cache_path()?;
        let pauza = ml::pauza_s()?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match ml::pobierz(url, &opcje, &cache, pauza, &mut przerwanie) {
            Ok(odp) => Ok(rdzen::WynikZewn::Ok(rdzen::Odpowiedz {
                kod: odp.kod,
                tresc: odp.tresc,
            })),
            Err(blad) if lapiety(&blad) => Ok(rdzen::WynikZewn::Lapiety(blad.to_string())),
            Err(blad) => Err(blad),
        }
    }

    fn rejestr(
        &mut self,
        nazwa: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, Blad> {
        rdzen::rejestr(nazwa, &mut *self, przerwanie)
    }
}

/// Uruchamia `paczki.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main("paczki.py", argv, &mut zaleznosci, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie, bledy })
        | Ok(rdzen::WynikMain::SystemExitKod { kod, wyjscie, bledy }) => {
            wypisz_stdout(&wyjscie);
            wypisz_stderr(&bledy);
            kod
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
