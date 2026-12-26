//! Pomoc i parsowanie delegowanych poleceń `serwis` i `komputer` bez Pythona.
//!
//! Opisy parserów argparse (Python 3.13) są w `delegowane.json` (dostarczany przy integracji):
//! obiekt `{serwis: parser, komputer: parser}` w tym samym schemacie co `parser.json`.
//! Rozpoznawanie opcji, pomoc i błędy robi `parsuj_parser` z `lib.rs`.

use std::sync::LazyLock;

use serde_json::Value;

use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::cli::WynikParsowania;

static PARSERY: LazyLock<Result<Value, String>> =
    LazyLock::new(|| serde_json::from_str::<Value>(include_str!("delegowane.json")).map_err(|e| e.to_string()));

fn schemat() -> Result<&'static Value, Blad> {
    match &*PARSERY {
        Ok(v) => Ok(v),
        Err(e) => Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("delegowane.json: {e}"))),
    }
}

fn parser_dla(polecenie: &str) -> Result<&'static Value, Blad> {
    let schemat = schemat()?;
    schemat
        .get(polecenie)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("delegowane.json: brak parsera {polecenie}")))
}

fn wypisz_blad(blad: &Blad) {
    crate::wypisz_blad_tekst(&format!("{blad}\n"));
}

/// Parsowanie argumentów delegowanego polecenia (`serwis` albo `komputer`) jak `parse_known_args`.
/// `argv` to argumenty po nazwie polecenia; pola są w `Argumenty::pola`.
pub(crate) fn parsuj(polecenie: &str, argv: &[String]) -> Result<WynikParsowania, Blad> {
    let parser = parser_dla(polecenie)?;
    match crate::parsuj_parser(parser, argv) {
        Ok((pola, reszta)) => Ok(WynikParsowania::Ok {
            argumenty: Box::new(crate::Argumenty {
                pola: Value::Object(pola),
            }),
            reszta,
        }),
        Err(crate::Przerwanie::Wyjscie(kod)) => Ok(WynikParsowania::SystemExit(Some(kod))),
        Err(crate::Przerwanie::Blad(blad)) => Err(blad),
    }
}

/// Parsowanie argumentów `jarvo serwis` (bez nazwy polecenia).
pub fn parsuj_serwis(argv: &[String]) -> Result<WynikParsowania, Blad> {
    parsuj("serwis", argv)
}

/// Parsowanie argumentów `jarvo komputer` (bez nazwy polecenia).
pub fn parsuj_komputer(argv: &[String]) -> Result<WynikParsowania, Blad> {
    parsuj("komputer", argv)
}

/// Pomoc i błędy `serwis`/`komputer` jak `parse_args` z argparse 3.13.
/// `argv` zawiera nazwę polecenia. `Some(kod)` to wypisana pomoc albo błąd,
/// `None` to poprawna komenda do dalszego wykonania.
pub fn pomoc(argv: &[String]) -> Option<i32> {
    let polecenie = argv.first()?.as_str();
    if !matches!(polecenie, "serwis" | "komputer") {
        return None;
    }
    let parser = match parser_dla(polecenie) {
        Ok(parser) => parser,
        Err(blad) => {
            wypisz_blad(&blad);
            return Some(2);
        }
    };
    let (pola, reszta) = match crate::parsuj_parser(parser, &argv[1..]) {
        Ok(wynik) => wynik,
        Err(crate::Przerwanie::Wyjscie(kod)) => return Some(kod),
        Err(crate::Przerwanie::Blad(blad)) => {
            wypisz_blad(&blad);
            return Some(2);
        }
    };
    if !reszta.is_empty() {
        let tekst = format!("nieznane argumenty: {}", reszta.join(" "));
        crate::wypisz_blad_tekst(&crate::pomoc::blad(parser, &tekst));
        return Some(2);
    }
    if polecenie == "komputer" && pola.get("akcja").and_then(Value::as_str).is_none() {
        crate::wypisz_tekst(&crate::pomoc::pomoc(parser));
        return Some(2);
    }
    None
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Kod, wyjście i błędy `parsuj_serwis` w osobnym procesie z terminalem o `kolumny` kolumnach.
    fn serwis(argument: &str, kolumny: &str) -> (Option<i32>, String, String) {
        let wynik = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "delegowane::testy::parsuj_serwis_jak_argparse",
                "--nocapture",
            ])
            .env("JARVO_PROBA_SERWISU", argument)
            .env("COLUMNS", kolumny)
            .output()
            .unwrap();
        let tekst = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (wynik.status.code(), tekst(wynik.stdout), tekst(wynik.stderr))
    }

    #[test]
    fn parsuj_serwis_jak_argparse() {
        if let Ok(argumenty) = std::env::var("JARVO_PROBA_SERWISU") {
            let argv: Vec<String> = argumenty.split(' ').map(str::to_owned).collect();
            match parsuj_serwis(&argv).unwrap() {
                WynikParsowania::SystemExit(kod) => std::process::exit(kod.unwrap()),
                WynikParsowania::Ok { argumenty, reszta } => {
                    assert!(reszta.is_empty());
                    let argumenty = argumenty.jako_any().downcast_ref::<crate::Argumenty>().unwrap();
                    println!("pola: {}", argumenty.pola);
                }
            }
            return;
        }
        for (argumenty, blad) in [
            ("-h=x", "-h/--help: ignored explicit argument 'x'"),
            ("--status --stop", "--stop: not allowed with argument --status"),
            ("--restart", "--restart: brakuje wartości"),
            ("--s", "niejednoznaczna opcja --s: pasuje do --status, --stop"),
        ] {
            let (kod, _, tekst) = serwis(argumenty, "80");
            assert_eq!(kod, Some(2), "{argumenty}");
            assert!(tekst.contains(blad), "{argumenty}: {tekst}");
        }
        let (kod, wyjscie, _) = serwis("--restart=-5", "80");
        assert_eq!(kod, Some(0));
        assert!(wyjscie.contains(r#""restart":"-5""#), "{wyjscie}");
        let szeroka = concat!(
            "użycie: jarvo serwis [-h] [--status | --restart USLUGA | --stop | --wznow]\n\n",
            "Nadzorca procesów Jarva: brama i panel Hermesa, włączony Komputer Jarva,\n",
            "restart po awarii, logi i stan dla `jarvo status`.\n\n",
            "opcje:\n",
            "  -h, --help        pokaż tę pomoc i zakończ\n",
            "  --status          stan działającego nadzorcy (JSON)\n",
            "  --restart USLUGA  uruchom usługę ponownie (brama, panel, komputer,\n",
            "                    aktualizacje, wektory)\n",
            "  --stop            zatrzymaj nadzorcę i usługi; autostart nie uruchomi ich,\n",
            "                    aż do `jarvo up`\n",
            "  --wznow           zdejmij znacznik zatrzymania (po `jarvo down`) i uruchom\n",
            "                    nadzorcę\n",
        );
        let waska = concat!(
            "użycie: jarvo serwis [-h] [--status |\n",
            "                     --restart USLUGA |\n",
            "                     --stop | --wznow]\n\n",
        );
        for argumenty in ["--help", "-hx"] {
            for (kolumny, pomoc) in [("80", szeroka), ("40", waska)] {
                let (kod, wyjscie, _) = serwis(argumenty, kolumny);
                assert_eq!(kod, Some(0), "{argumenty}");
                assert!(wyjscie.contains(pomoc), "{wyjscie}");
            }
        }
    }
}
