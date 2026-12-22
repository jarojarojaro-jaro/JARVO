//! Telefon przez PHONEUSE (`jarvo telefon ...`) i telefon testowy Androida (`jarvo android ...`) natywnie.
//!
//! Logika obu poleceń jest w `jarvo_logika_instalacji::telefon` i `jarvo_logika_instalacji::android`; ta skrzynia wykonuje cechy
//! `telefon::Operacje` i `android::Sasiad` na systemie, plikach, procesach i kanale nadzorcy.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;

use serde_json::Value;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj, system};
use jarvo_logika_instalacji::android as rdzen_android;
use jarvo_logika_instalacji::telefon as rdzen_telefon;

mod cli;
mod urzadzenie;

use crate::cli::{Cli, WyjscieStan};

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn bool_pola(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

/// Wartość tekstowa z namespace argparse: `None` dla braku i `None` w JSON, ale zachowuje pusty napis.
fn tekst_opcjonalny(pola: &Value, klucz: &str) -> Option<String> {
    match pole(pola, klucz) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(tekst_pythona(&Value::Number(n.clone()))),
        Some(Value::Bool(false)) => None,
        Some(v) => Some(tekst_pythona(v)),
    }
}

fn sciezka_z_pola(pola: &Value, klucz: &str) -> PathBuf {
    match tekst_opcjonalny(pola, klucz) {
        Some(s) => system::pathlib(OsStr::new(&s)),
        None => PathBuf::new(),
    }
}

/// `--rozmiar` z argparse (`type=int`): zero i brak są fałszywe jak w `if a.rozmiar:`.
fn rozmiar_z_pola(pola: &Value) -> Option<String> {
    match pole(pola, "rozmiar") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(tekst_pythona(v)),
    }
}

fn env_procesu() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect()
}

fn polecenie_android(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let mut cli = Cli::nowy(u.clone(), env.clone(), WyjscieStan::normal());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    match tekst_opcjonalny(pola, "android_polecenie").as_deref() {
        None | Some("status") => {
            let a = rdzen_android::ArgStatus {
                json: bool_pola(pola, "json"),
            };
            rdzen_android::polecenie_status(&mut cli, u, &a, &mut przerwanie)
        }
        Some("on") => {
            let a = rdzen_android::ArgOn {
                akceptuje_licencje: bool_pola(pola, "akceptuje_licencje"),
                wifi: tekst_opcjonalny(pola, "wifi"),
                paruj: tekst_opcjonalny(pola, "paruj"),
                kod: tekst_opcjonalny(pola, "kod"),
                urzadzenie: tekst_opcjonalny(pola, "urzadzenie"),
                telefon_testowy: bool_pola(pola, "telefon_testowy"),
                telefon_prywatny: bool_pola(pola, "telefon_prywatny"),
            };
            rdzen_android::polecenie_on(&mut cli, u, &a, &mut przerwanie)
        }
        Some("off") => {
            let a = rdzen_android::ArgOff {
                zostaw_adb: bool_pola(pola, "zostaw_adb"),
            };
            rdzen_android::polecenie_off(&mut cli, u, &a, &mut przerwanie)
        }
        Some("ekran") => {
            let a = rdzen_android::ArgEkran {
                urzadzenie: tekst_opcjonalny(pola, "urzadzenie"),
                bez_dzwieku: bool_pola(pola, "bez_dzwieku"),
                rozmiar: rozmiar_z_pola(pola),
                akceptuje_licencje: bool_pola(pola, "akceptuje_licencje"),
            };
            rdzen_android::polecenie_ekran(&mut cli, u, &a, &mut przerwanie)
        }
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie android {inne:?}"),
        )),
    }
}

fn polecenie_telefon(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let mut cli = Cli::nowy(u.clone(), env.clone(), WyjscieStan::normal());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    match tekst_opcjonalny(pola, "telefon_polecenie").as_deref() {
        None | Some("status") => rdzen_telefon::polecenie_status(&mut cli, u, bool_pola(pola, "json"), &mut przerwanie),
        Some("on") => {
            let python = tekst_opcjonalny(pola, "python")
                .filter(|s| !s.is_empty())
                .map(|s| system::pathlib(OsStr::new(&s)));
            let a = rdzen_telefon::ArgumentyOn {
                telefon: tekst_opcjonalny(pola, "telefon"),
                phoneuse: sciezka_z_pola(pola, "phoneuse"),
                python,
            };
            rdzen_telefon::polecenie_on(&mut cli, u, &a, &mut przerwanie)
        }
        Some("off") => rdzen_telefon::polecenie_off(&mut cli, u, &mut przerwanie),
        Some("przydziel") => {
            let a = rdzen_telefon::ArgumentyPrzydziel {
                profil: tekst_opcjonalny(pola, "profil").unwrap_or_default(),
                telefon: tekst_opcjonalny(pola, "telefon").unwrap_or_default(),
            };
            rdzen_telefon::polecenie_przydziel(&mut cli, u, &a, &mut przerwanie)
        }
        Some("zabierz") => {
            let a = rdzen_telefon::ArgumentyZabierz {
                profil: tekst_opcjonalny(pola, "profil").unwrap_or_default(),
            };
            rdzen_telefon::polecenie_zabierz(&mut cli, u, &a, &mut przerwanie)
        }
        Some("spis") => {
            let a = rdzen_telefon::ArgumentySpis {
                json: bool_pola(pola, "json"),
                bez_zapisu: bool_pola(pola, "bez_zapisu"),
            };
            rdzen_telefon::polecenie_spis(&mut cli, u, a, &mut przerwanie)
        }
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie telefon {inne:?}"),
        )),
    }
}

/// Wykonuje polecenie `android` albo `telefon` z surowego namespace argparse (`pola["polecenie"]`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let nazwa = pole(pola, "polecenie").and_then(Value::as_str).unwrap_or("");
    match nazwa {
        "android" => polecenie_android(u, env, pola),
        "telefon" => polecenie_telefon(u, env, pola),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie {inne:?}"),
        )),
    }
}

/// Wyniki `jarvo doctor` dla telefonu przez PHONEUSE (niczego nie zapisuje).
pub fn sprawdzenia(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    rdzen_telefon::sprawdzenia(&mut cli, u, &mut przerwanie)
}

/// Wyniki `jarvo doctor` dla telefonu testowego Androida (niczego nie zapisuje i nie uruchamia serwera adb).
pub fn android_sprawdzenia(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    rdzen_android::sprawdzenia(&mut cli, u, &mut przerwanie)
}

/// `jarvo telefon status` z przechwyconym wyjściem (stdout i stderr, jak `jarvo stan telefony`).
pub fn status(u: &Uklad) -> Result<String, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::bufor());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    rdzen_telefon::polecenie_status(&mut cli, u, false, &mut przerwanie)?;
    Ok(cli.wyjscie_tekst())
}

/// Klucze profili z serwerem phone (`telefon::klucze_profili`) na prawdziwym adapterze CLI, dla instalacji floty.
pub fn klucze_profili(u: &Uklad, agenci: Option<&[String]>) -> Result<Value, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    rdzen_telefon::klucze_profili(&mut cli, u, agenci)
}

/// Zapis kluczy w profilach (`telefon::ustaw_w_profilach`) na prawdziwym adapterze CLI, dla `local-ai`.
pub fn ustaw_w_profilach(u: &Uklad, klucze: &Value) -> Result<Vec<String>, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    rdzen_telefon::ustaw_w_profilach(&mut cli, u, klucze, &mut przerwanie)
}

/// Restart bramy, gdy nic nie trwa (`telefon::restart_bramy_gdy_wolno`), z prawdziwym kanałem nadzorcy.
pub fn restart_bramy_gdy_wolno(u: &Uklad) -> Result<(String, String), Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    rdzen_telefon::restart_bramy_gdy_wolno(&mut cli, u)
}

/// Restart bramy z komunikatem (`telefon::restart_gdy_wolno`), z prawdziwym kanałem nadzorcy; kod 0/1.
pub fn restart_gdy_wolno(u: &Uklad, co: &str) -> Result<i32, Blad> {
    let mut cli = Cli::nowy(u.clone(), env_procesu(), WyjscieStan::normal());
    rdzen_telefon::restart_gdy_wolno(&mut cli, u, co)
}
