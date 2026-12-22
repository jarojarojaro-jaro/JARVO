//! Protokół testowy JSON Lines między Pythonem a próbą CDP.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};

#[derive(Debug, Clone)]
pub(crate) struct BladProby {
    pub(crate) rodzaj: String,
    pub(crate) tekst: String,
    pub(crate) kod: Option<String>,
    pub(crate) dane: Value,
}

impl BladProby {
    pub(crate) fn nowy(rodzaj: &str, tekst: impl Into<String>) -> Self {
        Self {
            rodzaj: rodzaj.to_owned(),
            tekst: tekst.into(),
            kod: None,
            dane: Value::Null,
        }
    }

    pub(crate) fn z_danymi(mut self, dane: Value) -> Self {
        self.dane = dane;
        self
    }

    pub(crate) fn z_kodem(mut self, kod: &str) -> Self {
        self.kod = Some(kod.to_owned());
        self
    }

    pub(crate) fn z_bladu(b: &crate::sterownik::Blad) -> Self {
        Self {
            rodzaj: "BladSterownika".to_owned(),
            tekst: b.tekst.clone(),
            kod: Some(b.kod.clone()),
            dane: b.dane.clone(),
        }
    }

    pub(crate) fn z_cdp(b: jarvo_rdzen::komputer_cdp::BladCdp) -> Self {
        use jarvo_rdzen::komputer_cdp::BladCdp;
        match b {
            BladCdp::Blad { metoda, tekst, kod } => Self {
                rodzaj: "BladCDP".to_owned(),
                tekst,
                kod: None,
                dane: json!({"metoda": metoda, "kod_cdp": kod}),
            },
            BladCdp::KoniecCelu { metoda, tekst } => Self {
                rodzaj: "KoniecCelu".to_owned(),
                tekst,
                kod: None,
                dane: json!({"metoda": metoda}),
            },
            BladCdp::KoniecPrzegladarki { metoda, tekst } => Self {
                rodzaj: "KoniecPrzegladarki".to_owned(),
                tekst,
                kod: None,
                dane: json!({"metoda": metoda}),
            },
            BladCdp::Przerwane(e) | BladCdp::System(e) => {
                Self::nowy("OSError", e.to_string())
            }
            BladCdp::ZlyStatus(s) => {
                Self::nowy("RuntimeError", format!("invalid wait status: {s}"))
            }
        }
    }

    pub(crate) fn z_zgody(b: crate::zgoda::BladZgody) -> Self {
        match b {
            crate::zgoda::BladZgody::RozstrzygnietaProsba => {
                Self::nowy("RozstrzygnietaProsba", "RozstrzygnietaProsba")
            }
            crate::zgoda::BladZgody::NieaktualnaProsba => {
                Self::nowy("NieaktualnaProsba", "NieaktualnaProsba")
            }
            crate::zgoda::BladZgody::Wartosc(tekst) => Self::nowy("ValueError", tekst),
            crate::zgoda::BladZgody::Io(tekst) => Self::nowy("OSError", tekst),
        }
    }
}

struct Pytanie {
    wynik: Mutex<Option<Result<Value, BladProby>>>,
    cv: Condvar,
}

pub(crate) struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<String, Arc<Pytanie>>>,
    next_q: Mutex<u64>,
}

impl Most {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            next_q: Mutex::new(0),
        })
    }

    pub(crate) fn wyslij(&self, wiadomosc: &Value) {
        let _guard = self.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let tekst = match serde_json::to_string(wiadomosc) {
            Ok(t) => t,
            Err(_) => return,
        };
        let mut wyjscie = std::io::stdout().lock();
        let _ = wyjscie.write_all(tekst.as_bytes());
        let _ = wyjscie.write_all(b"\n");
        let _ = wyjscie.flush();
    }

    pub(crate) fn odpowiedz_zadanie(
        &self,
        msg: &Value,
        wynik: Result<Value, BladProby>,
    ) {
        let id = msg.get("zadanie_id").cloned().unwrap_or(Value::Null);
        match wynik {
            Ok(wynik) => self.wyslij(&json!({
                "typ": "odpowiedz",
                "zadanie_id": id,
                "wynik": wynik,
            })),
            Err(e) => {
                let mut m = Map::new();
                m.insert("typ".to_owned(), Value::String("blad".to_owned()));
                m.insert("zadanie_id".to_owned(), id);
                m.insert("rodzaj".to_owned(), Value::String(e.rodzaj));
                m.insert("tekst".to_owned(), Value::String(e.tekst));
                if let Some(kod) = e.kod {
                    m.insert("kod".to_owned(), Value::String(kod));
                }
                if !e.dane.is_null() {
                    m.insert("dane".to_owned(), e.dane);
                }
                self.wyslij(&Value::Object(m));
            }
        }
    }

    pub(crate) fn zdarzenie(&self, op: &str, dane: Value) {
        let mut m = Map::new();
        m.insert("typ".to_owned(), Value::String("zdarzenie".to_owned()));
        m.insert("op".to_owned(), Value::String(op.to_owned()));
        if let Value::Object(extra) = dane {
            for (k, v) in extra {
                m.insert(k, v);
            }
        }
        self.wyslij(&Value::Object(m));
    }

    pub(crate) fn pytanie(&self, op: &str, dane: Value) -> Result<Value, BladProby> {
        let id = {
            let mut n = self.next_q.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            format!("q{}", *n)
        };
        let pytanie = Arc::new(Pytanie {
            wynik: Mutex::new(None),
            cv: Condvar::new(),
        });
        {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            mapa.insert(id.clone(), Arc::clone(&pytanie));
        }
        let mut m = Map::new();
        m.insert("typ".to_owned(), Value::String("pytanie".to_owned()));
        m.insert("id".to_owned(), Value::String(id.clone()));
        m.insert("op".to_owned(), Value::String(op.to_owned()));
        if let Value::Object(extra) = dane {
            for (k, v) in extra {
                m.insert(k, v);
            }
        }
        self.wyslij(&Value::Object(m));
        let mut slot = pytanie.wynik.lock().unwrap_or_else(|e| e.into_inner());
        let koniec = std::time::Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(wynik) = slot.take() {
                return wynik;
            }
            let zostalo = koniec.saturating_duration_since(std::time::Instant::now());
            if zostalo.is_zero() {
                drop(slot);
                let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
                mapa.remove(&id);
                return Err(BladProby::nowy(
                    "RuntimeError",
                    format!("brak odpowiedzi Pythona na pytanie {op}"),
                ));
            }
            let (g, _) = pytanie
                .cv
                .wait_timeout(slot, zostalo)
                .unwrap_or_else(|e| e.into_inner());
            slot = g;
        }
    }

    pub(crate) fn przyjmij_odpowiedz(&self, msg: &Value) {
        let Some(id) = msg.get("id").and_then(Value::as_str) else {
            return;
        };
        let pytanie = {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            mapa.remove(id)
        };
        let Some(pytanie) = pytanie else {
            return;
        };
        let wynik = if msg.get("typ").and_then(Value::as_str) == Some("blad") {
            Err(BladProby::nowy(
                msg.get("rodzaj")
                    .and_then(Value::as_str)
                    .unwrap_or("RuntimeError"),
                msg.get("tekst")
                    .and_then(Value::as_str)
                    .unwrap_or("błąd"),
            ))
        } else {
            Ok(msg.get("wynik").cloned().unwrap_or(Value::Null))
        };
        let mut slot = pytanie.wynik.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(wynik);
        pytanie.cv.notify_all();
    }
}
