//! Natywne wejście `jarvo skrypt pakiet`: pakiet do sklepów — metadane, grafiki i zrzuty
//! (`jarvo_narzedzia::profiles_pakiet`).
//!
//! Implementuje trait `profiles_pakiet::Zaleznosci` bez Pythona: `mobile_lib` z
//! `jarvo_narzedzia::profiles_mobile_lib`, paletę i serwer podglądu z `profiles_aplikacja`,
//! urządzenie testowe z `profiles_urzadzenie`, YAML scenariusza zrzutów z `jarvo_build::yaml`.
//! Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia jak oryginalny skrypt
//! (`prog` to `jarvo skrypt pakiet`).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_build::yaml;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::prawdziwa;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sygnaly;
use jarvo_narzedzia::profiles_aplikacja;
use jarvo_narzedzia::profiles_mobile_lib as ml;
use jarvo_narzedzia::profiles_pakiet as rdzen;
use jarvo_narzedzia::profiles_urzadzenie as urz;
use jarvo_narzedzia::profiles_urzadzenie::Urzadzenie as _;
use serde_json::Value;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn wypisz_blad_z(blad: &rdzen::BladZ<Blad>) {
    match blad {
        rdzen::BladZ::Pakiet(blad) | rdzen::BladZ::Inny(blad) => wypisz_blad(blad),
        rdzen::BladZ::Indeks(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  IndexError: {tekst}\n"
        )),
        rdzen::BladZ::LimitCzasu { argv, limit_s } => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  TimeoutExpired: Command '{:?}' timed out after {} seconds\n",
            argv, limit_s
        )),
    }
}

fn blad_aplikacji(blad: profiles_aplikacja::BladAplikacji) -> Blad {
    match blad {
        profiles_aplikacja::BladAplikacji::Rdzen(blad) => blad,
        profiles_aplikacja::BladAplikacji::Blad(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        profiles_aplikacja::BladAplikacji::Timeout { cmd, timeout } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{:?}' timed out after {timeout} seconds", cmd),
        ),
        profiles_aplikacja::BladAplikacji::IndexError(tekst) => Blad::komunikat(Rodzaj::Indeks, tekst),
    }
}

fn ma_skrypty(kat: &Path) -> bool {
    kat.join("kadry.cjs").is_file() && kat.join("zrzuty.cjs").is_file()
}

/// Katalog skryptów profilu `jarvo-mobile` (`profiles/jarvo-mobile/scripts`).
pub(crate) fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(repo).join("profiles").join("jarvo-mobile").join("scripts");
        if ma_skrypty(&kat) {
            return kat;
        }
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(home);
        for przodek in kat.ancestors() {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    if let Ok(kat) = std::env::current_dir() {
        for przodek in kat.ancestors() {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    PathBuf::from("profiles").join("jarvo-mobile").join("scripts")
}

struct SerwerNatywny {
    serwer: profiles_aplikacja::SerwerSpa,
}

impl rdzen::SerwerSpa<Blad> for SerwerNatywny {
    fn shutdown(&mut self) -> Result<(), Blad> {
        self.serwer.shutdown();
        Ok(())
    }
}

struct PakietUrzadzenie {
    adb: crate::urzadzenie::Adb,
    test: String,
    wpisy: Vec<Value>,
    /// Ctrl+C przy zrzutach z telefonu najpierw przywraca jego pasek stanu, potem kończy program.
    _handlery: sygnaly::Handlery,
}

impl PakietUrzadzenie {
    fn nowe() -> Self {
        Self {
            adb: crate::urzadzenie::Adb::nowy(),
            test: String::new(),
            wpisy: Vec::new(),
            _handlery: sygnaly::Handlery::zainstaluj(),
        }
    }
}

impl rdzen::Urzadzenie<Blad> for PakietUrzadzenie {
    fn nowy_adb(&mut self) -> Result<(), Blad> {
        self.adb = crate::urzadzenie::Adb::nowy();
        Ok(())
    }

    fn polacz(&mut self) -> Result<(), rdzen::BladPolaczenia<Blad>> {
        match self.adb.polacz() {
            Ok(()) => Ok(()),
            Err(urz::BladUrzadzenia::Brak(tekst)) => Err(rdzen::BladPolaczenia::BrakUrzadzenia(tekst)),
            Err(inny) => Err(rdzen::BladPolaczenia::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn sh(&mut self, polecenie: &str) -> Result<String, rdzen::BladAdb<Blad>> {
        match self.adb.sh(polecenie, 60) {
            Ok(tekst) => Ok(tekst),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn zmiany(&mut self, test: &str) -> Result<(), Blad> {
        self.test = test.to_owned();
        self.wpisy.clear();
        Ok(())
    }

    fn zmien(
        &mut self,
        ustawienie: &str,
        wartosc: &str,
        polecenia: &[String],
        sprawdz: bool,
    ) -> Result<(), rdzen::BladAdb<Blad>> {
        match urz::zmien_wpis(
            &mut self.adb,
            &mut self.wpisy,
            &self.test,
            ustawienie,
            wartosc,
            polecenia,
            sprawdz,
        ) {
            Ok(()) => Ok(()),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn przywroc(&mut self) -> Result<Vec<String>, Blad> {
        urz::zmiany_przywroc(&mut self.adb, &mut self.wpisy)
            .map_err(crate::urzadzenie::blad_urzadzenia)
    }

    fn urzadzenie_testowe(&mut self) -> Result<bool, rdzen::BladAdb<Blad>> {
        match urz::urzadzenie_testowe(&mut self.adb) {
            Ok(wartosc) => Ok(wartosc.get("jednorazowe").is_some_and(prawdziwa)),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn odczytaj(
        &mut self,
        ustawienie: &str,
        jednorazowe: bool,
    ) -> Result<(Option<String>, bool), rdzen::BladAdb<Blad>> {
        match urz::odczytaj(&mut self.adb, ustawienie, jednorazowe) {
            Ok(wartosc) => Ok(wartosc),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, rdzen::BladAdb<Blad>> {
        match urz::zrzut(&mut self.adb, plik) {
            Ok(sciezka) => Ok(sciezka),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn czekaj_s(&mut self) -> Result<f64, Blad> {
        urz::czekaj_s_z_otoczenia()
    }
}

/// Zależności `profiles_pakiet` z gotowych modułów rdzenia.
pub(crate) struct ZaleznosciNatywne;

impl rdzen::Zaleznosci<Blad> for ZaleznosciNatywne {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, Blad> {
        Ok(katalog_skryptow())
    }

    fn ml_rok(&mut self) -> Result<i64, Blad> {
        let data = ml::dzis()?;
        Ok(i64::from(data.rok))
    }

    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
        ml::zapisz(sciezka, tresc)
    }

    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), Blad> {
        let info = ml::obraz(sciezka)?;
        Ok((info.szer, info.wys))
    }

    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, Blad> {
        let paleta = profiles_aplikacja::paleta(kolor).map_err(blad_aplikacji)?;
        match paleta {
            Value::Object(mapa) => mapa
                .get("jasny")
                .cloned()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "jasny")),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona_proste(&inne)),
            )),
        }
    }

    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, Blad> {
        wczytaj_yaml(sciezka)
    }

    fn serwer_spa(
        &mut self,
        dist: &Path,
        prefiks: &str,
    ) -> Result<(Box<dyn rdzen::SerwerSpa<Blad>>, u16), Blad> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let serwer =
            profiles_aplikacja::SerwerSpa::nowy(dist, prefiks, &mut przerwanie).map_err(blad_aplikacji)?;
        let port = serwer.port();
        Ok((Box::new(SerwerNatywny { serwer }), port))
    }

    fn urzadzenie(&mut self) -> Result<Box<dyn rdzen::Urzadzenie<Blad>>, Blad> {
        Ok(Box::new(PakietUrzadzenie::nowe()))
    }

    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
        if blad {
            wypisz_stderr(tekst);
        } else {
            wypisz_stdout(tekst);
        }
        Ok(())
    }
}

fn typ_pythona_proste(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_f64() {
                "float"
            } else {
                "int"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

// ------------------------------------------------------------------ YAML (scenariusz zrzutów i profil zgodności)

/// `yaml.safe_load(Path(...).read_text(encoding="utf-8"))` dla plików scenariusza, profilu i nauki.
pub(crate) fn wczytaj_yaml(sciezka: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
    yaml::parsuj(&tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.komunikat))
}

/// Uruchamia `jarvo skrypt pakiet` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne;
    let mut przerwanie = || sygnaly::sprawdz().map_err(Blad::bez_sciezki);
    match rdzen::main::<Blad>(&mut zaleznosci, "jarvo skrypt pakiet", argv, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod(kod)) | Ok(rdzen::WynikMain::Wyjscie(kod)) => kod,
        Err(rdzen::BladZ::Inny(_)) if sygnaly::sprawdz().is_err() => {
            wypisz_stderr("\nPrzerwane.\n");
            130
        }
        Err(blad) => {
            wypisz_blad_z(&blad);
            1
        }
    }
}
