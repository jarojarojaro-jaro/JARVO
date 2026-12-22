//! Parser opcji `jarvo skrypt install_fleet` (argparse) i otoczenie z podanych par zmiennych.

use std::ffi::OsString;
use std::path::Path;

use jarvo_fundament::json;
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::sciezki::{self, WINDOWS};
use jarvo_fundament::system;

use crate::flota::Opcje;

pub struct OtoczenieEnv<'a> {
    pub env: &'a [(String, String)],
}

impl Otoczenie for OtoczenieEnv<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.env.iter().find_map(|(k, v)| {
            let pasuje = if WINDOWS {
                k.eq_ignore_ascii_case(nazwa)
            } else {
                k == nazwa
            };
            pasuje.then(|| OsString::from(v))
        })
    }
}

pub enum Parsowanie {
    Opcje(Opcje),
    Pomoc(String),
    Blad(String),
}

const POMOC: &str = "\
usage: jarvo skrypt install_fleet [-h] [--dane DANE] [--build BUILD] [--repo REPO]
                        [--sekrety SEKRETY] [--bez-sekretow]
                        [--narzedzia NARZEDZIA]
                        [--hermes-python HERMES_PYTHON] [--first-run]
                        [--resume-cron] [--no-restart]
                        [--podsumowanie PODSUMOWANIE]
                        [--czekaj-na-skarbiec CZEKAJ_NA_SKARBIEC]
                        [--ustawienia-profili USTAWIENIA_PROFILI]

Instalacja albo aktualizacja floty Jarva z buildu (docs/NATYWNIE.md S07).

options:
  -h, --help            show this help message and exit
  --dane DANE           HERMES_HOME instalacji (domyślnie układ natywny)
  --build BUILD         wynik scripts/build.py (domyślnie układ natywny)
  --repo REPO           kod Jarva (domyślnie repo tego skryptu)
  --sekrety SEKRETY     opcjonalny katalog sekretów (host.env i <agent>.env)
  --bez-sekretow        bez katalogu sekretów (natywnie są w .env w <dane>)
  --narzedzia NARZEDZIA
                        narzędzia floty instalowane w locie (domyślnie
                        <program>/narzedzia-floty)
  --hermes-python HERMES_PYTHON
                        Python venvu Hermesa (domyślnie ten, który uruchamia
                        skrypt)
  --first-run           pierwsza instalacja: model floty w hoście, tablica
                        kanban
  --resume-cron         wznawia rutyny Jarva
  --no-restart          opcja zgodności: ten skrypt nigdy nie restartuje (mówi,
                        czy trzeba)
  --podsumowanie PODSUMOWANIE
                        plik JSON z wynikiem (agenci, wtyczki, czy restart)
  --czekaj-na-skarbiec CZEKAJ_NA_SKARBIEC
                        ile sekund czekać na koniec kompilacji skarbca przed
                        zasiewem
  --ustawienia-profili USTAWIENIA_PROFILI
                        JSON z kluczami configu profili zależnymi od instalacji
                        (natywnie: jarvo/flota.py)
";

fn blad_parsowania(tekst: impl Into<String>) -> Parsowanie {
    Parsowanie::Blad(format!(
        "usage: jarvo skrypt install_fleet [-h] [--dane DANE] [--build BUILD] [--repo REPO]\n                        [--sekrety SEKRETY] [--bez-sekretow]\n                        [--narzedzia NARZEDZIA]\n                        [--hermes-python HERMES_PYTHON] [--first-run]\n                        [--resume-cron] [--no-restart]\n                        [--podsumowanie PODSUMOWANIE]\n                        [--czekaj-na-skarbiec CZEKAJ_NA_SKARBIEC]\n                        [--ustawienia-profili USTAWIENIA_PROFILI]\ninstall_fleet.py: error: {}",
        tekst.into()
    ))
}

const OPCJE_Z_WARTOSCIA: [&str; 10] = [
    "--dane",
    "--build",
    "--repo",
    "--sekrety",
    "--narzedzia",
    "--hermes-python",
    "--podsumowanie",
    "--czekaj-na-skarbiec",
    "--ustawienia-profili",
    "--help",
];
const FLAGI: [&str; 4] = ["--bez-sekretow", "--first-run", "--resume-cron", "--no-restart"];

#[allow(clippy::result_large_err)] // błąd parsowania niesie pełne komunikaty argparse
fn znajdz_opcje(arg: &str) -> Result<Option<String>, Parsowanie> {
    let wszystkie: Vec<&str> = OPCJE_Z_WARTOSCIA
        .iter()
        .chain(FLAGI.iter())
        .copied()
        .chain(std::iter::once("-h"))
        .collect();
    if wszystkie.contains(&arg) {
        return Ok(Some(arg.to_owned()));
    }
    let dopasowane: Vec<&str> = wszystkie.iter().copied().filter(|o| o.starts_with(arg)).collect();
    if dopasowane.len() == 1 {
        Ok(Some(dopasowane[0].to_owned()))
    } else if dopasowane.len() > 1 {
        Err(blad_parsowania(format!(
            "ambiguous option: {arg} could match {}",
            dopasowane.join(", ")
        )))
    } else {
        Ok(None)
    }
}

pub fn parsuj(app: &Path, env: &[(String, String)], argv: &[String]) -> Parsowanie {
    let ot = OtoczenieEnv { env };
    let u = match sciezki::uklad(&ot) {
        Ok(u) => u,
        Err(e) => return blad_parsowania(format!("{e}")),
    };
    let app_abs = system::abspath(app.as_os_str())
        .unwrap_or_else(|_| app.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let mut opcje = Opcje {
        dane: u.dane.to_string_lossy().into_owned(),
        build: u.build.to_string_lossy().into_owned(),
        repo: app_abs,
        sekrety: None,
        bez_sekretow: false,
        narzedzia: u.program.join("narzedzia-floty").to_string_lossy().into_owned(),
        hermes_python: None,
        pierwsza: false,
        wznow_rutyny: false,
        no_restart: false,
        podsumowanie: None,
        czekaj_skarbiec: 300.0,
        ustawienia_profili: None,
    };
    let mut i = 0usize;
    let mut reszta: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" {
            return Parsowanie::Pomoc(POMOC.to_owned());
        }
        if !arg.starts_with("--") || arg == "--" {
            reszta.push(arg.clone());
            i += 1;
            continue;
        }
        let (nazwa_arg, wartosc_z_rowna) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_owned())),
            None => (arg.as_str(), None),
        };
        let nazwa = match znajdz_opcje(nazwa_arg) {
            Ok(Some(n)) => n,
            Ok(None) => {
                reszta.push(arg.clone());
                i += 1;
                continue;
            }
            Err(p) => return p,
        };
        if nazwa == "--help" {
            return Parsowanie::Pomoc(POMOC.to_owned());
        }
        if FLAGI.contains(&nazwa.as_str()) {
            if let Some(v) = wartosc_z_rowna {
                return blad_parsowania(format!("argument {nazwa}: ignored explicit argument '{v}'"));
            }
            match nazwa.as_str() {
                "--bez-sekretow" => opcje.bez_sekretow = true,
                "--first-run" => opcje.pierwsza = true,
                "--resume-cron" => opcje.wznow_rutyny = true,
                "--no-restart" => opcje.no_restart = true,
                _ => {}
            }
            i += 1;
            continue;
        }
        let wartosc = if let Some(v) = wartosc_z_rowna {
            v
        } else {
            if i + 1 >= argv.len() {
                return blad_parsowania(format!("argument {nazwa}: expected one argument"));
            }
            i += 1;
            argv[i].clone()
        };
        match nazwa.as_str() {
            "--dane" => opcje.dane = wartosc,
            "--build" => opcje.build = wartosc,
            "--repo" => opcje.repo = wartosc,
            "--sekrety" => opcje.sekrety = Some(wartosc),
            "--narzedzia" => opcje.narzedzia = wartosc,
            "--hermes-python" => opcje.hermes_python = Some(wartosc),
            "--podsumowanie" => opcje.podsumowanie = Some(wartosc),
            "--ustawienia-profili" => opcje.ustawienia_profili = Some(wartosc),
            "--czekaj-na-skarbiec" => match json::parsuj::<f64>(&wartosc) {
                Some(v) => opcje.czekaj_skarbiec = v,
                None => {
                    return blad_parsowania(format!(
                        "argument --czekaj-na-skarbiec: invalid float value: '{wartosc}'"
                    ));
                }
            },
            _ => {}
        }
        i += 1;
    }
    if !reszta.is_empty() {
        return blad_parsowania(format!("unrecognized arguments: {}", reszta.join(" ")));
    }
    Parsowanie::Opcje(opcje)
}
