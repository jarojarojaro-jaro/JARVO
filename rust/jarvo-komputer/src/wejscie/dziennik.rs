use super::*;
use std::io::Write;

/// Dziennik decyzji (`<dane>/jarvo/komputer/dziennik.jsonl`, 2 MB i jedna kopia), ten sam format co w kontenerze.
pub(crate) struct DziennikNatywny {
    sciezka: PathBuf,
    ostatnie: Mutex<VecDeque<Value>>,
    /// Rotacja i dopisanie to jedna całość: drugi wątek w środku przeniósłby świeży plik na dopiero co zapisaną kopię.
    plik: Mutex<()>,
}

impl DziennikNatywny {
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
            plik: Mutex::default(),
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
        let _plik = zamek(&self.plik);
        let wynik = (|| -> std::io::Result<()> {
            if let Ok(meta) = std::fs::metadata(&self.sciezka)
                && meta.len() > MAKS_DZIENNIK as u64
            {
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
                let _ = jarvo_fundament::przenosne::zamien(&self.sciezka, &nowa);
            }
            let json = jarvo_fundament::json::dumps(&wpis, false, false, None);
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

#[cfg(test)]
mod testy {
    use super::*;

    /// Wpisy wielu wątków przy przepełnionym pliku: jedna rotacja, a w pliku i jego kopii są wszystkie.
    #[test]
    fn rotacja_przy_wielu_watkach_nie_gubi_wpisow() {
        const WATKI: usize = 8;
        const RAZEM: usize = 5;
        for runda in 0..20 {
            let katalog = jarvo_fundament::testowe::Katalog::nowy();
            let sciezka = katalog.sciezka().join("dziennik.jsonl");
            let stary = format!("{{\"stary\":\"{}\"}}\n", "x".repeat(MAKS_DZIENNIK));
            std::fs::write(&sciezka, &stary).unwrap();
            let dziennik = DziennikNatywny::nowy(sciezka.clone());
            let bariera = std::sync::Barrier::new(WATKI);
            std::thread::scope(|s| {
                for watek in 0..WATKI {
                    let (dziennik, bariera) = (&dziennik, &bariera);
                    s.spawn(move || {
                        bariera.wait();
                        for n in 0..RAZEM {
                            dziennik.zapisz(json!({"wpis": format!("{watek}-{n}")}));
                        }
                    });
                }
            });
            let kopia = std::fs::read_to_string(katalog.sciezka().join("dziennik.jsonl.1")).unwrap();
            assert_eq!(kopia.len(), stary.len(), "runda {runda}: kopia nadpisana");
            let nowy = std::fs::read_to_string(&sciezka).unwrap();
            let wpisy: std::collections::HashSet<String> = nowy
                .lines()
                .map(|l| {
                    serde_json::from_str::<Value>(l).unwrap()["wpis"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect();
            assert_eq!(wpisy.len(), WATKI * RAZEM, "runda {runda}: brakuje wpisów");
        }
    }
}
