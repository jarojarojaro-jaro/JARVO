//! Natywne wejście `jarvo skrypt ceidg`: CEIDG (Hurtownia danych CEIDG i Biznes.gov.pl, API v3)
//! (`jarvo_narzedzia::profiles_ceidg`).
//!
//! Implementuje cechy `Lowca` i `Kontekst` bez Pythona: kontakty i JSONL z `profiles_lowca_lib`,
//! HTTP z `profiles_ceidg::http_get`, zegar i sen z `fundament`. Wypisuje stdout i stderr jak
//! oryginał i zwraca jego kod wyjścia; `prog` to `jarvo skrypt ceidg`.

use std::cell::Cell;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_ceidg as rdzen;
use jarvo_narzedzia::profiles_ceidg::Lowca;
use jarvo_narzedzia::profiles_lowca_lib as ll;

fn piszesz_stdout(tekst: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(tekst.as_bytes())?;
    out.flush()
}

fn piszesz_stderr(tekst: &str) -> io::Result<()> {
    let mut out = io::stderr().lock();
    out.write_all(tekst.as_bytes())?;
    out.flush()
}

fn wypisz_strumien(blad: bool, tekst: &str) {
    let _ = if blad {
        piszesz_stderr(tekst)
    } else {
        piszesz_stdout(tekst)
    };
}

fn wypisz_blad(blad: &Blad) {
    wypisz_strumien(
        true,
        &format!(
            "Traceback (most recent call last):\n  {}: {blad}\n",
            nazwa_wyjatku_rdzenia(blad)
        ),
    );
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

/// `lowca_lib.EMAIL_RE.search(tekst)` z granicami wyrazu poza grupami (pierwszy adres e-mail).
fn email_znajdz(tekst: &str) -> Option<(String, String)> {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        if !znaki[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        if i > 0 {
            let poprzedni = znaki[i - 1];
            if jest_slowo(poprzedni) || matches!(poprzedni, '.' | '+' | '-') {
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
            i += 1;
            continue;
        }
        if j >= znaki.len() || znaki[j] != '@' {
            i += 1;
            continue;
        }
        let at = j;
        let mut k = at + 1;
        if k >= znaki.len() || !jest_domena_znak(znaki[k]) {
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
            let lokal: String = znaki[i..at].iter().collect();
            let domena: String = znaki[at + 1..stop].iter().collect();
            return Some((lokal, domena));
        }
        i += 1;
    }
    None
}

struct Kontekst {
    poczatek: Instant,
    zapytania: Cell<i64>,
    bledy: Cell<i64>,
}

impl Kontekst {
    fn nowy() -> Self {
        Self {
            poczatek: Instant::now(),
            zapytania: Cell::new(0),
            bledy: Cell::new(0),
        }
    }
}

impl Lowca for Kontekst {
    fn ua(&self) -> Result<String, rdzen::BladCeidg> {
        Ok(ll::UA.to_owned())
    }

    fn licznik(&self, pole: rdzen::PoleLicznika) -> Result<(), rdzen::BladCeidg> {
        match pole {
            rdzen::PoleLicznika::Zapytania => self.zapytania.set(self.zapytania.get() + 1),
            rdzen::PoleLicznika::Bledy => self.bledy.set(self.bledy.get() + 1),
        }
        Ok(())
    }

    fn woj(&self, kod: &str) -> Result<Option<String>, rdzen::BladCeidg> {
        Ok(ll::WOJ
            .iter()
            .find(|(kod_woj, _)| *kod_woj == kod)
            .map(|(_, nazwa)| (*nazwa).to_owned()))
    }

    fn ma_woj_kod(&self, nazwa: &str) -> Result<bool, rdzen::BladCeidg> {
        Ok(ll::WOJ.iter().any(|(_, nazwa_woj)| *nazwa_woj == nazwa))
    }

    fn email_znajdz(&self, tekst: &str) -> Result<Option<(String, String)>, rdzen::BladCeidg> {
        Ok(email_znajdz(tekst))
    }

    fn typ_emaila(&self, email: &str) -> Result<String, rdzen::BladCeidg> {
        Ok(ll::typ_emaila(email))
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladCeidg> {
        Ok(ll::telefony(tekst))
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, rdzen::BladCeidg> {
        Ok(ll::nip(tekst))
    }

    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), rdzen::BladCeidg> {
        let sciezka = plik.filter(|s| !s.is_empty() && *s != "-").map(Path::new);
        match ll::zapisz_jsonl(wiersze, sciezka)? {
            Some(tekst) => piszesz_stdout(&tekst).map_err(|e| rdzen::BladCeidg::Rdzen(Blad::bez_sciezki(e))),
            None => Ok(()),
        }
    }

    fn podsumowanie(&self) -> Result<String, rdzen::BladCeidg> {
        Ok(ll::podsumowanie(
            &self.zapytania.get().to_string(),
            "0",
            &self.bledy.get().to_string(),
        ))
    }
}

impl rdzen::Kontekst for Kontekst {
    fn http(
        &self,
        url: &str,
        tok: &str,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikHttp, rdzen::BladCeidg> {
        let ua = self.ua()?;
        rdzen::http_get(url, tok, &ua, timeout, przerwanie)
    }

    fn sen(&self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), rdzen::BladCeidg> {
        jarvo_fundament::sen_z_przerwaniem(sekundy, przerwanie).map_err(rdzen::BladCeidg::Rdzen)
    }

    fn zegar(&self) -> Result<f64, rdzen::BladCeidg> {
        Ok(self.poczatek.elapsed().as_secs_f64())
    }

    fn dzis(&self) -> Result<rdzen::Data, rdzen::BladCeidg> {
        Ok(rdzen::dzis_lokalny())
    }

    fn wypisz(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladCeidg> {
        let wynik = if blad {
            piszesz_stderr(tekst)
        } else {
            piszesz_stdout(tekst)
        };
        wynik.map_err(|e| rdzen::BladCeidg::Rdzen(Blad::bez_sciezki(e)))
    }
}

fn uruchom_main_cli(argv: &[String]) -> i32 {
    let kontekst = Kontekst::nowy();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(argv, "jarvo skrypt ceidg", &Proces, &kontekst, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod(kod)) => kod,
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_strumien(false, &tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            wypisz_strumien(true, &tekst);
            2
        }
        Err(rdzen::BladCeidg::Rdzen(blad)) => {
            wypisz_blad(&blad);
            1
        }
        Err(blad) => {
            wypisz_strumien(true, &format!("✗ {blad}\n"));
            1
        }
    }
}

fn top_usage() -> String {
    let pelna = rdzen::POMOC_TOP.replace("{prog}", "jarvo skrypt ceidg");
    match pelna.split_once("\n\n") {
        Some((usage, _)) => usage.to_owned(),
        None => pelna,
    }
}

fn blad_top(komunikat: &str) -> i32 {
    wypisz_strumien(true, &format!("{}\nceidg.py: error: {komunikat}\n", top_usage()));
    2
}

fn czy_pomoc_top(token: &str) -> bool {
    token == "-h"
        || token == "--help"
        || (token.starts_with("--") && token.len() >= 3 && "--help".starts_with(token))
        || (token.starts_with("-h") && !token.starts_with("-h="))
}

fn uruchom_z_opcjami(argv: &[String]) -> i32 {
    let mut extras: Vec<String> = Vec::new();
    let mut po_kresce = false;
    let mut indeks = 0usize;
    let mut polecenie: Option<(String, usize)> = None;
    while indeks < argv.len() {
        let token = &argv[indeks];
        if !po_kresce {
            if token == "--" {
                po_kresce = true;
                indeks += 1;
                continue;
            }
            if czy_pomoc_top(token) {
                return uruchom_main_cli(&["--help".to_owned()]);
            }
            if let Some(wartosc) = token
                .strip_prefix("--help=")
                .or_else(|| token.strip_prefix("-h="))
            {
                return blad_top(&format!(
                    "argument -h/--help: ignored explicit argument {}",
                    jarvo_fundament::system::repr_napisu(wartosc)
                ));
            }
            if token.starts_with('-') && token != "-" {
                extras.push(token.clone());
                indeks += 1;
                continue;
            }
        }
        polecenie = Some((token.clone(), indeks + 1));
        break;
    }
    let Some((polecenie, dalej)) = polecenie else {
        return uruchom_main_cli(&[]);
    };
    if !matches!(polecenie.as_str(), "szukaj" | "firma" | "sprawdz") {
        return uruchom_main_cli(&[polecenie]);
    }
    let reszta = &argv[dalej..];
    if extras.is_empty() {
        let mut pelne = Vec::with_capacity(1 + reszta.len());
        pelne.push(polecenie);
        pelne.extend_from_slice(reszta);
        return uruchom_main_cli(&pelne);
    }
    let mut po_kresce_sub = false;
    for token in reszta {
        if !po_kresce_sub && token == "--" {
            po_kresce_sub = true;
            continue;
        }
        if !po_kresce_sub && czy_pomoc_top(token) {
            return uruchom_main_cli(&[polecenie, "--help".to_owned()]);
        }
    }
    blad_top(&format!("unrecognized arguments: {}", extras.join(" ")))
}

/// Uruchamia `jarvo skrypt ceidg` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match argv.first() {
        Some(pierwszy)
            if pierwszy.starts_with('-')
                && pierwszy != "-"
                && pierwszy != "-h"
                && pierwszy != "--help" =>
        {
            uruchom_z_opcjami(argv)
        }
        _ => uruchom_main_cli(argv),
    }
}
