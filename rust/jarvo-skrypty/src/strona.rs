//! Natywne wejście skryptu `strona.py` (profil `jarvo-lowca`).
//!
//! Logika strony jest w `jarvo_narzedzia::profiles_strona`, a zależności `lowca_lib` (HTTP z pamięcią,
//! kontakty, typy e-maili) są w `jarvo_narzedzia::profiles_lowca_lib`; tutaj implementacja traitów
//! `Lowca` i `Wyjscie` oraz wypisanie tych samych tekstów na stdout i stderr i kod wyjścia jak
//! `sys.exit(main())` w Pythonie.

use std::io::{self, Write};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_lowca_lib as lowca_lib;
use jarvo_narzedzia::profiles_seo_check;
use jarvo_narzedzia::profiles_strona as rdzen;

struct Kontekst;

fn pisz_strumien(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

fn wypisz_traceback(nazwa: &str, tekst: &str) {
    pisz_strumien(
        true,
        &format!("Traceback (most recent call last):\n  {nazwa}: {tekst}\n"),
    );
}

struct BladHttp(Blad);

impl From<Blad> for BladHttp {
    fn from(blad: Blad) -> Self {
        BladHttp(blad)
    }
}

fn na_blad_lowcy(blad: Blad) -> rdzen::BladLowcy {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Polaczenie,
            tekst,
        } => rdzen::BladLowcy::Polaczenie(tekst),
        Blad::Komunikat {
            rodzaj: Rodzaj::LowcaBlokada,
            tekst,
        }
        | Blad::Komunikat {
            rodzaj: Rodzaj::Blokada,
            tekst,
        } => rdzen::BladLowcy::Blokada(tekst),
        _ => rdzen::BladLowcy::Python,
    }
}

impl rdzen::Lowca for Kontekst {
    fn http(
        &self,
        url: &str,
        pamiec_h: i64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<(i64, String), rdzen::BladLowcy> {
        let otoczenie = Proces;
        let cache = lowca_lib::pamiec(&otoczenie).map_err(na_blad_lowcy)?;
        let pauza_s = lowca_lib::pauza_s(&otoczenie).map_err(na_blad_lowcy)?;
        let naglowki_vec: Vec<(String, String)> = naglowki
            .map(|lista| lista.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect())
            .unwrap_or_default();
        let parametry = lowca_lib::ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: pamiec_h as f64,
            naglowki: &naglowki_vec,
            timeout: 30.0,
            max_mb: 6,
            pauza: None,
            pauza_s,
        };
        let mut licznik = |_: lowca_lib::PoleLicznika| -> Result<(), BladHttp> { Ok(()) };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let mut dekoduj = |bajty: &[u8], charset: &str| -> Result<String, BladHttp> {
            let typ = format!("text/plain; charset={charset}");
            Ok(profiles_seo_check::odpowiedz_tekst(bajty, &typ))
        };
        match lowca_lib::http(
            url,
            &parametry,
            &cache,
            &mut licznik,
            &mut przerwanie,
            &mut dekoduj,
        ) {
            Ok(wynik) => Ok(wynik),
            Err(BladHttp(blad)) => Err(na_blad_lowcy(blad)),
        }
    }

    fn domena(&self, url: &str) -> Result<String, rdzen::BladLowcy> {
        Ok(lowca_lib::domena(url))
    }

    fn ua(&self) -> Result<String, rdzen::BladLowcy> {
        Ok(lowca_lib::UA.to_owned())
    }

    fn emaile(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladLowcy> {
        Ok(lowca_lib::emaile(tekst))
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladLowcy> {
        Ok(lowca_lib::telefony(tekst))
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, rdzen::BladLowcy> {
        Ok(lowca_lib::nip(tekst))
    }

    fn typ_emaila(&self, email: &str) -> Result<String, rdzen::BladLowcy> {
        Ok(lowca_lib::typ_emaila(email))
    }

    fn odslon(&self, tekst: &str) -> Result<String, rdzen::BladLowcy> {
        Ok(lowca_lib::odslon(tekst))
    }
}

impl rdzen::Wyjscie for Kontekst {
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladStrony> {
        pisz_strumien(blad, &format!("{tekst}\n"));
        Ok(())
    }
}

fn wypisz_blad(blad: &rdzen::BladStrony) {
    match blad {
        rdzen::BladStrony::Rdzen(b) => {
            wypisz_traceback(&nazwa_wyjatku_rdzenia(b), &b.to_string());
        }
        rdzen::BladStrony::Polaczenie(tekst) => wypisz_traceback("ConnectionError", tekst),
        rdzen::BladStrony::Blokada(tekst) => wypisz_traceback("Blokada", tekst),
        rdzen::BladStrony::Python => {
            wypisz_traceback("RuntimeError", "błąd wywołania Pythona");
        }
        rdzen::BladStrony::Przerwanie(blad) => {
            wypisz_traceback("KeyboardInterrupt", &blad.to_string());
        }
    }
}

/// Uruchamia `strona.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `strona.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let kontekst = Kontekst;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(
        argv,
        "strona.py",
        &kontekst,
        &kontekst,
        &mut przerwanie,
    ) {
        Ok(rdzen::WynikMain::Kod(kod)) => kod,
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            pisz_strumien(false, &tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            pisz_strumien(true, &tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
