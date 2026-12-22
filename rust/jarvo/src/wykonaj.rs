//! Wykonanie poleceń `jarvo`: nazwa polecenia z parsera trafia do funkcji rdzenia `cli::polecenie_*`
//! albo do adaptera właściwego modułu. Tutaj są też natywne wykonania `ot::Moduly` i `jarvo_stan::Zrodla`.

use std::collections::HashMap;
use std::path::PathBuf;

use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::cli::{ArgumentyCli, OtoczenieCli, WynikFunkcji, WynikModulu};
use serde_json::Value;

/// Natywne adaptery dużych modułów poleceń dla `ot::Otoczenie`.
#[derive(Debug, Clone)]
pub struct ModulyNatywne {
    app: PathBuf,
}

impl ModulyNatywne {
    /// `app` to katalog kodu Jarva (jak `instalator.APP`).
    pub fn nowe(app: PathBuf) -> Self {
        Self { app }
    }
}

/// Środowisko procesu dla adapterów, które nie dostają `ot`: `cli::main` na prawdziwym biegu wpisuje
/// do procesu te same `JARVO_ROOT` i ustawienia instalacji, które trafiają do `ot`.
fn env_procesu() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// Surowy namespace argparse z `jarvo_argumenty::Argumenty`.
fn pola_argumentow(a: &dyn ArgumentyCli) -> Result<&Value, Blad> {
    a.jako_any()
        .downcast_ref::<jarvo_argumenty::Argumenty>()
        .map(|argumenty| &argumenty.pola)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano argumentów z jarvo_argumenty::Argumenty"))
}

/// Środowisko z `ot` jako mapa napisów, jaką przyjmują adaptery modułów.
fn env_z_otoczenia(ot: &dyn OtoczenieCli) -> Result<HashMap<String, String>, Blad> {
    let env = ot.env()?;
    let mapa = match &env {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("oczekiwano słownika środowiska, jest {}", typ_pythona(inne)),
            ));
        }
    };
    let mut wynik = HashMap::with_capacity(mapa.len());
    for (klucz, wartosc) in mapa {
        let tekst = if prawdziwa(wartosc) {
            tekst_pythona(wartosc)
        } else {
            String::new()
        };
        wynik.insert(klucz.clone(), tekst);
    }
    Ok(wynik)
}

/// Wyjątek polecenia w kształcie, jaki `cli::main` wypisuje jako `BŁĄD: <klasa>: <komunikat>`.
fn z_bledu(blad: Blad) -> WynikFunkcji {
    WynikFunkcji::Wyjatek {
        nazwa: jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(&blad),
        tekst: blad.to_string(),
    }
}

fn z_wyniku(wynik: Result<i32, Blad>) -> WynikFunkcji {
    match wynik {
        Ok(kod) => WynikFunkcji::Kod(kod),
        Err(blad) => z_bledu(blad),
    }
}

/// Wywołanie adaptera, który bierze `env` i surowy namespace argparse z `a`.
fn z_polami(
    a: &dyn ArgumentyCli,
    ot: &dyn OtoczenieCli,
    f: impl FnOnce(&HashMap<String, String>, &Value) -> Result<i32, Blad>,
) -> WynikFunkcji {
    let pola = match pola_argumentow(a) {
        Ok(pola) => pola,
        Err(blad) => return z_bledu(blad),
    };
    let env = match env_z_otoczenia(ot) {
        Ok(env) => env,
        Err(blad) => return z_bledu(blad),
    };
    z_wyniku(f(&env, pola))
}

/// Źródła dla `jarvo stan`: status serwisu z rdzenia, wiedza i telefon z ich adapterów.
struct ZrodlaAdapter<'a> {
    ot: &'a dyn OtoczenieCli,
    z: &'a crate::zaplecze::Zaplecze,
}

impl jarvo_stan::Zrodla for ZrodlaAdapter<'_> {
    fn serwis_status(&self, u: &Uklad) -> Result<String, Blad> {
        let raport = jarvo_logika_instalacji::cli::zbierz_status(u, self.ot, self.z)?;
        jarvo_logika_instalacji::cli::opis_statusu(&raport, self.z)
    }

    fn wiedza_status(&self, u: &Uklad) -> Result<(i64, String), Blad> {
        jarvo_wiedza_cli::status(u)
    }

    fn wiedza_progi(&self, u: &Uklad) -> Result<jarvo_logika_instalacji::stan::ProgiWiedzy, Blad> {
        jarvo_wiedza_cli::progi(u)
    }

    fn telefony_status(&self, u: &Uklad) -> Result<String, Blad> {
        jarvo_telefon::status(u)
    }
}

impl crate::ot::Moduly for ModulyNatywne {
    fn instaluj(
        &self,
        u: &Uklad,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Blad> {
        jarvo_instalacja::instaluj(u, &self.app, autostart, web_lokalnie, start, bez_path)
    }

    fn instaluj_domyslne(&self, u: &Uklad) -> Result<i32, Blad> {
        jarvo_instalacja::instaluj(u, &self.app, true, false, true, false)
    }

    fn nadzorca_main(&self, reszta: &[String]) -> Result<WynikModulu<i32>, Blad> {
        jarvo_nadzorca::polecenie(reszta).map(WynikModulu::Wynik)
    }

    fn aktualizacja_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
        let pola = pola_argumentow(a)?;
        let env = env_procesu();
        jarvo_aktualizacja::polecenie(u, &env, pola).map(WynikModulu::Wynik)
    }

    fn odinstalowanie_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
        let pola = pola_argumentow(a)?;
        let env = env_procesu();
        jarvo_odinstalowanie::polecenie(u, &env, pola).map(WynikModulu::Wynik)
    }

    fn komputer_main(&self, reszta: &[String], u: &Uklad) -> Result<WynikModulu<i32>, Blad> {
        jarvo_komputer_polecenie::polecenie(u, reszta).map(WynikModulu::Wynik)
    }

    fn wiedza_cli_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        jarvo_wiedza_cli::sprawdzenia(u)
    }

    fn android_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        jarvo_telefon::android_sprawdzenia(u)
    }

    fn telefon_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        jarvo_telefon::sprawdzenia(u)
    }
}

/// Wykonanie polecenia wybranego przez parser (`Zaplecze::uruchom_funkcje`).
pub fn wykonaj(
    z: &crate::zaplecze::Zaplecze,
    a: &dyn ArgumentyCli,
    u: &Uklad,
    reszta: &[String],
    ot: &dyn OtoczenieCli,
) -> Result<WynikFunkcji, Blad> {
    let Some(polecenie) = a.polecenie() else {
        return Ok(z_bledu(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "'Namespace' object has no attribute 'funkcja'",
        )));
    };
    let wynik = match polecenie.as_str() {
        "version" | "wersja" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_wersja(u, z)),
        "help" | "pomoc" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_help(a, z)),
        "instaluj" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_instaluj(u, a, ot)),
        "serwis" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_serwis(reszta, ot, z)),
        "up" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_up(u, ot, z)),
        "down" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_down(u, ot, z)),
        "status" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_status(u, a, ot, z)),
        "logs" if a.sledz() => {
            let _przechwycenie = crate::ot::przechwyc_ctrl_c()?;
            z_wyniku(jarvo_logika_instalacji::cli::polecenie_logs(u, a, ot, z))
        }
        "logs" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_logs(u, a, ot, z)),
        "autostart" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_autostart(u, a, ot, z)),
        "chat" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_chat(u, a, reszta, ot, z)),
        "doctor" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_doctor(u, a, ot, z)),
        "update" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_update(u, a, ot, z)),
        "uninstall" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_uninstall(u, a, ot, z)),
        "panel" => {
            let podpolecenie = pola_argumentow(a)
                .ok()
                .and_then(|pola| pola.get("panel_polecenie"))
                .and_then(Value::as_str)
                .is_some();
            if podpolecenie {
                z_polami(a, ot, |env, pola| jarvo_siec::polecenie(u, env, pola))
            } else {
                z_wyniku(jarvo_logika_instalacji::cli::polecenie_panel(u, a, ot, z))
            }
        }
        "komputer" => z_wyniku(jarvo_logika_instalacji::cli::polecenie_komputer(u, reszta, ot, z)),
        "stan" => {
            let zrodla = ZrodlaAdapter { ot, z };
            z_polami(a, ot, |env, pola| jarvo_stan::polecenie(u, env, pola, &zrodla))
        }
        "flota" => z_polami(a, ot, |env, pola| jarvo_os::polecenie(u, env, pola)),
        "wiedza" | "rutyny" => z_polami(a, ot, |env, pola| jarvo_wiedza_cli::polecenie(u, env, pola)),
        "android" | "telefon" => z_polami(a, ot, |env, pola| jarvo_telefon::polecenie(u, env, pola)),
        "local-ai" => z_polami(a, ot, |env, pola| jarvo_local_ai::polecenie(u, env, pola)),
        "oddaj" | "przed-restartem" | "sesja" => {
            z_polami(a, ot, |env, pola| jarvo_sesje::polecenie(u, env, pola, reszta))
        }
        "dodatki" => z_polami(a, ot, |env, pola| jarvo_dodatki::polecenie(u, env, pola)),
        "agent" => z_polami(a, ot, |env, pola| jarvo_agenci::polecenie(u, env, pola)),
        inne => z_bledu(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie: {inne}"),
        )),
    };
    Ok(wynik)
}
