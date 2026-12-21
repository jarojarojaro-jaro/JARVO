//! Styk z pomocnikiem Hermesa (`rust/jarvo-panel/hermes.py`): jedno wywołanie operacji w osobnym Pythonie.
//! Pomocnik dostaje na stdin `{"operacja": …, "dane": …}` i wypisuje na stdout dokładnie jeden obiekt
//! `{"wynik": …}` albo `{"blad": "typ"}`. Interpreter wskazuje `JARVO_HERMES_PYTHON`; dane nie idą do
//! argumentów ani logu, a treść wyjścia pomocnika nie wraca w komunikacie błędu.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::fundament::proces;
use serde_json::{Map, Value};

const SKRYPT: &str = include_str!("../hermes.py");
const ZMIENNA: &str = "JARVO_HERMES_PYTHON";
const CZAS: Duration = Duration::from_secs(30);
const ZLA_ODPOWIEDZ: &str = "Hermes: nieprawidłowa odpowiedź pomocnika";

/// Wywołanie synchroniczne (do `spawn_blocking`): bez powłoki, z limitem czasu i zamkniętym stdin.
/// `{"blad": typ}` wraca jako `Err(typ)`; błąd uruchomienia, czasu albo protokołu jako `Err(opis)`.
pub(crate) fn wywolaj(operacja: &str, dane: Value) -> Result<Value, String> {
    let python = std::env::var_os(ZMIENNA)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("Hermes: brak {ZMIENNA}"))?;
    let mut zadanie = Map::new();
    zadanie.insert("operacja".to_owned(), Value::String(operacja.to_owned()));
    zadanie.insert("dane".to_owned(), dane);
    let wejscie = serde_json::to_vec(&Value::Object(zadanie))
        .map_err(|e| format!("Hermes: nie zapisano zadania: {e}"))?;
    let mut dziecko = Command::new(python)
        .args(["-I", "-X", "utf8", "-c", SKRYPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Hermes: nie uruchomię pomocnika: {e}"))?;

    let stdin = dziecko.stdin.take();
    let pisarz = thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&wejscie);
        }
    });
    let stdout = dziecko.stdout.take();
    let wyjscie = thread::spawn(move || {
        let mut dane = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_end(&mut dane);
        }
        dane
    });

    let start = Instant::now();
    let status = loop {
        match dziecko.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < CZAS => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Err(format!("Hermes: pomocnik nie odpowiedział w {} s", CZAS.as_secs()));
            }
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Err(format!("Hermes: błąd pomocnika: {e}"));
            }
        }
    };
    let kod = proces::kod(status);
    let _ = pisarz.join();
    let wyjscie = wyjscie.join().unwrap_or_default();

    let odpowiedz: Value = serde_json::from_slice(&wyjscie).map_err(|_| format!("{ZLA_ODPOWIEDZ} (kod {kod})"))?;
    match odpowiedz {
        Value::Object(mut mapa) if mapa.len() == 1 => {
            if let Some(wynik) = mapa.remove("wynik") {
                if kod == 0 {
                    Ok(wynik)
                } else {
                    Err(format!("Hermes: pomocnik zakończył się kodem {kod}"))
                }
            } else if let Some(Value::String(typ)) = mapa.remove("blad") {
                Err(typ)
            } else {
                Err(ZLA_ODPOWIEDZ.to_owned())
            }
        }
        _ => Err(ZLA_ODPOWIEDZ.to_owned()),
    }
}
