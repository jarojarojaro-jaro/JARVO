//! Otoczenie i zaplecze odinstalowania na systemie: zmienne procesu, procesy, pytania, polecenia, magazyn
//! klucza GitHuba i wpis w „Aplikacje”.

use std::any::Any;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;

use serde_json::{Map, Value};

use jarvo_logika_instalacji::odinstalowanie::{self as rdzen, BladOd, Proces, Zaplecze};
use jarvo_logika_instalacji::zmiany_hosta;

use crate::{env_map, sygnaly};

/// Otoczenie odinstalowania: migawka zmiennych procesu.
#[derive(Debug)]
pub(crate) struct OtoczenieNatywne {
    env: HashMap<String, String>,
}

impl OtoczenieNatywne {
    pub(crate) fn nowy(env: HashMap<String, String>) -> Self {
        OtoczenieNatywne { env }
    }
}

impl rdzen::Otoczenie for OtoczenieNatywne {
    fn env(&self) -> Result<Map<String, Value>, BladOd> {
        Ok(env_map(&self.env))
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

/// Zaplecze odinstalowania: procesy, pytania, polecenia, wpis w „Aplikacje” i klucz GitHuba.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ZapleczeNatywne;

impl Zaplecze for ZapleczeNatywne {
    fn procesy(&mut self) -> Result<Vec<Proces>, BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        rdzen::procesy_z(&mut przerwanie)
    }

    fn zakoncz(&mut self, lista: &[Proces]) -> Result<Vec<Proces>, BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        rdzen::zakoncz_z(lista, rdzen::CZAS_KONCA, &mut przerwanie)
    }

    fn odlacz(&mut self, argv: &[String], cwd: Option<&Path>) -> Result<i32, BladOd> {
        let argv_os: Vec<OsString> = argv.iter().map(|a| rdzen::os_z_tekstu(a)).collect();
        rdzen::uruchom_odlaczony_z(&argv_os, cwd)
    }

    fn pytaj(&mut self, tekst: &str) -> Result<String, BladOd> {
        {
            let mut blad = io::stderr();
            let _ = blad.write_all(tekst.as_bytes()).and_then(|()| blad.flush());
        }
        let mut linia = Vec::new();
        let stdin = io::stdin();
        let mut lock = stdin.lock();
        let _ = lock.read_until(b'\n', &mut linia);
        let tekst = String::from_utf8_lossy(&linia).into_owned();
        Ok(tekst.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn terminal(&mut self) -> Result<bool, BladOd> {
        Ok(io::stdin().is_terminal())
    }

    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie).map_err(BladOd::Blad)
    }

    fn aplikacje(&mut self, nazwa: &str) -> Result<Option<Map<String, Value>>, BladOd> {
        Ok(rdzen::wpis_aplikacji(nazwa))
    }

    fn usun_aplikacje(&mut self, nazwa: &str) -> Result<(), BladOd> {
        rdzen::usun_wpis_aplikacji(nazwa)
    }

    fn klucz_jest(&mut self) -> Result<bool, BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        rdzen::klucz_github_jest_z(&mut przerwanie)
    }

    fn usun_klucz(&mut self) -> Result<bool, BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        rdzen::usun_klucz_github_z(&mut przerwanie)
    }

    fn sesja(&mut self, pid: i32) -> Result<Option<i32>, BladOd> {
        Ok(rdzen::sesja_procesu(pid))
    }

    fn pid(&mut self) -> Result<i32, BladOd> {
        Ok(i32::try_from(std::process::id()).unwrap_or(i32::MAX))
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}
