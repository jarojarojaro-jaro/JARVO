//! Zegar i czas lokalny bez Pythona: `time.strftime`, `time.localtime`, `time.mktime` i `time.monotonic`.

use std::sync::LazyLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::parsuj;

/// Bieżący czas lokalny w formacie `strftime`; `ts = None` znaczy teraz (jak `time.strftime(format)`).
pub(crate) fn strftime(format: &str, ts: Option<f64>) -> Result<String, Blad> {
    strftime_system(format, ts)
}

/// Dzisiejsza data lokalna `RRRR-MM-DD` (albo dzień podanego znacznika).
pub(crate) fn dzis(teraz: Option<f64>) -> Result<String, Blad> {
    strftime("%Y-%m-%d", teraz)
}

/// `[początek, koniec)` dnia w strefie serwera, jak `time.mktime((r, m, d, 0, 0, 0, 0, 0, -1))`.
pub(crate) fn granice_dnia(dzien: &str) -> Result<(f64, f64), Blad> {
    let czesci: Vec<&str> = dzien.split('-').collect();
    if czesci.len() != 3 {
        return Err(blad_dnia());
    }
    let rok = parsuj::<i64>(czesci[0]).ok_or_else(blad_dnia)?;
    let miesiac = parsuj::<i64>(czesci[1]).ok_or_else(blad_dnia)?;
    let dzien = parsuj::<i64>(czesci[2]).ok_or_else(blad_dnia)?;
    Ok((
        lokalny_epoch(rok, miesiac, dzien)?,
        lokalny_epoch(rok, miesiac, dzien + 1)?,
    ))
}

/// `time.monotonic()`: ten sam początek dla wszystkich wywołań w procesie.
pub(crate) fn monotonic() -> f64 {
    static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
    POCZATEK.elapsed().as_secs_f64()
}

/// `time.time()`: sekundy od epoki jako liczba zmiennoprzecinkowa.
pub(crate) fn epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(roznica) => roznica.as_secs_f64(),
        Err(blad) => -blad.duration().as_secs_f64(),
    }
}

fn blad_dnia() -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, "zły dzień")
}

fn blad_czasu() -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, "timestamp out of range for platform time_t")
}

#[cfg(unix)]
fn strftime_system(format: &str, ts: Option<f64>) -> Result<String, Blad> {
    use std::ffi::CString;

    let format_c = CString::new(format).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null character"))?;
    let czas: libc::time_t = match ts {
        Some(t) => {
            if !t.is_finite() {
                return Err(blad_czasu());
            }
            let f = t.floor();
            if !((libc::time_t::MIN as f64)..=(libc::time_t::MAX as f64)).contains(&f) {
                return Err(blad_czasu());
            }
            f as libc::time_t
        }
        None => {
            // SAFETY: time(null) zwraca bieżący czas.
            unsafe { libc::time(std::ptr::null_mut()) }
        }
    };
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę tm dla wskaźnika na lokalny czas.
    if unsafe { libc::localtime_r(&czas, &mut tm) }.is_null() {
        return Err(Blad::komunikat(
            Rodzaj::System,
            "localtime_r nie zwróciło czasu lokalnego",
        ));
    }
    let mut bufor = [0u8; 256];
    // SAFETY: bufor i format są poprawne, strftime pisze do bufora.
    let n = unsafe {
        libc::strftime(
            bufor.as_mut_ptr().cast::<libc::c_char>(),
            bufor.len(),
            format_c.as_ptr(),
            &tm,
        )
    };
    if n == 0 && format.is_empty() {
        return Ok(String::new());
    }
    if n == 0 {
        let mut duzy = vec![0u8; 4096];
        // SAFETY: bufor i format są poprawne, strftime pisze do bufora.
        let n = unsafe {
            libc::strftime(
                duzy.as_mut_ptr().cast::<libc::c_char>(),
                duzy.len(),
                format_c.as_ptr(),
                &tm,
            )
        };
        if n == 0 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "strftime nie zmieścił wyniku"));
        }
        return Ok(String::from_utf8_lossy(&duzy[..n]).into_owned());
    }
    Ok(String::from_utf8_lossy(&bufor[..n]).into_owned())
}

#[cfg(not(unix))]
fn strftime_system(format: &str, ts: Option<f64>) -> Result<String, Blad> {
    use chrono::{Local, TimeZone};

    let czas = match ts {
        Some(t) => {
            if !t.is_finite() {
                return Err(blad_czasu());
            }
            let sekundy = t.floor();
            if !((i64::MIN as f64)..=(i64::MAX as f64)).contains(&sekundy) {
                return Err(blad_czasu());
            }
            Local.timestamp_opt(sekundy as i64, 0).single().ok_or_else(blad_czasu)?
        }
        None => Local::now(),
    };
    Ok(czas.format(format).to_string())
}

#[cfg(unix)]
fn lokalny_epoch(rok: i64, miesiac: i64, dzien: i64) -> Result<f64, Blad> {
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (rok - 1900) as libc::c_int;
    tm.tm_mon = (miesiac - 1) as libc::c_int;
    tm.tm_mday = dzien as libc::c_int;
    tm.tm_isdst = -1;
    // SAFETY: mktime przyjmuje wskaźnik na lokalną strukturę tm.
    let czas = unsafe { libc::mktime(&mut tm) };
    Ok(czas as f64)
}

#[cfg(not(unix))]
fn lokalny_epoch(rok: i64, miesiac: i64, dzien: i64) -> Result<f64, Blad> {
    use chrono::{Days, Local, NaiveDate, TimeZone};

    let rok_z = rok + (miesiac - 1).div_euclid(12);
    let miesiac_z = (miesiac - 1).rem_euclid(12) + 1;
    let rok_i = i32::try_from(rok_z).map_err(|_| blad_dnia())?;
    let miesiac_u = u32::try_from(miesiac_z).map_err(|_| blad_dnia())?;
    let baza = NaiveDate::from_ymd_opt(rok_i, miesiac_u, 1).ok_or_else(blad_dnia)?;
    let dni = dzien - 1;
    let data = if dni >= 0 {
        baza.checked_add_days(Days::new(u64::try_from(dni).map_err(|_| blad_dnia())?))
    } else {
        baza.checked_sub_days(Days::new(u64::try_from(-dni).map_err(|_| blad_dnia())?))
    };
    let data = data.ok_or_else(blad_dnia)?;
    let polnoc = data.and_hms_opt(0, 0, 0).ok_or_else(blad_dnia)?;
    let lokalny = Local.from_local_datetime(&polnoc).earliest().ok_or_else(blad_dnia)?;
    Ok(lokalny.timestamp() as f64)
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn granice_dnia_sa_ciagle() {
        let (od, do_) = granice_dnia("2026-11-28").unwrap();
        assert!(do_ > od);
        assert_eq!(dzis(Some(od)).unwrap(), "2026-11-28");
    }

    #[test]
    fn zly_dzien_to_value_error() {
        assert!(granice_dnia("28.11.2026").is_err());
        assert!(granice_dnia("2026-11").is_err());
    }
}
