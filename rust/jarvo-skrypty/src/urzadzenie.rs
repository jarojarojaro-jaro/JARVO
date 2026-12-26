//! Natywne wejście `jarvo skrypt urzadzenie`: telefon testowy z Androidem przez adb
//! (`jarvo_narzedzia::profiles_urzadzenie`).
//!
//! Implementuje trait `profiles_urzadzenie::Urzadzenie` bez Pythona: warstwę nad `AdbDane`
//! i gotowymi funkcjami rdzenia (`run_adb`, `przygotuj_polaczenie`, `przywroc_zalegle`).
//! Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia jak oryginalny skrypt
//! (`prog` to `jarvo skrypt urzadzenie`).

use crate::sources::{wypisz_stderr, wypisz_stdout};
use crate::wydanie::{wypisz_blad};
use std::io::{self};
use std::path::PathBuf;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sygnaly;
use jarvo_narzedzia::profiles_urzadzenie as rdzen;

/// Błąd warstwy urządzenia przetłumaczony na wyjątek rdzenia (dla zależności, które go łapią).
pub(crate) fn blad_urzadzenia(blad: rdzen::BladUrzadzenia) -> Blad {
    match blad {
        rdzen::BladUrzadzenia::Brak(tekst) => Blad::komunikat(Rodzaj::Pakiet, tekst),
        rdzen::BladUrzadzenia::Zmieniony(tekst) => Blad::komunikat(Rodzaj::Pakiet, tekst),
        rdzen::BladUrzadzenia::Runtime(tekst) => Blad::komunikat(Rodzaj::Runtime, tekst),
        rdzen::BladUrzadzenia::ValueError(tekst) => Blad::komunikat(Rodzaj::ZlaWartosc, tekst),
        rdzen::BladUrzadzenia::BrakKlucza(tekst) => Blad::komunikat(Rodzaj::BrakKlucza, tekst),
        rdzen::BladUrzadzenia::Indeks(tekst) => Blad::komunikat(Rodzaj::Indeks, tekst),
        rdzen::BladUrzadzenia::System(blad) => blad,
        rdzen::BladUrzadzenia::Przerwanie(e) => Blad::bez_sciezki(e),
        rdzen::BladUrzadzenia::Python => Blad::komunikat(Rodzaj::Python, "błąd wywołania zwrotnego Pythona"),
    }
}

fn wypisz_blad_urzadzenia(blad: &rdzen::BladUrzadzenia) {
    match blad {
        rdzen::BladUrzadzenia::Brak(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  BrakUrzadzenia: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::Zmieniony(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  TelefonZmieniony: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::Runtime(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  RuntimeError: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::ValueError(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  ValueError: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::BrakKlucza(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  KeyError: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::Indeks(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  IndexError: {tekst}\n"
        )),
        rdzen::BladUrzadzenia::System(blad) => wypisz_blad(blad),
        rdzen::BladUrzadzenia::Przerwanie(_) => {
            wypisz_stderr("Traceback (most recent call last):\n  KeyboardInterrupt\n")
        }
        rdzen::BladUrzadzenia::Python => wypisz_stderr(
            "Traceback (most recent call last):\n  RuntimeError: błąd wywołania zwrotnego Pythona\n",
        ),
    }
}

/// Warstwa adb z gotowego rdzenia: wywołania `run_adb` i połączenie z urządzeniem.
pub(crate) struct Adb {
    pub(crate) dane: rdzen::AdbDane,
}

impl Adb {
    pub(crate) fn nowy() -> Self {
        Adb {
            dane: rdzen::AdbDane::nowy(None, None, None, None, rdzen::adb_natywny),
        }
    }
}

impl rdzen::Urzadzenie for Adb {
    fn sh(&mut self, polecenie: &str, timeout: i64) -> Result<String, rdzen::BladUrzadzenia> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let args = ["shell".to_owned(), polecenie.to_owned()];
        match rdzen::run_adb(&self.dane, &args, timeout, false, &mut przerwanie)? {
            rdzen::WynikAdb::Tekst(tekst) => Ok(tekst),
            rdzen::WynikAdb::Bajty(bajty) => Ok(String::from_utf8_lossy(&bajty).into_owned()),
        }
    }

    fn run(
        &mut self,
        args: &[String],
        timeout: i64,
        binarnie: bool,
    ) -> Result<rdzen::WynikAdb, rdzen::BladUrzadzenia> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        rdzen::run_adb(&self.dane, args, timeout, binarnie, &mut przerwanie)
    }

    fn polacz(&mut self) -> Result<(), rdzen::BladUrzadzenia> {
        if self.dane.polaczony {
            return Ok(());
        }
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        rdzen::przygotuj_polaczenie(&mut self.dane, &mut przerwanie)?;
        let (przywrocone, zalegle) = rdzen::przywroc_zalegle(self)?;
        self.dane.przywrocone_zalegle = przywrocone.clone();
        self.dane.zalegle = zalegle.clone();
        if !przywrocone.is_empty() {
            wypisz_stderr(&format!(
                "Przywróciłem ustawienia telefonu zostawione przez przerwany test: {}.\n",
                przywrocone.join(", ")
            ));
        }
        if !zalegle.is_empty() {
            wypisz_stderr(&format!(
                "UWAGA: na telefonie zostały ustawienia zmienione przez przerwany test, których nie umiem teraz przywrócić: {}. Spróbuję przy następnym poleceniu (jarvo skrypt urzadzenie przywroc).\n",
                zalegle.join(", ")
            ));
        }
        Ok(())
    }

    fn serial(&mut self) -> Result<Option<String>, rdzen::BladUrzadzenia> {
        Ok(self.dane.serial.clone())
    }

    fn korzen(&mut self) -> Result<Option<PathBuf>, rdzen::BladUrzadzenia> {
        Ok(self.dane.korzen.clone())
    }

    fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, rdzen::BladUrzadzenia> {
        Ok(self.dane.plik_przywrocen.clone())
    }

    fn zalegle(&mut self) -> Result<Vec<String>, rdzen::BladUrzadzenia> {
        Ok(self.dane.zalegle.clone())
    }

    fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, rdzen::BladUrzadzenia> {
        Ok(self.dane.przywrocone_zalegle.clone())
    }
}

/// Uruchamia `jarvo skrypt urzadzenie` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let czekaj = match rdzen::czekaj_s_z_otoczenia() {
        Ok(wartosc) => wartosc,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let polecenie = match rdzen::parsuj(argv, "jarvo skrypt urzadzenie") {
        rdzen::WynikParsowania::Polecenie(p) => p,
        rdzen::WynikParsowania::Pomoc(tekst) => {
            wypisz_stdout(&tekst);
            return 0;
        }
        rdzen::WynikParsowania::Blad(tekst) => {
            wypisz_stderr(&tekst);
            return 2;
        }
    };
    let mut adb = Adb::nowy();
    // Ctrl+C przerywa czekanie testu, a nie program: zmienione ustawienia telefonu wracają przed wyjściem
    let _handlery =
        matches!(polecenie, rdzen::Polecenie::Wrogie { .. }).then(sygnaly::Handlery::zainstaluj);
    match rdzen::main_z_adb(polecenie, &mut adb, czekaj, &mut sygnaly::sprawdz) {
        rdzen::WynikMain::Kod { kod, wyjscia } => {
            for wypis in wyjscia {
                let tekst = format!("{}\n", wypis.tekst);
                if wypis.blad {
                    wypisz_stderr(&tekst);
                } else {
                    wypisz_stdout(&tekst);
                }
            }
            kod
        }
        rdzen::WynikMain::Wyjscie { kod, tekst, blad } => {
            if blad {
                wypisz_stderr(&tekst);
            } else {
                wypisz_stdout(&tekst);
            }
            kod
        }
        rdzen::WynikMain::Blad { wyjscia, blad } => {
            for wypis in wyjscia {
                let tekst = format!("{}\n", wypis.tekst);
                if wypis.blad {
                    wypisz_stderr(&tekst);
                } else {
                    wypisz_stdout(&tekst);
                }
            }
            wypisz_blad_urzadzenia(&blad);
            1
        }
    }
}

#[cfg(all(test, unix))]
mod testy {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};
    use std::{env, fs, process, thread};

    use super::uruchom;

    const NAZWA: &str = "urzadzenie::testy::ctrl_c_w_czasie_testu_przywraca_ustawienie_telefonu";
    const ZMIENNA: &str = "JARVO_TEST_CTRL_C_TELEFON";

    /// Sygnał dostaje osobny proces: ten sam test ze zmienną, która każe mu być poleceniem `wrogie`.
    #[test]
    fn ctrl_c_w_czasie_testu_przywraca_ustawienie_telefonu() {
        if let Some(kat) = env::var_os(ZMIENNA) {
            // jak w terminalu: proces uruchomiony w tle dziedziczy ignorowanie SIGINT
            // SAFETY: domyślna obsługa sygnału we własnym procesie, zanim cokolwiek ją zmieni.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
            let out = Path::new(&kat).join("out").to_string_lossy().into_owned();
            let argv = ["wrogie", "pl.x", &out, "--tylko", "duza-czcionka"].map(str::to_owned);
            process::exit(uruchom(&argv));
        }
        let kat = tempfile::tempdir().unwrap();
        let adb = kat.path().join("adb");
        let skala = kat.path().join("skala");
        fs::write(&skala, "1.15\n").unwrap();
        // atrapa: `adb -s S1 shell <polecenie>` pamięta wielkość czcionki, na resztę odpowiada rozmiarem ekranu
        fs::write(
            &adb,
            format!(
                "#!/bin/sh\nshift 2\ncase \"$*\" in\n  get-state) echo device ;;\n  *'get system font_scale') cat '{0}' ;;\n  \
                 *'put system font_scale '*) echo \"${{2##* }}\" > '{0}' ;;\n  *) echo 1080x2340 ;;\nesac\n",
                skala.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&adb, fs::Permissions::from_mode(0o755)).unwrap();
        let mut program = Command::new(env::current_exe().unwrap())
            .args([NAZWA, "--exact", "--nocapture"])
            .env(ZMIENNA, kat.path())
            .env("JARVO_ADB", &adb)
            .env("JARVO_ANDROID_ADB", "S1")
            .env("JARVO_ANDROID_CZEKAJ", "60")
            .env_remove("JARVO_ROOT")
            .env_remove("JARVO_DATA_DIR")
            .spawn()
            .unwrap();
        let start = Instant::now();
        while fs::read_to_string(&skala).unwrap().trim() != "2.0" {
            assert!(start.elapsed() < Duration::from_secs(30), "test nie zmienił czcionki");
            thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: sygnał do własnego procesu potomnego, którego jeszcze nie odebraliśmy przez `wait`.
        unsafe { libc::kill(program.id() as i32, libc::SIGINT) };
        let status = program.wait().unwrap();
        assert_eq!(fs::read_to_string(&skala).unwrap().trim(), "1.15");
        assert_eq!(status.code(), Some(130));
        assert!(start.elapsed() < Duration::from_secs(40), "Ctrl+C nie przerwał czekania");
    }
}
