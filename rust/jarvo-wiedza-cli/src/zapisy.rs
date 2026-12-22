//! Operacje zapisu skarbca i floty: natywne wykonanie cechy `Zapisy` bez atrap i bez Pythona.

use std::path::Path;

use serde_json::Value;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_wiedzy::wiedza_cli::BladOperacji;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{Skarbiec, WEKTORY_CZAS_ZAPISU_S};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::wykonanie::OtoczenieWiedzy;

/// Zapisowe operacje skarbca i floty (kompilacja, lint, indeks, porządki, wektory, wdrożenie floty).
pub(crate) trait Zapisy<E: BladOperacji> {
    fn flota_zainstaluj(&mut self, u: &Uklad, ot: &OtoczenieWiedzy, env: &Value) -> Result<Value, E>;
    fn lint(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<Value, E>;
    fn zbuduj_index(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, E>;
    fn odswiez_listy_hubow(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, E>;
    fn odswiez_wektory(&mut self, ix: &mut Indeks, stan: &Path) -> Result<Value, E>;
    fn wiedza_main(&mut self, argv: &[String]) -> Result<i32, E>;
    fn synchronizuj_briefy(
        &mut self,
        plik: &Path,
        znacznik: &(String, i64),
        skarbiec: &Path,
        output: &Path,
    ) -> Result<Vec<String>, E>;
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ZapisyWiedzy;

impl Zapisy<Blad> for ZapisyWiedzy {
    fn flota_zainstaluj(&mut self, u: &Uklad, _ot: &OtoczenieWiedzy, env: &Value) -> Result<Value, Blad> {
        let bez_zrodel: Vec<String> = Vec::new();
        jarvo_flota::instaluj(u, env, &bez_zrodel)
    }

    fn lint(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<Value, Blad> {
        jarvo_skarbiec::lint::lint(sk, ix)
    }

    fn zbuduj_index(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, Blad> {
        jarvo_skarbiec::indeks::zbuduj_index(sk, ix)
    }

    fn odswiez_listy_hubow(&mut self, sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, Blad> {
        jarvo_skarbiec::indeks::odswiez_listy_hubow(sk, ix)
    }

    fn odswiez_wektory(&mut self, ix: &mut Indeks, stan: &Path) -> Result<Value, Blad> {
        let klient = KlientWektorow::nowy(stan, Some(WEKTORY_CZAS_ZAPISU_S));
        ix.odswiez_wektory(&klient, Some(WEKTORY_CZAS_ZAPISU_S), 0.0)
    }

    fn wiedza_main(&mut self, argv: &[String]) -> Result<i32, Blad> {
        crate::porzadki::wiedza_main(argv)
    }

    fn synchronizuj_briefy(
        &mut self,
        plik: &Path,
        znacznik: &(String, i64),
        skarbiec: &Path,
        output: &Path,
    ) -> Result<Vec<String>, Blad> {
        let _ = (plik, znacznik);
        crate::briefy::synchronizuj(skarbiec, output)
    }
}
