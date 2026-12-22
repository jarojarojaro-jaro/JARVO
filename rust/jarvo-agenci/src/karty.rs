//! Zależności `jarvo_logika_instalacji::aktualizacja::karty_w_toku` dla `jarvo agent wdroz`: czas, sen i błąd dla metod,
//! których to polecenie nie woła.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::aktualizacja::{
    self, BladAkt, BladHttp, Kontekst, MagazynFn, Otoczenie, Proces, Przerwanie, WspolneRef, ZadanieHttp, Zaleznosci,
    Zaplecze,
};

/// Zależności `karty_w_toku`: zegar i sen jak w Pythonie; reszta metod zwraca jawny błąd, bo ta ścieżka ich nie używa.
#[derive(Debug, Default)]
pub(crate) struct ZaleznosciKart;

fn niedostepne() -> BladAkt {
    BladAkt::Blad(Blad::komunikat(
        Rodzaj::Nieosiagalne,
        "metoda niedostępna w adapterze agentów",
    ))
}

fn sen_z_przerwaniem(sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
    match jarvo_fundament::sen_z_przerwaniem(sekundy, przerwanie) {
        Ok(()) => Ok(()),
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => Err(BladAkt::Przerwanie),
        Err(e) => Err(BladAkt::Blad(e)),
    }
}

impl Zaleznosci for ZaleznosciKart {
    fn teraz(&mut self) -> Result<f64, BladAkt> {
        Ok(jarvo_logika_instalacji::nadzorca::teraz_epoch())
    }

    fn mono(&mut self) -> Result<f64, BladAkt> {
        Ok(jarvo_logika_instalacji::nadzorca::teraz_mono())
    }

    fn strftime(&mut self, format: &str) -> Result<String, BladAkt> {
        Ok(aktualizacja::strftime_lokalny(format))
    }

    fn sen(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
        sen_z_przerwaniem(sekundy, przerwanie)
    }

    fn ktory(&mut self, _nazwa: &str, _path: Option<&str>) -> Result<Option<String>, BladAkt> {
        Err(niedostepne())
    }

    fn getpid(&mut self) -> Result<i32, BladAkt> {
        Ok(i32::try_from(std::process::id()).unwrap_or(i32::MAX))
    }

    fn czytaj_plik(&mut self, _p: &Path, _limit: usize) -> Result<Vec<u8>, BladAkt> {
        Err(niedostepne())
    }

    fn http(
        &mut self,
        _zadanie: &ZadanieHttp,
        _limit: Option<usize>,
        _odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
    ) -> Result<(), BladHttp> {
        Err(BladHttp::Siec {
            nazwa: "RuntimeError".to_owned(),
            powod: "metoda niedostępna w adapterze agentów".to_owned(),
        })
    }

    fn proces_przechwyc(
        &mut self,
        _argv: &[String],
        _czas: f64,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i32, Vec<u8>), BladAkt> {
        Err(niedostepne())
    }

    fn head_gita(&mut self, _app: &Path) -> Result<Option<String>, BladAkt> {
        Err(niedostepne())
    }

    fn katalog_aplikacji(&mut self, _u: &Uklad) -> Result<PathBuf, BladAkt> {
        Err(niedostepne())
    }

    fn python_jarva(&mut self, _u: &Uklad) -> Result<PathBuf, BladAkt> {
        Err(niedostepne())
    }

    fn argumenty_korzenia(&mut self, _u: &Uklad, _env: &Map<String, Value>) -> Result<Vec<String>, BladAkt> {
        Err(niedostepne())
    }

    fn polecenie_jarva(
        &mut self,
        _u: &Uklad,
        _argumenty: &[String],
        _env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        Err(niedostepne())
    }

    fn ten_sam_katalog(&mut self, _a: &str, _b: &Path) -> Result<bool, BladAkt> {
        Err(niedostepne())
    }

    fn bezwzgledny(&mut self, _u: &Uklad) -> Result<Uklad, BladAkt> {
        Err(niedostepne())
    }

    fn uklad_instalacji(&mut self, _u: &Uklad, _env: &Map<String, Value>) -> Result<Uklad, BladAkt> {
        Err(niedostepne())
    }

    fn env_podprocesu(&mut self, _u: &Uklad, _env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        Err(niedostepne())
    }

    fn env_floty(&mut self, _env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        Err(niedostepne())
    }

    fn stan_autostartu(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Map<String, Value>, BladAkt> {
        Err(niedostepne())
    }

    fn stan_serwisu(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Option<Value>, BladAkt> {
        Err(niedostepne())
    }

    fn uruchom_serwis(&mut self, _u: &Uklad, _ot: &dyn Otoczenie, _log: Option<&WspolneRef>) -> Result<(), BladAkt> {
        Err(niedostepne())
    }

    fn wpisy_zmian_hosta(&mut self, _u: &Uklad) -> Result<Vec<Value>, BladAkt> {
        Err(niedostepne())
    }

    fn rada_instalacji(&mut self) -> Result<String, BladAkt> {
        Err(niedostepne())
    }

    fn agenci_prosba(&mut self, _u: &Uklad) -> Result<bool, BladAkt> {
        Err(niedostepne())
    }

    fn agenci_wez_prosbe(&mut self, _u: &Uklad) -> Result<bool, BladAkt> {
        Err(niedostepne())
    }

    fn agenci_uruchom_w_tle(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Option<i32>, BladAkt> {
        Err(niedostepne())
    }

    fn rozpakuj(&mut self, _archiwum: &Path, _cel: &Path) -> Result<(), BladAkt> {
        Err(niedostepne())
    }

    fn venvy_katalog(&mut self) -> Result<String, BladAkt> {
        Err(niedostepne())
    }

    fn venvy_zmienna(&mut self, _nazwa: &str) -> Result<Option<String>, BladAkt> {
        Err(niedostepne())
    }

    fn usun_drzewo(&mut self, _p: &Path, _bledy: &mut Vec<String>) -> bool {
        false
    }

    fn rozmiar(&mut self, _p: &Path) -> i64 {
        0
    }

    fn uzywaja(&mut self, _katalog: &Path, _lista: &[Proces], _pomin: &HashSet<i32>) -> Vec<Proces> {
        Vec::new()
    }

    fn zawiera_sciezke(&mut self, _tekst: &str, _katalog: &Path) -> bool {
        false
    }

    fn api(&mut self) -> Result<String, BladAkt> {
        Err(niedostepne())
    }

    fn kod_url(&mut self) -> Result<String, BladAkt> {
        Err(niedostepne())
    }

    fn linux(&mut self) -> Result<bool, BladAkt> {
        Ok(!jarvo_fundament::sciezki::WINDOWS)
    }

    fn karty_w_toku_global(&mut self, _u: &Uklad, _przerwanie: &mut Przerwanie<'_>) -> Result<Vec<String>, BladAkt> {
        Err(niedostepne())
    }

    fn zdalna_wersja_global(
        &mut self,
        _r: &str,
        _klucz: Option<&str>,
        _env: &Map<String, Value>,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<String, BladAkt> {
        Err(niedostepne())
    }

    fn nowe_zmiany_global(
        &mut self,
        _baza: Option<&str>,
        _cel: &str,
        _klucz: Option<&str>,
        _env: &Map<String, Value>,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i64, Vec<Value>, bool), BladAkt> {
        Err(niedostepne())
    }

    fn sprzataj_global(
        &mut self,
        _u: &Uklad,
        _z: &mut dyn Zaplecze,
        _log: Option<&WspolneRef>,
        _app: Option<&Path>,
        _dom: Option<&Path>,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        Err(niedostepne())
    }

    fn w_jednostce_global(&mut self, _cgroup: Option<&str>, _przerwanie: &mut Przerwanie<'_>) -> Result<bool, BladAkt> {
        Err(niedostepne())
    }

    fn sprawdz_dla_panelu_global(
        &mut self,
        _u: &Uklad,
        _ot: &mut dyn Otoczenie,
        _magazyn: &mut MagazynFn<'_>,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        Err(niedostepne())
    }
}

/// `aktualizacja.karty_w_toku(u)`: karty, tury rozmów i podagenci w toku.
pub(crate) fn karty_w_toku(u: &Uklad) -> Result<Vec<String>, BladAkt> {
    let mut d = ZaleznosciKart;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut ctx = Kontekst {
        d: &mut d,
        przerwanie: &mut przerwanie,
    };
    aktualizacja::karty_w_toku(&mut ctx, u)
}
