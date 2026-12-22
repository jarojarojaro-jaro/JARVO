//! Silniki tury rozmowy panelu: omp (domyślny, `sesje_omp.Rpc`) i silniki jednej tury (grok, agy).
//! Etap 1 projektu zamiany silnika: obcy silnik udaje obiekt `Rpc` i nadaje zdarzenia we wspólnym słowniku omp.
//!
//! Rejestr silników jednej tury i wybór nazwy dla bieżącej rozmowy.

/// Domyślna nazwa silnika w klasie `Silnik`.
pub const NAZWA_DOMYSLNA: &str = "?";
/// Domyślna wartość `Silnik.dopiski` (steer w trakcie tury).
pub const DOPISKI_DOMYSLNE: bool = false;
/// Domyślna wartość `Silnik.straz_limitu` (`omp usage` ma sens tylko dla omp).
pub const STRAZ_LIMITU_DOMYSLNY: bool = false;
/// Domyślna wartość `Silnik.pid` (proces jeszcze nie wystartował).
pub const PID_DOMYSLNY: Option<i32> = None;
/// Domyślna wartość `Silnik.od` (czas startu procesu).
pub const OD_DOMYSLNE: f64 = 0.0;
/// Domyślny wynik `Silnik.bledy`.
pub const BLEDY_DOMYSLNE: &str = "";
/// Domyślny wynik `Silnik.linia_modelu`.
pub const LINIA_MODELU_DOMYSLNA: &str = "";
/// Domyślny wynik `Silnik.limit` (obce silniki w wersji 1 bez samoczynnej pauzy).
pub const LIMIT_DOMYSLNY: Option<f64> = None;

/// Wpis rejestru silników jednej tury: nazwa w `silnik.json`, funkcja w module i klasa procesu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wpis {
    pub nazwa: &'static str,
    pub funkcja: &'static str,
    pub modul: &'static str,
    pub klasa: &'static str,
}

/// Silnik Grok Build.
pub const GROK: Wpis = Wpis {
    nazwa: "grok",
    funkcja: "grok",
    modul: "grok",
    klasa: "Grok",
};

/// Silnik Antigravity.
pub const AGY: Wpis = Wpis {
    nazwa: "agy",
    funkcja: "agy",
    modul: "agy",
    klasa: "Agy",
};

/// Rejestr silników jednej tury w kolejności z `REJESTR` w Pythonie.
pub const REJESTR: [Wpis; 2] = [GROK, AGY];

/// Wpis rejestru dla nazwy z `silnik.json` z rozróżnianiem wielkości liter; `None` dla omp i nieznanej nazwy.
pub fn wpis(nazwa: &str) -> Option<Wpis> {
    REJESTR.into_iter().find(|w| w.nazwa == nazwa)
}

/// Nazwa silnika wybrana dla tury: podana, gdy niepusta, inaczej domyślna z `silnik.json` (`nazwa or ...`).
/// Domyślna wartość jest wyliczana tylko wtedy, gdy podanej nazwy nie ma albo jest pusta.
pub fn wybierz_nazwe<E>(nazwa: Option<&str>, domyslna: impl FnOnce() -> Result<String, E>) -> Result<String, E> {
    match nazwa {
        Some(n) if !n.is_empty() => Ok(n.to_owned()),
        _ => domyslna(),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn rejestr_ma_kolejnosc_i_wpisy_silnikow() {
        let nazwy: Vec<&str> = REJESTR.iter().map(|w| w.nazwa).collect();
        assert_eq!(nazwy, ["grok", "agy"]);
        assert_eq!(wpis("grok"), Some(GROK));
        assert_eq!(wpis("agy"), Some(AGY));
        assert_eq!(wpis("omp"), None);
        assert_eq!(wpis("GROK"), None);
        assert_eq!(wpis(" grok"), None);
        assert_eq!(wpis(""), None);
        assert_eq!(GROK.funkcja, "grok");
        assert_eq!(AGY.funkcja, "agy");
        assert_eq!(AGY.modul, "agy");
        assert_eq!(AGY.klasa, "Agy");
    }

    #[test]
    fn wybierz_nazwe_uzywa_podanej_albo_domyslnej() {
        let mut wolane = 0;
        let wynik = wybierz_nazwe(Some("grok"), || -> Result<String, ()> {
            wolane += 1;
            Ok("agy".to_owned())
        });
        assert_eq!(wynik, Ok("grok".to_owned()));
        assert_eq!(wolane, 0);

        let wynik = wybierz_nazwe(Some(""), || -> Result<String, ()> {
            wolane += 1;
            Ok("agy".to_owned())
        });
        assert_eq!(wynik, Ok("agy".to_owned()));
        assert_eq!(wolane, 1);

        let wynik = wybierz_nazwe(None, || -> Result<String, ()> {
            wolane += 1;
            Ok("omp".to_owned())
        });
        assert_eq!(wynik, Ok("omp".to_owned()));
        assert_eq!(wolane, 2);
    }

    #[test]
    fn wybierz_nazwe_oddaje_blad_domyslnej() {
        let wynik: Result<String, &str> = wybierz_nazwe(None, || Err("brak silnika"));
        assert_eq!(wynik, Err("brak silnika"));
    }
}
