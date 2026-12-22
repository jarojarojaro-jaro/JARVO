//! Natywne wejście `audyt_mobilny.py`: darmowy audyt mobilny firmy
//! (`jarvo_narzedzia::profiles_audyt_mobilny`).
//!
//! Implementuje trait `Mobilne` bez Pythona: HTTP, daty, zapis i podsumowanie z
//! `jarvo_narzedzia::profiles_mobile_lib`. Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia
//! jak oryginalny skrypt (`prog` to `audyt_mobilny.py`).

use std::io::{self, Write};
use std::path::Path;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_audyt_mobilny as rdzen;
use jarvo_narzedzia::profiles_mobile_lib as ml;
use serde_json::Value;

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

fn blad_mobilny(blad: Blad) -> rdzen::BladMobilny {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Polaczenie,
            tekst,
        } => rdzen::BladMobilny::Polaczenie(tekst),
        Blad::Komunikat {
            rodzaj: Rodzaj::Blokada,
            tekst,
        } => rdzen::BladMobilny::Blokada(tekst),
        inne => rdzen::BladMobilny::Rdzen(inne),
    }
}

fn data_rdzenia(d: ml::Data) -> rdzen::Data {
    rdzen::Data {
        rok: d.rok,
        miesiac: d.miesiac,
        dzien: d.dzien,
    }
}

/// Zależności `mobile_lib` z gotowego modułu rdzenia zamiast modułu Pythona.
struct MobilneNatywne;

impl rdzen::Mobilne for MobilneNatywne {
    fn pobierz(&self, url: &str, pamiec_h: Option<f64>, roboty: bool) -> Result<rdzen::Odpowiedz, rdzen::BladMobilny> {
        let opcje = ml::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            roboty,
            ..ml::Opcje::default()
        };
        let cache = ml::cache_path().map_err(blad_mobilny)?;
        let pauza = ml::pauza_s().map_err(blad_mobilny)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let odp = ml::pobierz(url, &opcje, &cache, pauza, &mut przerwanie).map_err(blad_mobilny)?;
        Ok(rdzen::Odpowiedz {
            kod: odp.kod,
            tresc: odp.tresc,
            url: odp.url,
            typ: odp.typ,
            przekierowania: odp.przekierowania,
        })
    }

    fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, rdzen::BladMobilny> {
        let opcje = ml::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            ..ml::Opcje::default()
        };
        let cache = ml::cache_path().map_err(blad_mobilny)?;
        let pauza = ml::pauza_s().map_err(blad_mobilny)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        ml::json_z(url, &opcje, &cache, pauza, &mut przerwanie).map_err(blad_mobilny)
    }

    fn domena(&self, url: &str) -> Result<String, rdzen::BladMobilny> {
        Ok(ml::domena(url))
    }

    fn strona_glowna(&self, url: &str) -> Result<String, rdzen::BladMobilny> {
        Ok(ml::strona_glowna(url))
    }

    fn data_pl(&self, tekst: &str) -> Result<Option<rdzen::Data>, rdzen::BladMobilny> {
        Ok(ml::data_pl(tekst).map(data_rdzenia))
    }

    fn data_iso(&self, wartosc: &Value) -> Result<Option<rdzen::Data>, rdzen::BladMobilny> {
        if !prawdziwa(wartosc) {
            return Ok(None);
        }
        Ok(ml::data_iso(&tekst_pythona(wartosc)).map(data_rdzenia))
    }

    fn dni_temu(&self, d: Option<rdzen::Data>) -> Result<Option<i64>, rdzen::BladMobilny> {
        let Some(d) = d else {
            return Ok(None);
        };
        let dzis = ml::dzis().map_err(blad_mobilny)?;
        let wczesniej = ml::Data {
            rok: d.rok,
            miesiac: d.miesiac,
            dzien: d.dzien,
        };
        Ok(Some(ml::dni_temu(wczesniej, dzis)))
    }

    fn dzis_iso(&self) -> Result<String, rdzen::BladMobilny> {
        let d = ml::dzis().map_err(blad_mobilny)?;
        Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
    }

    fn md_komorka(&self, wartosc: &Value) -> Result<String, rdzen::BladMobilny> {
        if wartosc.is_null() {
            return Ok(String::new());
        }
        Ok(ml::md_komorka(&tekst_pythona(wartosc)))
    }

    fn zapisz(&self, sciezka: &Path, tresc: &str) -> Result<(), rdzen::BladMobilny> {
        ml::zapisz(sciezka, tresc).map(|_| ()).map_err(blad_mobilny)
    }

    fn podsumowanie(&self) -> Result<String, rdzen::BladMobilny> {
        Ok(ml::podsumowanie())
    }

    fn waga(&self, status: &str) -> Result<i64, rdzen::BladMobilny> {
        ml::WAGA
            .iter()
            .find(|(klucz, _)| *klucz == status)
            .map(|(_, wartosc)| *wartosc)
            .ok_or_else(|| {
                rdzen::BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned()))
            })
    }

    fn znak(&self, status: &str) -> Result<String, rdzen::BladMobilny> {
        ml::ZNAK
            .iter()
            .find(|(klucz, _)| *klucz == status)
            .map(|(_, wartosc)| (*wartosc).to_owned())
            .ok_or_else(|| {
                rdzen::BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned()))
            })
    }
}

fn wypisz_blad_mobilny(blad: &rdzen::BladMobilny) {
    match blad {
        rdzen::BladMobilny::Rdzen(b) => wypisz_blad(b),
        rdzen::BladMobilny::Polaczenie(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  ConnectionError: {tekst}\n"
        )),
        rdzen::BladMobilny::Blokada(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  mobile_lib.Blokada: {tekst}\n"
        )),
        rdzen::BladMobilny::Python => wypisz_stderr(
            "Traceback (most recent call last):\n  RuntimeError: błąd wywołania Pythona\n",
        ),
        rdzen::BladMobilny::Przerwanie(e) => {
            let nazwa = if e.kind() == io::ErrorKind::Interrupted {
                "KeyboardInterrupt"
            } else {
                "OSError"
            };
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {nazwa}: {e}\n"));
        }
    }
}

/// Uruchamia `audyt_mobilny.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mobilne = MobilneNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argv, "audyt_mobilny.py", &mobilne, &mut przerwanie) {
        Ok(rdzen::WynikCli::Kod { kod, wyjscie, bledy }) => {
            wypisz_stdout(&wyjscie);
            wypisz_stderr(&bledy);
            kod
        }
        Ok(rdzen::WynikCli::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikCli::BladArgumentow(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad_mobilny(&blad);
            1
        }
    }
}
