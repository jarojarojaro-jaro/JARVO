//! Słuchacz zdarzeń próby: opóźnienie żądania testowego i obsługa poczty testowej pod adresem Gmaila.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use base64::Engine as _;
use jarvo_rdzen::komputer_cdp::{Przegladarka, Sluchacz};
use serde_json::{json, Value};

use crate::sterownik::Sterownik;

#[derive(Clone)]
pub(crate) struct SluchaczProby {
    pub(crate) st: Weak<Sterownik>,
    pub(crate) b: Arc<Przegladarka>,
    pub(crate) opoznienia: Arc<Mutex<Vec<(String, f64)>>>,
    sesje: Arc<Mutex<HashMap<String, String>>>,
    retry: Arc<Mutex<HashSet<String>>>,
}

impl SluchaczProby {
    pub(crate) fn nowy(
        st: Weak<Sterownik>,
        b: Arc<Przegladarka>,
        opoznienia: Arc<Mutex<Vec<(String, f64)>>>,
    ) -> Self {
        Self {
            st,
            b,
            opoznienia,
            sesje: Arc::new(Mutex::new(HashMap::new())),
            retry: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn wlacz_fetch(&self, sesja: &str) {
        let Some(st) = self.st.upgrade() else {
            return;
        };
        let mut wzorce = match st.wzorce_fetch() {
            Value::Array(a) => a,
            _ => Vec::new(),
        };
        wzorce.push(json!({"urlPattern": "https://mail.google.com/*"}));
        let _ = self.b.wyslij(
            "Fetch.enable",
            json!({"patterns": wzorce}),
            Some(Value::String(sesja.to_owned())),
            Some(5.0),
            &mut || Ok(()),
        );
    }

    fn czekaj_i_wlacz(&self, sesja: String, strona: bool) {
        if strona {
            std::thread::sleep(Duration::from_millis(5));
            self.wlacz_fetch(&sesja);
            std::thread::sleep(Duration::from_millis(15));
            self.wlacz_fetch(&sesja);
            let koniec = Instant::now() + Duration::from_secs(3);
            while Instant::now() < koniec {
                if let Some(st) = self.st.upgrade() {
                    let gotowe = st.okna().iter().any(|o| {
                        if o.sesja != sesja {
                            return false;
                        }
                        o.stan().gotowe
                    });
                    if gotowe {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        } else {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.wlacz_fetch(&sesja);
    }

    fn serwuj_poczte(&self, request_id: &Value, url: &str, sesja: Option<&str>) {
        let Some(st) = self.st.upgrade() else {
            return;
        };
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
        let sesja_val = sesja.map(|s| Value::String(s.to_owned()));
        let _ = self.b.wyslij(
            "Fetch.fulfillRequest",
            json!({
                "requestId": request_id,
                "responseCode": kod,
                "body": body,
                "responseHeaders": naglowki_json
            }),
            sesja_val,
            Some(10.0),
            &mut || Ok(()),
        );
    }
}

impl Sluchacz for SluchaczProby {
    fn zdarzenie(&self, metoda: &str, p: &Value, sesja: Option<&Value>) {
        match metoda {
            "Target.attachedToTarget" => {
                let info = p.get("targetInfo");
                let typ = info
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let tid = info
                    .and_then(|i| i.get("targetId"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let s = p
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let (Some(tid), Some(s)) = (tid.clone(), s.clone()) {
                    self.sesje
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(tid, s.clone());
                }
                if matches!(typ, "page" | "iframe") {
                    if let Some(s) = s {
                        let ja = self.clone();
                        let strona = typ == "page";
                        std::thread::spawn(move || ja.czekaj_i_wlacz(s, strona));
                    }
                }
            }
            "Target.detachedFromTarget" => {
                let s = p.get("sessionId").and_then(Value::as_str);
                if let Some(s) = s {
                    let mut mapa = self.sesje.lock().unwrap_or_else(|e| e.into_inner());
                    mapa.retain(|_, v| v.as_str() != s);
                }
            }
            "Target.targetInfoChanged" => {
                let info = p.get("targetInfo");
                let url = info
                    .and_then(|i| i.get("url"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let tid = info
                    .and_then(|i| i.get("targetId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if url.starts_with("https://mail.google.com/") && !tid.is_empty() {
                    let sesja = self
                        .sesje
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(tid)
                        .cloned();
                    if let Some(sesja) = sesja {
                        let pierwszy = {
                            let mut r = self.retry.lock().unwrap_or_else(|e| e.into_inner());
                            r.insert(tid.to_owned())
                        };
                        if pierwszy {
                            let ja = self.clone();
                            let url = url.to_owned();
                            std::thread::spawn(move || {
                                ja.wlacz_fetch(&sesja);
                                let _ = ja.b.wyslij(
                                    "Page.navigate",
                                    json!({"url": url}),
                                    Some(Value::String(sesja)),
                                    Some(15.0),
                                    &mut || Ok(()),
                                );
                            });
                        }
                    }
                }
            }
            "Fetch.requestPaused" => {
                let url = p
                    .get("request")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("url"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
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
                if url.starts_with("https://mail.google.com/") {
                    let request_id = p.get("requestId").cloned().unwrap_or(Value::Null);
                    let sesja = sesja.and_then(Value::as_str);
                    self.serwuj_poczte(&request_id, &url, sesja);
                }
            }
            _ => {}
        }
    }
}
