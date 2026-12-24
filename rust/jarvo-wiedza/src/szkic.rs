//! Szukanie w czasie pisania: właściciel jeszcze pisze, a wybór notatek do tury już powstaje.
//!
//! Panel oddaje szkic wtyczce w procesie bramy. Od razu idzie szybkie szukanie, potem w tle wybór szybkim modelem
//! floty. `przed::przypomnienie` bierze gotowy wybór, gdy szkic zgadza się z wiadomością, i nigdy na niego nie czeka.
//! Wszystko żyje tylko w pamięci procesu i znika po turze, po skasowaniu tekstu albo po minucie.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::zawiera_sekret;
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::metody_ix::tekst_wymagany;
use crate::przed::{Profil, przytnij};
use crate::szukanie::{self, Szukanie, rdzenie};

pub const WAZNOSC_S: u64 = 60;
const MAX_SZKICOW: usize = 16;
/// Dłuższy tekst to wklejka, nie pisanie: zostaje zwykłe szukanie.
pub const MAX_ZNAKOW: usize = 4_000;
const MIN_SLOW: usize = 2;
/// Najwięcej pytań do modelu o jedną wiadomość (panel pilnuje tempa, to jest granica kosztu).
pub const MAX_PYTAN: u32 = 10;
/// Szukanie takie jak przy pomiarze wyboru: 50 wyników, modelowi pokazujemy pierwsze 30.
pub const LIMIT_SZUKANIA: usize = 50;
const KANDYDATOW: usize = 30;
const MAX_WYBRANYCH: usize = 5;
const ZNAKOW_STRESZCZENIA: usize = 140;
/// Jaką część słów wysłanej wiadomości musi mieć szkic i jaka część słów szkicu musi w niej zostać.
const MIN_POKRYCIA: f64 = 0.5;
const MIN_ZOSTALO: f64 = 0.7;
/// Od takiej części wspólnych słów (krótszego z tekstów) szkic uznajemy za początek tej wiadomości i kasujemy.
const MIN_TA_SAMA: f64 = 0.3;

const PROMPT: &str = "Właściciel napisał wiadomość do swojego agenta. Zanim agent odpowie, dostanie notatki z pamięci. Wybierz notatki, które pomogą mu odpowiedzieć albo dobrze wykonać polecenie: takie, które zawierają odpowiedź, wcześniejszą decyzję, zasadę albo stan tej sprawy.

Zasady:
- Wiadomość bywa potoczna, bez polskich znaków i z literówkami. Zrozum, o co chodzi, i nie szukaj samych wspólnych słów.
- Najpierw notatka, która wprost odpowiada na wiadomość, potem pokrewne. Najwyżej 5.
- Gdy wiadomość to podziękowanie, powitanie, potwierdzenie albo zwykły komentarz, nie wybieraj nic.
";

static LICZBA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("wzór numeru notatki"));
/// Panel z blokiem kontekstu stawia treść właściciela po tym znaczniku (`rejestr.rs`, `tekst_przebiegu_wew`).
static WIADOMOSC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\[Wiadomość właściciela [0-9a-f]+\]\n").expect("wzór znacznika wiadomości"));

/// Słowa, przy których wyraz z cyfrą albo znakiem specjalnym jest pewnie hasłem, także w „hasło do banku to …”.
static MOWA_O_SEKRECIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(has[łl][aoeu]\w*|password|passwd|pin\w{0,3}|cvv|cvc|token\w{0,3}|secret|api[ _-]?key|klucz\w{0,3}|kod\w{0,3})\b")
        .expect("wzór mowy o sekrecie")
});
/// Numer karty albo konta: 13 i więcej cyfr, także w grupach.
static DLUGI_NUMER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d(?:[ -]?\d){12,}").expect("wzór długiego numeru"));

/// Ostrzej niż `zawiera_sekret`, bo pomyłka nic nie kosztuje: tura idzie wtedy zwykłym szukaniem.
fn moze_byc_sekretem(tekst: &str) -> bool {
    if zawiera_sekret(tekst).is_some() || DLUGI_NUMER_RE.is_match(tekst) {
        return true;
    }
    let mowa = MOWA_O_SEKRECIE_RE.is_match(tekst);
    tekst.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| ".,;:()\"'„”".contains(c));
        let cyfra = w.chars().any(|c| c.is_ascii_digit());
        let litera = w.chars().any(char::is_alphabetic);
        let znak = w.chars().any(|c| "!@#$%^&*+=~?".contains(c));
        let dlugosc = w.chars().count();
        (mowa && dlugosc >= 4 && (cyfra || znak))
            || (cyfra && litera && znak && dlugosc >= 8 && !w.contains("://"))
            || (cyfra && litera && dlugosc >= 20 && !w.contains('/'))
    })
}

struct Wybor {
    slowa: HashSet<String>,
    notatki: Vec<String>,
}

struct Szkic {
    nr: u64,
    zmiana: Instant,
    pytan: u32,
    slowa: HashSet<String>,
    kandydaci: Vec<String>,
    wybor: Option<Wybor>,
}

/// Co wyszło ze szkicu dla tej tury; `nazwa` idzie do dziennika przypomnień.
#[derive(Debug, PartialEq)]
pub enum Gotowe {
    /// Szkicu nie było.
    Brak,
    /// Szkic pasuje, ale model nie zdążył.
    Niegotowe,
    /// Gotowy wybór dotyczy innej treści niż wysłana.
    Niezgodne,
    Wybrane(Vec<String>),
}

impl Gotowe {
    pub fn nazwa(&self) -> Option<&'static str> {
        match self {
            Self::Brak => None,
            Self::Niegotowe => Some("nie zdążył"),
            Self::Niezgodne => Some("inna treść"),
            Self::Wybrane(_) => Some("gotowy"),
        }
    }
}

static SZKICE: LazyLock<Mutex<HashMap<String, Szkic>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Zamek z usuniętymi przeterminowanymi szkicami.
fn szkice() -> MutexGuard<'static, HashMap<String, Szkic>> {
    let mut s = SZKICE.lock().unwrap_or_else(|e| e.into_inner());
    s.retain(|_, x| x.zmiana.elapsed() < Duration::from_secs(WAZNOSC_S));
    s
}

fn zgodne(szkic: &HashSet<String>, wiadomosc: &HashSet<String>) -> bool {
    let wspolne = szkic.intersection(wiadomosc).count() as f64;
    wspolne >= MIN_POKRYCIA * wiadomosc.len() as f64 && wspolne >= MIN_ZOSTALO * szkic.len() as f64
}

/// Bierze i kasuje szkic wysłanej wiadomości: ten, z którym ma najwięcej wspólnych słów. Szkice innych rozmów zostają,
/// także gdy w tym czasie rusza inna tura.
pub fn wez(wiadomosc: &str) -> Gotowe {
    let mut szkice = szkice();
    if szkice.is_empty() {
        return Gotowe::Brak;
    }
    let tresc = WIADOMOSC_RE
        .find_iter(wiadomosc)
        .last()
        .map_or(wiadomosc, |m| &wiadomosc[m.end()..]);
    let slowa = rdzenie(tresc);
    let Some(klucz) = szkice
        .iter()
        .map(|(k, s)| (s.slowa.intersection(&slowa).count(), s.slowa.len().min(slowa.len()), k))
        .filter(|(wspolne, krotszy, _)| *wspolne > 0 && *wspolne as f64 >= MIN_TA_SAMA * *krotszy as f64)
        .max()
        .map(|(_, _, k)| k.clone())
    else {
        return Gotowe::Brak;
    };
    let Some(s) = szkice.remove(&klucz) else {
        return Gotowe::Brak;
    };
    match s.wybor {
        Some(w) if zgodne(&w.slowa, &slowa) => Gotowe::Wybrane(w.notatki),
        None if zgodne(&s.slowa, &slowa) => Gotowe::Niegotowe,
        _ => Gotowe::Niezgodne,
    }
}

/// Wybrane notatki na początek w kolejności modelu, reszta jak z silnika, razem najwyżej `limit`.
pub fn uloz(notatki: &mut Vec<Value>, wybrane: &[String], limit: usize) {
    notatki.sort_by_key(|n| {
        let sciezka = n.get("sciezka").and_then(Value::as_str).unwrap_or("");
        wybrane.iter().position(|w| w == sciezka).unwrap_or(wybrane.len())
    });
    notatki.truncate(limit);
}

fn prompt(tekst: &str, kandydaci: &[Value]) -> String {
    let mut p = format!("{PROMPT}\nWiadomość:\n<<<\n{tekst}\n>>>\n\nNotatki:\n");
    for (i, n) in kandydaci.iter().enumerate() {
        let pole = |k: &str| n.get(k).and_then(Value::as_str).unwrap_or("");
        p.push_str(&format!(
            "{}. {}: {}\n",
            i + 1,
            pole("tytul"),
            przytnij(pole("streszczenie"), ZNAKOW_STRESZCZENIA)
        ));
    }
    p.push_str("\nNie analizuj i nie rozważaj. Od razu wypisz same numery po przecinku, od najlepszej. Gdy nic nie pasuje, wypisz: 0");
    p
}

/// `szkic.nowy`: pytanie do modelu, `null`, gdy szkicu już nie ma (skasowany tekst, sekret, wklejka), albo `false`,
/// gdy poprzedni zostaje w mocy (te same słowa, starszy numer, wyczerpana granica). `nr` rośnie z każdym szkicem okna, więc spóźniony starszy szkic nic nie zmienia.
fn nowy(home: &Path, klucz: &str, nr: u64, tekst: &str) -> Result<Value, Blad> {
    let slowa = rdzenie(tekst);
    {
        let mut szkice = szkice();
        if szkice.get(klucz).is_some_and(|s| s.nr >= nr) {
            return Ok(Value::Bool(false));
        }
        if slowa.len() < MIN_SLOW || tekst.chars().count() > MAX_ZNAKOW || moze_byc_sekretem(tekst) {
            szkice.remove(klucz);
            return Ok(Value::Null);
        }
        if !szkice.contains_key(klucz) && szkice.len() >= MAX_SZKICOW {
            return Ok(Value::Null);
        }
        let s = szkice.entry(klucz.to_owned()).or_insert_with(|| Szkic {
            nr: 0,
            zmiana: Instant::now(),
            pytan: 0,
            slowa: HashSet::new(),
            kandydaci: Vec::new(),
            wybor: None,
        });
        s.zmiana = Instant::now();
        if s.slowa == slowa || s.pytan >= MAX_PYTAN {
            return Ok(Value::Bool(false));
        }
        s.nr = nr;
        s.pytan += 1;
        s.slowa = slowa;
        s.kandydaci.clear();
    }
    let profil = Profil::nowy(home, "", "primary", "")?;
    let Some(sk) = profil.skarbiec() else {
        return Ok(Value::Null);
    };
    let mut ix = Indeks::nowy(sk.clone())?;
    let kandydaci = (|| {
        let klient = KlientWektorow::nowy(&sk.stan, None);
        let wektory: Option<&dyn jarvo_skarbiec::wektory::Osadzacz> =
            if klient.dostepny() { Some(&klient) } else { None };
        let zakres = profil.zakres()?;
        szukanie::notatki_przypomnienia(
            &mut ix,
            tekst,
            Szukanie {
                limit: LIMIT_SZUKANIA,
                wektory,
                zakres: &zakres,
                ..Default::default()
            },
            &profil.agent,
        )
    })();
    ix.zamknij();
    let mut kandydaci = kandydaci?;
    kandydaci.truncate(KANDYDATOW);
    if kandydaci.is_empty() {
        return Ok(Value::Null);
    }
    let mut szkice = szkice();
    let Some(s) = szkice.get_mut(klucz).filter(|s| s.nr == nr) else {
        return Ok(Value::Null);
    };
    s.kandydaci = kandydaci
        .iter()
        .filter_map(|n| n.get("sciezka").and_then(Value::as_str).map(str::to_owned))
        .collect();
    Ok(Value::String(prompt(tekst, &kandydaci)))
}

/// `szkic.wybor`: numery z odpowiedzi modelu. Szkic nowszy niż pytanie albo skasowany: odpowiedź przepada.
fn wybor(klucz: &str, nr: u64, odpowiedz: &str) {
    let mut szkice = szkice();
    let Some(s) = szkice.get_mut(klucz).filter(|s| s.nr == nr) else {
        return;
    };
    let mut notatki: Vec<String> = Vec::new();
    for m in LICZBA_RE.find_iter(odpowiedz) {
        if let Some(n) = m
            .as_str()
            .parse::<usize>()
            .ok()
            .and_then(|i| s.kandydaci.get(i.checked_sub(1)?))
            && !notatki.contains(n)
        {
            notatki.push(n.clone());
            if notatki.len() == MAX_WYBRANYCH {
                break;
            }
        }
    }
    s.wybor = Some(Wybor {
        slowa: s.slowa.clone(),
        notatki,
    });
}

pub fn wywolaj(operacja: &str, mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let nr = || {
        mapa.get("nr")
            .and_then(Value::as_u64)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "argument nr musi być liczbą nieujemną"))
    };
    match operacja {
        "nowy" => nowy(
            Path::new(tekst_wymagany(mapa, "home")?),
            tekst_wymagany(mapa, "klucz")?,
            nr()?,
            tekst_wymagany(mapa, "tekst")?,
        ),
        "wybor" => {
            wybor(
                tekst_wymagany(mapa, "klucz")?,
                nr()?,
                tekst_wymagany(mapa, "odpowiedz")?,
            );
            Ok(Value::Null)
        }
        "sprzatnij" => {
            drop(szkice());
            Ok(Value::Null)
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: szkic.{operacja}"),
        )),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    static ZAMEK: Mutex<()> = Mutex::new(());

    fn dodaj(klucz: &str, tekst: &str, zmiana: Instant) {
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).insert(
            klucz.to_owned(),
            Szkic {
                nr: 7,
                zmiana,
                pytan: 1,
                slowa: rdzenie(tekst),
                kandydaci: vec!["a".into(), "b".into(), "c".into()],
                wybor: None,
            },
        );
    }

    #[test]
    fn wybor_bierze_tylko_zgodna_wiadomosc_i_tylko_raz() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let szkic = "jakie kolory ma marka Acme na stronie";
        dodaj("k", szkic, Instant::now());
        wybor("k", 6, "3"); // odpowiedź na starszy szkic
        assert_eq!(wez(szkic), Gotowe::Niegotowe);
        dodaj("k", szkic, Instant::now());
        wybor("k", 7, "2, 9, 2, 1");
        let z_kontekstem =
            format!("[Jarvo: kontekst]\nWeb: coś innego\n\n[Wiadomość właściciela a1b2c3]\n{szkic} głównej?");
        assert_eq!(wez(&z_kontekstem), Gotowe::Wybrane(vec!["b".into(), "a".into()]));
        assert_eq!(wez(szkic), Gotowe::Brak);
    }

    #[test]
    fn inna_tresc_i_przeterminowany_szkic_nie_daja_wyboru() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        dodaj("k", "jakie kolory ma marka Acme", Instant::now());
        wybor("k", 7, "1");
        assert_eq!(
            wez("marka Acme zamówiła paczki, wyślij jutro kuriera do magazynu w Gdańsku"),
            Gotowe::Niezgodne
        );
        dodaj("k", "jakie kolory ma marka Acme", Instant::now());
        assert_eq!(wez("wyłącz serwer"), Gotowe::Brak);
        assert!(szkice().contains_key("k"), "szkic innej rozmowy zostaje");
        if let Some(dawno) = Instant::now().checked_sub(Duration::from_secs(WAZNOSC_S + 1)) {
            dodaj("k", "jakie kolory ma marka Acme", dawno);
            assert!(szkice().is_empty());
        }
    }

    #[test]
    fn wybrane_na_poczatek_reszta_z_silnika() {
        let mut n: Vec<Value> = ["a", "b", "c", "d"].iter().map(|s| json!({"sciezka": s})).collect();
        uloz(&mut n, &["c".to_owned(), "brak".to_owned(), "b".to_owned()], 3);
        let s: Vec<&str> = n.iter().filter_map(|x| x["sciezka"].as_str()).collect();
        assert_eq!(s, ["c", "b", "a"]);
    }

    #[test]
    fn sekret_wklejka_i_pusty_tekst_kasuja_szkic_bez_pytania() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!moze_byc_sekretem(
            "popraw stronę Acme na 2 kolumny, wersja v4.1 z 24.12, zobacz https://acme.pl/a?b=2"
        ));
        for tekst in [
            "",
            "hasło do banku to kotek2345",
            "zaloguj się na stronę Kotek!2345",
            "zapłać kartą 4111 1111 1111 1111 za hosting",
            "użyj na stronie abcd1234efgh5678ijkl9012",
            &"słowo ważne ".repeat(500),
        ] {
            dodaj("s", "jakie kolory ma marka Acme", Instant::now());
            let r = nowy(Path::new("/nie-ma"), "s", 8, tekst).expect("szkic");
            assert!(r.is_null() && !szkice().contains_key("s"));
        }
    }
}
