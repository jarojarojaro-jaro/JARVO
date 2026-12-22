//! Protokół JSON Lines między testami Pythona a próbą starego wejścia.

use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

pub(crate) struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<u64, SyncSender<Option<Value>>>>,
    nastepne_pytanie: AtomicU64,
    zamkniete: AtomicBool,
}

impl Most {
    pub(crate) fn nowy() -> Arc<Self> {
        Arc::new(Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            nastepne_pytanie: AtomicU64::new(1),
            zamkniete: AtomicBool::new(false),
        })
    }

    pub(crate) fn wyslij(&self, wiadomosc: &Value) {
        let Ok(tekst) = serde_json::to_string(wiadomosc) else {
            return;
        };
        let _blokada = self.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }

    pub(crate) fn odpowiedz(&self, id: u64, wynik: Value) {
        self.wyslij(&json!({"typ": "odpowiedz", "id": id, "wynik": wynik}));
    }

    pub(crate) fn blad(&self, id: u64, rodzaj: &str, tekst: &str) {
        self.wyslij(&json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}));
    }

    pub(crate) fn pytanie(&self, op: &str, dane: Value) -> Option<Value> {
        let id = self.nastepne_pytanie.fetch_add(1, Ordering::SeqCst);
        let (nadawca, odbiorca) = mpsc::sync_channel(1);
        {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            if self.zamkniete.load(Ordering::SeqCst) {
                return None;
            }
            mapa.insert(id, nadawca);
        }
        let mut dane_mapy = match dane {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        dane_mapy.insert("typ".to_owned(), Value::String("pytanie".to_owned()));
        dane_mapy.insert("id".to_owned(), json!(id));
        dane_mapy.insert("op".to_owned(), Value::String(op.to_owned()));
        self.wyslij(&Value::Object(dane_mapy));
        match odbiorca.recv_timeout(Duration::from_secs(30)) {
            Ok(wynik) => wynik,
            Err(_) => {
                let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
                mapa.remove(&id);
                None
            }
        }
    }

    pub(crate) fn przyjmij_odpowiedz(&self, wiadomosc: &Value) {
        let Some(id) = wiadomosc.get("id").and_then(Value::as_u64) else {
            return;
        };
        let nadawca = {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            mapa.remove(&id)
        };
        if let Some(nadawca) = nadawca {
            let jest_blad =
                wiadomosc.get("typ").and_then(Value::as_str) == Some("blad") || wiadomosc.get("blad").is_some();
            if jest_blad {
                let _ = nadawca.send(None);
            } else {
                let wynik = wiadomosc.get("wynik").cloned().unwrap_or(Value::Null);
                let _ = nadawca.send(Some(wynik));
            }
        }
    }

    pub(crate) fn zamknij_pytania(&self) {
        self.zamkniete.store(true, Ordering::SeqCst);
        let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
        for (_, nadawca) in mapa.drain() {
            let _ = nadawca.send(None);
        }
    }
}
