//! Styk C ABI wtyczek `jarvo-zgody`, `jarvo-wiedza`, `jarvo-pulpit` i `jarvo-sesje` oraz programów mowy (`mowa.*`).
//! JSON UTF-8 zakończony NUL w obie strony; pamięć wyniku zwalnia `jarvo_zwolnij`.

mod strumien;

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char};
use std::io::{self, IsTerminal, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::{instalator::nazwa_wyjatku_rdzenia, modele};
use jarvo_narzedzia_inne::infra_jarvo_tts_pl;
use serde_json::{Value, json};

use jarvo_zgody::{dyspozytor as dyspozytor_zgod, ustaw_zwrotny};

/// Wywołanie zwrotne do cienkiego styku Pythona: `[nazwa, lista_argumentów]` -> goły JSON.
fn wywolaj_zwrotnie(
    zwrotnie: extern "C" fn(*const c_char) -> *const c_char,
    nazwa: &str,
    argumenty: Value,
) -> Result<Value, String> {
    let zadanie = Value::Array(vec![Value::String(nazwa.to_owned()), argumenty]);
    let tekst = serde_json::to_string(&zadanie).map_err(|_| "błąd zapisu żądania".to_owned())?;
    let c = CString::new(tekst).map_err(|_| "NUL w żądaniu".to_owned())?;
    // SAFETY: wywołanie zwrotne dostaje napis zakończony NUL, ważny do końca tego wywołania.
    let odpowiedz = zwrotnie(c.as_ptr());
    if odpowiedz.is_null() {
        return Err("błąd wywołania zwrotnego".to_owned());
    }
    // SAFETY: odpowiedź Pythona to napis UTF-8 zakończony NUL, ważny do następnego wywołania;
    // czytamy go od razu i nie zwalniamy.
    let odpowiedz = unsafe { CStr::from_ptr(odpowiedz) };
    let odpowiedz = odpowiedz.to_str().map_err(|_| "zły UTF-8 odpowiedzi".to_owned())?;
    serde_json::from_str(odpowiedz).map_err(|_| "zły JSON odpowiedzi".to_owned())
}

fn pole<'a>(dane: &'a Value, nazwa: &str) -> Result<&'a str, Blad> {
    dane.get(nazwa)
        .and_then(Value::as_str)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa))
}

fn na_stderr(tekst: &str) -> Result<(), Blad> {
    let mut stderr = io::stderr().lock();
    stderr
        .write_all(tekst.as_bytes())
        .and_then(|()| stderr.flush())
        .map_err(Blad::bez_sciezki)
}

/// `mowa.normalizuj` {tekst}: polski tekst lektora słowami. `mowa.model` {model, modele}: katalog modelu z manifestu
/// i czy leży w całości. `mowa.pobierz` {nazwa, model, modele}: pobranie z sumą każdego pliku, pasek na stderr.
fn mowa(operacja: &str, dane: &Value) -> Result<Value, Blad> {
    let model = dane.get("model").unwrap_or(&Value::Null);
    match operacja {
        "normalizuj" => Ok(infra_jarvo_tts_pl::normalizuj(pole(dane, "tekst")?).into()),
        "model" => {
            let katalog = modele::katalog(Path::new(pole(dane, "modele")?), model)?;
            Ok(json!([katalog.to_string_lossy(), modele::gotowy(&katalog, model)?]))
        }
        "pobierz" => {
            modele::zainstaluj(
                pole(dane, "nazwa")?,
                model,
                Path::new(pole(dane, "modele")?),
                true,
                &mut |t| na_stderr(&format!("{t}\n")),
                &mut |_, _, _| Ok(()),
                &mut na_stderr,
                io::stderr().is_terminal(),
                &mut || Ok(()),
            )?;
            Ok(Value::Null)
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja mowy: {operacja}"),
        )),
    }
}

/// Wejście: JSON `[nazwa, lista_argumentów]`. Dla zgód wynik: goły JSON (alokowany przez Rust, zwolnić
/// `jarvo_zwolnij`) albo NULL przy błędzie, panice lub błędzie wywołania zwrotnego. Dla `wiedza.NAZWA`,
/// `pulpit.NAZWA`, `mowa.NAZWA` i `strumien.NAZWA`
/// (dokładnie jeden argument: obiekt nazwanych parametrów): `[true, wynik]` albo
/// `[false, [nazwa_wyjątku_Pythona, treść]]`, a NULL przy błędzie ABI.
///
/// # Safety
/// `wejscie` musi być napisem C ważnym podczas wywołania, a odpowiedź funkcji
/// zwrotnej napisem C ważnym do jej następnego wywołania albo NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_hak(
    wejscie: *const c_char,
    zwrotnie: extern "C" fn(*const c_char) -> *const c_char,
) -> *mut c_char {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        if wejscie.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: wejście to napis UTF-8 zakończony NUL, ważny na czas tego wywołania.
        let wejscie = unsafe { CStr::from_ptr(wejscie) };
        let Ok(wejscie) = wejscie.to_str() else {
            return std::ptr::null_mut();
        };
        let _kontekst = ustaw_zwrotny(Box::new(
            move |nazwa: &str, argumenty: Value| -> Result<Value, String> {
                wywolaj_zwrotnie(zwrotnie, nazwa, argumenty)
            },
        ));
        let zadanie: Value = match serde_json::from_str(wejscie) {
            Ok(zadanie) => zadanie,
            Err(_) => return std::ptr::null_mut(),
        };
        let Some(tablica) = zadanie.as_array() else {
            return std::ptr::null_mut();
        };
        if tablica.len() != 2 {
            return std::ptr::null_mut();
        }
        let Some(nazwa) = tablica[0].as_str() else {
            return std::ptr::null_mut();
        };
        let Some(argumenty) = tablica[1].as_array() else {
            return std::ptr::null_mut();
        };
        if let Some((dzial @ ("wiedza" | "pulpit" | "mowa" | "strumien"), operacja)) = nazwa.split_once('.') {
            if operacja.is_empty() || argumenty.len() != 1 || !argumenty[0].is_object() {
                return std::ptr::null_mut();
            }
            let blad_abi = Cell::new(false);
            let hermes = |nazwa_py: &str, argumenty_py: Value| -> Result<Value, Blad> {
                match wywolaj_zwrotnie(zwrotnie, nazwa_py, argumenty_py) {
                    Ok(wynik) => Ok(wynik),
                    Err(tekst) => {
                        blad_abi.set(true);
                        Err(Blad::komunikat(Rodzaj::Runtime, tekst))
                    }
                }
            };
            let wynik = match dzial {
                "wiedza" => jarvo_wiedza::dyspozytor(nazwa, &argumenty[0], &hermes),
                "pulpit" => jarvo_pulpit::dyspozytor(nazwa, &argumenty[0]),
                "strumien" => strumien::wywolaj(operacja, &argumenty[0]),
                _ => mowa(operacja, &argumenty[0]),
            };
            if wynik.is_err() && blad_abi.get() {
                return std::ptr::null_mut();
            }
            let odpowiedz = match wynik {
                Ok(wynik) => Value::Array(vec![Value::Bool(true), wynik]),
                Err(blad) => {
                    let nazwa_wyjatku = nazwa_wyjatku_rdzenia(&blad);
                    let tekst = blad.to_string();
                    Value::Array(vec![
                        Value::Bool(false),
                        Value::Array(vec![Value::String(nazwa_wyjatku), Value::String(tekst)]),
                    ])
                }
            };
            let tekst = match serde_json::to_string(&odpowiedz) {
                Ok(tekst) => tekst,
                Err(_) => return std::ptr::null_mut(),
            };
            return match CString::new(tekst) {
                Ok(tekst) => tekst.into_raw(),
                Err(_) => std::ptr::null_mut(),
            };
        }
        match dyspozytor_zgod(nazwa, argumenty) {
            Ok(wynik) => match serde_json::to_string(&wynik) {
                Ok(tekst) => match CString::new(tekst) {
                    Ok(tekst) => tekst.into_raw(),
                    Err(_) => std::ptr::null_mut(),
                },
                Err(_) => std::ptr::null_mut(),
            },
            Err(_) => std::ptr::null_mut(),
        }
    })) {
        Ok(wynik) => wynik,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Zwalnia bufor wyniku `jarvo_hak`; NULL jest ignorowany.
///
/// # Safety
/// Wskaźnik inny niż NULL musi pochodzić z `jarvo_hak` i nie może być już zwolniony.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_zwolnij(wskaznik: *mut c_char) {
    if wskaznik.is_null() {
        return;
    }
    // SAFETY: wskaźnik pochodzi z CString::into_raw w jarvo_hak i nie był jeszcze zwolniony.
    unsafe {
        drop(CString::from_raw(wskaznik));
    }
}
