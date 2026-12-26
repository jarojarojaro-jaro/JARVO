//! Redakcja sekretów w krokach tury (`hq/plugin/ochrona.py`, `utajnij` i `utajnij_krok`).
//!
//! Wzorce sekretów i numerów kart są wspólne z `jarvo_logika_komputera::infra_zasady`; znacznik `[ukryte]` i dodatkowe wzorce
//! kroku (Bearer/Basic, przypisania sekretów, hasło w adresie) są jak w oryginale.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use jarvo_logika_komputera::infra_zasady::{WZORY_SEKRETOW, numery_kart};

const UKRYTE: &str = "[ukryte]";

static SEKRETY_RE: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = WZORY_SEKRETOW.join("|").replacen("|$)", r"|(?:\n?\z))", 1);
    Regex::new(&wzor).expect("wzorzec sekretów")
});

static BEARER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(bearer|basic)(\s+)[A-Za-z0-9._~+/-]{8,}=*").expect("wzorzec Bearer"));

static PRZYPISANIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(\b[A-Za-z0-9_.-]*(?:api[_-]?key|secret|token|passw(?:or)?d|pwd|credential|private[_-]?key|access[_-]?key)[A-Za-z0-9_.-]*["']?\s*[:=]\s*["']?)([^\s"',;}]{4,})"#,
    )
    .expect("wzorzec przypisania sekretu")
});

static HASLO_W_ADRESIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\b[a-z][a-z0-9+.-]*://[^:/\s@]+:)[^@/\s]+(@)").expect("wzorzec hasła w adresie")
});

fn przypisanie(caps: &Captures<'_>) -> String {
    let wartosc = caps.get(2).map_or("", |m| m.as_str());
    if wartosc.chars().any(|c| c.is_ascii_alphabetic()) {
        format!("{}{UKRYTE}", caps.get(1).map_or("", |m| m.as_str()))
    } else {
        caps.get(0).map_or(String::new(), |m| m.as_str().to_owned())
    }
}

/// `utajnij(tekst)`: klucze, tokeny, klucze prywatne i numery kart (Luhn) znacznikiem `[ukryte]`.
pub(crate) fn utajnij(tekst: &str) -> String {
    let mut wynik = SEKRETY_RE.replace_all(tekst, UKRYTE).into_owned();
    for numer in numery_kart(&wynik) {
        wynik = wynik.replace(&numer, UKRYTE);
    }
    wynik
}

/// `utajnij_krok(tekst)`: `utajnij` i wzorce kroku (Bearer/Basic, przypisania, hasło w adresie).
pub(crate) fn utajnij_krok(tekst: &str) -> String {
    let tekst = utajnij(tekst);
    let tekst = BEARER_RE
        .replace_all(&tekst, |caps: &Captures<'_>| {
            format!(
                "{}{}{UKRYTE}",
                caps.get(1).map_or("", |m| m.as_str()),
                caps.get(2).map_or("", |m| m.as_str())
            )
        })
        .into_owned();
    let tekst = PRZYPISANIE_RE.replace_all(&tekst, przypisanie).into_owned();
    HASLO_W_ADRESIE_RE
        .replace_all(&tekst, |caps: &Captures<'_>| {
            format!(
                "{}{UKRYTE}{}",
                caps.get(1).map_or("", |m| m.as_str()),
                caps.get(2).map_or("", |m| m.as_str())
            )
        })
        .into_owned()
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn utajnij_klucze_i_karty() {
        assert_eq!(utajnij("klucz sk-proj-abcdefghijklmnopqrstuvwxyz"), "klucz [ukryte]");
        assert_eq!(utajnij("karta 4111 1111 1111 1111 koniec"), "karta [ukryte] koniec");
        assert_eq!(utajnij("numer 1234 5678 9012 3456"), "numer 1234 5678 9012 3456");
    }

    #[test]
    fn utajnij_krok_dodatkowe_wzorce() {
        assert_eq!(
            utajnij_krok("Authorization: Bearer abcdefgh12345678"),
            "Authorization: Bearer [ukryte]"
        );
        assert_eq!(utajnij_krok("API_KEY=abcdef123456"), "API_KEY=[ukryte]");
        assert_eq!(utajnij_krok("max_tokens: 4096"), "max_tokens: 4096");
        assert_eq!(
            utajnij_krok("https://user:haslo@example.com/x"),
            "https://user:[ukryte]@example.com/x"
        );
    }
}
