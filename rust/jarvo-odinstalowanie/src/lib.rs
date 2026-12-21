//! Natywny adapter odinstalowania Jarva: `jarvo uninstall [--all] [--yes] [--json]` bez Pythona i PyO3.
//!
//! Logika przebiegu, pytań, cofania dziennika zmian hosta, usuwania plików i skanu śladów jest w
//! `jarvo_rdzen::odinstalowanie`; ta skrzynia wykonuje jej cechy (`Otoczenie`, `Zaplecze`, `Sasiedzi`)
//! na systemie, procesach, kanale nadzorcy (`jarvo-kanal`) i module autostartu z rdzenia.

mod sasiedzi;
mod sygnaly;
mod zaplecze;

use std::collections::HashMap;
use std::io::{self, Write};

use serde_json::{Map, Value};

use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_rdzen::instalator::BladI;
use jarvo_rdzen::odinstalowanie::{self as rdzen, BladOd, Opcje, Wywolanie};
use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::{Blad, Rodzaj};

use crate::sasiedzi::SasiedziNatywni;
use crate::zaplecze::{OtoczenieNatywne, ZapleczeNatywne};

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn bool_pola(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

/// Migawka zmiennych procesu jako mapa JSON (wartości są napisami, jak `dict(os.environ)`).
pub(crate) fn env_map(env: &HashMap<String, String>) -> Map<String, Value> {
    let mut mapa = Map::new();
    for (klucz, wartosc) in env {
        mapa.insert(klucz.clone(), Value::String(wartosc.clone()));
    }
    mapa
}

/// Mapa JSON otoczenia jako `dict[str, str]` dla `instalator.korzen_domyslny`.
pub(crate) fn env_tekst(env: &Map<String, Value>) -> HashMap<String, String> {
    let mut mapa = HashMap::new();
    for (klucz, wartosc) in env {
        let tekst = match wartosc {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            inne => tekst_pythona(inne),
        };
        mapa.insert(klucz.clone(), tekst);
    }
    mapa
}

/// Błąd instalatora jako błąd odinstalowania (zachowuje typ wyjątku i znaczniki OSError/BladInstalacji).
pub(crate) fn blad_i_do_od(e: BladI) -> BladOd {
    match e {
        BladI::Rdzen(b) => BladOd::Blad(b),
        BladI::Obcy => BladOd::Przerwanie,
        other => {
            let typ = other.typ_py();
            let tekst = other.tekst();
            let import_error = other.czy_import_error();
            let oserror = other.czy_oserror();
            let blad_instalacji = matches!(
                &other,
                BladI::Instalator(_) | BladI::BrakMiejsca(_) | BladI::DyskBezOchrony(_)
            );
            let blad_autostartu = matches!(&other, BladI::Autostart(_));
            BladOd::Wywolanie(Wywolanie {
                typ,
                tekst,
                import_error,
                blad_instalacji,
                blad_autostartu,
                oserror,
            })
        }
    }
}

/// Wiersz na ekran: przy `--json` na stderr, inaczej na stdout.
fn pisz_linie(do_stderr: bool, tekst: &str) -> io::Result<()> {
    if do_stderr {
        let mut wyjscie = io::stderr().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    } else {
        let mut wyjscie = io::stdout().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    }
}

fn blad_od_do_bledu(e: BladOd) -> Blad {
    match e {
        BladOd::Blad(b) => b,
        BladOd::Przerwanie => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladOd::Odmowa(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        BladOd::Wywolanie(w) => {
            let rodzaj = if w.blad_autostartu {
                Rodzaj::Autostart
            } else if w.blad_instalacji {
                Rodzaj::System
            } else if w.import_error {
                Rodzaj::Python
            } else if w.oserror {
                Rodzaj::System
            } else {
                Rodzaj::System
            };
            let tekst = if w.tekst.is_empty() { w.typ } else { w.tekst };
            Blad::komunikat(rodzaj, tekst)
        }
    }
}

/// `jarvo uninstall [--all] [--yes] [--json]`.
///
/// `pola` to namespace argparse (`jarvo_argumenty::Argumenty.pola`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let _handlery = sygnaly::Handlery::zainstaluj();
    let wszystko = bool_pola(pola, "wszystko");
    let tak = bool_pola(pola, "tak");
    let jako_json = bool_pola(pola, "json");
    let mut ot = OtoczenieNatywne::nowy(env.clone());
    let mut z = ZapleczeNatywne;
    let s = SasiedziNatywni;
    let mut log = |tekst: &str| -> Result<(), BladOd> {
        pisz_linie(jako_json, tekst).map_err(|e| BladOd::Blad(Blad::bez_sciezki(e)))
    };
    let mut przerwanie = || sygnaly::sprawdz();
    let wynik = rdzen::polecenie_z(
        u,
        &mut ot,
        &mut z,
        &s,
        &mut log,
        Opcje { wszystko, tak },
        &mut przerwanie,
    );
    match wynik {
        Ok((kod, raport)) => {
            if jako_json {
                let tekst = dumps(&Value::Object(raport), false, false, Some(2));
                pisz_linie(false, &tekst).map_err(|e| Blad::bez_sciezki(e))?;
            }
            Ok(kod)
        }
        Err(BladOd::Przerwanie) => Ok(130),
        Err(e) => Err(blad_od_do_bledu(e)),
    }
}
