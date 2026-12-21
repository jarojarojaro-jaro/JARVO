//! Styl odpowiedzi floty: bez myślników, zadania z listy nazywamy zadaniami, a karty płatnicze kartami.
//!
//! Logika modułu `wiedza/plugin/styl.py` bez Pythona. Tekst każdej odpowiedzi przechodzi poza promptem przez
//! `bez_myslnikow`, `bez_karty` i `powitanie_bez_imienia`.
//!
//! Zasady zamiany (kod w trójkątnych cudzysłowach kodu i w `...` oraz adresy URL zostają bez zmian):
//! - jeden myślnik ze spacjami w zdaniu na dwukropek, a gdy przed nim już jest dwukropek, na przecinek;
//! - dwa i więcej myślników ze spacjami w jednym wierszu na przecinki;
//! - myślnik na początku wiersza (punkt listy) na `- `; sam myślnik w komórce tabeli na `-`;
//! - myślnik bez spacji między słowami na przecinek ze spacją; zakres liczb (np. 2 do 3, godziny 13:46 do 15:01)
//!   zostaje.

use std::sync::LazyLock;

use fancy_regex::{Captures, Regex, RegexBuilder};

/// Znaki myślnika, których szukamy w tekście odpowiedzi.
pub const ZNAKI: [&str; 3] = ["—", "–", "--"];

/// Odmiany „karty” (zadanie z listy zadań) i ich zamiany na „zadanie”.
pub const KARTA: [(&str, &str); 9] = [
    ("karta", "zadanie"),
    ("karty", "zadania"),
    ("kartę", "zadanie"),
    ("kartą", "zadaniem"),
    ("karcie", "zadaniu"),
    ("kart", "zadań"),
    ("kartom", "zadaniom"),
    ("kartami", "zadaniami"),
    ("kartach", "zadaniach"),
];

/// Przymiotniki przy „karcie” (ta, ona, moja...) i ich postać przy „zadaniu”.
pub const PRZYMIOTNIK: [(&str, &str); 6] = [
    ("ta", "to"),
    ("ona", "ono"),
    ("moja", "moje"),
    ("twoja", "twoje"),
    ("nasza", "nasze"),
    ("jego", "jego"),
];

/// Wzór pomijania „karty” w znaczeniu karty graficznej, płatniczej, SIM i podobnych.
pub const INNA_KARTA: &str = r"(?!\s+(?:graficzn|kredytow|płatnicz|debetow|SIM|sim|pamięci|sieciow|dźwiękow|podarunkow|przeglądark|telefon|NFC|wideo))";

/// Wzór fragmentu `kodu` i adresu URL.
pub const WZOR_KOD: &str = r"(`[^`\n]*`|https?://\S+)";
/// Wzór myślnika ze spacjami (także twardymi) po obu stronach.
pub const WZOR_SPACJA: &str = r"[ \t\u00a0]+(?:—|–|--)[ \t\u00a0]+";
/// Wzór myślnika na początku wiersza (punkt listy).
pub const WZOR_POCZATEK: &str = r"^([ \t]*)(?:—|–|--)[ \t]+";
/// Wzór myślnika w komórce tabeli (między pionowymi kreskami).
pub const WZOR_KOMORKA: &str = r"(?<=\|)([ \t]*)(?:—|–|--)([ \t]*)(?=\|)";
/// Wzór myślnika na końcu wiersza.
pub const WZOR_KONIEC: &str = r"[ \t\u00a0]+(?:—|–)[ \t\u00a0]*$";
/// Wzór myślnika między literami bez spacji.
pub const WZOR_MIEDZY_SLOWAMI: &str = r"(?<=[^\W\d_])(?:—|–)(?=[^\W\d_])";
/// Wzór odmiany „karty” wraz z przymiotnikiem przed nią i czasownikiem w czasie przeszłym po niej.
pub const WZOR_SLOWO_KARTA: &str = r"(?<![\w`/.-])(?:(\w+a)\s+)?(kartami|kartach|karcie|kartom|karta|karty|kartę|kartą|kart)\b(?!\s+(?:graficzn|kredytow|płatnicz|debetow|SIM|sim|pamięci|sieciow|dźwiękow|podarunkow|przeglądark|telefon|NFC|wideo))(\s+\w+ła\b)?";
/// Wzór słów o płatności (saldo, doładowanie, sejf, numer karty, waluta).
pub const WZOR_PLATNOSC: &str = concat!(
    r"\b(?:sald[oaue]|doładow\w*|sejf\w*|płatnoś\w*|numer\w*|visa|mastercard|solcard|revolut|przedpłacon\w*)\b",
    r"|(?:\b|(?<=\d))(?:USD|zł)\b"
);
/// Wzór granicy frazy: po znaku interpunkcji, gdy nie następuje cyfra.
pub const WZOR_GRANICA_FRAZY: &str = r"(?<=[!?;|.,])(?!\d)";
/// Wzór rozmowy o płatności (bank, zapłata, zakup, transakcja, CVV i podobne).
pub const WZOR_ROZMOWA_O_PLATNOSCI: &str = concat!(
    r"\b(?:cv[vc]|3-?d ?secure|3ds|bank\w*|zapła[tc]\w*|zakup\w*|kup(?:i[łćl]\w*|ion\w*|uj\w*)?|",
    r"sklep\w*|transakcj\w*|obciąż\w*|declin\w*|wydawc\w*|stripe|checkout|blik)\b"
);
/// Wzór frazy, która wprost mówi o zadaniu z listy zadań.
pub const WZOR_FRAZA_O_ZADANIU: &str =
    r"\bt_?[0-9a-f]{4,}\b|\bocen\w*|\bw toku\b|\bkanban\w*|\bspecjalist\w*|\blist\w+ zadań\b";

static KOD: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KOD).expect("wzór KOD jest poprawny"));
static SPACJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SPACJA).expect("wzór SPACJA jest poprawny"));
static POCZATEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_POCZATEK).expect("wzór POCZATEK jest poprawny"));
static KOMORKA: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KOMORKA).expect("wzór KOMORKA jest poprawny"));
static KONIEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KONIEC).expect("wzór KONIEC jest poprawny"));
static MIEDZY_SLOWAMI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_MIEDZY_SLOWAMI).expect("wzór MIEDZY_SLOWAMI jest poprawny"));
static SLOWO_KARTA: LazyLock<Regex> =
    LazyLock::new(|| kompiluj_bez_wielkosci(WZOR_SLOWO_KARTA, "SLOWO_KARTA"));
static PLATNOSC: LazyLock<Regex> = LazyLock::new(|| kompiluj_bez_wielkosci(WZOR_PLATNOSC, "PLATNOSC"));
static GRANICA_FRAZY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_GRANICA_FRAZY).expect("wzór GRANICA_FRAZY jest poprawny"));
static ROZMOWA_O_PLATNOSCI: LazyLock<Regex> =
    LazyLock::new(|| kompiluj_bez_wielkosci(WZOR_ROZMOWA_O_PLATNOSCI, "ROZMOWA_O_PLATNOSCI"));
static FRAZA_O_ZADANIU: LazyLock<Regex> =
    LazyLock::new(|| kompiluj_bez_wielkosci(WZOR_FRAZA_O_ZADANIU, "FRAZA_O_ZADANIU"));
static SZUKAJ_KARTY: LazyLock<Regex> =
    LazyLock::new(|| kompiluj_bez_wielkosci(r"\bkar(t|ci)", "SZUKAJ_KARTY"));

fn kompiluj_bez_wielkosci(wzor: &str, nazwa: &str) -> Regex {
    RegexBuilder::new(wzor)
        .case_insensitive(true)
        .build()
        .unwrap_or_else(|blad| panic!("wzór {nazwa} jest poprawny: {blad}"))
}

fn czy_dopasowanie(re: &Regex, tekst: &str) -> bool {
    matches!(re.is_match(tekst), Ok(true))
}

fn ile_dopasowan(re: &Regex, tekst: &str) -> usize {
    re.find_iter(tekst).filter(|wynik| wynik.is_ok()).count()
}

/// `re.sub` z funkcją zamiany dla wszystkich dopasowań.
fn podmien<'t>(re: &Regex, tekst: &'t str, zamiana: impl Fn(&Captures<'t, str>) -> String) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    for dopasowanie in re.captures_iter(tekst) {
        let Ok(cap) = dopasowanie else { break };
        let Some(cale) = cap.get(0) else { continue };
        if cale.start() < ostatni {
            continue;
        }
        wynik.push_str(&tekst[ostatni..cale.start()]);
        wynik.push_str(&zamiana(&cap));
        ostatni = cale.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

/// `re.split` z grupami przechwytywania (grupy trafiają do wyniku jak w Pythonie).
fn podziel_py(re: &Regex, tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut ostatni = 0usize;
    for dopasowanie in re.captures_iter(tekst) {
        let Ok(cap) = dopasowanie else { break };
        let Some(cale) = cap.get(0) else { continue };
        wynik.push(tekst[ostatni..cale.start()].to_string());
        for nr in 1..cap.len() {
            if let Some(grupa) = cap.get(nr) {
                wynik.push(grupa.as_str().to_string());
            }
        }
        ostatni = cale.end();
    }
    wynik.push(tekst[ostatni..].to_string());
    wynik
}

fn czy_bialy_py(znak: char) -> bool {
    znak.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&znak)
}

fn lstrip_py(tekst: &str) -> &str {
    tekst.trim_start_matches(czy_bialy_py)
}

fn bez_ostatniego(tekst: &str) -> &str {
    match tekst.char_indices().next_back() {
        Some((i, _)) => &tekst[..i],
        None => "",
    }
}

fn odmiana_karty(male: &str) -> Option<&'static str> {
    KARTA
        .iter()
        .find(|(odmiana, _)| *odmiana == male)
        .map(|(_, zamiana)| *zamiana)
}

fn zamiana_przymiotnika(male: &str) -> Option<&'static str> {
    PRZYMIOTNIK
        .iter()
        .find(|(odmiana, _)| *odmiana == male)
        .map(|(_, zamiana)| *zamiana)
}

/// Pierwszy znak `slowo` wielką literą, gdy `wzor` zaczyna się wielką literą.
pub fn jak(wzor: &str, slowo: &str) -> String {
    if wzor.chars().next().is_some_and(char::is_uppercase) {
        let mut wynik = String::with_capacity(slowo.len());
        let mut znaki = slowo.chars();
        if let Some(znak) = znaki.next() {
            wynik.extend(znak.to_uppercase());
            wynik.push_str(znaki.as_str());
        }
        wynik
    } else {
        slowo.to_string()
    }
}

/// Zamiana grupy dopasowania `_SLOWO_KARTA` (przymiotnik, rzeczownik, czasownik) na zadanie.
pub fn karta_grupy(przym: Option<&str>, rzecz: &str, czas: Option<&str>) -> String {
    let male_rzeczy = rzecz.to_lowercase();
    let odmiana = odmiana_karty(&male_rzeczy).unwrap_or(rzecz);
    let mut nowe = jak(rzecz, odmiana);
    if let Some(przym_oryginal) = przym {
        let mut przym = przym_oryginal.to_string();
        let p = przym_oryginal.to_lowercase();
        if male_rzeczy == "karta"
            && (zamiana_przymiotnika(&p).is_some()
                || p.ends_with("owa")
                || p.ends_with("na")
                || p.ends_with("ta")
                || p.ends_with("ja")
                || p.ends_with("ia"))
        {
            let podstawa = zamiana_przymiotnika(&p)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}e", bez_ostatniego(&p)));
            przym = jak(przym_oryginal, &podstawa);
        }
        nowe = format!("{przym} {nowe}");
    }
    if let Some(czas_oryginal) = czas {
        let mut czas = czas_oryginal.to_string();
        if male_rzeczy == "karta" {
            czas = format!("{}o", bez_ostatniego(&czas));
        }
        nowe.push_str(&czas);
    }
    nowe
}

fn karta_z_dopasowania(cap: &Captures<'_, str>) -> String {
    let przym = grupa_z(cap, 1);
    let rzecz = grupa_z(cap, 2).unwrap_or("");
    let czas = grupa_z(cap, 3);
    karta_grupy(przym, rzecz, czas)
}

fn grupa_z<'t>(cap: &Captures<'t, str>, nr: usize) -> Option<&'t str> {
    cap.get(nr).map(|m| m.as_str())
}

/// Jeden wiersz poza blokiem kodu; fragmenty `kodu` i adresy URL bez zmian.
pub fn wiersz(w: &str) -> String {
    if !ZNAKI.iter().any(|znak| w.contains(znak)) {
        return w.to_string();
    }
    let czesci = podziel_py(&KOD, w);
    let ile: usize = czesci
        .iter()
        .step_by(2)
        .map(|czesc| ile_dopasowan(&SPACJA, czesc))
        .sum();
    let mut wynik = String::with_capacity(w.len());
    for (i, czesc) in czesci.iter().enumerate() {
        if i % 2 == 1 {
            wynik.push_str(czesc);
            continue;
        }
        let mut c = czesc.clone();
        if i == 0 {
            c = podmien(&POCZATEK, &c, |cap| {
                let odstep = grupa_z(cap, 1).unwrap_or("");
                format!("{odstep}- ")
            });
        }
        c = podmien(&KOMORKA, &c, |cap| {
            let przed = grupa_z(cap, 1).unwrap_or("");
            let po = grupa_z(cap, 2).unwrap_or("");
            format!("{przed}-{po}")
        });
        if ile >= 2 {
            c = podmien(&SPACJA, &c, |_| ", ".to_string());
        } else {
            let nowe = podmien(&SPACJA, &c, |cap| {
                let Some(cale) = cap.get(0) else {
                    return ": ".to_string();
                };
                let prefiks = &c[..cale.start()];
                let po_kropce = prefiks.rsplit_once('.').map(|(_, po)| po).unwrap_or(prefiks);
                if po_kropce.contains(':') {
                    ", ".to_string()
                } else {
                    ": ".to_string()
                }
            });
            c = nowe;
        }
        c = podmien(&KONIEC, &c, |_| String::new());
        c = podmien(&MIEDZY_SLOWAMI, &c, |_| ", ".to_string());
        wynik.push_str(&c);
    }
    wynik
}

/// Tekst odpowiedzi bez myślników poza blokami kodu (trzy backticki) i fragmentami `kodu`.
pub fn bez_myslnikow(tekst: &str) -> String {
    if tekst.is_empty() || !ZNAKI.iter().any(|znak| tekst.contains(znak)) {
        return tekst.to_string();
    }
    let mut wyjscie = Vec::new();
    let mut w_kodzie = false;
    for w in tekst.split('\n') {
        if lstrip_py(w).starts_with("```") {
            w_kodzie = !w_kodzie;
            wyjscie.push(w.to_string());
            continue;
        }
        if w_kodzie {
            wyjscie.push(w.to_string());
        } else {
            wyjscie.push(wiersz(w));
        }
    }
    wyjscie.join("\n")
}

/// Tekst odpowiedzi z „zadaniem” zamiast „karty” poza blokami kodu (trzy backticki), `kodem` i adresami URL.
pub fn bez_karty(tekst: &str) -> String {
    if tekst.is_empty() || !czy_dopasowanie(&SZUKAJ_KARTY, tekst) {
        return tekst.to_string();
    }
    let o_platnosci = czy_dopasowanie(&ROZMOWA_O_PLATNOSCI, tekst) || czy_dopasowanie(&PLATNOSC, tekst);
    let mut wyjscie = Vec::new();
    let mut w_kodzie = false;
    for w in tekst.split('\n') {
        if lstrip_py(w).starts_with("```") {
            w_kodzie = !w_kodzie;
            wyjscie.push(w.to_string());
            continue;
        }
        if w_kodzie {
            wyjscie.push(w.to_string());
            continue;
        }
        let mut czesci = podziel_py(&KOD, w);
        for i in (0..czesci.len()).step_by(2) {
            let nowy = if o_platnosci {
                let czesci_frazy = podziel_py(&GRANICA_FRAZY, &czesci[i]);
                let mut zlozone = String::with_capacity(czesci[i].len());
                for fragment in czesci_frazy {
                    if czy_dopasowanie(&FRAZA_O_ZADANIU, &fragment) && !czy_dopasowanie(&PLATNOSC, &fragment) {
                        zlozone.push_str(&podmien(&SLOWO_KARTA, &fragment, karta_z_dopasowania));
                    } else {
                        zlozone.push_str(&fragment);
                    }
                }
                zlozone
            } else {
                podmien(&SLOWO_KARTA, &czesci[i], karta_z_dopasowania)
            };
            czesci[i] = nowy;
        }
        wyjscie.push(czesci.join(""));
    }
    wyjscie.join("\n")
}

fn escape_re(tekst: &str) -> String {
    const SPECJALNE: &str = "\t\n\x0b\x0c\r #$&()*+-.?[\\]^{|}~";
    let mut wynik = String::with_capacity(tekst.len());
    for znak in tekst.chars() {
        if SPECJALNE.contains(znak) {
            wynik.push('\\');
        }
        wynik.push(znak);
    }
    wynik
}

/// Odpowiedź zaczęta od „Jestem, <imię właściciela>” zamiast przedstawiania się jego imieniem mówi wprost
/// „Jestem tutaj, <imię>”.
pub fn powitanie_bez_imienia(tekst: &str, imie: &str) -> String {
    if tekst.is_empty() || imie.is_empty() {
        return tekst.to_string();
    }
    let wzor = format!(r"\A(\s*)Jestem,\s+({})\b", escape_re(imie));
    let Ok(re) = RegexBuilder::new(&wzor).case_insensitive(true).build() else {
        return tekst.to_string();
    };
    let Ok(Some(cap)) = re.captures(tekst) else {
        return tekst.to_string();
    };
    let Some(cale) = cap.get(0) else {
        return tekst.to_string();
    };
    let odstep = grupa_z(&cap, 1).unwrap_or("");
    let imie_w_tekscie = grupa_z(&cap, 2).unwrap_or(imie);
    let mut wynik = String::with_capacity(tekst.len() + 12);
    wynik.push_str(&tekst[..cale.start()]);
    wynik.push_str(odstep);
    wynik.push_str("Jestem tutaj, ");
    wynik.push_str(imie_w_tekscie);
    wynik.push_str(&tekst[cale.end()..]);
    wynik
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn bez_myslnikow_przypadki_z_pytest() {
        let przypadki = [
            ("Działa — sprawdzone przed chwilą.", "Działa: sprawdzone przed chwilą."),
            ("Status: Web — zrobione.", "Status: Web, zrobione."),
            (
                "Sherlock — po dwóch rundach — oddał raport.",
                "Sherlock, po dwóch rundach, oddał raport.",
            ),
            ("Monid -- ocena przed wydaniem $1.", "Monid: ocena przed wydaniem $1."),
            ("— punkt listy\n– drugi punkt", "- punkt listy\n- drugi punkt"),
            ("| misja | — |\n| x | – |", "| misja | - |\n| x | - |"),
            ("tak—nie", "tak, nie"),
            ("zakres 2–3 min, 13:46–15:01", "zakres 2–3 min, 13:46–15:01"),
            ("Na końcu —", "Na końcu"),
        ];
        for (przed, po) in przypadki {
            assert_eq!(bez_myslnikow(przed), po);
        }
    }

    #[test]
    fn bez_myslnikow_kod_i_adresy_bez_zmian() {
        let tekst = "Polecenie `ls -- -x` — działa.\n```\na — b\n```\nLink https://x.com/a—b — gotowe.";
        assert_eq!(
            bez_myslnikow(tekst),
            "Polecenie `ls -- -x`: działa.\n```\na — b\n```\nLink https://x.com/a—b: gotowe."
        );
    }

    #[test]
    fn bez_myslnikow_brief_z_20_11() {
        let wiersz = "| Z-261118-monid | Monid: płatne API pod sygnały zakupowe (Reddit, LinkedIn, G2) — ocena przed \
                      wydaniem $1 (wpis @Jasperli0122) | zakończona |";
        let wynik = bez_myslnikow(wiersz);
        assert!(!wynik.contains('—'));
        assert!(wynik.contains("(Reddit, LinkedIn, G2), ocena przed wydaniem $1"));
    }

    #[test]
    fn bez_karty_przypadki_z_pytest() {
        let przypadki = [
            (
                "Karta wróciła do oceny. Sprawdzam dowody.",
                "Zadanie wróciło do oceny. Sprawdzam dowody.",
            ),
            (
                "Zakładam kartę dla Wideografa, karta `t_e2666e55`.",
                "Zakładam zadanie dla Wideografa, zadanie `t_e2666e55`.",
            ),
            ("Nowa karta stoi.", "Nowe zadanie stoi."),
            ("karta SolCard ma saldo 23,75 USD", "karta SolCard ma saldo 23,75 USD"),
            ("doładowanie karty", "doładowanie karty"),
            ("dane karty z sejfu", "dane karty z sejfu"),
            ("karta floty do płatności", "karta floty do płatności"),
            ("karta t9e43 jest w toku", "zadanie t9e43 jest w toku"),
            ("oddałem kartę do oceny", "oddałem zadanie do oceny"),
            (
                "Numer karty Visa. Karta wróciła do oceny.",
                "Numer karty Visa. Zadanie wróciło do oceny.",
            ),
            (
                "Karta Mastercard, karta Revolut i karta za 5 zł",
                "Karta Mastercard, karta Revolut i karta za 5 zł",
            ),
            ("Karta floty z kartą 23,75 USD", "Karta floty z kartą 23,75 USD"),
            (
                "Karta floty ma saldo, karta t9e43 jest w toku.",
                "Karta floty ma saldo, zadanie t9e43 jest w toku.",
            ),
            ("Numer karty. Karta przedpłacona.", "Numer karty. Karta przedpłacona."),
            (
                "Rozdane: 3 karty w toku, w kartach są dowody.",
                "Rozdane: 3 zadania w toku, w zadaniach są dowody.",
            ),
            ("Jak w karcie Łowcy.", "Jak w zadaniu Łowcy."),
            (
                "Karta graficzna Intela koduje, płacę kartą kredytową.",
                "Karta graficzna Intela koduje, płacę kartą kredytową.",
            ),
            (
                "Plik `karta.md` i https://x.pl/karta zostają.",
                "Plik `karta.md` i https://x.pl/karta zostają.",
            ),
            (
                "Karta SolCard jest wpisana. Nie ponawiam tej samej karty, bo dwie próby mają wynik nieznany.",
                "Karta SolCard jest wpisana. Nie ponawiam tej samej karty, bo dwie próby mają wynik nieznany.",
            ),
            (
                "W oknie banku wpisz CVV i potwierdź, że masz kartę przy sobie.",
                "W oknie banku wpisz CVV i potwierdź, że masz kartę przy sobie.",
            ),
            (
                "Transakcja Allegro ma status DECLINED. Po tych odmowach karta ma decline rate 50%.",
                "Transakcja Allegro ma status DECLINED. Po tych odmowach karta ma decline rate 50%.",
            ),
            (
                "Zakup nie przeszedł, bo karta ma limit. Karta t_9e43ab jest w toku.",
                "Zakup nie przeszedł, bo karta ma limit. Zadanie t_9e43ab jest w toku.",
            ),
        ];
        for (przed, po) in przypadki {
            assert_eq!(bez_karty(przed), po);
        }
    }

    #[test]
    fn powitanie_bez_imienia_przypadki_z_pytest() {
        let przypadki = [
            (
                "Jestem, Jaro. Z czym potrzebujesz pomocy?",
                "Jestem tutaj, Jaro. Z czym potrzebujesz pomocy?",
            ),
            ("jestem, JARO!", "Jestem tutaj, JARO!"),
            ("Jestem Jarvo, szef floty.", "Jestem Jarvo, szef floty."),
            ("Hej Jaro, jestem.", "Hej Jaro, jestem."),
            (
                "Jestem, Jarosław wspominał o tym wczoraj.",
                "Jestem, Jarosław wspominał o tym wczoraj.",
            ),
        ];
        for (przed, po) in przypadki {
            assert_eq!(powitanie_bez_imienia(przed, "Jaro"), po);
            assert_eq!(powitanie_bez_imienia(przed, ""), przed);
        }
    }
}
