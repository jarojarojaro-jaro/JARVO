//! Odpowiedź, która mówi „zapisałem”, choć w turze niczego nie zapisano. Rozpoznaje to program, bez modelu.

use std::collections::VecDeque;
use std::sync::LazyLock;

use jarvo_skarbiec::jezyki::{Slowa, wzor};
use regex::Regex;
use serde_json::{Map, Value};

/// Narzędzia, które tylko czytają. Każde inne (terminal, zapis pliku, zlecenie) mogło coś zapisać.
const CZYTAJACE: [&str; 25] = [
    "read_file",
    "search_files",
    "web_search",
    "web_extract",
    "wiedza_szukaj",
    "wiedza_czytaj",
    "session_search",
    "vision_analyze",
    "skill_view",
    "skills_list",
    "kanban_show",
    "kanban_list",
    "pobierz_link",
    "browser_snapshot",
    "browser_navigate",
    "browser_console",
    "browser_scroll",
    "browser_vision",
    "read",
    "grep",
    "glob",
    "wait",
    "clarify",
    "x_search",
    "mapa",
];

static ZDANIE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^.!?\n]+[.!?]*").expect("wzór zdania"));
/// „Zapisałem”, „I've saved”: agent o sobie.
static ZAPISALEM_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}\b",
        r"(?:zapisa|zapamięta|zapamieta|zanotowa|odnotowa|utrwali)(?:łem|łam|lem|lam)",
        r"i(?:['’]ve| have)?(?: also| just| now)* (?:saved|noted|recorded|remembered|stored|logged|made a note)",
    )
});
/// „Dodałem” znaczy zapis tylko przy pamięci, notatce, liście albo przypomnieniu.
static DODALEM_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}\b",
        r"(?:doda|dopisa)(?:łem|łam|lem|lam)\b.*\b(?:pamięci|pamieci|notat\w*|list[ęey]|skarb\w*|przypomnie\w*|kalendarz\w*)",
        r"i(?:['’]ve| have)?(?: also| just| now)* added\b.*\b(?:memory|notes?|list|reminders?|calendar)",
    )
});
/// „Zapisane.”, „Zapisane: odbiór w piątek” albo „Saved to memory.”
static KROTKO_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)^\W*{}(?:\s+[\w-]+){0,3}\W*$",
        r"(?:(?:zapisane|zapamiętane|zapamietane|zanotowane|odnotowane)(?:[:,].*)?|dopisane|dodane|zapisano|dodano)",
        r"(?:saved(?:[:,].*)?|recorded|added|stored|logged)",
    )
});
/// Mowa o wcześniejszym zapisie, o warunku albo o tym, że zapisu nie było.
const NIE_TERAZ: Slowa = Slowa::nowe(
    &[
        "już",
        "juz",
        "wcześniej",
        "wczesniej",
        "wczoraj",
        "poprzednio",
        "nie",
        "jeśli",
        "jesli",
        "gdy",
        "gdybym",
        "kiedy",
    ],
    &[
        "already",
        "earlier",
        "previously",
        "before",
        "yesterday",
        "not",
        "never",
        "if",
        "when",
        "once",
    ],
);

/// Zdanie, w którym agent twierdzi, że coś zapisał; `None`, gdy tura miała krok, który mógł to zrobić.
pub(super) fn bez_pokrycia(tekst: &str, kroki: &VecDeque<Map<String, Value>>, liczba_krokow: i64) -> Option<String> {
    let nieznane = usize::try_from(liczba_krokow).is_ok_and(|n| n > kroki.len());
    let zapisal = |k: &Map<String, Value>| {
        k.get("blad") != Some(&Value::Bool(true))
            && k.get("narzedzie")
                .and_then(Value::as_str)
                .is_some_and(|n| !n.is_empty() && !CZYTAJACE.contains(&n))
    };
    if nieznane || kroki.iter().any(zapisal) {
        return None;
    }
    let bez = tekst.replace('*', "");
    ZDANIE_RE
        .find_iter(&bez)
        .map(|z| z.as_str().trim())
        .find(|z| {
            !z.ends_with('?')
                && (ZAPISALEM_RE.is_match(z) || DODALEM_RE.is_match(z) || KROTKO_RE.is_match(z))
                && !z
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| NIE_TERAZ.contains(w))
        })
        .map(str::to_owned)
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;

    fn kroki(lista: &[(&str, bool)]) -> VecDeque<Map<String, Value>> {
        lista
            .iter()
            .map(|(n, blad)| json!({"narzedzie": n, "blad": blad}).as_object().unwrap().clone())
            .collect()
    }

    fn alarm(tekst: &str, lista: &[(&str, bool)]) -> bool {
        bez_pokrycia(tekst, &kroki(lista), lista.len() as i64).is_some()
    }

    #[test]
    fn twierdzenie_o_zapisie_bez_zapisu_w_obu_jezykach() {
        for t in [
            "Jasne. Pomysł zapisałem jako luźny, wrócimy do niego.",
            "**Zapisane.** Odbiór w piątek o 12.",
            "Zapisane: od stycznia mąka kosztuje 2,65 zł.",
            "Dodałam mleko do listy zakupów.",
            "Got it, I've saved the new address.",
            "Saved to memory.",
            "Saved, Tom.",
            "I have also added milk to your shopping list.",
        ] {
            assert!(alarm(t, &[]), "{t}");
            assert!(alarm(t, &[("wiedza_szukaj", false), ("write_file", true)]), "{t}");
            assert!(!alarm(t, &[("wiedza_szukaj", false), ("write_file", false)]), "{t}");
        }
    }

    #[test]
    fn mowa_o_czyms_innym_niz_zapis_w_tej_turze() {
        for t in [
            "Ten adres już wcześniej zapisałem.",
            "Nie zapisałem tego, bo nie podałeś daty.",
            "Zapisaliśmy to w zeszłym tygodniu.",
            "Dodałem dwa zdania o cenie w szkicu poniżej.",
            "Mam to zapisać?",
            "Zapisane w umowie 30 dni liczy się od dnia doręczenia faktury.",
            "I already saved that yesterday.",
            "I have not saved anything yet.",
            "Your saved cards are in the settings.",
            "If I noted it wrong, tell me.",
        ] {
            assert!(!alarm(t, &[]), "{t}");
        }
    }

    #[test]
    fn urwana_lista_krokow_nie_daje_alarmu() {
        assert!(bez_pokrycia("Zapisane.", &kroki(&[("read_file", false)]), 51).is_none());
    }
}
