//! Kanał `ster` usługi Komputera, budzenie przez bramkę i wywołanie MCP bramki z manifestu.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::komputer_kanal;
use serde_json::{Map, Value};

use super::ekran::Env;
use super::stale::*;

enum OdpSter {
    Obiekt(Value),
    NieObiekt,
    Brak,
    Wyjatek(String),
}

fn blad_wylaczony() -> Value {
    let mut mapa = Map::new();
    mapa.insert("ok".to_owned(), Value::Bool(false));
    mapa.insert("dziala".to_owned(), Value::Bool(false));
    mapa.insert("blad".to_owned(), Value::String(WYLACZONY.to_owned()));
    Value::Object(mapa)
}

fn blad_ster_wyjatek(nazwa: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("ok".to_owned(), Value::Bool(false));
    mapa.insert("dziala".to_owned(), Value::Bool(false));
    mapa.insert(
        "blad".to_owned(),
        Value::String(format!("{WYLACZONY} ({nazwa})")),
    );
    Value::Object(mapa)
}

fn blad_ster_odpowiedz() -> Value {
    let mut mapa = Map::new();
    mapa.insert("ok".to_owned(), Value::Bool(false));
    mapa.insert(
        "blad".to_owned(),
        Value::String("wejście odpowiedziało nie po JSON-owemu".to_owned()),
    );
    Value::Object(mapa)
}

fn parsuj_odp(bajty: &[u8]) -> OdpSter {
    let bajty: &[u8] = if bajty.is_empty() { &b"{}"[..] } else { bajty };
    let bajty = bajty.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bajty);
    match serde_json::from_slice::<Value>(bajty) {
        Ok(v @ Value::Object(_)) => OdpSter::Obiekt(v),
        Ok(_) => OdpSter::NieObiekt,
        Err(_) => OdpSter::Wyjatek("JSONDecodeError".to_owned()),
    }
}

pub(crate) fn adres_natywny(root: &str) -> Result<String, BladW> {
    komputer_kanal::adres(Path::new(root), "ster").map_err(|e| BladW::Wiadomosc(e.to_string()))
}

pub(crate) fn ster(polecenie: &Value, czas: f64, env: &Env) -> Result<Value, BladW> {
    let root = match env.get("JARVO_ROOT") {
        Some(r) if !r.is_empty() => r.to_owned(),
        _ => return Ok(blad_wylaczony()),
    };
    let adres = adres_natywny(&root)?;
    let mut dane = dumps(polecenie, false, false, None).into_bytes();
    dane.push(b'\n');
    let odp = zapytaj_ster(&adres, &dane, czas);
    match odp {
        OdpSter::Obiekt(v) => Ok(v),
        OdpSter::NieObiekt => Ok(blad_ster_odpowiedz()),
        OdpSter::Brak => Ok(blad_wylaczony()),
        OdpSter::Wyjatek(nazwa) => Ok(blad_ster_wyjatek(&nazwa)),
    }
}

#[cfg(unix)]
fn zapytaj_ster(adres: &str, dane: &[u8], czas: f64) -> OdpSter {
    use std::os::unix::net::UnixStream;

    if !Path::new(adres).exists() {
        return OdpSter::Brak;
    }
    let mut s = match UnixStream::connect(adres) {
        Ok(s) => s,
        Err(e) => return OdpSter::Wyjatek(nazwa_bledu_socket(&e).to_owned()),
    };
    if czas.is_finite() && czas > 0.0 {
        let dur = Duration::from_secs_f64(czas);
        let _ = s.set_read_timeout(Some(dur));
        let _ = s.set_write_timeout(Some(dur));
    } else {
        let _ = s.set_nonblocking(true);
    }
    if let Err(e) = s.write_all(dane) {
        return OdpSter::Wyjatek(nazwa_bledu_socket(&e).to_owned());
    }
    let mut odp: Vec<u8> = Vec::new();
    let mut bufor = [0u8; 65536];
    loop {
        if odp.ends_with(b"\n") || odp.len() >= (1 << 20) {
            break;
        }
        match s.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => odp.extend_from_slice(&bufor[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return OdpSter::Wyjatek(nazwa_bledu_socket(&e).to_owned()),
        }
    }
    parsuj_odp(&odp)
}

#[cfg(windows)]
fn zapytaj_ster(adres: &str, dane: &[u8], czas: f64) -> OdpSter {
    use std::fs::OpenOptions;
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();
    let adres = adres.to_owned();
    let dane = dane.to_vec();
    std::thread::spawn(move || {
        let wynik = (|| -> io::Result<Vec<u8>> {
            let mut f = OpenOptions::new().read(true).write(true).open(&adres)?;
            f.write_all(&dane)?;
            let mut odp = Vec::new();
            let mut bufor = [0u8; 65536];
            loop {
                if odp.ends_with(b"\n") || odp.len() >= (1 << 20) {
                    break;
                }
                let n = f.read(&mut bufor)?;
                if n == 0 {
                    break;
                }
                odp.extend_from_slice(&bufor[..n]);
            }
            Ok(odp)
        })();
        let _ = tx.send(wynik);
    });
    let limit = if czas.is_finite() && czas > 0.0 {
        Duration::from_secs_f64(czas)
    } else {
        Duration::ZERO
    };
    match rx.recv_timeout(limit) {
        Ok(Ok(bajty)) => parsuj_odp(&bajty),
        Ok(Err(e)) => OdpSter::Wyjatek(nazwa_bledu_io(&e).to_owned()),
        Err(_) => OdpSter::Wyjatek("TimeoutError".to_owned()),
    }
}

pub(crate) fn obudz(env: &Env) -> String {
    let cmd = env
        .get("HERMES_CUA_DRIVER_CMD")
        .map(jarvo_rdzen::system::py_strip)
        .unwrap_or("");
    if cmd.is_empty() {
        return WYLACZONY.to_owned();
    }
    let mut command = Command::new(cmd);
    command.arg("obudz");
    command.stdin(Stdio::null());
    env.ustaw_dziecko(&mut command, None);
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut sen = |s: f64| proces::spij::<io::Error>(s);
    let wynik = proces::wynik(
        &mut command,
        Duration::from_secs(200),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    );
    match wynik {
        Ok(Ok(Some(output))) => {
            if proces::kod(output.status) == 0 {
                return String::new();
            }
            let stderr = proces::tekst(&output.stderr);
            let oczyszczone = jarvo_rdzen::system::py_strip(&stderr);
            let wszystkie = linie(oczyszczone);
            let ostatnie: Vec<String> = wszystkie
                .iter()
                .rev()
                .take(3)
                .rev()
                .map(|s| (*s).to_owned())
                .collect();
            let tekst = ostatnie.join(" ");
            if tekst.is_empty() {
                WYLACZONY.to_owned()
            } else {
                tekst
            }
        }
        Ok(Ok(None)) => format!("{WYLACZONY} (TimeoutExpired)"),
        Ok(Err(e)) => format!("{WYLACZONY} ({})", nazwa_bledu_io(&e)),
        Err(_) => format!("{WYLACZONY} (OSError)"),
    }
}

pub(crate) fn wywolanie_bramki(env: &Env) -> Result<Vec<String>, BladW> {
    let cmd = env
        .get("HERMES_CUA_DRIVER_CMD")
        .map(jarvo_rdzen::system::py_strip)
        .unwrap_or("");
    if cmd.is_empty() {
        return Err(BladW::BrakBramki(
            "brak bramki Komputera (HERMES_CUA_DRIVER_CMD): właściciel uruchamia `jarvo komputer on`".to_owned(),
        ));
    }
    let fallback = || vec![cmd.to_owned(), "mcp".to_owned()];
    let mut command = Command::new(cmd);
    command.arg("manifest");
    command.stdin(Stdio::null());
    env.ustaw_dziecko(&mut command, None);
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut sen = |s: f64| proces::spij::<io::Error>(s);
    let wynik = proces::wynik(
        &mut command,
        Duration::from_secs(15),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    );
    let Ok(Ok(Some(output))) = wynik else {
        return Ok(fallback());
    };
    let bajty: &[u8] = if output.stdout.is_empty() {
        &b"{}"[..]
    } else {
        &output.stdout
    };
    let bajty = bajty.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bajty);
    let Ok(Value::Object(mapa)) = serde_json::from_slice::<Value>(bajty) else {
        return Ok(fallback());
    };
    if let Some(Value::Object(w)) = mapa.get("mcp_invocation") {
        if let Some(Value::String(program)) = w.get("command") {
            if let Some(Value::Array(args)) = w.get("args") {
                let mut lista = Vec::with_capacity(args.len() + 1);
                lista.push(program.clone());
                let mut ok = true;
                for a in args {
                    if let Value::String(s) = a {
                        lista.push(s.clone());
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return Ok(lista);
                }
            }
        }
    }
    Ok(fallback())
}
