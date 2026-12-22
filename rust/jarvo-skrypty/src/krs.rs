//! Natywne wejście `krs.py`: KRS (odpisy i biuletyn) dla Łowcy (`jarvo_narzedzia::profiles_krs`).
//!
//! Implementuje cechę `Lowca` bez Pythona: HTTP z pamięcią i licznikiem z `profiles_lowca_lib`,
//! kontakty, skróty nazw i JSONL z tego samego modułu. Wypisuje stdout i stderr jak oryginał
//! i zwraca jego kod wyjścia; `prog` to `krs.py`.

use crate::przetargi::{ISO_8859_2, WIN_1250, WIN_1252, normalizuj_kodowanie, piszesz_stderr, piszesz_stdout, wypisz_blad};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_fundament::Rodzaj;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_krs as rdzen;
use jarvo_narzedzia::profiles_krs::Lowca;
use jarvo_narzedzia::profiles_lowca_lib as ll;

fn dekoduj_tabele(bajty: &[u8], tabela: &[u16; 128]) -> String {
    bajty
        .iter()
        .map(|&b| {
            if b < 128 {
                char::from(b)
            } else {
                char::from_u32(u32::from(tabela[usize::from(b - 128)])).unwrap_or('\u{FFFD}')
            }
        })
        .collect()
}

fn dekoduj_bajty(bajty: &[u8], charset: &str) -> Result<String, Blad> {
    let nazwa = normalizuj_kodowanie(charset);
    match nazwa.as_str() {
        "" | "utf_8" | "utf8" | "u8" | "utf" | "cp65001" => Ok(String::from_utf8_lossy(bajty).into_owned()),
        "utf_8_sig" | "utf8_sig" => {
            let bajty = bajty.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bajty);
            Ok(String::from_utf8_lossy(bajty).into_owned())
        }
        "ascii" | "us_ascii" | "ansi_x3.4_1968" | "ansi_x3.4_1986" | "ansi_x3_4_1968" | "646" | "cp367" | "csascii"
        | "ibm367" | "iso646_us" | "iso_646.irv_1991" | "iso_ir_6" | "us" => Ok(bajty
            .iter()
            .map(|&b| if b < 128 { char::from(b) } else { '\u{FFFD}' })
            .collect()),
        "latin_1" | "latin1" | "latin" | "l1" | "iso8859_1" | "iso_8859_1" | "iso_8859_1_1987" | "iso_ir_100"
        | "cp819" | "ibm819" | "csisolatin1" | "8859" | "iso8859" => Ok(bajty.iter().map(|&b| char::from(b)).collect()),
        "iso8859_2" | "iso_8859_2" | "iso_8859_2_1987" | "iso_ir_101" | "csisolatin2" | "l2" | "latin2" => {
            Ok(dekoduj_tabele(bajty, &ISO_8859_2))
        }
        "windows_1250" | "cp1250" | "1250" => Ok(dekoduj_tabele(bajty, &WIN_1250)),
        "windows_1252" | "cp1252" | "1252" => Ok(dekoduj_tabele(bajty, &WIN_1252)),
        _ => Err(Blad::komunikat(
            Rodzaj::Kodowanie,
            format!("unknown encoding: {charset}"),
        )),
    }
}

#[derive(Default)]
struct Licznik {
    zapytania: i64,
    z_pamieci: i64,
    bledy: i64,
}

struct Kontekst {
    cache: PathBuf,
    pauza_s: f64,
    licznik: Mutex<Licznik>,
}

impl Kontekst {
    fn nowy(cache: PathBuf, pauza_s: f64) -> Self {
        Self {
            cache,
            pauza_s,
            licznik: Mutex::new(Licznik::default()),
        }
    }
}

impl Lowca for Kontekst {
    type Blad = Blad;

    fn json_z(&self, url: &str, pamiec_h: i64) -> Result<Value, Blad> {
        let parametry = ll::ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: pamiec_h as f64,
            naglowki: &[],
            timeout: 30.0,
            max_mb: 6,
            pauza: None,
            pauza_s: self.pauza_s,
        };
        let mut licznik = |pole: ll::PoleLicznika| -> Result<(), Blad> {
            let mut l = self.licznik.lock().unwrap_or_else(|e| e.into_inner());
            match pole {
                ll::PoleLicznika::Zapytania => l.zapytania += 1,
                ll::PoleLicznika::ZPamieci => l.z_pamieci += 1,
                ll::PoleLicznika::Bledy => l.bledy += 1,
            }
            Ok(())
        };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let mut dekoduj = |bajty: &[u8], charset: &str| -> Result<String, Blad> { dekoduj_bajty(bajty, charset) };
        let wynik = ll::json_z::<Blad>(
            url,
            &parametry,
            &self.cache,
            &mut licznik,
            &mut przerwanie,
            &mut dekoduj,
        )?;
        Ok(wynik.unwrap_or(Value::Null))
    }

    fn typ_emaila(&self, email: &str) -> Result<String, Blad> {
        Ok(ll::typ_emaila(email))
    }

    fn krotka_nazwa(&self, nazwa: &Value) -> Result<String, Blad> {
        let tekst = if prawdziwa(nazwa) {
            tekst_pythona(nazwa)
        } else {
            "?".to_owned()
        };
        Ok(ll::krotka_nazwa(&tekst))
    }

    fn woj(&self, kod: &str) -> Result<Option<String>, Blad> {
        Ok(ll::WOJ
            .iter()
            .find(|(kod_woj, _)| *kod_woj == kod)
            .map(|(_, nazwa)| (*nazwa).to_owned()))
    }

    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), Blad> {
        let sciezka = plik.filter(|s| !s.is_empty() && *s != "-").map(Path::new);
        match ll::zapisz_jsonl(wiersze, sciezka)? {
            Some(tekst) => piszesz_stdout(&tekst),
            None => Ok(()),
        }
    }

    fn podsumowanie(&self) -> Result<String, Blad> {
        let l = self.licznik.lock().unwrap_or_else(|e| e.into_inner());
        Ok(ll::podsumowanie(
            &l.zapytania.to_string(),
            &l.z_pamieci.to_string(),
            &l.bledy.to_string(),
        ))
    }

    fn pisz_stdout(&self, tekst: &str) -> Result<(), Blad> {
        piszesz_stdout(tekst)
    }

    fn pisz_stderr(&self, tekst: &str) -> Result<(), Blad> {
        piszesz_stderr(tekst)
    }

    fn blokada(&self, blad: &Blad) -> Option<String> {
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::LowcaBlokada,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }
}

/// Uruchamia `krs.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let cache = match ll::pamiec(&Proces) {
        Ok(cache) => cache,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let pauza_s = match ll::pauza_s(&Proces) {
        Ok(pauza) => pauza,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let zrodlo = Kontekst::nowy(cache, pauza_s);
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    match rdzen::main(argv, "krs.py", &zrodlo, &mut przerwanie) {
        Ok(kod) => kod,
        Err(rdzen::BladMain::SystemExit(kod)) => kod,
        Err(rdzen::BladMain::Blad(blad)) => {
            wypisz_blad(&blad);
            1
        }
    }
}
