//! Natywne wejście `krs.py`: KRS (odpisy i biuletyn) dla Łowcy (`jarvo_narzedzia::profiles_krs`).
//!
//! Implementuje cechę `Lowca` bez Pythona: HTTP z pamięcią i licznikiem z `profiles_lowca_lib`,
//! kontakty, skróty nazw i JSONL z tego samego modułu. Wypisuje stdout i stderr jak oryginał
//! i zwraca jego kod wyjścia; `prog` to `krs.py`.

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

const ISO_8859_2: [u16; 128] = [
    0x0080, 0x0081, 0x0082, 0x0083, 0x0084, 0x0085, 0x0086, 0x0087, 0x0088, 0x0089, 0x008A, 0x008B, 0x008C, 0x008D,
    0x008E, 0x008F, 0x0090, 0x0091, 0x0092, 0x0093, 0x0094, 0x0095, 0x0096, 0x0097, 0x0098, 0x0099, 0x009A, 0x009B,
    0x009C, 0x009D, 0x009E, 0x009F, 0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7, 0x00A8, 0x0160,
    0x015E, 0x0164, 0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E, 0x015B, 0x02C7,
    0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

const WIN_1250: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0xFFFD, 0x201E, 0x2026, 0x2020, 0x2021, 0xFFFD, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164,
    0x017D, 0x0179, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x0161, 0x203A,
    0x015B, 0x0165, 0x017E, 0x017A, 0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B, 0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

const WIN_1252: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD,
    0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0xFFFD, 0x017E, 0x0178, 0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x00AA, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5,
    0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF, 0x00D0, 0x00D1, 0x00D2, 0x00D3,
    0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1,
    0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7, 0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF,
    0x00F0, 0x00F1, 0x00F2, 0x00F3, 0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD,
    0x00FE, 0x00FF,
];

fn normalizuj_kodowanie(nazwa: &str) -> String {
    let mut wynik = String::with_capacity(nazwa.len());
    let mut separator = false;
    for c in nazwa.chars() {
        if c.is_ascii_alphanumeric() || c == '.' {
            if separator && !wynik.is_empty() {
                wynik.push('_');
            }
            separator = false;
            wynik.push(c.to_ascii_lowercase());
        } else {
            separator = true;
        }
    }
    wynik
}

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

fn piszesz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stdout().lock();
    out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    out.flush().map_err(Blad::bez_sciezki)
}

fn piszesz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stderr().lock();
    out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    out.flush().map_err(Blad::bez_sciezki)
}

fn wypisz_blad(blad: &Blad) {
    let _ = piszesz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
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
