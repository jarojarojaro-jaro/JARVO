//! Słowa właściciela, które czekają w `skrzynka/` na kompilację. Notatka zmieni się dopiero po kilku minutach, a pytanie
//! może paść od razu, więc przypomnienie i `wiedza_szukaj` pokazują te szkice osobno, nad notatkami. Skompilowany albo
//! odrzucony szkic wychodzi ze skrzynki i tym samym stąd znika.

use std::fs;
use std::time::SystemTime;

use chrono::{DateTime, Local};
use serde_json::{Map, Value};

use jarvo_skarbiec::jezyki::{STOPSLOWA, Slowa};
use jarvo_skarbiec::skarbiec::{Skarbiec, zawiera_sekret};

use crate::dopytanie::ADRES_RE;
use crate::przed::przytnij;
use crate::szkic::tresc_wlasciciela;
use crate::szukanie::slowa_lista;
use crate::wyciag;

const MAX_POKAZANYCH: usize = 3;
/// Najnowsze szkice; po długiej przerwie w kompilacji może ich być więcej.
const MAX_CZYTANYCH: usize = 40;
const ZNAKOW_TRESCI: usize = 320;
const ZNAKOW_CYTATU: usize = 200;
/// Kiedy szkic jest o tym samym co wiadomość (`o_tym`): 225 pytań przy 12 szkicach o czym innym pokazało blok 2 razy.
const WSPOLNYCH: f64 = 2.0;
const POKRYCIE_PYTANIA: f64 = 0.4;
const WSPOLNYCH_DLUGIEGO: f64 = 3.0;
const POKRYCIE_SZKICU: f64 = 0.5;
/// Część słów zdania właściciela, która musi być w szkicu, żeby zdanie było jego źródłem.
const POKRYCIE_CYTATU: f64 = 0.4;

#[derive(Debug)]
pub(crate) struct Swiezy {
    pub sciezka: String,
    pub kiedy: String,
    pub tresc: String,
    pub cytat: String,
    slowa: Vec<String>,
}

impl Swiezy {
    pub(crate) fn wpis(&self) -> Value {
        let mut m = Map::new();
        for (k, v) in [
            ("sciezka", &self.sciezka),
            ("kiedy", &self.kiedy),
            ("tresc", &self.tresc),
            ("cytat_wlasciciela", &self.cytat),
        ] {
            m.insert(k.to_owned(), Value::String(v.clone()));
        }
        Value::Object(m)
    }
}

/// Słowa, które coś mówią, razem z pojedynczymi cyframi („5 dni”).
fn slowa(tekst: &str) -> Vec<String> {
    let mut s: Vec<String> = slowa_lista(tekst)
        .into_iter()
        .filter(|w| (w.chars().count() >= 2 || liczba(w)) && !STOPSLOWA.contains(w))
        .collect();
    s.sort_unstable();
    s.dedup();
    s
}

fn liczba(slowo: &str) -> bool {
    slowo.starts_with(|c: char| c.is_ascii_digit())
}

/// Tekst ma polskie litery albo polskie słowa bez znaczenia („się”, „nie”, „dla”). Służy tylko do rozpoznania pary
/// zdanie i szkic w dwóch różnych językach.
fn po_polsku(tekst: &str) -> bool {
    // bez słów, które znaczą coś też po angielsku („to”, „do”, „i”)
    const SLOWKA: [&str; 11] = ["w", "z", "na", "sie", "nie", "jest", "od", "po", "bez", "dla", "ze"];
    tekst.contains(|c: char| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(c))
        || slowa_lista(tekst).iter().any(|w| SLOWKA.contains(&w.as_str()))
}

/// To samo słowo w innej odmianie: „tort” i „tortów”, „cake” i „cakes”; liczby tylko równe.
fn to_samo(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if liczba(a) || liczba(b) {
        return false;
    }
    let wspolny = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let (na, nb) = (a.chars().count(), b.chars().count());
    wspolny >= 5 || (wspolny >= 3 && wspolny == na.min(nb) && na.abs_diff(nb) <= 2)
}

fn wspolne(a: &[String], b: &[String]) -> usize {
    a.iter().filter(|x| b.iter().any(|y| to_samo(x, y))).count()
}

/// Pierwsze słowa poleceń, po których treść szkicu pochodzi z tego, co agent znalazł, a nie od właściciela.
const SZUKAJ: Slowa = Slowa::nowe(
    &[
        "sprawdz",
        "znajdz",
        "poszukaj",
        "przejrzyj",
        "zobacz",
        "przeczytaj",
        "otworz",
        "wejdz",
        "zbadaj",
        "porownaj",
        "przeszukaj",
        "zajrzyj",
    ],
    &[
        "check",
        "find",
        "look",
        "search",
        "open",
        "read",
        "research",
        "browse",
        "scan",
        "review",
        "compare",
        "investigate",
    ],
);

/// Zdanie właściciela coś mówi: nie jest pytaniem, prośbą ani poleceniem szukania.
pub(crate) fn ustala(zdanie: &str) -> bool {
    !zdanie.ends_with('?')
        && !wyciag::zaczyna_sie_prosba(zdanie)
        && !slowa_lista(zdanie).iter().take(3).any(|w| SZUKAJ.contains(w))
}

/// Zdanie właściciela z tej tury, z którego jest szkic. Pusty tekst, gdy treść wzięła się skądinąd (strona, plik,
/// wynik narzędzia) albo właściciel o coś pytał lub prosił: „napisz maila, że 5 dni” niczego nie ustala.
pub(crate) fn cytat(wiadomosc: &str, tresc: &str) -> String {
    if wyciag::od_automatu(wiadomosc) {
        return String::new();
    }
    let w_szkicu = slowa(tresc);
    let zrodlo = |z: &&str| {
        let s = slowa(z);
        let ile = wspolne(&s, &w_szkicu);
        // szkic w drugim języku ma z wiadomością wspólne tylko liczby; w tym samym języku sama liczba to przypadek
        // („zostały 2 godziny” i „oferta za 2 USD”)
        let same_liczby = ile > 0
            && ile == s.iter().filter(|w| liczba(w) && w_szkicu.contains(w)).count()
            && po_polsku(z) != po_polsku(tresc);
        ustala(z) && ((same_liczby && s.len() >= 3) || (ile >= 2 && ile as f64 >= POKRYCIE_CYTATU * s.len() as f64))
    };
    let moje = tresc_wlasciciela(wiadomosc);
    let zdania: Vec<&str> = moje
        .split_inclusive(['.', '!', '?', ';', '\n'])
        .map(str::trim)
        .filter(zrodlo)
        .collect();
    let cytat = przytnij(&zdania.join(" "), ZNAKOW_CYTATU);
    if zawiera_sekret(&cytat).is_some() {
        String::new()
    } else {
        cytat
    }
}

/// Szkice z potwierdzonymi słowami właściciela, od najnowszego. Agent z marką widzi tylko szkice swojej marki.
fn czekajace(sk: &Skarbiec, marka: &str) -> Vec<Swiezy> {
    let Ok(wpisy) = fs::read_dir(sk.root.join("skrzynka")) else {
        return Vec::new();
    };
    let mut pliki: Vec<(SystemTime, String)> = wpisy
        .flatten()
        .filter_map(|w| {
            let nazwa = w.file_name().to_string_lossy().strip_suffix(".md")?.to_owned();
            let m = w.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((m.modified().ok()?, nazwa))
        })
        .collect();
    pliki.sort_unstable_by(|a, b| b.cmp(a));
    pliki.truncate(MAX_CZYTANYCH);
    let mut out = Vec::new();
    for (czas, nazwa) in pliki {
        let sciezka = format!("skrzynka/{nazwa}");
        let Ok(n) = sk.wczytaj(&sciezka) else {
            continue; // kompilacja właśnie go zabrała
        };
        let pole = |k: &str| n.fm.get(k).and_then(Value::as_str).unwrap_or("");
        if (!marka.is_empty() && pole("marka") != marka) || zawiera_sekret(&n.tresc).is_some() {
            continue;
        }
        let kiedy = DateTime::<Local>::from(czas).format("%Y-%m-%d %H:%M").to_string();
        let mut dodaj = |tresc: &str, cytat: &str| {
            out.push(Swiezy {
                sciezka: sciezka.clone(),
                kiedy: kiedy.clone(),
                tresc: przytnij(tresc, ZNAKOW_TRESCI),
                cytat: przytnij(cytat, ZNAKOW_CYTATU),
                slowa: slowa(&format!("{} {tresc} {cytat}", n.tytul)),
            });
        };
        if !pole("cytat").is_empty() {
            let tresc = n.tresc.trim_start();
            let tresc = if tresc.starts_with("# ") {
                tresc.split_once('\n').map_or("", |(_, t)| t)
            } else {
                tresc
            };
            dodaj(&format!("{}: {}", n.tytul, tresc.trim()), pole("cytat"));
            continue;
        }
        for (linia, cytat) in wyciag::ustalenia_wlasciciela(&n.tresc) {
            dodaj(linia, cytat);
        }
    }
    out
}

/// Czy tekst właściciela jest o tym, co mówi szkic: wspólne słowa to spora część pytania albo większość szkicu.
/// Jedno czy dwa przypadkowe słowa w długiej wiadomości nie wystarczą.
fn o_tym(tekst: &str, szkic: &Swiezy) -> bool {
    let q = slowa(&ADRES_RE.replace_all(tekst, " "));
    let ile = wspolne(&q, &szkic.slowa) as f64;
    ile >= WSPOLNYCH && ile >= POKRYCIE_PYTANIA * q.len() as f64
        || ile >= WSPOLNYCH_DLUGIEGO && ile >= POKRYCIE_SZKICU * szkic.slowa.len() as f64
}

/// Świeże słowa właściciela o tym, o co pyta wiadomość, od najnowszych. Same słowa, bez wektorów: liczone na miejscu
/// kosztowały sekundę na turę i dokładały niezwiązane szkice.
pub(crate) fn pasujace(sk: &Skarbiec, marka: &str, pytanie: &str, poprzednie: &[String]) -> Vec<Swiezy> {
    let mut szkice = czekajace(sk, marka);
    let moje = tresc_wlasciciela(pytanie);
    szkice.retain(|s| o_tym(&moje, s) || poprzednie.iter().any(|p| o_tym(p, s)));
    szkice.truncate(MAX_POKAZANYCH);
    szkice
}

const NAGLOWEK: &str = "## Świeżo od właściciela (nowsze, jeszcze niewpisane do notatki; gdy temat albo notatka niżej mówi co innego, obowiązuje to, a z dwóch wpisów późniejszy)";
const NAGLOWEK_EN: &str = "## Fresh from the owner (newer, not yet in a note; when a topic or note below says otherwise, this holds, and the later of two entries wins)";

/// Blok przypomnienia, nad tematem i notatkami.
pub(crate) fn blok(szkice: &[Swiezy], angielski: bool) -> Vec<String> {
    if szkice.is_empty() {
        return Vec::new();
    }
    let mut out = vec![if angielski { NAGLOWEK_EN } else { NAGLOWEK }.to_owned()];
    let slowa = if angielski {
        "owner's words"
    } else {
        "słowa właściciela"
    };
    out.extend(
        szkice
            .iter()
            .map(|s| format!("- {}: {} ({slowa}: „{}”)", s.kiedy, s.tresc, s.cytat)),
    );
    out
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn cytat_tylko_z_postanowienia_wlasciciela() {
        for (wiadomosc, tresc) in [
            (
                "ok so birthday cakes need 5 days notice now, not 3",
                "Birthday cakes need 5 days' notice, previously 3.",
            ),
            (
                "torty urodzinowe od teraz 5 dni wcześniej, nie 3",
                "Torty urodzinowe zamawia się 5 dni wcześniej.",
            ),
            (
                "birthday cakes need 5 days notice now",
                "Torty urodzinowe wymagają 5 dni wyprzedzenia.",
            ),
            ("zmień to na 5 dni", "Torty urodzinowe: zamówienie 5 dni wcześniej."),
        ] {
            assert_eq!(cytat(wiadomosc, tresc), wiadomosc);
        }
        for (wiadomosc, tresc) in [
            (
                "napisz maila, że torty urodzinowe potrzebują 5 dni",
                "Torty urodzinowe potrzebują 5 dni wyprzedzenia.",
            ),
            (
                "write an email that birthday cakes need 5 days notice",
                "Birthday cakes need 5 days notice.",
            ),
            (
                "ile dni wcześniej zamawia się torty urodzinowe?",
                "Torty urodzinowe zamawia się 5 dni wcześniej.",
            ),
            (
                "sprawdź stronę Acme i zapisz najważniejsze rzeczy",
                "Acme ma nowy cennik tortów.",
            ),
            (
                "[Automat] torty urodzinowe 5 dni wcześniej",
                "Torty urodzinowe 5 dni wcześniej.",
            ),
            // ta sama liczba w niezwiązanym zdaniu w tym samym języku to przypadek
            (
                "Zostały 2 godziny do spotkania, ogarnij ofertę Public AI",
                "Oferta 2 USD bez karty.",
            ),
            (
                "I have 2 hours before the meeting, look into the Public AI offer",
                "The plan costs 2 USD without a card.",
            ),
        ] {
            assert_eq!(cytat(wiadomosc, tresc), "", "{wiadomosc}");
        }
        let panel = "[Jarvo: kontekst]\nWeb: 5 dni\n\n[Wiadomość właściciela a1b2]\ntorty teraz 5 dni wcześniej. napisz o tym maila";
        assert_eq!(cytat(panel, "Torty: 5 dni wcześniej"), "torty teraz 5 dni wcześniej.");
    }
}
