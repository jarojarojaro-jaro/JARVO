//! Minimalna atrapa CDP dla próby `postoj` (dziecko tego samego programu z `JARVO_PROBA_NATYWNY_CDP=1`).
//! Odpowiada tylko na polecenia używane przez `Usluga::postoj` i `Sterownik::wlasciciel_przy_oknie`.

use serde_json::{json, Value};

#[cfg(unix)]
pub(crate) fn main() -> i32 {
    use std::io::{Read, Write};
    use std::os::unix::io::FromRawFd;

    let mut wejscie = unsafe { std::fs::File::from_raw_fd(3) };
    let mut wyjscie = unsafe { std::fs::File::from_raw_fd(4) };
    let mut bufor: Vec<u8> = Vec::new();
    let mut kawalek = [0u8; 65536];
    loop {
        let n = match wejscie.read(&mut kawalek) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        bufor.extend_from_slice(&kawalek[..n]);
        while let Some(poz) = bufor.iter().position(|&b| b == 0) {
            let linia: Vec<u8> = bufor.drain(..=poz).collect();
            let linia = &linia[..linia.len().saturating_sub(1)];
            let wiadomosc: Value = match serde_json::from_slice(linia) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let id = wiadomosc.get("id").cloned().unwrap_or(Value::Null);
            let metoda = wiadomosc
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("");
            let params = wiadomosc.get("params").cloned().unwrap_or_else(|| json!({}));
            let wynik = match metoda {
                "Page.getFrameTree" => {
                    json!({"frameTree": {"frame": {"id": "f1", "url": "https://example.test/"}}})
                }
                "Page.createIsolatedWorld" => json!({"executionContextId": 1}),
                "Runtime.evaluate" => {
                    let wyrazenie = params
                        .get("expression")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if wyrazenie == "document.hasFocus()" {
                        let fokus = std::env::var("JARVO_PROBA_NATYWNY_CDP_FOKUS")
                            .ok()
                            .and_then(|p| std::fs::read_to_string(p).ok())
                            .map(|t| t.trim() == "1")
                            .unwrap_or(false);
                        json!({"result": {"value": fokus}})
                    } else {
                        json!({"result": {"value": null}})
                    }
                }
                "Page.navigate" => json!({"frameId": "f1"}),
                _ => json!({}),
            };
            let odp = json!({"id": id, "result": wynik});
            if let Ok(tekst) = serde_json::to_string(&odp) {
                let mut dane = tekst.into_bytes();
                dane.push(0);
                if wyjscie.write_all(&dane).is_err() {
                    return 0;
                }
                let _ = wyjscie.flush();
            }
        }
    }
    0
}

#[cfg(not(unix))]
pub(crate) fn main() -> i32 {
    0
}
