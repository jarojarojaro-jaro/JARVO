//! Natywne wejście `jarvo skrypt przetargi`: przetargi BZP i TED (`jarvo_narzedzia::profiles_przetargi`).
//!
//! Implementuje cechy `Zaleznosci` i `Klasyfikuj` bez Pythona: HTTP z pamięcią i licznikiem
//! z `profiles_lowca_lib`, kontakty, województwa i JSONL z tego samego modułu. Wypisuje stdout
//! i stderr jak oryginał i zwraca jego kod wyjścia; `prog` to `jarvo skrypt przetargi`.

pub(crate) use jarvo_fundament::wspolne::{ISO_8859_2, WIN_1250, WIN_1252};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_fundament::Rodzaj;
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_lowca_lib as ll;
use jarvo_narzedzia::profiles_przetargi as rdzen;

pub(crate) fn normalizuj_kodowanie(nazwa: &str) -> String {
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

pub(crate) fn piszesz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stdout().lock();
    out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    out.flush().map_err(Blad::bez_sciezki)
}

pub(crate) fn piszesz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stderr().lock();
    out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    out.flush().map_err(Blad::bez_sciezki)
}

pub(crate) fn wypisz_blad(blad: &Blad) {
    let _ = piszesz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

#[derive(Debug)]
struct BladZalezny(Blad);

impl From<Blad> for BladZalezny {
    fn from(blad: Blad) -> Self {
        Self(blad)
    }
}

impl rdzen::Klasyfikuj for BladZalezny {
    fn blokada(&self) -> Option<String> {
        match &self.0 {
            Blad::Komunikat {
                rodzaj: Rodzaj::LowcaBlokada,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }

    fn polaczenie(&self) -> Option<String> {
        match &self.0 {
            Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }
}

struct Zaleznosci {
    cache: PathBuf,
    pauza_s: f64,
    zapytania: i64,
    z_pamieci: i64,
    bledy: i64,
}

impl Zaleznosci {
    fn nowy(cache: PathBuf, pauza_s: f64) -> Self {
        Self {
            cache,
            pauza_s,
            zapytania: 0,
            z_pamieci: 0,
            bledy: 0,
        }
    }

    fn policz(&mut self, pole: ll::PoleLicznika) {
        match pole {
            ll::PoleLicznika::Zapytania => self.zapytania += 1,
            ll::PoleLicznika::ZPamieci => self.z_pamieci += 1,
            ll::PoleLicznika::Bledy => self.bledy += 1,
        }
    }
}

impl rdzen::Zaleznosci for Zaleznosci {
    type Blad = BladZalezny;

    fn nip(&mut self, tekst: &Value) -> Result<Value, BladZalezny> {
        let tekst = if prawdziwa(tekst) {
            tekst_pythona(tekst)
        } else {
            String::new()
        };
        Ok(ll::nip(&tekst).map_or(Value::Null, Value::String))
    }

    fn woj(&mut self, klucz: &Value, domyslny: &Value) -> Result<Value, BladZalezny> {
        match klucz {
            Value::String(kod) => Ok(ll::WOJ
                .iter()
                .find(|(kod_woj, _)| *kod_woj == kod.as_str())
                .map_or_else(|| domyslny.clone(), |(_, nazwa)| Value::String((*nazwa).to_owned()))),
            Value::Array(_) | Value::Object(_) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unhashable type: '{}'", typ_pythona(klucz)),
            )
            .into()),
            _ => Ok(domyslny.clone()),
        }
    }

    fn woj_kod(&mut self, klucz: &str) -> Result<String, BladZalezny> {
        Ok(ll::WOJ
            .iter()
            .find(|(_, nazwa)| *nazwa == klucz)
            .map_or_else(|| klucz.to_owned(), |(kod, _)| (*kod).to_owned()))
    }

    fn woj_kody(&mut self) -> Result<Vec<String>, BladZalezny> {
        Ok(ll::WOJ.iter().map(|(kod, _)| (*kod).to_owned()).collect())
    }

    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: i64,
        max_mb: Option<i64>,
        timeout: Option<i64>,
        pauza: rdzen::Pauza,
    ) -> Result<Value, BladZalezny> {
        let cache = self.cache.clone();
        let parametry = ll::ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: pamiec_h as f64,
            naglowki: &[],
            timeout: timeout.unwrap_or(30) as f64,
            max_mb: max_mb.unwrap_or(6),
            pauza: match pauza {
                rdzen::Pauza::Sekundy(sekundy) => Some(sekundy),
                rdzen::Pauza::Pominiety | rdzen::Pauza::Brak => None,
            },
            pauza_s: self.pauza_s,
        };
        let mut licznik = |pole: ll::PoleLicznika| -> Result<(), BladZalezny> {
            self.policz(pole);
            Ok(())
        };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let mut dekoduj =
            |bajty: &[u8], charset: &str| -> Result<String, BladZalezny> { dekoduj_bajty(bajty, charset).map_err(BladZalezny) };
        let wynik = ll::json_z::<BladZalezny>(
            url,
            &parametry,
            &cache,
            &mut licznik,
            &mut przerwanie,
            &mut dekoduj,
        )?;
        if wynik.is_none() {
            // Kod inny niż 200 to błąd serwera: 404 nie zostaje w pamięci na kolejne uruchomienia.
            self.bledy += 1;
            let plik = ll::klucz(&cache, "GET", url, None);
            if plik.exists() {
                std::fs::remove_file(&plik).map_err(|e| Blad::systemu(e, &plik))?;
            }
        }
        Ok(wynik.unwrap_or(Value::Null))
    }

    fn http(
        &mut self,
        url: &str,
        dane: &Value,
        pamiec_h: i64,
        timeout: Option<i64>,
    ) -> Result<(i64, String), BladZalezny> {
        let cache = self.cache.clone();
        let parametry = ll::ParametryHttp {
            metoda: "POST",
            dane: Some(dane),
            pamiec_h: pamiec_h as f64,
            naglowki: &[],
            timeout: timeout.unwrap_or(30) as f64,
            max_mb: 6,
            pauza: None,
            pauza_s: self.pauza_s,
        };
        let mut licznik = |pole: ll::PoleLicznika| -> Result<(), BladZalezny> {
            self.policz(pole);
            Ok(())
        };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let mut dekoduj =
            |bajty: &[u8], charset: &str| -> Result<String, BladZalezny> { dekoduj_bajty(bajty, charset).map_err(BladZalezny) };
        ll::http::<BladZalezny>(
            url,
            &parametry,
            &cache,
            &mut licznik,
            &mut przerwanie,
            &mut dekoduj,
        )
    }

    fn zapisz_jsonl(&mut self, wiersze: &[Value], plik: Option<&str>) -> Result<(), BladZalezny> {
        let sciezka = plik.filter(|s| !s.is_empty() && *s != "-").map(Path::new);
        match ll::zapisz_jsonl(wiersze, sciezka)? {
            Some(tekst) => piszesz_stdout(&tekst).map_err(BladZalezny),
            None => Ok(()),
        }
    }

    fn podsumowanie(&mut self) -> Result<String, BladZalezny> {
        Ok(ll::podsumowanie(
            &self.zapytania.to_string(),
            &self.z_pamieci.to_string(),
            &self.bledy.to_string(),
        ))
    }

    fn pisz(&mut self, tekst: &str, strumien: rdzen::Strumien) -> Result<(), BladZalezny> {
        let wynik = match strumien {
            rdzen::Strumien::Stdout => piszesz_stdout(tekst),
            rdzen::Strumien::Stderr => piszesz_stderr(tekst),
        };
        wynik.map_err(BladZalezny)
    }

    fn sprawdz_przerwanie(&mut self) -> Result<(), BladZalezny> {
        Ok(())
    }
}

/// Uruchamia `jarvo skrypt przetargi` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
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
    let mut zaleznosci = Zaleznosci::nowy(cache, pauza_s);
    match rdzen::main(&mut zaleznosci, argv, "jarvo skrypt przetargi") {
        Ok(rdzen::WynikMain::Kod(kod)) => kod,
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            let _ = piszesz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            let _ = piszesz_stderr(&tekst);
            2
        }
        Err(rdzen::BladPrzetargow::Rdzen(blad)) => {
            wypisz_blad(&blad);
            1
        }
        Err(rdzen::BladPrzetargow::Zalezny(BladZalezny(blad))) => {
            wypisz_blad(&blad);
            1
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_narzedzia::profiles_przetargi::Zaleznosci as _;

    #[test]
    fn blad_serwera_liczy_sie_i_nie_zostaje_w_pamieci() {
        use std::io::Read;
        let serwer = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/ogloszenia", serwer.local_addr().unwrap());
        let watek = std::thread::spawn(move || {
            for odpowiedz in ["404 Not Found\r\nContent-Length: 0", "200 OK\r\nContent-Length: 4"] {
                let (mut s, _) = serwer.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                let tresc = if odpowiedz.starts_with("200") { "[{}]" } else { "" };
                write!(s, "HTTP/1.1 {odpowiedz}\r\nConnection: close\r\n\r\n{tresc}").unwrap();
            }
        });
        let k = tempfile::tempdir().unwrap();
        let mut z = Zaleznosci::nowy(k.path().to_path_buf(), 0.0);
        let pobierz = |z: &mut Zaleznosci| z.json_z(&url, 6, None, None, rdzen::Pauza::Brak).unwrap();
        assert_eq!(pobierz(&mut z), Value::Null);
        assert_eq!(z.bledy, 1);
        assert_eq!(pobierz(&mut z), serde_json::json!([{}]), "404 z pamięci zamiast nowego pytania");
        assert_eq!((z.bledy, z.z_pamieci), (1, 0));
        watek.join().unwrap();
        assert_eq!(pobierz(&mut z), serde_json::json!([{}]));
        assert_eq!(z.z_pamieci, 1);
    }
}
