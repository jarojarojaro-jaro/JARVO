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

static CEL: LazyLock<Regex> = LazyLock::new(|| wzor(r"(?i)^(?:cel|zadanie|goal|task|objective)\b"));
static DALEJ: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)^(?:zmiana|zachowanie|praca|zakres|wynik|change|behavior|work|scope|result)\b"));
static NAWIAS: LazyLock<Regex> = LazyLock::new(|| wzor(r"\s*\([^)]*\)"));
static ETYKIETA: LazyLock<Regex> = LazyLock::new(|| wzor(r"^[^:]{2,20}:\s+"));
/// Przytoczone słowa właściciela są powodem zlecenia, a nie robotą.
static CYTAT: LazyLock<Regex> = LazyLock::new(|| wzor(r#"[„“"][^”"]{20,}(?:[”"]|$)"#));
/// Wiersz o miejscu pracy to warunek zlecenia.
static NIE_CEL: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)^(?:maszyna|repo|repozytorium|drzewo|worktree|katalog|gałąź|pliki|wejście|lista|kod|machine|files|branch)\b",
    )
});
static SKROT: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"(?i)(?:^|\s|\()(?:ok|np|m\.in|tys|mln|min|godz|tzn|itp|e\.g|i\.e|approx)\.$"));

/// `task` i `context` z wpisu `session_init`; puste, gdy zlecenie nie mówi niczego zwykłym zdaniem.
pub fn opis_zlecenia(task: &str, context: &str) -> String {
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
        .or_else(|| z_rozdzialu(&kontekst, &CEL))
        .or_else(|| z_rozdzialu(&zlecenie, &DALEJ))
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

/// Pierwsze zdanie, które mówi o robocie.
fn zdanie(wiersze: &[&str]) -> Option<String> {
    wiersze.iter().find_map(|w| {
        let w = zwykly_tekst(&CYTAT.replace_all(w, ""));
        let w = NAWIAS.replace_all(&w, "");
        let mut od = 0;
        let mut konce: Vec<usize> = w
            .match_indices(['.', '!', '?', ';'])
            .map(|(i, z)| i + z.len())
            .filter(|i| w[*i..].starts_with(' ') && !SKROT.is_match(&w[..*i]))
            .collect();
        konce.push(w.len());
        konce.into_iter().find_map(|i| {
            let z = w[od..i].trim().trim_end_matches(['.', ';', ':']);
            od = i;
            (z.chars().count() >= ZNAKOW_ZDANIA && !NIE_CEL.is_match(z)).then(|| z.to_owned())
        })
    })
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
    use super::opis_zlecenia;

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
            ("# Target\nWorktree ~/praca/warm-ort", "# Zasady\nBez pusha.", ""),
        ] {
            assert_eq!(opis_zlecenia(task, context), jest);
        }
        let dlugi = opis_zlecenia(&format!("# Cel\n{}", "bardzo długie zdanie ".repeat(20)), "");
        assert!(dlugi.ends_with('…') && dlugi.chars().count() <= 141);
    }
}
