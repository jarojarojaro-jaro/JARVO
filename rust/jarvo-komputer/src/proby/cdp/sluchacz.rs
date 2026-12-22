//! Hak testowy jedynego właściciela Fetch w produkcji: wzorzec poczty testowej i opóźnienie żądania.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use crate::sterownik::{HakProby, Sterownik};

/// Hak próby podpinany do produkcyjnego `Sterownik`. Fetch włącza i obsługuje wyłącznie produkcja;
/// ten hak dokłada wzorzec `https://mail.google.com/*` (poczta testowa bez sieci zewnętrznej) oraz
/// śpi w wątku obsługi żądania, gdy test poprosił o opóźnienie pliku testowego.
#[derive(Debug)]
pub(crate) struct HakFetchProby {
    pub(crate) opoznienia: Arc<Mutex<Vec<(String, f64)>>>,
}

impl HakProby for HakFetchProby {
    fn wzorce_fetch(&self) -> Vec<Value> {
        vec![json!({"urlPattern": "https://mail.google.com/*"})]
    }

    fn fetch(&self, st: &Sterownik, p: &Value, sesja: Option<&str>) -> bool {
        let url = p
            .get("request")
            .and_then(Value::as_object)
            .and_then(|m| m.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let opoznienie = {
            let lista = self.opoznienia.lock().unwrap_or_else(|e| e.into_inner());
            lista
                .iter()
                .find(|wpis| url.ends_with(wpis.0.as_str()))
                .map(|wpis| wpis.1)
        };
        if let Some(s) = opoznienie {
            if s > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(s));
            }
        }
        if !url.starts_with("https://mail.google.com/") {
            return false;
        }
        let request_id = p.get("requestId").cloned().unwrap_or(Value::Null);
        let reszta = url
            .strip_prefix("https://mail.google.com/")
            .unwrap_or("");
        let bez_fragmentu = reszta.split('#').next().unwrap_or(reszta);
        let fake = format!("https://sklep.jarvo.test/{bez_fragmentu}");
        let (kod, naglowki, tresc) = match st.plik_testowy(&fake) {
            Some((200, n, t)) => (200, n, t),
            _ => (
                200,
                vec![
                    (
                        "Content-Type".to_owned(),
                        "text/html; charset=utf-8".to_owned(),
                    ),
                    ("Cache-Control".to_owned(), "no-store".to_owned()),
                ],
                b"<html><head><title>Inbox</title></head><body><div role=\"main\">Inbox</div></body></html>"
                    .to_vec(),
            ),
        };
        let body = base64::engine::general_purpose::STANDARD.encode(&tresc);
        let naglowki_json: Vec<Value> = naglowki
            .iter()
            .map(|(k, v)| json!({"name": k, "value": v}))
            .collect();
        let _ = st.cdp(
            sesja.unwrap_or(""),
            "Fetch.fulfillRequest",
            json!({
                "requestId": request_id,
                "responseCode": kod,
                "body": body,
                "responseHeaders": naglowki_json
            }),
        );
        true
    }
}
