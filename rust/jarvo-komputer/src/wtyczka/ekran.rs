//! Otoczenie procesu, klucz grupy ekranu i skrót rozmowy Hermesa.

use std::collections::HashMap;
use std::process::Command;
use std::sync::{LazyLock, Mutex};

use jarvo_fundament::skrot::sha256_hex;
use serde_json::{Map, Value};

use super::stale::*;

#[derive(Debug, Clone)]
pub(crate) struct Env {
    mapa: HashMap<String, String>,
}

impl Env {
    pub(crate) fn z_zadania(obj: Option<&Map<String, Value>>) -> Self {
        let mut mapa: HashMap<String, String> = std::env::vars().collect();
        if let Some(obj) = obj {
            for k in KLUCZE_ENV {
                mapa.remove(k);
            }
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    mapa.insert(k.clone(), s.to_owned());
                }
            }
        }
        Env { mapa }
    }

    pub(crate) fn get(&self, klucz: &str) -> Option<&str> {
        self.mapa.get(klucz).map(String::as_str)
    }

    pub(crate) fn set(&mut self, klucz: &str, wartosc: String) {
        self.mapa.insert(klucz.to_owned(), wartosc);
    }

    pub(crate) fn remove(&mut self, klucz: &str) {
        self.mapa.remove(klucz);
    }

    pub(crate) fn ustaw_dziecko(&self, cmd: &mut Command, rozmowa_klienta: Option<&str>) {
        for klucz in KLUCZE_ENV {
            match self.mapa.get(klucz) {
                Some(v) => {
                    cmd.env(klucz, v);
                }
                None => {
                    cmd.env_remove(klucz);
                }
            }
        }
        if let Some(rozmowa) = rozmowa_klienta {
            if rozmowa.is_empty() {
                cmd.env_remove(ROZMOWA_ENV);
            } else {
                cmd.env(ROZMOWA_ENV, rozmowa);
            }
        }
    }
}

impl jarvo_fundament::otoczenie::Otoczenie for Env {
    fn surowa(&self, nazwa: &str) -> Option<std::ffi::OsString> {
        self.get(nazwa).map(Into::into)
    }
}

static GRUPA_STAN: LazyLock<Mutex<Option<(u32, String)>>> = LazyLock::new(|| Mutex::new(None));

/// Klucz grupy ekranu procesu Hermesa: `p<pid>-<32 znaki hex>`, obok karta procesu z HERMES_KANBAN_TASK.
pub(crate) fn zapewnij_grupe(pid: u32, env: &mut Env) -> Result<EnvZmiany, BladW> {
    let przedrostek = format!("p{pid}-");
    let biezacy = env.get(GRUPA_ENV).unwrap_or("").to_owned();
    let mut zmiany = EnvZmiany::default();
    if biezacy.starts_with(&przedrostek) {
        let mut stan = GRUPA_STAN.lock().unwrap_or_else(|e| e.into_inner());
        *stan = Some((pid, biezacy));
        return Ok(zmiany);
    }
    let mut stan = GRUPA_STAN.lock().unwrap_or_else(|e| e.into_inner());
    let istniejacy = match stan.as_ref() {
        Some((z_pid, z_klucz)) if *z_pid == pid && z_klucz.starts_with(&przedrostek) => Some(z_klucz.clone()),
        _ => None,
    };
    let klucz = match istniejacy {
        Some(k) => k,
        None => {
            let los = losowy_hex(16)?;
            let nowy = format!("{przedrostek}{los}");
            *stan = Some((pid, nowy.clone()));
            nowy
        }
    };
    drop(stan);
    let karta = env
        .get("HERMES_KANBAN_TASK")
        .map(jarvo_fundament::system::py_strip)
        .unwrap_or("")
        .to_owned();
    env.set(GRUPA_ENV, klucz.clone());
    zmiany_ustaw(&mut zmiany, GRUPA_ENV, klucz);
    if !karta.is_empty() {
        env.set(KARTA_EKRANU_ENV, karta.clone());
        zmiany_ustaw(&mut zmiany, KARTA_EKRANU_ENV, karta);
    } else {
        env.remove(KARTA_EKRANU_ENV);
        zmiany.usun.push(Value::String(KARTA_EKRANU_ENV.to_owned()));
    }
    Ok(zmiany)
}

fn zmiany_ustaw(zmiany: &mut EnvZmiany, klucz: &str, wartosc: String) {
    zmiany.ustaw.insert(klucz.to_owned(), Value::String(wartosc));
}

pub(crate) fn rozmowa_sesji(session: Option<&Value>) -> String {
    let sid = tekst_or_pusty(session);
    if sid.is_empty() {
        return String::new();
    }
    let skrot = sha256_hex(sid.as_bytes());
    skrot[..16].to_owned()
}

pub(crate) fn klucz_kontekstu(kontekst: Option<&Value>) -> String {
    let mapa = kontekst.and_then(Value::as_object);
    let wybor = mapa
        .and_then(|m| m.get("session_id"))
        .filter(|v| prawda(v))
        .or_else(|| mapa.and_then(|m| m.get("task_id")).filter(|v| prawda(v)));
    match wybor {
        Some(v) => tekst_py(Some(v)),
        None => String::new(),
    }
}

pub(crate) fn wartosc_sesji(kontekst: Option<&Value>) -> Option<&Value> {
    kontekst.and_then(Value::as_object).and_then(|m| m.get("session_id"))
}
