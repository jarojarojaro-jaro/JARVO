//! Styk C ABI wtyczek `jarvo-zgody`, `jarvo-wiedza`, `jarvo-sesje` i `jarvo-pulpit`: cienka warstwa nad skrzyniami, bez PyO3.
//! JSON UTF-8 zakończony NUL w obie strony dla `jarvo_hak`; pamięć wyniku zwalnia `jarvo_zwolnij`.
//! Dla gorącej ścieżki `jarvo-sesje` (delty strumienia i `ArgumentyNaZywo`) dodatkowo bezpośrednie funkcje C ABI
//! na surowych bajtach WTF-8 bez JSON i bez wywołań zwrotnych; pamięć wyniku zwalnia `jarvo_sesje_bajty_zwolnij`.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char};
use std::panic::{self, AssertUnwindSafe};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_sesje_wtyczka::KonfigStrumienia;
use serde_json::Value;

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

/// Wejście: JSON `[nazwa, lista_argumentów]`. Dla zgód wynik: goły JSON (alokowany przez Rust, zwolnić
/// `jarvo_zwolnij`) albo NULL przy błędzie, panice lub błędzie wywołania zwrotnego. Dla `wiedza.NAZWA`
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
        if let Some(operacja) = nazwa
            .strip_prefix("wiedza.")
            .or_else(|| nazwa.strip_prefix("sesje."))
            .or_else(|| nazwa.strip_prefix("pulpit."))
        {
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
            let wynik = if nazwa.starts_with("wiedza.") {
                jarvo_wiedza::dyspozytor(nazwa, &argumenty[0], &hermes)
            } else if nazwa.starts_with("sesje.") {
                jarvo_sesje_wtyczka::dyspozytor(nazwa, &argumenty[0], &hermes)
            } else {
                jarvo_pulpit::dyspozytor(nazwa, &argumenty[0])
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

fn oddaj_bajty(dane: Vec<u8>, out_len: *mut usize) -> *mut u8 {
    let len = dane.len();
    if !out_len.is_null() {
        // SAFETY: wywołujący przekazuje ważny wskaźnik out_len albo NULL.
        unsafe {
            *out_len = len;
        }
    }
    if len == 0 {
        return std::ptr::null_mut();
    }
    Box::into_raw(dane.into_boxed_slice()) as *mut u8
}

/// Zwalnia bufor bajtów zwrócony przez funkcje `jarvo_sesje_*`; NULL lub `len == 0` jest ignorowane.
///
/// # Safety
/// Para `(wskaznik, len)` musi pochodzić z funkcji `jarvo_sesje_*` i nie może być już zwolniona.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_bajty_zwolnij(wskaznik: *mut u8, len: usize) {
    if wskaznik.is_null() || len == 0 {
        return;
    }
    // SAFETY: wskaznik i len pochodzą z `Box::into_raw(dane.into_boxed_slice())` w `oddaj_bajty`.
    unsafe {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(wskaznik, len)));
    }
}

/// Tworzy instancję `ArgumentyNaZywo` po stronie Rusta i zwraca jej uchwyt (> 0).
#[unsafe(no_mangle)]
pub extern "C" fn jarvo_sesje_arg_utworz() -> u64 {
    panic::catch_unwind(jarvo_sesje_wtyczka::arg_utworz).unwrap_or(0)
}

/// Karmi `ArgumentyNaZywo` surowym fragmentem WTF-8. Zwraca bufor wyjściowy WTF-8 (NULL dla pustego wyniku).
/// Bit 0 w `out_flags` = 1, jeśli wynik zawiera samotny surogat; bit 1 = 1 przy błędzie uchwytu/panice.
///
/// # Safety
/// `ptr` musi wskazywać na `len` ważnych bajtów (lub NULL gdy `len == 0`). `out_len` i `out_flags` mogą być NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_arg_karm(
    uchwyt: u64,
    ptr: *const u8,
    len: usize,
    out_len: *mut usize,
    out_flags: *mut u8,
) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let slice = if ptr.is_null() || len == 0 {
            &[][..]
        } else {
            // SAFETY: wywołujący gwarantuje ważność bufora `len` bajtów na czas wywołania.
            unsafe { std::slice::from_raw_parts(ptr, len) }
        };
        let Some((out, ma_surogat)) = jarvo_sesje_wtyczka::arg_karm(uchwyt, slice) else {
            if !out_flags.is_null() {
                // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
                unsafe {
                    *out_flags = 2;
                }
            }
            return std::ptr::null_mut();
        };
        if !out_flags.is_null() {
            // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
            unsafe {
                *out_flags = u8::from(ma_surogat);
            }
        }
        oddaj_bajty(out, out_len)
    })) {
        Ok(p) => p,
        Err(_) => {
            if !out_flags.is_null() {
                // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
                unsafe {
                    *out_flags = 2;
                }
            }
            std::ptr::null_mut()
        }
    }
}

/// Karmi `ArgumentyNaZywo` z zapisem w buforze wywołującego (bez malloc/free na małych wynikach).
/// Gdy wynik mieści się w `out_cap`: zapisuje do `out_ptr`, ustawia `meta = [len, ma_surogat]`, zwraca NULL.
/// Gdy wynik przekracza `out_cap`: alokuje bufor, ustawia `meta = [len, 4 | ma_surogat]` i zwraca go
/// (wywołujący zwalnia przez `jarvo_sesje_bajty_zwolnij`). Błąd uchwytu/panika: `meta = [0, 2]`, NULL.
///
/// # Safety
/// `in_ptr` musi wskazywać na `in_len` bajtów (lub NULL gdy 0); `out_ptr` na `out_cap` bajtów;
/// `meta_ptr` na 2 elementy `usize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_arg_karm_do(
    uchwyt: u64,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    meta_ptr: *mut usize,
) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let slice = if in_ptr.is_null() || in_len == 0 {
            &[][..]
        } else {
            // SAFETY: wywołujący gwarantuje ważność bufora `in_len` bajtów.
            unsafe { std::slice::from_raw_parts(in_ptr, in_len) }
        };
        let Some((out, ma_surogat)) = jarvo_sesje_wtyczka::arg_karm(uchwyt, slice) else {
            if !meta_ptr.is_null() {
                // SAFETY: wywołujący gwarantuje 2 elementy `usize`.
                unsafe {
                    *meta_ptr = 0;
                    *meta_ptr.add(1) = 2;
                }
            }
            return std::ptr::null_mut();
        };
        let len = out.len();
        if len <= out_cap && !out_ptr.is_null() {
            if len > 0 {
                // SAFETY: wywołujący gwarantuje ważność `out_cap >= len` bajtów.
                unsafe {
                    std::ptr::copy_nonoverlapping(out.as_ptr(), out_ptr, len);
                }
            }
            if !meta_ptr.is_null() {
                // SAFETY: wywołujący gwarantuje 2 elementy `usize`.
                unsafe {
                    *meta_ptr = len;
                    *meta_ptr.add(1) = usize::from(ma_surogat);
                }
            }
            return std::ptr::null_mut();
        }
        if !meta_ptr.is_null() {
            // SAFETY: wywołujący gwarantuje 2 elementy `usize`.
            unsafe {
                *meta_ptr = len;
                *meta_ptr.add(1) = 4 | usize::from(ma_surogat);
            }
        }
        Box::into_raw(out.into_boxed_slice()) as *mut u8
    })) {
        Ok(p) => p,
        Err(_) => {
            if !meta_ptr.is_null() {
                // SAFETY: wywołujący gwarantuje 2 elementy `usize`.
                unsafe {
                    *meta_ptr = 0;
                    *meta_ptr.add(1) = 2;
                }
            }
            std::ptr::null_mut()
        }
    }
}

/// Odczytuje domkniętą ścieżkę z `ArgumentyNaZywo`.
/// `out_flags`: bit 0 = surogat, bit 1 = `Some` (czyli odróżnia `Some("")` od `None`).
///
/// # Safety
/// `out_len` i `out_flags` muszą być ważnymi wskaźnikami albo NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_arg_sciezka(uchwyt: u64, out_len: *mut usize, out_flags: *mut u8) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let Some((out, ma_surogat)) = jarvo_sesje_wtyczka::arg_sciezka(uchwyt) else {
            if !out_flags.is_null() {
                // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
                unsafe {
                    *out_flags = 0;
                }
            }
            if !out_len.is_null() {
                // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
                unsafe {
                    *out_len = 0;
                }
            }
            return std::ptr::null_mut();
        };
        if !out_flags.is_null() {
            // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
            unsafe {
                *out_flags = 2 | u8::from(ma_surogat);
            }
        }
        oddaj_bajty(out, out_len)
    })) {
        Ok(p) => p,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Zwalnia uchwyt `ArgumentyNaZywo` (idempotentne).
#[unsafe(no_mangle)]
pub extern "C" fn jarvo_sesje_arg_zwolnij(uchwyt: u64) {
    let _ = panic::catch_unwind(|| jarvo_sesje_wtyczka::arg_zwolnij(uchwyt));
}

/// Tworzy stan przebiegu strumienia i zwraca uchwyt (> 0).
/// `cfg_ptr`: opcjonalny wskaźnik na 9 liczb `f64`
/// (`mysl_koal`, `arg_koal`, `arg_min`, `tempo_odstep`, `tempo_okno`, `tempo_min`, `petla_okno`, `petla_co`, `petla_rozne_linie`).
///
/// # Safety
/// Jeśli `cfg_ptr` nie jest NULL, musi wskazywać na 9 ważnych liczb `f64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_utworz(baza_tokenow: i64, cfg_ptr: *const f64) -> u64 {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let cfg = if cfg_ptr.is_null() {
            KonfigStrumienia::default()
        } else {
            // SAFETY: wywołujący gwarantuje 9 ważnych wartości f64.
            let c = unsafe { std::slice::from_raw_parts(cfg_ptr, 9) };
            KonfigStrumienia {
                mysl_koalescencja_s: c[0],
                argumenty_koalescencja_s: c[1],
                argumenty_min_zwloka_s: c[2],
                tempo_odstep_s: c[3],
                tempo_okno_s: c[4],
                tempo_min_s: c[5],
                petla_okno: c[6].max(0.0) as usize,
                petla_co: c[7].max(0.0) as usize,
                petla_rozne_linie: c[8],
            }
        };
        jarvo_sesje_wtyczka::przebieg_utworz(baza_tokenow, cfg)
    }))
    .unwrap_or(0)
}

/// Karmi stan przebiegu binarną paczką zdarzeń; zwraca binarny wynik do natychmiastowego wysłania.
///
/// # Safety
/// `ptr` musi wskazywać na `len` ważnych bajtów (lub NULL gdy `len == 0`). `out_len` może być NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_karm(uchwyt: u64, ptr: *const u8, len: usize, out_len: *mut usize) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let slice = if ptr.is_null() || len == 0 {
            &[][..]
        } else {
            // SAFETY: wywołujący gwarantuje ważność bufora `len` bajtów.
            unsafe { std::slice::from_raw_parts(ptr, len) }
        };
        match jarvo_sesje_wtyczka::przebieg_karm(uchwyt, slice) {
            Some(out) => oddaj_bajty(out, out_len),
            None => std::ptr::null_mut(),
        }
    })) {
        Ok(p) => p,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Przekazuje wynik sprawdzenia pętli powtórzeń z Pythona (i ewentualnego `agent.interrupt()`).
///
/// # Safety
/// `ogon_ptr` musi wskazywać na `ogon_len` ważnych bajtów (lub NULL gdy `ogon_len == 0`). `out_len` może być NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_potwierdz_petle(
    uchwyt: u64,
    gdzie: u8,
    mono: f64,
    wall: f64,
    ogon_ptr: *const u8,
    ogon_len: usize,
    wykryto: u8,
    out_len: *mut usize,
) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let ogon = if ogon_ptr.is_null() || ogon_len == 0 {
            &[][..]
        } else {
            // SAFETY: wywołujący gwarantuje ważność bufora `ogon_len` bajtów.
            unsafe { std::slice::from_raw_parts(ogon_ptr, ogon_len) }
        };
        match jarvo_sesje_wtyczka::przebieg_potwierdz_petle(uchwyt, gdzie, mono, wall, ogon, wykryto != 0) {
            Some(out) => oddaj_bajty(out, out_len),
            None => std::ptr::null_mut(),
        }
    })) {
        Ok(p) => p,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Fluszuje wszystkie bufory przebiegu i usuwa uchwyt z tabeli (idempotentne zwolnienie).
///
/// # Safety
/// `out_len` musi być ważnym wskaźnikiem albo NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_zakoncz(uchwyt: u64, mono: f64, wall: f64, out_len: *mut usize) -> *mut u8 {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        match jarvo_sesje_wtyczka::przebieg_zakoncz(uchwyt, mono, wall) {
            Some(out) => oddaj_bajty(out, out_len),
            None => std::ptr::null_mut(),
        }
    })) {
        Ok(p) => p,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Zwalnia uchwyt przebiegu bez fluszowania (idempotentne).
#[unsafe(no_mangle)]
pub extern "C" fn jarvo_sesje_zwolnij(uchwyt: u64) {
    let _ = panic::catch_unwind(|| jarvo_sesje_wtyczka::przebieg_zwolnij(uchwyt));
}

/// Zwraca liczbę żywych uchwytów `(ArgumentyNaZywo, StanPrzebiegu)` do testów braku wycieków.
///
/// # Safety
/// `out_arg` i `out_przebiegi` muszą być ważnymi wskaźnikami albo NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvo_sesje_aktywne(out_arg: *mut usize, out_przebiegi: *mut usize) {
    let (a, p) = panic::catch_unwind(jarvo_sesje_wtyczka::aktywne_uchwyty).unwrap_or((0, 0));
    if !out_arg.is_null() {
        // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
        unsafe {
            *out_arg = a;
        }
    }
    if !out_przebiegi.is_null() {
        // SAFETY: wywołujący przekazuje ważny wskaźnik albo NULL.
        unsafe {
            *out_przebiegi = p;
        }
    }
}
