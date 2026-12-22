//! Styk z pomocnikiem Hermesa (`rust/jarvo-panel/hermes.py`): jeden trwały proces Pythona obsługuje operacje.
//! Pomocnik dostaje na stdin linię `{"operacja": …, "dane": …}` i wypisuje na stdout dokładnie jedną linię
//! `{"wynik": …}` albo `{"blad": "typ"}`. Interpreter wskazuje `JARVO_HERMES_PYTHON`; dane nie idą do
//! argumentów ani logu, a treść wyjścia pomocnika nie wraca w komunikacie błędu. Po błędzie, limicie czasu
//! albo zamknięciu procesu pomocnik jest zabijany i następne wywołanie startuje nowy.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value};

const SKRYPT: &str = include_str!("../hermes.py");
const ZMIENNA: &str = "JARVO_HERMES_PYTHON";
const CZAS: Duration = Duration::from_secs(30);
const ZLA_ODPOWIEDZ: &str = "Hermes: nieprawidłowa odpowiedź pomocnika";

struct Pomocnik {
    python: PathBuf,
    dziecko: Child,
    stdin: ChildStdin,
    wyjscie: Receiver<Vec<u8>>,
}

static POMOCNIK: LazyLock<Mutex<Option<Pomocnik>>> = LazyLock::new(|| Mutex::new(None));

fn zakoncz(pomocnik: Option<Pomocnik>) {
    if let Some(mut p) = pomocnik {
        let _ = p.dziecko.kill();
        let _ = p.dziecko.wait();
    }
}

fn uruchom(python: PathBuf) -> Result<Pomocnik, String> {
    let mut dziecko = Command::new(&python)
        .args(["-I", "-X", "utf8", "-c", SKRYPT, "--serwer"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Hermes: nie uruchomię pomocnika: {e}"))?;
    let Some(stdin) = dziecko.stdin.take() else {
        let _ = dziecko.kill();
        let _ = dziecko.wait();
        return Err("Hermes: brak wejścia pomocnika".to_owned());
    };
    let Some(stdout) = dziecko.stdout.take() else {
        let _ = dziecko.kill();
        let _ = dziecko.wait();
        return Err("Hermes: brak wyjścia pomocnika".to_owned());
    };
    let mut stdout = BufReader::new(stdout);
    let (nadawca, wyjscie) = channel::<Vec<u8>>();
    thread::spawn(move || {
        loop {
            let mut linia = Vec::new();
            match stdout.read_until(b'\n', &mut linia) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if nadawca.send(linia).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Ok(Pomocnik {
        python,
        dziecko,
        stdin,
        wyjscie,
    })
}

/// Pomocnik z najcięższymi importami w tle, chwilę po starcie panelu: pierwsze limity i komendy nie czekają kilku sekund.
pub(crate) fn rozgrzej() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(5));
        let _ = wywolaj("rozgrzej", Value::Object(Map::new()));
    });
}

/// Wywołanie synchroniczne (do `spawn_blocking`): bez powłoki, z limitem czasu i trwałym procesem pomocnika.
/// `{"blad": typ}` wraca jako `Err(typ)`; błąd uruchomienia, czasu albo protokołu jako `Err(opis)`.
pub(crate) fn wywolaj(operacja: &str, dane: Value) -> Result<Value, String> {
    let python = std::env::var_os(ZMIENNA)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("Hermes: brak {ZMIENNA}"))?;
    let mut zadanie = Map::new();
    zadanie.insert("operacja".to_owned(), Value::String(operacja.to_owned()));
    zadanie.insert("dane".to_owned(), dane);
    let mut wejscie =
        serde_json::to_vec(&Value::Object(zadanie)).map_err(|e| format!("Hermes: nie zapisano zadania: {e}"))?;
    wejscie.push(b'\n');

    let mut g = POMOCNIK.lock().unwrap_or_else(|e| e.into_inner());
    let restart = match g.as_mut() {
        Some(p) => p.python != python || p.dziecko.try_wait().ok().flatten().is_some(),
        None => false,
    };
    if restart {
        zakoncz(g.take());
    }
    if g.is_none() {
        *g = Some(uruchom(python)?);
    }
    let p = g.as_mut().expect("pomocnik jest uruchomiony");
    if let Err(e) = p.stdin.write_all(&wejscie).and_then(|_| p.stdin.flush()) {
        zakoncz(g.take());
        return Err(format!("Hermes: nie zapisano zadania: {e}"));
    }
    let linia = match p.wyjscie.recv_timeout(CZAS) {
        Ok(linia) => linia,
        Err(RecvTimeoutError::Timeout) => {
            zakoncz(g.take());
            return Err(format!("Hermes: pomocnik nie odpowiedział w {} s", CZAS.as_secs()));
        }
        Err(RecvTimeoutError::Disconnected) => {
            zakoncz(g.take());
            return Err("Hermes: pomocnik zakończył się przed odpowiedzią".to_owned());
        }
    };
    drop(g);

    let odpowiedz: Value = serde_json::from_slice(&linia).map_err(|_| ZLA_ODPOWIEDZ.to_owned())?;
    match odpowiedz {
        Value::Object(mut mapa) if mapa.len() == 1 => {
            if let Some(wynik) = mapa.remove("wynik") {
                Ok(wynik)
            } else if let Some(Value::String(typ)) = mapa.remove("blad") {
                Err(typ)
            } else {
                Err(ZLA_ODPOWIEDZ.to_owned())
            }
        }
        _ => Err(ZLA_ODPOWIEDZ.to_owned()),
    }
}
