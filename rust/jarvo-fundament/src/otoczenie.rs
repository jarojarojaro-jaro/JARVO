//! Zmienne otoczenia, z których czytają funkcje rdzenia, jak `env.get(nazwa)` w Pythonie: otoczenie procesu albo
//! słownik podany przez wołającego (testy, `instalator.Otoczenie`). Wiązanie Pythona czyta ze słownika tylko nazwy
//! z list `ZMIENNE_*` modułów.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

/// Źródło zmiennych otoczenia.
pub trait Otoczenie {
    /// Wartość zmiennej, także pusta; `None`, gdy jej nie ma.
    fn surowa(&self, nazwa: &str) -> Option<OsString>;

    /// Wartość zmiennej albo `None`, gdy jej nie ma albo jest pusta (`env.get(nazwa) or …` w Pythonie).
    fn zmienna(&self, nazwa: &str) -> Option<OsString> {
        self.surowa(nazwa).filter(|w| !w.is_empty())
    }
}

/// Otoczenie bieżącego procesu (na Windows nazwy bez względu na wielkość liter, jak `os.environ`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Proces;

impl Otoczenie for Proces {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        std::env::var_os(nazwa)
    }
}

impl Otoczenie for HashMap<String, OsString> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.get(nazwa).cloned()
    }
}

/// Otoczenie bez jednej zmiennej (`{k: v for k, v in env.items() if k != nazwa}` w Pythonie).
#[derive(Debug)]
pub struct Bez<'a, O: ?Sized> {
    pub otoczenie: &'a O,
    pub nazwa: &'a str,
}

impl<O: Otoczenie + ?Sized> Otoczenie for Bez<'_, O> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        if nazwa == self.nazwa {
            None
        } else {
            self.otoczenie.surowa(nazwa)
        }
    }
}

/// Słownik zmiennych z par (testy, binarka).
pub fn slownik<'a>(pary: impl IntoIterator<Item = (&'a str, &'a OsStr)>) -> HashMap<String, OsString> {
    pary.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn pusta_wartosc_to_brak_zmiennej() {
        let env = slownik([("A", OsStr::new("")), ("B", OsStr::new("x"))]);
        assert_eq!(env.zmienna("A"), None);
        assert_eq!(env.surowa("A"), Some(OsString::new()));
        assert_eq!(env.zmienna("B"), Some(OsString::from("x")));
        assert_eq!(env.zmienna("C"), None);
        let bez = Bez {
            otoczenie: &env,
            nazwa: "B",
        };
        assert_eq!(bez.zmienna("B"), None);
        assert_eq!(bez.surowa("A"), Some(OsString::new()));
    }
}
