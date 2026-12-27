//! Jedno zdanie o tym, co robi subagent, wyjęte z jego zlecenia (docs/HQ.md „Podagenci omp i prace w tle”). omp nie ma
//! osobnego pola opisu, więc źródłem jest nagłówek zlecenia, potem rozdział celu w zleceniu i we wspólnym kontekście.

use std::sync::LazyLock;

use regex::Regex;

use crate::hq_konce_prac::zwykly_tekst;

const OPIS_MAKS: usize = 140;
/// Krótszy nagłówek nazywa rozdział („Punkt wyjścia”), a krótsze zdanie niczego nie mówi („Pełny fokus na pamięci.”).
const SLOW_NAGLOWKA: usize = 4;
const ZNAKOW_ZDANIA: usize = 30;

fn wzor(w: &str) -> Regex {
    Regex::new(w).expect("wzór opisu zlecenia")
}

static CEL: LazyLock<Regex> = LazyLock::new(|| wzor(r"(?i)^(?:co robi|cel|zadanie|goal|task|objective)\b"));
static DALEJ: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)^(?:zmiana|zachowanie|praca|zakres|wynik|change|behavior|work|scope|result)\b"));
static NAWIAS: LazyLock<Regex> = LazyLock::new(|| wzor(r"\s*\([^)]*\)"));
static ETYKIETA: LazyLock<Regex> = LazyLock::new(|| wzor(r"^[^:]{2,20}:\s+"));
/// Przytoczone słowa właściciela są powodem zlecenia, a nie robotą.
static CYTAT: LazyLock<Regex> = LazyLock::new(|| wzor(r#"[„“"][^”"]{20,}(?:[”"]|$)"#));
/// Zdanie, które tylko zapowiada cytat albo listę, robotą nie jest.
static ZAPOWIEDZ: LazyLock<Regex> = LazyLock::new(|| wzor(r#"[^.!?;]*:\s*(?:[„“"][^”"]{20,}(?:[”"]|$)[.,;]?|$)"#));
/// Wiersz o miejscu pracy to warunek zlecenia.
static NIE_CEL: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)^(?:maszyna|repo|repozytorium|drzewo|worktree|katalog|gałąź|pliki|wejście|lista|kod|machine|files|branch)\b",
    )
});
static PILNE: LazyLock<Regex> = LazyLock::new(|| wzor(r"(?i)^(?:pilne|urgent)\b[^:]{0,60}(?::\s*|$)"));
/// Krótsza wiadomość do pracującego podagenta to odpowiedź albo uwaga, a nie nowe zlecenie.
const NOWA_ROBOTA: usize = 300;
static PYTANIE: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)\b(?:pyta|pytają|odpisz|odpowiedz|podaj teraz|asks|reply|answer)\b"));
/// Początek, po którym dopiero jest treść: zgoda albo kto i kiedy to powiedział („JARO 15:11: ”).
static ZGODA: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)^(?:(?:tak|zgoda|dobrze|ok|jasne|yes|agreed|approved)\b(?:[,.:]\s+)?|\w+(?: \d\d\.\d\d)? \d\d:\d\d[^:„(]{0,40}:\s*)",
    )
});
static POCHWALA: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)świetn|dobra robota|dziękuję|przyjęte|obejrzał|przeczytane|great (?:work|job)|thank"));
static POLECENIE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)(?:^|[\s:,])(?:zrób|popraw|napraw|puść|uruchom|sprawdź|zmierz|zbuduj|dodaj|bierz|weź|przejdź|porównaj|przygotuj|znajdź|dokończ|scal|napisz|pokaż|powtórz|przebuduj|zbadaj|odsuń|usuń|zamień|fix|run|check|build|test|review|add|write|compare|find|finish|repeat)\b",
    )
});
static SKROT: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)(?:^|\s|\()(?:ok|np|m\.in|tys|mln|min|godz|tzn|itp|e\.g|i\.e|approx)\.$"));

/// `task` i `context` z wpisu `session_init`; puste, gdy zlecenie nie mówi niczego zwykłym zdaniem.
pub(crate) fn opis_zlecenia(task: &str, context: &str) -> String {
    let task = task.trim_start();
    let task = task
        .strip_prefix("Complete assignment thoroughly:")
        .unwrap_or(task)
        .trim();
    let zlecenie = rozdzialy(task);
    if let Some((naglowek, _)) = zlecenie.first().filter(|(n, _)| !n.is_empty()) {
        let n = zwykly_tekst(&NAWIAS.replace_all(naglowek, ""));
        let n = ETYKIETA.replace(&n, "");
        if n.split_whitespace().count() >= SLOW_NAGLOWKA {
            return utnij(&n);
        }
    }
    let kontekst = rozdzialy(context);
    let z_rozdzialu = |r: &[(&str, Vec<&str>)], wzor: &Regex| {
        r.iter()
            .filter(|(n, _)| wzor.is_match(n))
            .find_map(|(_, wiersze)| zdanie(wiersze))
    };
    z_rozdzialu(&zlecenie, &CEL)
        // wspólny kontekst jest taki sam u całej partii podagentów, więc dopiero po ich własnych rozdziałach
        .or_else(|| z_rozdzialu(&zlecenie, &DALEJ))
        .or_else(|| z_rozdzialu(&kontekst, &CEL))
        .or_else(|| {
            zlecenie
                .first()
                .filter(|(n, _)| n.is_empty())
                .and_then(|(_, w)| zdanie(w))
        })
        .map_or_else(String::new, |z| utnij(&z))
}

fn rozdzialy(tekst: &str) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for wiersz in tekst.lines().map(str::trim).filter(|w| !w.is_empty()) {
        if wiersz.starts_with('#') {
            out.push((wiersz.trim_start_matches('#').trim(), Vec::new()));
        } else {
            if out.is_empty() {
                out.push(("", Vec::new()));
            }
            if let Some((_, wiersze)) = out.last_mut() {
                wiersze.push(wiersz);
            }
        }
    }
    out
}

/// Kolejne zlecenie dla podagenta, który skończył i rusza od nowa: zdanie z poleceniem albo pilną sprawą. Puste, gdy
/// wiadomość tylko coś oznajmia (pochwała, zgoda, zmiana adresu): robota jest wtedy ta sama co przedtem.
pub(crate) fn opis_dalszy(wiadomosc: &str) -> String {
    let wiersze: Vec<&str> = wiadomosc.lines().map(str::trim).filter(|w| !w.is_empty()).collect();
    let mut zdania = wiersze.iter().flat_map(|w| zdania(w));
    let Some(z) = zdania.find(|z| PILNE.is_match(z) || POLECENIE.is_match(z)) else {
        return String::new();
    };
    utnij(&z_duzej(&PILNE.replace(&z, "")))
}

fn z_duzej(z: &str) -> String {
    let mut znaki = z.trim_start_matches([' ', ':', ',']).trim_end().chars();
    znaki
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(znaki)
        .collect()
}

/// Nowa robota dosłana pracującemu podagentowi, jednym zdaniem. Puste, gdy to krótka odpowiedź, zgoda albo pytanie
/// o postęp: zlecenie zostaje to samo.
pub(crate) fn opis_w_trakcie(wiadomosc: &str) -> String {
    let ile = wiadomosc.chars().count();
    let poczatek: String = wiadomosc.chars().take(200).collect();
    let pytanie = PYTANIE.is_match(&poczatek) || wiadomosc.contains("Main?progress");
    if ile < NOWA_ROBOTA || (pytanie && ile < 2 * NOWA_ROBOTA) {
        return String::new();
    }
    let wiadomosc = ZGODA.replace(wiadomosc, "");
    let zdania: Vec<String> = wiadomosc
        .lines()
        .flat_map(zdania)
        .filter(|z| !POCHWALA.is_match(z))
        .collect();
    // polecenie z początku wiadomości, a gdy stoi dalej (szczegół), jej pierwsze zdanie
    zdania
        .iter()
        .take(2)
        .find(|z| POLECENIE.is_match(z))
        .or(zdania.first())
        .map_or_else(String::new, |z| utnij(&z_duzej(z)))
}

/// Pierwsze zdanie, które mówi o robocie.
fn zdanie(wiersze: &[&str]) -> Option<String> {
    let pierwsze = |w: &str| zdania(w).into_iter().find(|z| !NIE_CEL.is_match(z));
    let robota = wiersze.iter().find_map(|w| pierwsze(&ZAPOWIEDZ.replace_all(w, "")));
    robota.or_else(|| wiersze.iter().find_map(|w| pierwsze(w)))
}

/// Zdania wiersza bez cytatów, nawiasów i znaczników, dość długie, żeby coś znaczyły.
fn zdania(wiersz: &str) -> Vec<String> {
    let w = zwykly_tekst(&CYTAT.replace_all(wiersz, ""));
    let w = NAWIAS.replace_all(&w, "");
    let mut od = 0;
    let mut konce: Vec<usize> = w
        .match_indices(['.', '!', '?', ';'])
        .map(|(i, z)| i + z.len())
        .filter(|i| w[*i..].starts_with(' ') && !SKROT.is_match(&w[..*i]))
        .collect();
    konce.push(w.len());
    konce
        .into_iter()
        .filter_map(|i| {
            let z = w[od..i].trim().trim_end_matches(['.', ';', ':', ' ']);
            od = i;
            (z.chars().count() >= ZNAKOW_ZDANIA).then(|| z.to_owned())
        })
        .collect()
}

fn utnij(z: &str) -> String {
    let Some((granica, _)) = z.char_indices().nth(OPIS_MAKS) else {
        return z.trim_end_matches(['.', ';', ':']).to_owned();
    };
    let slowo = z[..granica].rfind(' ').unwrap_or(granica);
    format!("{}…", z[..slowo].trim_end_matches([',', ';', ':', ' ']))
}

#[cfg(test)]
mod testy {
    use super::{opis_dalszy, opis_w_trakcie, opis_zlecenia};

    /// 24.12: wznowiony podagent stał na liście ze zdaniem z pierwszego zlecenia sprzed 11 godzin.
    #[test]
    fn wznowiony_podagent_ma_zdanie_z_ostatniego_zlecenia() {
        for (wiadomosc, jest) in [
            (
                "309 jest złożone: kod ~/x (gałąź w309), programy /var/tmp/p. Zrób test pamięci prawdziwego Jarva z 309, bo od tego zależy wgranie:\n1. Czysty Jarvo.",
                "Zrób test pamięci prawdziwego Jarva z 309, bo od tego zależy wgranie",
            ),
            (
                "pamiec-omp przyjęte, świetny wynik, wchodzi do 310. Pilne, blokuje 309 (dowód: ~/x): zmiana decyzji w istniejącym temacie ginie na stałe. Szkic trafia do kosza.",
                "Zmiana decyzji w istniejącym temacie ginie na stałe",
            ),
            ("Zgoda na próbę z punktu 5 i progi z punktu 6, najwyżej 2 godziny.", ""),
            ("Dobra robota.", ""),
        ] {
            assert_eq!(opis_dalszy(wiadomosc), jest);
        }
    }

    /// Podagent, który nie kończy między zleceniami, stał ze zdaniem sprzed 8 godzin.
    #[test]
    fn w_trakcie_liczy_sie_nowa_robota_a_nie_odpowiedz_ani_pytanie() {
        let reszta = " Szczegóły zadania i miary są niżej.".repeat(9);
        for (poczatek, jest) in [
            (
                "Zgoda: eliminacje na `glm-5`, wszystkie programy po 3 próby.",
                "Eliminacje na glm-5, wszystkie programy po 3 próby",
            ),
            (
                "JARO 15:11: „wykorzystaj tego najnowszego i porób testy na różnych modelach”. Po pełnym egzaminie najlepsze 4 silniki idą jeszcze na trzy modele.",
                "Po pełnym egzaminie najlepsze 4 silniki idą jeszcze na trzy modele",
            ),
            (
                "drobne-311 jest w w311, dziękuję. Kolejna poprawka do 311 (JARO 21:21: „ten jeden to już 21 godzin pracuje”): pasek i Oś liczą czas od złej chwili.",
                "Kolejna poprawka do 311: pasek i Oś liczą czas od złej chwili",
            ),
            (
                "JARO 21:27 podesłał bibliotekę (https://a.dev/x, MIT): ten sam kod w przeglądarce i w Node.",
                "JARO 21:27 podesłał bibliotekę: ten sam kod w przeglądarce i w Node",
            ),
            (
                "JARO 24.12 17:20 o dwóch wersjach: „musisz zrobić jedną wersję, której jesteśmy pewni”. Czyli koniec z wyborem: jedna wersja, podstawa A.",
                "Czyli koniec z wyborem: jedna wersja, podstawa A",
            ),
            (
                "Świetna robota, wchodzi do 310 dziś wieczorem. Zrób na gałęzi x od w311: czas liczony od zlecenia.",
                "Zrób na gałęzi x od w311: czas liczony od zlecenia",
            ),
            (
                "JARO pyta 21:20, jak to wygląda. Odpowiedz od razu 5 zdaniami, ile zostało.",
                "",
            ),
        ] {
            assert_eq!(opis_w_trakcie(&format!("{poczatek}{reszta}")), jest);
        }
        assert_eq!(
            opis_w_trakcie("Zrób kolejność inaczej: najpierw Jarvo do końca, potem reszta silników."),
            ""
        );
    }

    #[test]
    fn zdanie_o_robocie_z_naglowka_celu_albo_kontekstu() {
        for (task, context, jest) in [
            (
                "Complete assignment thoroughly:\n\n# Prototyp Jarva na goose, maszyna flota-01 (katalog /data)\nTo samo…",
                "",
                "Prototyp Jarva na goose, maszyna flota-01",
            ),
            (
                "# Zadanie\nPrzebuduj `~/x/onb.rs` (ok. 800 linii), żeby pierwszy krok mieścił się na ekranie. Potem reszta.",
                "# Cel\nInny, wspólny cel całej partii zleceń.",
                "Przebuduj onb.rs, żeby pierwszy krok mieścił się na ekranie",
            ),
            (
                "# Wejście\n- Badanie ~/x/RAPORT.md (całe).",
                "# Cel\nJARO 24.12: „w momencie wpisywania już tekstu. Zaczęłoby się szukanie pamięci, tak chcę”. Pełny fokus. Gdy właściciel pisze, szukanie rusza w tle, ok. 2 s wcześniej. Dalej.",
                "Gdy właściciel pisze, szukanie rusza w tle, ok. 2 s wcześniej",
            ),
            (
                "Maszyna: flota-04, katalog /data/home/x do dyspozycji.\n1. Zmierz trzy silniki pamięci na tym samym teście.",
                "",
                "Zmierz trzy silniki pamięci na tym samym teście",
            ),
            (
                "Przeczytaj: `baza czytaj x`, kod osi.",
                "# Co robi ten agent\nRobi z Osi floty jedno prawdziwe miejsce, które wie, co kto robi.\n# Zasady\nBez pusha.",
                "Robi z Osi floty jedno prawdziwe miejsce, które wie, co kto robi",
            ),
            (
                "# Zadanie\nWłaściciel napisał 27.12 01:56 o ekranie Oś floty (panel): „OŚ FLOTY JEST ROZJECHANA, nie wiem po co”.\n\nDwie rzeczy nazwane wprost i jedna ogólna:\n1. Zasoby bez pracy zajmują każdy osobny wiersz, choć nic nie robią.",
                "",
                "Zasoby bez pracy zajmują każdy osobny wiersz, choć nic nie robią",
            ),
            ("# Target\nWorktree ~/praca/warm-ort", "# Zasady\nBez pusha.", ""),
        ] {
            assert_eq!(opis_zlecenia(task, context), jest);
        }
        let dlugi = opis_zlecenia(&format!("# Cel\n{}", "bardzo długie zdanie ".repeat(20)), "");
        assert!(dlugi.ends_with('…') && dlugi.chars().count() <= 141);
    }
}
