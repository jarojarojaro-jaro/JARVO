//! Zdania notatki pasujące do pytania. Streszczenie mówi, o czym jest notatka, a odpowiedź stoi zwykle niżej, więc
//! przypomnienie i pytanie o wybór notatek pokazują obok niego zdania, które mają słowa właściciela.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use jarvo_skarbiec::jezyki::wzor;
use jarvo_skarbiec::skarbiec::{BEZ_SEKCJI, bez_gen_lista, bez_markdown};

use crate::szukanie::rdzenie;

const MIN_ZNAKOW: usize = 12;
/// Tyle początkowych znaków zdania w pokazanym streszczeniu znaczy, że już je widać.
const ZNAKOW_POWTORKI: usize = 60;

/// Komentarz, kreski tabeli i „Wcześniej: …”, czyli wersja, którą kompilacja zastąpiła nowszą (`kompilacja/tekst.rs`).
static LINIA_POMINIETA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:<!--|[|\-: ]+$|(?:Wcześniej|Previously|Earlier):)").expect("wzór linii pominiętej")
});
static PUNKT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[-*+]|\d+\.)\s+").expect("wzór punktu listy"));
static KONIEC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?]\s+["„(]?[\p{Lu}0-9]"#).expect("wzór końca zdania"));
/// Kropka po skrócie albo jednej literze nie kończy zdania.
static SKROT_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)(?:\b{}|\b\w)\.$",
        "np|tj|tzn|ok|ul|al|tel|godz|nr|min|maks|dr|inż|tys|mln|pkt|str|wg|itd|itp|art",
        "etc|vs|approx|incl|mr|mrs|ms|st|inc|ltd|fig|max|e\\.g|i\\.e",
    )
});
/// Zdanie z rozstrzygnięciem: przy tych samych słowach mówi więcej niż opis, jak do niego doszło.
static ROZSTRZYGA_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)^{}",
        r"zasada|decyzj|rozwiązanie|jak poprawnie|wniosek|wynik|naprawa|obowiązuje|rekomend|stan|.*\bustal(?:ił|ono|enie)|.*\bdecyzj",
        r"rule|solution|fix\b|conclusion|result|recommend|status|correct way|.*\b(?:decided|decision|agreed|settled)\b",
    )
});

fn zdania_linii(linia: &str) -> Vec<&str> {
    let (mut out, mut start, mut od) = (Vec::new(), 0, 0);
    while let Some(m) = KONIEC_RE.find_at(linia, od) {
        let koniec = m.start() + 1; // za kropką, znak końca ma jeden bajt
        od = koniec;
        if !SKROT_RE.is_match(&linia[start..koniec]) {
            out.push(&linia[start..koniec]);
            start = koniec + linia[koniec..].len() - linia[koniec..].trim_start().len();
        }
    }
    out.push(&linia[start..]);
    out
}

/// (sekcja, zdanie) z treści notatki: bez nagłówków, kodu, kresek tabel i list linków.
fn zdania(tresc: &str) -> Vec<(String, String)> {
    let tresc = bez_gen_lista(tresc);
    let (mut out, mut sekcja, mut kod) = (Vec::new(), String::new(), false);
    for linia in tresc.lines().map(str::trim) {
        if linia.starts_with("```") {
            kod = !kod;
            continue;
        }
        let linia = bez_markdown(&PUNKT_RE.replace(linia, ""));
        if kod || linia.is_empty() || LINIA_POMINIETA_RE.is_match(&linia) {
            continue;
        }
        if linia.starts_with('#') && linia.trim_start_matches('#').starts_with(' ') {
            sekcja.clear();
            if linia.starts_with("##") {
                sekcja.push_str(linia.trim_start_matches('#').trim());
            }
        } else if !BEZ_SEKCJI.contains(&sekcja.as_str()) {
            for z in zdania_linii(&linia) {
                if z.chars().count() >= MIN_ZNAKOW {
                    out.push((sekcja.clone(), z.trim().to_owned()));
                }
            }
        }
    }
    out
}

fn same_slowa(tekst: &str) -> String {
    tekst
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Do `ile` zdań notatki, od najlepszego: najwięcej słów pytania (rzadkie w notatce ważą więcej), przy równych
/// rozstrzygnięcie i wcześniejsze miejsce. Zdania widocznego w `pokazane` nie powtarza. `dopelnij` dokłada początek
/// notatki, gdy trafionych zdań brakuje.
pub(crate) fn pasujace(
    pytanie: &HashSet<String>,
    tresc: &str,
    pokazane: &str,
    ile: usize,
    dopelnij: bool,
) -> Vec<(String, String)> {
    let wszystkie = zdania(tresc);
    let trafione: Vec<Vec<String>> = wszystkie
        .iter()
        .map(|(_, z)| rdzenie(z).into_iter().filter(|w| pytanie.contains(w)).collect())
        .collect();
    let mut w_ilu: HashMap<&str, usize> = HashMap::new();
    for w in trafione.iter().flatten() {
        *w_ilu.entry(w).or_default() += 1;
    }
    let pokazane = same_slowa(pokazane);
    let mut oceny: Vec<(f64, usize)> = Vec::new();
    for (i, ((_, z), slowa)) in wszystkie.iter().zip(&trafione).enumerate() {
        let poczatek: String = same_slowa(z).chars().take(ZNAKOW_POWTORKI).collect();
        if (slowa.is_empty() && !dopelnij) || pokazane.contains(&poczatek) {
            continue;
        }
        let waga: f64 = slowa
            .iter()
            .map(|w| (1.0 + wszystkie.len() as f64 / (1.0 + w_ilu[w.as_str()] as f64)).ln())
            .sum();
        let rozstrzyga = if ROZSTRZYGA_RE.is_match(z) { 0.4 } else { 0.0 };
        oceny.push((waga + rozstrzyga + 0.5 / (1.0 + i as f64), i));
    }
    oceny.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    oceny.truncate(ile);
    let mut wszystkie: Vec<Option<(String, String)>> = wszystkie.into_iter().map(Some).collect();
    oceny.into_iter().filter_map(|(_, i)| wszystkie[i].take()).collect()
}

#[cfg(test)]
mod testy {
    use super::*;

    const NOTATKA: &str = "# Zakwas i Spółka\n\n**Piekarnia czeka na termostat do pieca nr 2.**\n\nWcześniej: Termostat pieca psuł się co tydzień.\n\nKlientem jest Marek, tel. 600 700 800.\n\n## Ludzie\n- Zdjęcia do sklepu robi Kasia, np. Nowe bułki w sobotę. Fakturę wystawia Ela.\n```\nzdjęcia w kodzie\n```\n\n## Powiązane\n- [[zdjęcia]] zdjęcia chleba do sklepu\n";

    #[test]
    fn zdanie_z_odpowiedzia_bez_powtorki_i_bez_zastapionej_wersji() {
        let q = rdzenie("kto robi zdjecia chleba do sklepu?");
        let z = pasujace(&q, NOTATKA, "Piekarnia czeka na termostat do pieca nr 2.", 2, false);
        assert_eq!(
            z,
            [(
                "Ludzie".to_owned(),
                "Zdjęcia do sklepu robi Kasia, np. Nowe bułki w sobotę.".to_owned()
            )]
        );
        let q = rdzenie("co z termostatem pieca");
        assert!(pasujace(&q, NOTATKA, "Piekarnia czeka na termostat do pieca nr 2.", 2, false).is_empty());
        let z = pasujace(&q, NOTATKA, "Piekarnia czeka na termostat do pieca nr 2.", 1, true);
        assert_eq!(z[0].1, "Klientem jest Marek, tel. 600 700 800.");
    }

    #[test]
    fn angielska_notatka_dziala_tak_samo() {
        let n = "# Oak and Salt\n\n**Pottery studio with two kilns.**\n\nPreviously: glaze orders went to Potclays.\n\n## Suppliers\n- Rule: glaze orders go to Bath Potters, approx. 20 kg a month. Maya pays the invoice.\n- Glaze samples sit on the shelf.\n";
        let z = pasujace(
            &rdzenie("where do we get the glaze from?"),
            n,
            "Pottery studio with two kilns.",
            1,
            false,
        );
        assert_eq!(
            z,
            [(
                "Suppliers".to_owned(),
                "Rule: glaze orders go to Bath Potters, approx. 20 kg a month.".to_owned()
            )]
        );
    }
}
