//! Wiadomość, która sama niewiele mówi: „dzięki” nie uruchamia szukania, a „to wgl nie działa” szuka razem ze słowami
//! poprzednich wiadomości właściciela. Pomysł dopytania: n8n nod, `memory-recall.ts` (Apache-2.0), słowa własne.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use jarvo_fundament::blad::Blad;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::jezyki::{Slowa, wiadomosc_po_angielsku};

use crate::szkic::plik;
use crate::szukanie::{self, Szukanie, slowa, slowa_lista};
use crate::tematy::Temat;

/// Tyle znaków ma najdłuższe dopytanie; do `KROTKIE` nie musi mieć słowa wskazującego.
const DOPYTANIE: usize = 90;
const KROTKIE: usize = 45;
/// Tyle poprzednich wiadomości i tyle słów każdej dokładamy do szukania.
const POPRZEDNICH: usize = 2;
const SLOW_POPRZEDNIEJ: usize = 8;
const RRF_K: f64 = 10.0;

/// Słowa wskazujące na wcześniejszą rozmowę, bez polskich znaków.
const WSKAZUJACE: Slowa = Slowa::nowe(
    &[
        "to", "tam", "ten", "ta", "te", "tego", "tej", "tym", "tych", "tamto", "tamten", "tamta", "tu", "tutaj", "on",
        "ona", "ono", "jego", "jej", "ich", "nim", "nia", "niego", "niej", "wyzej", "dalej", "znowu", "znow", "nadal",
        "taki", "taka", "takie", "jeszcze", "wtedy",
    ],
    &[
        "it", "its", "that", "this", "those", "these", "there", "them", "they", "he", "she", "him", "his", "her",
        "same", "above", "again", "still", "one", "ones", "then", "previous", "earlier",
    ],
);
/// Podziękowania, potwierdzenia i powitania, bez polskich znaków.
const DROBNE: Slowa = Slowa::nowe(
    &[
        "dzieki",
        "dzikei",
        "dziekuje",
        "dziekuwa",
        "dzienki",
        "ok",
        "oki",
        "okej",
        "okey",
        "tak",
        "ta",
        "nie",
        "no",
        "dobra",
        "dobrze",
        "super",
        "spoko",
        "git",
        "gites",
        "luz",
        "fajnie",
        "swietnie",
        "ekstra",
        "sztos",
        "zajebiscie",
        "mega",
        "bardzo",
        "wielkie",
        "jasne",
        "pewnie",
        "elo",
        "siema",
        "siemka",
        "hej",
        "czesc",
        "yo",
        "yoo",
        "dobranoc",
        "pozdro",
        "xd",
        "xdd",
        "haha",
        "hahaha",
        "i",
        "to",
        "a",
        "robota",
        "robote",
        "dobry",
    ],
    &[
        "thx",
        "thanks",
        "thank",
        "you",
        "ty",
        "cheers",
        "okay",
        "k",
        "kk",
        "yes",
        "yeah",
        "yep",
        "yup",
        "sure",
        "nope",
        "nah",
        "please",
        "cool",
        "great",
        "nice",
        "perfect",
        "awesome",
        "amazing",
        "excellent",
        "brilliant",
        "lovely",
        "good",
        "fine",
        "alright",
        "right",
        "got",
        "it",
        "that",
        "s",
        "gotcha",
        "sounds",
        "well",
        "done",
        "job",
        "work",
        "one",
        "all",
        "very",
        "so",
        "much",
        "wow",
        "lol",
        "lmao",
        "hi",
        "hello",
        "hey",
        "morning",
        "night",
        "bye",
        "mate",
        "bro",
    ],
);
const MAX_DROBNYCH: usize = 5;

pub(crate) static ADRES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").expect("wzór adresu"));

/// Podziękowanie, potwierdzenie albo powitanie: same drobne słowa, najwyżej kilka.
pub fn drobna(tekst: &str) -> bool {
    let s = slowa_lista(tekst);
    !tekst.contains('?') && !s.is_empty() && s.len() <= MAX_DROBNYCH && s.iter().all(|w| DROBNE.contains(w))
}

/// Krótka wiadomość albo taka, która wskazuje na wcześniejszą rozmowę.
pub(crate) fn dopytanie(tekst: &str) -> bool {
    let n = tekst.trim().chars().count();
    let wskazuje = || {
        let s = slowa_lista(tekst);
        let angielska = wiadomosc_po_angielsku(&s);
        s.iter()
            .any(|w| WSKAZUJACE.en.contains(&w.as_str()) || (!angielska && WSKAZUJACE.contains(w)))
    };
    n <= KROTKIE || (n <= DOPYTANIE && wskazuje())
}

/// Zapytanie dopytania ze słowami poprzednich wiadomości (od najnowszej); `None`, gdy nie ma czego dołożyć.
fn z_poprzednimi(tekst: &str, poprzednie: &[String]) -> Option<String> {
    if !dopytanie(tekst) {
        return None;
    }
    let mut widziane: HashSet<String> = slowa(tekst).into_iter().collect();
    let mut out = tekst.trim().to_owned();
    for p in poprzednie.iter().rev().take(POPRZEDNICH) {
        let bez_adresow = ADRES_RE.replace_all(p, " ");
        for s in slowa(&bez_adresow).into_iter().take(SLOW_POPRZEDNIEJ) {
            if widziane.insert(s.clone()) {
                out.push(' ');
                out.push_str(&s);
            }
        }
    }
    (out.len() > tekst.trim().len()).then_some(out)
}

/// Dwie listy na jedną, po miejscach: notatka obecna w obu wygrywa.
fn polacz(a: Vec<Value>, b: Vec<Value>, limit: usize) -> Vec<Value> {
    let mut out: Vec<(f64, Value)> = Vec::with_capacity(a.len() + b.len());
    for lista in [a, b] {
        for (i, n) in lista.into_iter().enumerate() {
            let punkty = 1.0 / (RRF_K + i as f64);
            match out.iter_mut().find(|(_, x)| plik(x) == plik(&n)) {
                Some((p, _)) => *p += punkty,
                None => out.push((punkty, n)),
            }
        }
    }
    out.sort_by(|x, y| y.0.total_cmp(&x.0));
    out.truncate(limit);
    out.into_iter().map(|(_, n)| n).collect()
}

/// Szukanie przypomnienia; dopytanie szuka drugi raz razem ze słowami poprzednich wiadomości.
pub(crate) fn szukaj(
    ix: &mut Indeks,
    tekst: &str,
    poprzednie: &[String],
    opcje: &Szukanie<'_>,
    agent: &str,
) -> Result<(Vec<Value>, Option<Temat>), Blad> {
    let kopia = || Szukanie {
        limit: opcje.limit,
        wektory: opcje.wektory,
        zakres: opcje.zakres,
        wlasna_baza: opcje.wlasna_baza,
        ..Default::default()
    };
    let (notatki, temat) = szukanie::przypomnienie_z_tematem(ix, tekst, kopia(), agent)?;
    let Some(szersze) = z_poprzednimi(tekst, poprzednie) else {
        return Ok((notatki, temat));
    };
    let (dalsze, temat_rozmowy) = szukanie::przypomnienie_z_tematem(ix, &szersze, kopia(), agent)?;
    Ok((polacz(notatki, dalsze, opcje.limit), temat.or(temat_rozmowy)))
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn drobne_slowa_nie_szukaja_a_pytania_i_polecenia_tak() {
        for t in [
            "dzięki",
            "Ok!",
            "tak",
            "super robota dzięki",
            "no i git",
            "spoko, dzięki wielkie",
            "XD",
            "thanks",
            "cool",
            "ok great",
            "got it, thanks!",
            "Nice one mate",
            "yes please",
            "that's perfect, thank you",
            "ok dzięki bro",
        ] {
            assert!(drobna(t), "{t}");
        }
        for t in [
            "",
            "tak zrób",
            "ok a co z fakturą",
            "to działa?",
            "nie, w piątek",
            "dobra dobra dobra dobra dobra dobra",
            "yes, do it",
            "ok and the invoice",
            "is it good?",
            "no, on Friday",
            "thanks, now restart the server",
        ] {
            assert!(!drobna(t), "{t}");
        }
    }

    #[test]
    fn dopytanie_bierze_slowa_dwoch_poprzednich_wiadomosci() {
        let p: Vec<String> = [
            "stara sprawa kuriera",
            "załóż konto Nexus na telefonach",
            "https://x.com/a/1 ile kosztuje Pass",
        ]
        .map(str::to_owned)
        .to_vec();
        let q = z_poprzednimi("to wgl nie działa", &p).expect("dopytanie");
        assert!(q.starts_with("to wgl nie działa") && q.contains("kosztuje") && q.contains("nexus"));
        assert!(!q.contains("kuriera") && !q.contains("x.com"));
        assert_eq!(z_poprzednimi("to wgl nie działa", &[]), None);
        let dlugie = "and what about the invoices from the bakery in that second folder on the drive";
        for t in [
            "it still doesn't work",
            "same as above",
            "that one",
            "a co z that one",
            dlugie,
        ] {
            assert!(z_poprzednimi(t, &p).is_some_and(|q| q.contains("nexus")), "{t}");
        }
        let samo_en = "prepare a summary of all November invoices for the accountant and email the PDF on Friday";
        assert_eq!(z_poprzednimi(samo_en, &p), None);
        let samo =
            "przygotuj proszę zestawienie wszystkich faktur za listopad dla księgowej i wyślij mailem do piątku rano";
        assert_eq!(z_poprzednimi(samo, &p), None);
    }

    #[test]
    fn notatka_z_obu_list_wygrywa() {
        let n = |l: &[&str]| -> Vec<Value> { l.iter().map(|s| json!({"sciezka": s})).collect() };
        let s: Vec<String> = polacz(n(&["a", "b", "c"]), n(&["d", "c#X", "e"]), 4)
            .iter()
            .map(|x| x["sciezka"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(s, ["c", "a", "d", "b"]);
    }
}
