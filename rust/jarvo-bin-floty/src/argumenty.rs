//! Opcje programów `jarvo-model` i `jarvo-ekran`: `--opcja wartość`, `--opcja=wartość`, `-o wartość` i pytanie.

use jarvo_fundament::blad::{Blad, Rodzaj};

pub(crate) struct Opis {
    /// (nazwy, czy bierze wartość)
    pub opcje: &'static [(&'static [&'static str], bool)],
    pub pomoc: &'static str,
}

#[derive(Default)]
pub(crate) struct Argumenty {
    opcje: Vec<(&'static str, String)>,
    pub pozycyjne: Vec<String>,
}

pub(crate) fn blad(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Programy, tekst)
}

impl Argumenty {
    /// `None`: proszono o pomoc.
    pub(crate) fn czytaj(opis: &Opis, argv: &[String]) -> Result<Option<Self>, Blad> {
        let mut wynik = Self::default();
        let mut reszta = argv.iter();
        while let Some(arg) = reszta.next() {
            if arg == "-h" || arg == "--help" {
                return Ok(None);
            }
            if arg == "--" {
                wynik.pozycyjne.extend(reszta.cloned());
                break;
            }
            if !arg.starts_with('-') || arg == "-" {
                wynik.pozycyjne.push(arg.clone());
                continue;
            }
            let (nazwa, dolaczona) = match arg.split_once('=') {
                Some((n, w)) if arg.starts_with("--") => (n, Some(w.to_owned())),
                _ => (arg.as_str(), None),
            };
            // `-d5`: krótka opcja z wartością bez odstępu
            let (nazwa, dolaczona) = match arg.char_indices().nth(2) {
                Some((i, _))
                    if !arg.starts_with("--") && opis.opcje.iter().any(|(n, w)| *w && n.contains(&&arg[..i])) =>
                {
                    (&arg[..i], Some(arg[i..].to_owned()))
                }
                _ => (nazwa, dolaczona),
            };
            let Some((nazwy, z_wartoscia)) = opis.opcje.iter().find(|(nazwy, _)| nazwy.contains(&nazwa)) else {
                // pytanie zaczęte od listy, nagłówka YAML albo liczby ujemnej
                if arg.contains(char::is_whitespace) || arg.parse::<f64>().is_ok() {
                    wynik.pozycyjne.push(arg.clone());
                    continue;
                }
                return Err(blad(format!("nieznana opcja {nazwa} (pomoc: --help)")));
            };
            let wartosc = match (z_wartoscia, dolaczona) {
                (true, Some(w)) => w,
                (true, None) => reszta
                    .next()
                    .cloned()
                    .ok_or_else(|| blad(format!("{nazwa} wymaga wartości")))?,
                (false, None) => String::new(),
                (false, Some(_)) => return Err(blad(format!("{nazwa} nie bierze wartości"))),
            };
            wynik.opcje.push((nazwy[0], wartosc));
        }
        Ok(Some(wynik))
    }

    pub(crate) fn wszystkie<'a>(&'a self, nazwa: &'a str) -> impl Iterator<Item = &'a str> {
        self.opcje
            .iter()
            .filter(move |(n, _)| *n == nazwa)
            .map(|(_, w)| w.as_str())
    }

    pub(crate) fn opcja(&self, nazwa: &str) -> Option<&str> {
        self.opcje
            .iter()
            .rev()
            .find(|(n, _)| *n == nazwa)
            .map(|(_, w)| w.as_str())
    }

    pub(crate) fn jest(&self, nazwa: &str) -> bool {
        self.opcja(nazwa).is_some()
    }

    pub(crate) fn liczba<T: std::str::FromStr>(&self, nazwa: &str, domyslna: T) -> Result<T, Blad> {
        match self.opcja(nazwa) {
            None => Ok(domyslna),
            Some(w) => w.parse().map_err(|_| blad(format!("{nazwa}: „{w}” to nie liczba"))),
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    const OPIS: Opis = Opis {
        opcje: &[(&["--model", "-m"], true), (&["--plik"], true), (&["--lista"], false)],
        pomoc: "",
    };

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn opcje_z_wartoscia_powtorzone_i_pytanie() {
        let a = Argumenty::czytaj(
            &OPIS,
            &argv(&["-m", "gpt", "--plik=a=b.md", "--plik", "c.md", "--", "-pytanie"]),
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.opcja("--model"), Some("gpt"));
        assert_eq!(a.wszystkie("--plik").collect::<Vec<_>>(), ["a=b.md", "c.md"]);
        assert_eq!(a.pozycyjne, ["-pytanie"]);
        assert!(!a.jest("--lista"));
        assert!(Argumenty::czytaj(&OPIS, &argv(&["--help"])).unwrap().is_none());
        for pytanie in ["- wymyśl 5 pomysłów", "---\ntytul: x\n---", "-5"] {
            let a = Argumenty::czytaj(&OPIS, &argv(&["-mgpt", pytanie])).unwrap().unwrap();
            assert_eq!(a.opcja("--model"), Some("gpt"));
            assert_eq!(a.pozycyjne, [pytanie]);
        }
        for zle in [&["--inna"][..], &["-m"], &["--lista=1"]] {
            assert!(Argumenty::czytaj(&OPIS, &argv(zle)).is_err());
        }
    }
}
