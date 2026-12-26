//! Styk panelu z logiką edytora filmów `jarvo_wideo::edytor`: błędy na odpowiedzi HTTP i sprawdzenie projektu
//! z żądania.

use std::path::PathBuf;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::prawdziwa;
use jarvo_wideo::edytor::{self, Dane, dane_z_json};
use serde_json::Value;

#[derive(Debug, Clone)]
pub(crate) enum BladEdycji {
    Projekt(String),
    Wartosc(String),
    Wewnetrzny(String),
    Wyjscie(String),
}

impl BladEdycji {
    pub(crate) fn komunikat(&self) -> String {
        match self {
            Self::Projekt(s) | Self::Wartosc(s) | Self::Wewnetrzny(s) | Self::Wyjscie(s) => s.clone(),
        }
    }
}

impl From<Blad> for BladEdycji {
    fn from(e: Blad) -> Self {
        match e {
            Blad::Komunikat { rodzaj, tekst } => match rodzaj {
                Rodzaj::Projekt => Self::Projekt(tekst),
                Rodzaj::ZlaWartosc => Self::Wartosc(tekst),
                Rodzaj::Wyjscie => Self::Wyjscie(tekst),
                _ => Self::Wewnetrzny(tekst),
            },
            Blad::System { zrodlo, .. } => Self::Wewnetrzny(zrodlo.to_string()),
            inny => Self::Wewnetrzny(inny.to_string()),
        }
    }
}

/// Zły typ w projekcie z żądania to błąd serwera; `jarvo_wideo::edytor::normalize` czytałby go jak brak pola.
pub(crate) fn sprawdz_ksztalt(projekt: &Value) -> Result<(), BladEdycji> {
    let zle = |co: &str| BladEdycji::Wewnetrzny(co.to_owned());
    let pole = |k: &str| projekt.get(k).filter(|v| prawdziwa(v));
    if pole("canvas").is_some_and(|v| !v.is_object()) {
        return Err(zle("canvas"));
    }
    for (k, wpis) in [("clips", "klip"), ("texts", "tekst"), ("audio", "audio")] {
        let Some(lista) = pole(k) else { continue };
        let lista = lista.as_array().ok_or_else(|| zle(k))?;
        // pusty wpis zamiast klipu albo dźwięku to wpis bez pól, ale tekst musi być obiektem
        if lista.iter().any(|x| !x.is_object() && (k == "texts" || prawdziwa(x))) {
            return Err(zle(wpis));
        }
    }
    Ok(())
}

pub(crate) fn normalize(projekt: &Value, resolve: &mut dyn FnMut(&str) -> Option<PathBuf>) -> Result<Dane, BladEdycji> {
    sprawdz_ksztalt(projekt)?;
    Ok(edytor::normalize(&dane_z_json(projekt), resolve)?)
}
