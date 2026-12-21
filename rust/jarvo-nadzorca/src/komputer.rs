//! Usługa Komputera Jarva z perspektywy nadzorcy: bramka, kanał `ster`, bramka startu i usługa wektorów.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_rdzen::nadzorca;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki::{Uklad, WINDOWS};
use jarvo_rdzen::system;

const MAKS_GNIAZDA: usize = 100;

pub(crate) fn nakladka_bramki(u: &Uklad, app: &Path, python: &Path) -> Result<(), Blad> {
    let bramka = app.join("komputer").join("jarvo_cua.py");
    let (cel, tresc, tryb) = if WINDOWS {
        let cel = u.bin_floty().join("jarvo-cua.cmd");
        let tresc = format!(
            "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{}\" -I -X utf8 \"{}\" %*\r\n",
            python.display(),
            bramka.display()
        );
        (cel, tresc, None)
    } else {
        let cel = u.bin_floty().join("jarvo-cua");
        let tresc = format!(
            "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec '{}' -I -X utf8 '{}' \"$@\"\n",
            python.display(),
            bramka.display()
        );
        (cel, tresc, Some(0o755))
    };
    if let Some(katalog) = cel.parent() {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), tryb, 20)?;
    Ok(())
}

fn dlugosc_bajtow(p: &Path) -> usize {
    p.as_os_str().as_encoded_bytes().len()
}

fn adres_ster(u: &Uklad) -> PathBuf {
    let skrot = nadzorca::skrot(&u.root);
    if WINDOWS {
        return PathBuf::from(format!("\\\\.\\pipe\\jarvo-komputer-ster-{skrot}"));
    }
    let katalog = u.stan.join("komputer");
    let p = katalog.join("ster.sock");
    if dlugosc_bajtow(&p) <= MAKS_GNIAZDA {
        return p;
    }
    let uid = {
        #[cfg(unix)]
        {
            // SAFETY: getuid nie przyjmuje argumentów i nie zmienia pamięci.
            unsafe { libc::getuid() }
        }
        #[cfg(not(unix))]
        {
            0u32
        }
    };
    let bazy = [std::env::temp_dir(), PathBuf::from("/tmp")];
    for baza in &bazy {
        let p = baza.join(format!("jarvo-{uid}-{skrot}-k")).join("ster.sock");
        if dlugosc_bajtow(&p) <= MAKS_GNIAZDA {
            return p;
        }
    }
    PathBuf::from("/tmp")
        .join(format!("jarvo-{uid}-{skrot}-k"))
        .join("ster.sock")
}

fn pid_uslugi(u: &Uklad) -> Option<i64> {
    let dane = wczytaj_json(&u.stan.join("komputer").join("usluga.json"));
    dane.get("pid").and_then(Value::as_i64).filter(|pid| *pid > 0)
}

#[cfg(unix)]
fn zapytaj_komputer(adres: &Path, zadanie: &Value, czas: f64) -> Result<Value, String> {
    use std::os::unix::net::UnixStream;
    let limit = Duration::from_secs_f64(czas.max(0.05));
    let mut strumien = UnixStream::connect(adres).map_err(|e| e.to_string())?;
    let _ = strumien.set_read_timeout(Some(limit));
    let _ = strumien.set_write_timeout(Some(limit));
    let mut tresc = serde_json::to_vec(zadanie).map_err(|e| e.to_string())?;
    tresc.push(b'\n');
    strumien.write_all(&tresc).map_err(|e| e.to_string())?;
    strumien.flush().map_err(|e| e.to_string())?;
    let mut bufor = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match strumien.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                bufor.extend_from_slice(&tmp[..n]);
                if bufor.contains(&b'\n') || bufor.len() >= (1 << 20) {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let linia = match bufor.iter().position(|b| *b == b'\n') {
        Some(i) => &bufor[..i],
        None => &bufor[..],
    };
    let dane: &[u8] = if linia.is_empty() { b"{}" } else { linia };
    let odp: Value = serde_json::from_slice(dane).map_err(|e| e.to_string())?;
    Ok(odp)
}

#[cfg(windows)]
fn zapytaj_komputer(adres: &Path, zadanie: &Value, czas: f64) -> Result<Value, String> {
    use std::sync::mpsc;
    let mut plik = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(adres)
        .map_err(|e| e.to_string())?;
    let mut tresc = serde_json::to_vec(zadanie).map_err(|e| e.to_string())?;
    tresc.push(b'\n');
    plik.write_all(&tresc).map_err(|e| e.to_string())?;
    plik.flush().map_err(|e| e.to_string())?;
    let (nadawca, odbiorca) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bufor = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            match plik.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    bufor.extend_from_slice(&tmp[..n]);
                    if bufor.contains(&b'\n') || bufor.len() >= (1 << 20) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = nadawca.send(bufor);
    });
    let bufor = odbiorca
        .recv_timeout(Duration::from_secs_f64(czas.max(0.05)))
        .map_err(|e| e.to_string())?;
    let linia = match bufor.iter().position(|b| *b == b'\n') {
        Some(i) => &bufor[..i],
        None => &bufor[..],
    };
    let dane: &[u8] = if linia.is_empty() { b"{}" } else { linia };
    let odp: Value = serde_json::from_slice(dane).map_err(|e| e.to_string())?;
    Ok(odp)
}

#[cfg(not(any(unix, windows)))]
fn zapytaj_komputer(_adres: &Path, _zadanie: &Value, _czas: f64) -> Result<Value, String> {
    Err("kanał Komputera nieobsługiwany na tej platformie".to_owned())
}

pub(crate) fn dziala(u: &Uklad) -> Result<bool, Blad> {
    if pid_uslugi(u).is_none() {
        return Ok(false);
    }
    let adres = adres_ster(u);
    let zadanie = serde_json::json!({"polecenie": "stan"});
    match zapytaj_komputer(&adres, &zadanie, 5.0) {
        Ok(odp) => Ok(odp.get("ok").is_some_and(prawdziwa)),
        Err(_) => Ok(false),
    }
}

pub(crate) fn do_startu(u: &Uklad, env: &[(String, String)]) -> Result<bool, Blad> {
    let ustawienia = wczytaj_json(&u.stan.join("komputer").join("ustawienia.json"));
    if !ustawienia.get("wlaczony").is_some_and(prawdziwa) {
        return Ok(false);
    }
    if let Some(proba) = env
        .iter()
        .find(|(k, _)| k == "JARVO_KOMPUTER_CHROME_PROBA")
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
    {
        return Ok(Path::new(proba).is_file());
    }
    if let Some(proba) = ustawienia.get("proba").filter(|v| prawdziwa(v)).map(tekst_pythona) {
        let proba = proba.trim();
        if !proba.is_empty() {
            return Ok(Path::new(proba).is_file());
        }
    }
    let env_os: HashMap<String, OsString> = env.iter().map(|(k, v)| (k.clone(), OsString::from(v))).collect();
    let mut ktory = |nazwa: &str, sciezka: Option<&OsStr>| -> Result<Option<OsString>, Blad> {
        Ok(system::ktory(OsStr::new(nazwa), sciezka))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, Blad> { Ok(jarvo_rdzen::chrome::jest_plikiem(p)) };
    let znaleziony = jarvo_rdzen::chrome::znajdz::<Blad>(&env_os, None, &mut ktory, &mut istnieje, None)?;
    Ok(znaleziony.is_some())
}

pub(crate) fn wektory_zdrowie(_app: &Path, stan: &Path) -> Result<bool, Blad> {
    let dane = wczytaj_json(&stan.join("wektory.json"));
    let port = dane
        .get("port")
        .and_then(Value::as_i64)
        .filter(|p| (1..=65535).contains(p));
    let token = dane
        .get("token")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let model = dane
        .get("model")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let Some(port) = port else {
        return Ok(false);
    };
    if token.is_empty() || model.is_empty() {
        return Ok(false);
    }
    if let Some(pid) = dane.get("pid").and_then(Value::as_i64)
        && nadzorca::odcisk_procesu(Some(pid)).is_none()
    {
        return Ok(false);
    }
    let url = format!("http://127.0.0.1:{port}/zdrowie");
    let naglowki = vec![
        ("Authorization".to_owned(), format!("Bearer {token}")),
        ("Content-Type".to_owned(), "application/json".to_owned()),
    ];
    match crate::http::zapytaj(&url, "GET", None, &naglowki, 2.0, 32 << 20) {
        Ok(odp) if odp.kod == 200 => {
            let Ok(odp) = serde_json::from_slice::<Value>(&odp.tresc) else {
                return Ok(false);
            };
            Ok(odp.get("model").and_then(Value::as_str) == Some(model.as_str()))
        }
        _ => Ok(false),
    }
}
