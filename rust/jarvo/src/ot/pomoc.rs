//! Wspólne wykonanie natywne dla `OtoczenieCli`: środowisko, procesy, HTTP, porty, przeglądarka i czas.
//! Wszystko idzie przez skrzynie logiki i bibliotekę standardową.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::{Blad, Rodzaj, system};
use jarvo_logika_instalacji::cli::Przerwanie;
use jarvo_logika_instalacji::instalator::{self, BladI};
use serde_json::Value;

/// Błąd instalatora rdzenia jako błąd rdzenia dla metod `OtoczenieCli` zwracających `Blad`.
pub(super) fn z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(blad) => blad,
        BladI::Instalator(tekst) | BladI::BrakMiejsca(tekst) | BladI::DyskBezOchrony(tekst) => {
            Blad::komunikat(Rodzaj::Nadzorca, tekst)
        }
        BladI::Autostart(tekst) => Blad::komunikat(Rodzaj::Autostart, tekst),
        BladI::Wyjatek { typ, tekst, .. } => {
            Blad::komunikat(Rodzaj::System, if tekst.is_empty() { typ } else { tekst })
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

/// `str(e.strerror or e)` dla błędu systemowego rdzenia (komunikaty znacznika zatrzymania).
pub(super) fn oserror_strerror(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.raw_os_error() {
            Some(kod) => system::opis_bledu(kod),
            None => zrodlo.to_string(),
        },
        _ => blad.to_string(),
    }
}

/// Sygnał przerwania (POSIX `SIGINT` albo Windows `CTRL_C_EVENT`) ustawia flagę; `czekaj` zamienia ją na
/// `Przerwanie::Przerwane`, jak `KeyboardInterrupt` z `time.sleep`.
static PRZERWANO: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn przerwanie_sigint(_sygnal: libc::c_int) {
    PRZERWANO.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
unsafe extern "system" fn przerwanie_ctrl_c(typ: u32) -> windows_sys::core::BOOL {
    if typ == windows_sys::Win32::System::Console::CTRL_C_EVENT {
        PRZERWANO.store(true, Ordering::SeqCst);
        1
    } else {
        0
    }
}

/// Strażnik przechwycenia Ctrl+C: po `drop` wraca poprzedni handler.
struct PrzechwycenieCtrlC {
    #[cfg(unix)]
    poprzedni: libc::sigaction,
}

impl Drop for PrzechwycenieCtrlC {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            // SAFETY: przywracamy zapisaną akcję SIGINT; wskaźnik na `self.poprzedni` jest poprawny.
            unsafe {
                libc::sigaction(libc::SIGINT, &self.poprzedni, std::ptr::null_mut());
            }
        }
        #[cfg(windows)]
        {
            // SAFETY: usuwamy ten sam handler, który zarejestrowała `przechwyc_ctrl_c`.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(przerwanie_ctrl_c), 0);
            }
        }
        PRZERWANO.store(false, Ordering::SeqCst);
    }
}

/// Przechwytuje Ctrl+C na czas życia strażnika: `SIGINT` (POSIX) albo `CTRL_C_EVENT` (Windows) przerywa
/// `ot.czekaj` błędem `Przerwanie::Przerwane`; po `drop` wraca poprzedni handler.
pub fn przechwyc_ctrl_c() -> Result<impl Drop, Blad> {
    PRZERWANO.store(false, Ordering::SeqCst);
    #[cfg(unix)]
    {
        let mut akcja: libc::sigaction = unsafe {
            // SAFETY: `sigaction` z zerami to poprawna akcja (SIG_DFL, pusta maska, brak flag).
            std::mem::zeroed()
        };
        let wskaznik: extern "C" fn(libc::c_int) = przerwanie_sigint;
        akcja.sa_sigaction = wskaznik as usize;
        akcja.sa_flags = libc::SA_RESTART;
        let mut poprzedni: libc::sigaction = unsafe {
            // SAFETY: `sigaction` z zerami jest poprawną wartością, nadpisywaną przez `sigaction`.
            std::mem::zeroed()
        };
        // SAFETY: `akcja` i `poprzedni` to poprawne struktury `sigaction`; `SIGINT` to poprawny numer sygnału.
        let wynik = unsafe { libc::sigaction(libc::SIGINT, &akcja, &mut poprzedni) };
        if wynik != 0 {
            return Err(Blad::bez_sciezki(io::Error::last_os_error()));
        }
        Ok(PrzechwycenieCtrlC { poprzedni })
    }
    #[cfg(windows)]
    {
        // SAFETY: `przerwanie_ctrl_c` ma sygnaturę `PHANDLER_ROUTINE`; `1` dodaje handler do listy procesu.
        let ok = unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(przerwanie_ctrl_c), 1) };
        if ok == 0 {
            return Err(Blad::bez_sciezki(io::Error::last_os_error()));
        }
        Ok(PrzechwycenieCtrlC {})
    }
}

/// `time.sleep(sekundy)` z zachowaniem błędu ujemnego/niepoprawnego czasu jak w Pythonie; przechwycone Ctrl+C
/// wraca jako `Przerwanie::Przerwane` (jak `KeyboardInterrupt`).
pub(super) fn czekaj(sekundy: f64) -> Result<(), Przerwanie> {
    if sekundy.is_nan() || sekundy < 0.0 {
        return Err(Przerwanie::Blad(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "sleep length must be non-negative",
        )));
    }
    if !sekundy.is_finite() {
        return Err(Przerwanie::Blad(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "sleep length is too large",
        )));
    }
    let mut przerwane = false;
    let wynik = {
        let mut przerwanie = || {
            if PRZERWANO.swap(false, Ordering::SeqCst) {
                przerwane = true;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        jarvo_fundament::sen_z_przerwaniem(sekundy, &mut przerwanie)
    };
    match wynik {
        Ok(()) => Ok(()),
        Err(_) if przerwane => Err(Przerwanie::Przerwane),
        Err(blad) => Err(Przerwanie::Blad(blad)),
    }
}

/// `instalator.zapytaj_http(url, czas)` natywnie (bez proxy, z limitem i JSON-em).
pub(super) fn zapytaj_http(url: &str, czas: f64) -> Result<Option<(i64, Value)>, Blad> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    match instalator::zapytaj_http_core(url, czas, &mut przerwanie) {
        Ok(Some((kod, tresc))) => Ok(Some((kod, tresc.unwrap_or(Value::Null)))),
        Ok(None) => Ok(None),
        Err(e) => Err(z_blad_i(e)),
    }
}

/// `instalator.sluchacz(port)` natywnie: netstat/tasklist (Windows), lsof albo `/proc` (POSIX).
pub(super) fn sluchacz(port: i64, env: &HashMap<String, String>) -> Result<Option<(i64, String)>, Blad> {
    let mut systemowy =
        |nazwa: &str| -> Result<Option<String>, BladI> { Ok(instalator::systemowy_core(nazwa, WINDOWS, env)) };
    let mut przerwanie = || Ok::<(), io::Error>(());
    match instalator::sluchacz_core(port, WINDOWS, &mut systemowy, &mut przerwanie) {
        Ok(wynik) => Ok(wynik),
        Err(e) => Err(z_blad_i(e)),
    }
}

/// `instalator.program_bezwzgledny(ot, nazwa)`: program z PATH tylko z pełną ścieżką.
pub(super) fn program_bezwzgledny(nazwa: &str, env: &HashMap<String, String>) -> Result<Option<String>, Blad> {
    let path = env.get("PATH").map(|s| OsString::from(s.as_str()));
    let Some(p) = system::ktory(OsStr::new(nazwa), path.as_deref()) else {
        return Ok(None);
    };
    if !system::isabs(p.as_os_str()) {
        return Ok(None);
    }
    Ok(Some(p.to_string_lossy().into_owned()))
}

/// Otwarcie adresu w przeglądarce systemu (jak `webbrowser.open`, bez wywracania polecenia brakiem przeglądarki).
pub(super) fn otworz(adres: &str, env: &HashMap<String, String>) -> Result<(), Blad> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    if instalator::WINDOWS {
        let cmd = instalator::systemowy_core("cmd", true, env).unwrap_or_else(|| "cmd".to_owned());
        let argv = vec![
            cmd,
            "/C".to_owned(),
            "start".to_owned(),
            String::new(),
            adres.to_owned(),
        ];
        let _ = jarvo_logika_instalacji::zmiany_hosta::uruchom_domyslnie(&argv, 20.0, &mut przerwanie);
        return Ok(());
    }
    if instalator::MACOS {
        let argv = vec!["/usr/bin/open".to_owned(), adres.to_owned()];
        let _ = jarvo_logika_instalacji::zmiany_hosta::uruchom_domyslnie(&argv, 20.0, &mut przerwanie);
        return Ok(());
    }
    let path = env.get("PATH").map(|s| OsString::from(s.as_str()));
    let programy: [(&str, &[&str]); 4] = [
        ("xdg-open", &[] as &[&str]),
        ("gio", &["open"]),
        ("gvfs-open", &[] as &[&str]),
        ("kde-open", &[] as &[&str]),
    ];
    for (program, prefiks) in programy {
        let Some(p) = system::ktory(OsStr::new(program), path.as_deref()) else {
            continue;
        };
        let mut argv = vec![p.to_string_lossy().into_owned()];
        argv.extend(prefiks.iter().map(|s| (*s).to_owned()));
        argv.push(adres.to_owned());
        let _ = jarvo_logika_instalacji::zmiany_hosta::uruchom_domyslnie(&argv, 20.0, &mut przerwanie);
        break;
    }
    Ok(())
}

/// Odłączony proces w tle z wyjściem dopisywanym do `log`, w otoczeniu bez sekretów (jak `env_floty`).
pub(super) fn uruchom_w_tle(argv: &[String], env: &HashMap<String, String>, log: &Path) -> Result<i64, Blad> {
    let pary: Vec<(String, String)> = env
        .iter()
        .filter(|(klucz, _)| jarvo_logika_instalacji::srodowisko::przechodzi(klucz.as_str()))
        .map(|(klucz, wartosc)| (klucz.clone(), wartosc.clone()))
        .collect();
    match instalator::uruchom_w_tle_core(argv, &pary, log, WINDOWS) {
        Ok(pid) => Ok(pid),
        Err(e) => Err(z_blad_i(e)),
    }
}

/// Ścieżka jako tekst do argv i komunikatów.
pub(super) fn tekst(p: &Path) -> String {
    tekst_sciezki(p)
}

/// Zmienne środowiska procesu jako mapa `OsString` dla rdzenia autostartu.
pub(super) fn env_os(env: &HashMap<String, String>) -> HashMap<String, OsString> {
    env.iter()
        .map(|(klucz, wartosc)| (klucz.clone(), OsString::from(wartosc.as_str())))
        .collect()
}
