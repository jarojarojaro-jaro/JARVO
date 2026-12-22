//! Natywne wejście `jarvo skrypt zrodlo` (profil `jarvo-lowca`).
//!
//! Logika rozpoznania źródła jest w `jarvo_narzedzia::profiles_zrodlo`; zależności `lowca_lib`
//! (HTTP z pamięcią, kontakty, typy e-maili) i sąsiad `strona` są natywnie w
//! `jarvo_narzedzia::profiles_lowca_lib` i `jarvo_narzedzia::profiles_strona`. Tutaj implementacja
//! traitów `Lowca`, `Strona` i `Wyjscie` oraz wypisanie tych samych tekstów na stdout i stderr
//! i kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_lowca_lib as lowca_lib;
use jarvo_narzedzia::profiles_seo_check;
use jarvo_narzedzia::profiles_strona;
use jarvo_narzedzia::profiles_zrodlo as rdzen;

struct Kontekst;

pub(crate) fn pisz_strumien(blad: bool, tekst: &str) {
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

pub(crate) fn wypisz_traceback(nazwa: &str, tekst: &str) {
    pisz_strumien(
        true,
        &format!("Traceback (most recent call last):\n  {nazwa}: {tekst}\n"),
    );
}

pub(crate) struct BladHttp(pub(crate) Blad);

impl From<Blad> for BladHttp {
    fn from(blad: Blad) -> Self {
        BladHttp(blad)
    }
}

fn na_blad_lowcy(blad: Blad) -> profiles_strona::BladLowcy {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Polaczenie,
            tekst,
        } => profiles_strona::BladLowcy::Polaczenie(tekst),
        Blad::Komunikat {
            rodzaj: Rodzaj::LowcaBlokada,
            tekst,
        }
        | Blad::Komunikat {
            rodzaj: Rodzaj::Blokada,
            tekst,
        } => profiles_strona::BladLowcy::Blokada(tekst),
        _ => profiles_strona::BladLowcy::Python,
    }
}

impl profiles_strona::Lowca for Kontekst {
    fn http(
        &self,
        url: &str,
        pamiec_h: i64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<(i64, String), profiles_strona::BladLowcy> {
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

    fn domena(&self, url: &str) -> Result<String, profiles_strona::BladLowcy> {
        Ok(lowca_lib::domena(url))
    }

    fn ua(&self) -> Result<String, profiles_strona::BladLowcy> {
        Ok(lowca_lib::UA.to_owned())
    }

    fn emaile(&self, tekst: &str) -> Result<Vec<String>, profiles_strona::BladLowcy> {
        Ok(lowca_lib::emaile(tekst))
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, profiles_strona::BladLowcy> {
        Ok(lowca_lib::telefony(tekst))
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, profiles_strona::BladLowcy> {
        Ok(lowca_lib::nip(tekst))
    }

    fn typ_emaila(&self, email: &str) -> Result<String, profiles_strona::BladLowcy> {
        Ok(lowca_lib::typ_emaila(email))
    }

    fn odslon(&self, tekst: &str) -> Result<String, profiles_strona::BladLowcy> {
        Ok(lowca_lib::odslon(tekst))
    }
}

fn jest_slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn jest_lokalny(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn jest_domena_znak(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

/// `lowca_lib.EMAIL_RE.sub("<e-mail>", tekst)`: ten sam wzór i te same granice co `EMAIL_RE`.
fn zamien_emails(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        if !znaki[i].is_ascii_alphanumeric() {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        if i > 0 {
            let poprzedni = znaki[i - 1];
            if jest_slowo(poprzedni) || matches!(poprzedni, '.' | '+' | '-') {
                wynik.push(znaki[i]);
                i += 1;
                continue;
            }
        }
        let mut j = i + 1;
        let mut liczba = 1;
        while j < znaki.len() && liczba < 64 && jest_lokalny(znaki[j]) {
            j += 1;
            liczba += 1;
        }
        if j < znaki.len() && jest_lokalny(znaki[j]) {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        if j >= znaki.len() || znaki[j] != '@' {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        let mut k = j + 1;
        if k >= znaki.len() || !jest_domena_znak(znaki[k]) {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        let mut komponenty: Vec<(usize, usize)> = Vec::new();
        loop {
            let start = k;
            while k < znaki.len() && jest_domena_znak(znaki[k]) {
                k += 1;
            }
            komponenty.push((start, k));
            if k < znaki.len()
                && znaki[k] == '.'
                && k + 1 < znaki.len()
                && jest_domena_znak(znaki[k + 1])
            {
                k += 1;
                continue;
            }
            break;
        }
        let mut koniec = None;
        if komponenty.len() >= 2 {
            for &(start, stop) in komponenty[1..].iter().rev() {
                let dlugosc = stop - start;
                if !(2..=24).contains(&dlugosc) {
                    continue;
                }
                if !znaki[start..stop].iter().all(|c| c.is_ascii_alphabetic()) {
                    continue;
                }
                if stop < znaki.len() {
                    let nastepny = znaki[stop];
                    if jest_slowo(nastepny) || nastepny == '-' {
                        continue;
                    }
                }
                koniec = Some(stop);
                break;
            }
        }
        if let Some(stop) = koniec {
            wynik.push_str("<e-mail>");
            i = stop;
        } else {
            wynik.push(znaki[i]);
            i += 1;
        }
    }
    wynik
}

impl rdzen::Lowca for Kontekst {
    fn ua(&self) -> Result<String, rdzen::BladZrodla> {
        Ok(lowca_lib::UA.to_owned())
    }

    fn zamien_email(&self, tekst: &str) -> Result<String, rdzen::BladZrodla> {
        Ok(zamien_emails(tekst))
    }

    fn lowca_strony(&self) -> Option<&dyn profiles_strona::Lowca> {
        Some(self)
    }
}

fn plik_har_cjs() -> PathBuf {
    let wzgledna = Path::new("profiles")
        .join("jarvo-lowca")
        .join("scripts")
        .join("har.cjs");
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let kandydat = PathBuf::from(repo).join(&wzgledna);
        if kandydat.is_file() {
            return kandydat;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let kandydat = korzen.join(&wzgledna);
            if kandydat.is_file() {
                return kandydat;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let kandydat = korzen.join(&wzgledna);
            if kandydat.is_file() {
                return kandydat;
            }
        }
    }
    wzgledna
}

impl rdzen::Strona for Kontekst {
    fn robots_pozwala(&self, url: &str, ua: &str) -> Result<bool, rdzen::BladZrodla> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        rdzen::robots_pozwala_natywnie(url, ua, self, &mut przerwanie)
    }

    fn har_cjs(&self) -> Result<PathBuf, rdzen::BladZrodla> {
        Ok(plik_har_cjs())
    }
}

impl rdzen::Wyjscie for Kontekst {
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladZrodla> {
        pisz_strumien(blad, &format!("{tekst}\n"));
        Ok(())
    }

    fn strumien(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladZrodla> {
        pisz_strumien(blad, tekst);
        Ok(())
    }
}

fn wypisz_blad(blad: &rdzen::BladZrodla) {
    match blad {
        rdzen::BladZrodla::Rdzen(b) => {
            wypisz_traceback(&nazwa_wyjatku_rdzenia(b), &b.to_string());
        }
        rdzen::BladZrodla::Python => {
            wypisz_traceback("RuntimeError", "błąd wywołania Pythona");
        }
        rdzen::BladZrodla::Przerwanie(e) => {
            wypisz_traceback("KeyboardInterrupt", &e.to_string());
        }
    }
}

/// Uruchamia `jarvo skrypt zrodlo` z argumentami `argv` (bez nazwy skryptu); `prog` to `jarvo skrypt zrodlo`.
pub fn uruchom(argv: &[String]) -> i32 {
    let kontekst = Kontekst;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(
        argv,
        "jarvo skrypt zrodlo",
        &kontekst,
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
