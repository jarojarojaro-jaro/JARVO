//! Natywne wejście `ze_strony.py`: strona firmy → plan aplikacji
//! (`jarvo_narzedzia::profiles_ze_strony`).
//!
//! Implementuje trait `Zaleznosci` bez Pythona: HTTP, `json_z`, `DZIS`, zapis i podsumowanie z
//! `jarvo_narzedzia::profiles_mobile_lib`. Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia
//! jak oryginalny skrypt (`prog` to `ze_strony.py`).

use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_mobile_lib as ml;
use jarvo_narzedzia::profiles_ze_strony as rdzen;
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

#[derive(Debug)]
enum BladZ {
    Polaczenie(String),
    Blokada(String),
    Rdzen(Blad),
}

impl fmt::Display for BladZ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladZ::Polaczenie(tekst) | BladZ::Blokada(tekst) => f.write_str(tekst),
            BladZ::Rdzen(blad) => write!(f, "{blad}"),
        }
    }
}

impl rdzen::BladZaleznosci for BladZ {
    fn polaczenie(tekst: String) -> Self {
        BladZ::Polaczenie(tekst)
    }

    fn z_rdzenia(blad: Blad) -> Self {
        BladZ::Rdzen(blad)
    }

    fn czy_polaczenie(&self) -> bool {
        matches!(self, BladZ::Polaczenie(_))
    }

    fn czy_blokada(&self) -> bool {
        matches!(self, BladZ::Blokada(_))
    }
}

fn blad_z(blad: Blad) -> BladZ {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Polaczenie,
            tekst,
        } => BladZ::Polaczenie(tekst),
        Blad::Komunikat {
            rodzaj: Rodzaj::Blokada,
            tekst,
        } => BladZ::Blokada(tekst),
        inne => BladZ::Rdzen(inne),
    }
}

/// Zależności `mobile_lib` z gotowego modułu rdzenia zamiast modułu Pythona.
struct ZaleznosciNatywne;

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    type Blad = BladZ;

    fn pobierz(&mut self, url: &str, roboty: bool, max_mb: Option<u32>) -> Result<rdzen::Odpowiedz, BladZ> {
        let opcje = ml::Opcje {
            max_mb: max_mb.map(i64::from).unwrap_or(4),
            roboty,
            ..ml::Opcje::default()
        };
        let cache = ml::cache_path().map_err(blad_z)?;
        let pauza = ml::pauza_s().map_err(blad_z)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let odp = ml::pobierz(url, &opcje, &cache, pauza, &mut przerwanie).map_err(blad_z)?;
        Ok(rdzen::Odpowiedz {
            kod: odp.kod,
            tresc: odp.tresc,
            url: odp.url,
        })
    }

    fn json_z(&mut self, url: &str) -> Result<Option<Value>, BladZ> {
        let opcje = ml::Opcje::default();
        let cache = ml::cache_path().map_err(blad_z)?;
        let pauza = ml::pauza_s().map_err(blad_z)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        ml::json_z(url, &opcje, &cache, pauza, &mut przerwanie).map_err(blad_z)
    }

    fn dzis(&mut self) -> Result<String, BladZ> {
        let d = ml::dzis().map_err(blad_z)?;
        Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
    }

    fn zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<(), BladZ> {
        ml::zapisz(sciezka, tresc).map(|_| ()).map_err(blad_z)
    }

    fn podsumowanie(&mut self) -> Result<String, BladZ> {
        Ok(ml::podsumowanie())
    }
}

fn wypisz_blad_z(blad: &BladZ) {
    match blad {
        BladZ::Rdzen(b) => wypisz_blad(b),
        BladZ::Polaczenie(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  ConnectionError: {tekst}\n"
        )),
        BladZ::Blokada(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  mobile_lib.Blokada: {tekst}\n"
        )),
    }
}

/// Uruchamia `ze_strony.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne;
    match rdzen::main_cli::<BladZ>(argv, "ze_strony.py", &mut zaleznosci) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie, blad }) => {
            if let Some(tekst) = wyjscie {
                wypisz_stdout(&format!("{tekst}\n"));
            }
            if let Some(tekst) = blad {
                wypisz_stderr(&format!("{tekst}\n"));
            }
            kod
        }
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad_z(&blad);
            1
        }
    }
}
