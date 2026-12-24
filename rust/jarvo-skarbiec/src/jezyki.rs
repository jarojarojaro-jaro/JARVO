//! Listy słów zależnych od języka. Właściciel pisze po polsku albo po angielsku, bywa że w jednej wiadomości, więc
//! każda lista ma obie części: bez jednej z nich się nie zbuduje, a szukanie słowa sprawdza obie naraz.

use regex::Regex;

/// Słowa małymi literami w obu językach.
#[derive(Debug, Clone, Copy)]
pub struct Slowa {
    pub pl: &'static [&'static str],
    pub en: &'static [&'static str],
}

impl Slowa {
    pub const fn nowe(pl: &'static [&'static str], en: &'static [&'static str]) -> Self {
        assert!(
            !pl.is_empty() && !en.is_empty(),
            "lista słów wymaga polskiego i angielskiego"
        );
        Self { pl, en }
    }

    pub fn contains(&self, slowo: &str) -> bool {
        self.iter().any(|w| w == slowo)
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static str> {
        self.pl.iter().chain(self.en).copied()
    }
}

/// Czy wiadomość jest po angielsku: więcej w niej słów, które znaczą coś tylko po angielsku. Rozstrzyga słowa wspólne
/// obu językom („to”, „on”, „ten”), które po polsku wskazują, a po angielsku nic nie mówią.
pub fn wiadomosc_po_angielsku(slowa: &[String]) -> bool {
    let ile = |ta: &[&str], druga: &[&str]| {
        slowa
            .iter()
            .filter(|w| ta.contains(&w.as_str()) && !druga.contains(&w.as_str()))
            .count()
    };
    ile(STOPSLOWA.en, STOPSLOWA.pl) > ile(STOPSLOWA.pl, STOPSLOWA.en)
}

/// Wzór z polskimi i angielskimi odmianami wstawionymi w `{}` ramki.
///
/// # Panics
/// Gdy brakuje którejś części albo wzór jest błędny; wzory są stałe, więc widać to w pierwszym teście.
pub fn wzor(ramka: &str, pl: &str, en: &str) -> Regex {
    assert!(!pl.is_empty() && !en.is_empty(), "wzór wymaga polskiego i angielskiego");
    Regex::new(&ramka.replace("{}", &format!("(?:{pl}|{en})"))).expect("wzór dwujęzyczny")
}

/// Słowa, które same nic nie mówią o treści: szukanie i porównywanie zdań je pomija.
pub const STOPSLOWA: Slowa = Slowa::nowe(
    &[
        "i", "a", "w", "z", "na", "do", "to", "że", "ze", "się", "sie", "nie", "jak", "co", "czy", "dla", "od", "po",
        "przez", "jest", "są", "sa", "mi", "mnie", "ten", "ta", "te", "ale", "oraz", "o", "kto", "we", "gdzie",
        "kiedy", "czym", "który", "która", "które", "ktory", "ktora", "ktore", "jaki", "jaka", "jakie", "ma", "mam",
        "masz", "być", "byc", "był", "była", "było", "będzie", "bedzie", "ich", "jego", "jej", "nam", "nas", "moja",
        "mój", "moje",
    ],
    &[
        "the", "and", "or", "of", "for", "an", "is", "are", "was", "were", "be", "been", "am", "it", "its", "this",
        "that", "these", "those", "there", "here", "what", "which", "who", "how", "why", "when", "where", "do", "does",
        "did", "don", "doesn", "didn", "isn", "can", "could", "would", "should", "will", "have", "has", "had", "my",
        "your", "our", "their", "his", "her", "me", "you", "us", "them", "they", "he", "she", "in", "on", "at", "to",
        "from", "with", "by", "as", "if", "so", "but", "not", "no", "about", "into", "just", "than", "then", "too",
        "any", "some", "please", "let", "ve", "re", "ll",
    ],
);

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn stopslowa_i_wzor_obejmuja_oba_jezyki() {
        assert!(STOPSLOWA.contains("gdzie") && STOPSLOWA.contains("where") && !STOPSLOWA.contains("faktura"));
        assert!(STOPSLOWA.iter().all(|w| w == w.to_lowercase()));
        let po = |t: &str| wiadomosc_po_angielsku(&t.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert!(po("send the invoice on friday") && !po("on ma to na jutro") && !po("sprawdz ten invoice"));
        let w = wzor(r"(?i)^{}\b", "zasada", "rule");
        assert!(w.is_match("Zasada: jasno") && w.is_match("rule of thumb") && !w.is_match("ruler"));
    }
}
