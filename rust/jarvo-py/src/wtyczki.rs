//! Styk C ABI wtyczki `jarvo-zgody`: cienka warstwa nad skrzynią `jarvo-zgody`, bez PyO3.
//! JSON UTF-8 zakończony NUL w obie strony; pamięć wyniku zwalnia `jarvo_zwolnij`.

use std::ffi::{CStr, CString, c_char};
use std::panic::{self, AssertUnwindSafe};

use serde_json::Value;

use jarvo_zgody::{hak_z_json, ustaw_zwrotny};

/// Wejście: JSON `[nazwa, lista_argumentów]`. Wynik: goły JSON (alokowany przez Rust, zwolnić
/// `jarvo_zwolnij`) albo NULL przy błędzie, panice lub błędzie wywołania zwrotnego.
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
            },
        ));
        match hak_z_json(wejscie) {
            Ok(wynik) => match CString::new(wynik) {
                Ok(wynik) => wynik.into_raw(),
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
