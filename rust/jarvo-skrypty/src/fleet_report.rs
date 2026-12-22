//! Natywne wejście skryptów `fleet_report.py`, `brief_daily.py` i `review_weekly.py`.
//!
//! Logika raportu jest w `jarvo_narzedzia::profiles_fleet_report`; tutaj natywne implementacje traitów
//! `Sciezki` i `Zaleznosci` (lekcje z `profiles_lekcje`, poczekalnia skilli bez Pythona, strona tygodnia bez
//! `jarvo_link.py`) oraz wypisanie wyjścia i kodu jak w Pythonie.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_fleet_report as raport;
use jarvo_narzedzia::profiles_lekcje;
use jarvo_narzedzia::profiles_raport_strona::BladStrony;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn wypisz_blad_raportu(blad: &raport::BladRaportu) {
    match blad {
        raport::BladRaportu::Rdzen(blad) => wypisz_blad(blad),
        raport::BladRaportu::Runtime(tekst) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  RuntimeError: {tekst}\n"
            ));
        }
        raport::BladRaportu::PrzekroczonyCzas { .. } => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  TimeoutExpired: {blad}\n"
            ));
        }
        raport::BladRaportu::Zaleznosc(zaleznosc) => match zaleznosc {
            raport::BladZaleznosci::Rdzen { blad, .. } => wypisz_blad(blad),
            raport::BladZaleznosci::Python {
                kategoria,
                komunikat,
                ..
            } => {
                let nazwa = match *kategoria {
                    raport::KategoriaZaleznosci::OSError => "OSError",
                    raport::KategoriaZaleznosci::Sqlite => "OperationalError",
                    raport::KategoriaZaleznosci::Inne => "RuntimeError",
                    raport::KategoriaZaleznosci::Przerwanie => "KeyboardInterrupt",
                };
                wypisz_stderr(&format!(
                    "Traceback (most recent call last):\n  {nazwa}: {komunikat}\n"
                ));
            }
        },
    }
}

fn ma_korzen_profilu(korzen: &Path) -> bool {
    let profil = korzen.join("profiles").join("jarvo");
    profil
        .join("skills")
        .join("fleet")
        .join("prosty-polski")
        .join("references")
        .join("slownik.md")
        .is_file()
        || profil.join("scripts").join("fleet_report.py").is_file()
}

fn plik_skryptu_fleet_report() -> Option<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let korzen = PathBuf::from(repo);
        if ma_korzen_profilu(&korzen) {
            return Some(
                korzen
                    .join("profiles")
                    .join("jarvo")
                    .join("scripts")
                    .join("fleet_report.py"),
            );
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            if ma_korzen_profilu(korzen) {
                return Some(
                    korzen
                        .join("profiles")
                        .join("jarvo")
                        .join("scripts")
                        .join("fleet_report.py"),
                );
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            if ma_korzen_profilu(korzen) {
                return Some(
                    korzen
                        .join("profiles")
                        .join("jarvo")
                        .join("scripts")
                        .join("fleet_report.py"),
                );
            }
        }
    }
    None
}

struct Srodowisko;

impl raport::Sciezki for Srodowisko {
    fn plik_skryptu(&self) -> Option<PathBuf> {
        plik_skryptu_fleet_report()
    }
}

impl raport::Zaleznosci for Srodowisko {
    fn lekcje_domyslne(&self) -> Result<(PathBuf, PathBuf), raport::BladZaleznosci> {
        profiles_lekcje::domyslne(&Proces).map_err(raport::BladZaleznosci::from)
    }

    fn lekcje_podsumuj(&self, plik: &Path, evals: &Path) -> Result<Value, raport::BladZaleznosci> {
        profiles_lekcje::podsumuj(plik, evals, profiles_lekcje::dzisiaj()).map_err(raport::BladZaleznosci::from)
    }

    fn poczekalnia_podsumuj(&self, dane: &Path) -> Result<Value, raport::BladZaleznosci> {
        crate::poczekalnia::podsumuj(dane).map_err(raport::BladZaleznosci::from)
    }

    fn raport_strona_zapisz(
        &self,
        summary: &Value,
        teraz: f64,
        _plik_skryptu: &Path,
        _python: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, raport::BladZaleznosci> {
        przerwanie().map_err(|e| raport::BladZaleznosci::from(Blad::bez_sciezki(e)))?;
        crate::raport_strona::zapisz(summary, teraz).map_err(|blad| match blad {
            BladStrony::Rdzen(blad) => raport::BladZaleznosci::from(blad),
            BladStrony::Przerwanie(e) => raport::BladZaleznosci::Rdzen {
                kategoria: raport::KategoriaZaleznosci::Przerwanie,
                blad: Blad::bez_sciezki(e),
            },
        })
    }
}

/// Uruchamia `fleet_report.main` z nazwą programu `prog` (dla `fleet_report.py`, `brief_daily.py` i
/// `review_weekly.py`) oraz argumentami bez nazwy skryptu. Zwraca kod wyjścia.
pub fn z_programem(prog: &str, argv: &[String]) -> i32 {
    let misje = match raport::misje() {
        Ok(p) => p,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let srodowisko = Srodowisko;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match raport::main(argv, prog, &misje, &srodowisko, &mut przerwanie) {
        Ok(raport::WynikMain::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(raport::WynikMain::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(raport::WynikMain::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad_raportu(&blad);
            1
        }
    }
}

/// Uruchamia `fleet_report.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    z_programem("fleet_report.py", argv)
}
