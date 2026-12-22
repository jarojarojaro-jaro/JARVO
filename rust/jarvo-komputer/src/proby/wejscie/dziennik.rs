//! Dziennik decyzji próby starego wejścia: ten sam format i obrót co `infra/komputer/wejscie.py` (`Dziennik`).

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::wejscie::{MAKS_DZIENNIK, log, zamek};

pub(crate) struct DziennikProb {
    sciezka: PathBuf,
    ostatnie: Mutex<VecDeque<Value>>,
}

impl DziennikProb {
    pub(crate) fn nowy(sciezka: PathBuf) -> Self {
        if let Some(parent) = sciezka.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut ostatnie: VecDeque<Value> = VecDeque::with_capacity(200);
        if let Ok(tresc) = std::fs::read_to_string(&sciezka) {
            let linie: Vec<&str> = tresc.lines().collect();
            let start = linie.len().saturating_sub(200);
            for linia in &linie[start..] {
                if let Ok(wpis) = serde_json::from_str::<Value>(linia) {
                    ostatnie.push_back(wpis);
                }
            }
        }
        Self {
            sciezka,
            ostatnie: Mutex::new(ostatnie),
        }
    }

    pub(crate) fn ostatnie(&self) -> Vec<Value> {
        zamek(&self.ostatnie).iter().cloned().collect()
    }

    pub(crate) fn zapisz(&self, wpis: Value) {
        let t = format!("{}", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00"));
        let mut mapa = Map::new();
        mapa.insert("t".to_owned(), Value::String(t));
        if let Value::Object(obj) = wpis {
            for (k, v) in obj {
                mapa.insert(k, v);
            }
        }
        let wpis = Value::Object(mapa);
        {
            let mut ostatnie = zamek(&self.ostatnie);
            ostatnie.push_back(wpis.clone());
            while ostatnie.len() > 200 {
                ostatnie.pop_front();
            }
        }
        let wynik = (|| -> std::io::Result<()> {
            if let Ok(meta) = std::fs::metadata(&self.sciezka) {
                if meta.len() > MAKS_DZIENNIK as u64 {
                    let nazwa = self
                        .sciezka
                        .file_name()
                        .map(|n| {
                            let mut n = n.to_os_string();
                            n.push(".1");
                            n
                        })
                        .unwrap_or_else(|| std::ffi::OsString::from("dziennik.jsonl.1"));
                    let nowa = self.sciezka.with_file_name(nazwa);
                    let _ = jarvo_rdzen::przenosne::zamien(&self.sciezka, &nowa);
                }
            }
            let json = jarvo_rdzen::fundament::json::dumps(&wpis, false, false, None);
            let linia = if cfg!(windows) {
                format!("{json}\r\n")
            } else {
                format!("{json}\n")
            };
            let mut plik = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.sciezka)?;
            plik.write_all(linia.as_bytes())?;
            Ok(())
        })();
        if let Err(e) = wynik {
            log(&format!("dziennik: {e}"));
        }
    }
}
