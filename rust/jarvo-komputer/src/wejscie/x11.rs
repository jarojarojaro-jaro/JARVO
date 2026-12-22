//! Logika pulpitu X11 używana tylko w trybie kontenerowym (stare wejście): xprop, pid/tytuł/aktywne okno
//! i program procesu. Natywnie te dane daje sterownik CDP; tu zostają te same zapytania co w
//! `infra/komputer/wejscie.py` (`KontekstSesji._xprop`, `_tytul`, `aktywne_okno`, `pid_okna`, `program`).

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Wynik `xprop` (stdout jako UTF-8, maks. 2 s); brak programu, błąd albo timeout: pusty napis.
pub(crate) fn xprop(args: &[&str]) -> String {
    let mut child = match Command::new("xprop")
        .args(args.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return String::new(),
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > Duration::from_secs(2) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return String::new();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return String::new(),
        }
    }
    match child.wait_with_output() {
        Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

/// `KontekstSesji._tytul`: `_NET_WM_NAME` okna bez cudzysłowów.
pub(crate) fn tytul(okno: i64) -> String {
    let tekst = okno.to_string();
    let wynik = xprop(&["-id", tekst.as_str(), "_NET_WM_NAME"]);
    let reszta = wynik.split_once(" = ").map(|(_, r)| r).unwrap_or("");
    let oczyszczony = reszta.trim();
    let bez_lewego = oczyszczony.strip_prefix('"').unwrap_or(oczyszczony);
    bez_lewego.strip_suffix('"').unwrap_or(bez_lewego).to_owned()
}

/// `KontekstSesji.aktywne_okno`: `_NET_ACTIVE_WINDOW` jako liczba szesnastkowa; 0 i błąd: None.
pub(crate) fn aktywne_okno() -> Option<i64> {
    let wynik = xprop(&["-root", "_NET_ACTIVE_WINDOW"]);
    let ogon = match wynik.rfind('#') {
        Some(i) => &wynik[i + 1..],
        None => wynik.as_str(),
    };
    let pierwszy = ogon.trim().split(',').next().unwrap_or("").trim();
    let bez_prefiksu = pierwszy
        .strip_prefix("0x")
        .or_else(|| pierwszy.strip_prefix("0X"))
        .unwrap_or(pierwszy);
    let numer = i64::from_str_radix(bez_prefiksu, 16).ok()?;
    if numer == 0 { None } else { Some(numer) }
}

/// `KontekstSesji.pid_okna`: `_NET_WM_PID` okna; brak i błąd: None.
pub(crate) fn pid_okna(okno: i64) -> Option<i64> {
    let tekst = okno.to_string();
    let wynik = xprop(&["-id", tekst.as_str(), "_NET_WM_PID"]);
    let ogon = match wynik.rfind('=') {
        Some(i) => &wynik[i + 1..],
        None => wynik.as_str(),
    };
    ogon.trim().parse::<i64>().ok()
}

/// `KontekstSesji.program`: dokąd wskazuje `/proc/<pid>/exe`; błąd: pusty napis.
pub(crate) fn program(pid: i64) -> String {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .map(|sciezka| sciezka.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `okna.X11.ekran()` bez wyjątku Pythona: błąd X11 albo brak serwera to None.
pub(crate) fn x11_ekran() -> Result<Option<(i32, i32)>, String> {
    let x = jarvo_logika_komputera::infra_okna::X11::new();
    let mut przerwanie = || -> std::io::Result<()> { Ok(()) };
    x.ekran(&mut przerwanie).map_err(|e| e.to_string())
}

/// `okna.X11.geometria(okno)`.
pub(crate) fn x11_geometria(okno: u64) -> Result<Option<(i32, i32, i32, i32)>, String> {
    let x = jarvo_logika_komputera::infra_okna::X11::new();
    let mut przerwanie = || -> std::io::Result<()> { Ok(()) };
    x.geometria(okno as jarvo_logika_komputera::infra_okna::Okno, &mut przerwanie)
        .map_err(|e| e.to_string())
}

/// `okna.X11.na_wierzchu(x, y, okno)`.
pub(crate) fn x11_na_wierzchu(px: f64, py: f64, okno: u64) -> Result<Option<bool>, String> {
    let x = jarvo_logika_komputera::infra_okna::X11::new();
    let mut przerwanie = || -> std::io::Result<()> { Ok(()) };
    x.na_wierzchu(
        px,
        py,
        okno as jarvo_logika_komputera::infra_okna::Okno,
        &mut przerwanie,
    )
    .map_err(|e| e.to_string())
}
