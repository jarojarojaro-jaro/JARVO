//! Operacje wejścia natywnego w próbie: prawdziwe Wejscie, sesje MCP i most potoku.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use jarvo_rdzen::komputer_kanal::Strumien;
use serde_json::{json, Map, Value};

use super::most::BladProby;
use super::sciezki;
use super::Probe;
use crate::wejscie::{KluczEkranu, SesjaNatywna, Wejscie};

pub(crate) struct SesjaProby {
    pub(crate) sesja: Arc<SesjaNatywna>,
    pub(crate) klient: Arc<Strumien>,
    pub(crate) stop: Arc<AtomicBool>,
}


pub(crate) struct WejscieProby {
    pub(crate) wej: Arc<Wejscie>,
    pub(crate) katalog: PathBuf,
    pub(crate) kanban_link: PathBuf,
    pub(crate) kanban_puste: PathBuf,
    pub(crate) sesje: Mutex<HashMap<u64, Arc<SesjaProby>>>,
}

fn znajdz(probe: &Probe, msg: &Value) -> Result<Arc<WejscieProby>, BladProby> {
    let id = msg
        .get("wejscie_id")
        .and_then(crate::sterownik::jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak wejscie_id"))?;
    probe
        .wejscia
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma wejścia {id}")))
}

fn adres_gniazda(probe: &Probe, id: u64) -> String {
    #[cfg(unix)]
    {
        probe
            .root
            .join(format!("s{id}.sock"))
            .to_string_lossy()
            .to_string()
    }
    #[cfg(windows)]
    {
        let _ = probe;
        format!("\\\\.\\pipe\\jarvo-proba-cdp-{}-{id}", std::process::id())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (probe, id);
        String::new()
    }
}

pub(crate) fn nowy(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let katalog = msg
        .get("katalog_danych")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak katalogu danych"))?;
    let token = msg
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let id = probe.next_id();
    let kanban_puste = probe.root.join(format!("wejscie-{id}-kanban-puste"));
    sciezki::utworz_katalog(&kanban_puste)?;
    let kanban_link = probe.root.join(format!("wejscie-{id}-kanban"));
    sciezki::ustaw_katalog(&kanban_link, &kanban_puste)?;
    if let Some(sciezka) = msg
        .get("kanban")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let cel = PathBuf::from(sciezka);
        sciezki::utworz_katalog(&cel)?;
        sciezki::ustaw_katalog(&kanban_link, &cel)?;
    }
    let polecenie: Arc<dyn Fn(&str, &Value) -> Value + Send + Sync> =
        Arc::new(|_co: &str, _p: &Value| json!({"ok": false, "blad": "brak usługi"}));
    let wej = Wejscie::nowe(katalog.clone(), token, polecenie, Some(kanban_link.clone()));
    let wpis = WejscieProby {
        wej,
        katalog,
        kanban_link,
        kanban_puste,
        sesje: Mutex::new(HashMap::new()),
    };
    probe
        .wejscia
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(wpis));
    Ok(json!({"id": id}))
}

pub(crate) fn ustaw_sterownik(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let sterownik_id = msg.get("sterownik_id").and_then(crate::sterownik::jako_nr);
    let st = match sterownik_id {
        Some(id) => {
            let s = probe
                .sterowniki
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned()
                .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma sterownika {id}")))?;
            Some(Arc::clone(&s.st))
        }
        None => None,
    };
    w.wej.ustaw_sterownik(st);
    Ok(Value::Null)
}

pub(crate) fn ustaw_kanban(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let cel = match msg.get("sciezka").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(s) => {
            let p = PathBuf::from(s);
            sciezki::utworz_katalog(&p)?;
            p
        }
        None => w.kanban_puste.clone(),
    };
    sciezki::ustaw_katalog(&w.kanban_link, &cel)?;
    Ok(Value::Null)
}

pub(crate) fn sesja_nowa(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let id = probe.next_id();
    let adres = adres_gniazda(probe, id);
    let (tx, rx) = std::sync::mpsc::channel::<Strumien>();
    let tx = Arc::new(Mutex::new(tx));
    let tx2 = Arc::clone(&tx);
    let obsluga: Arc<dyn Fn(Strumien) + Send + Sync> = Arc::new(move |strumien| {
        if let Ok(tx) = tx2.lock() {
            let _ = tx.send(strumien);
        }
    });
    let serwer = crate::kanaly::Serwer::nowy(adres.clone(), obsluga, "proba");
    serwer
        .start()
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    let klient = jarvo_rdzen::komputer_kanal::polacz(&adres, 5.0, None, &mut || Ok(()))
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    let serw_strumien = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| BladProby::nowy("OSError", "kanał próby nie przyjął połączenia"))?;
    serwer.zamknij();
    let przed: HashSet<u64> = w.wej.sesje().iter().map(|s| s.numer()).collect();
    let wej2 = Arc::clone(&w.wej);
    let _ = std::thread::Builder::new()
        .name(format!("proba-sesja-{id}"))
        .spawn(move || {
            wej2.obsluz_cua(serw_strumien);
        })
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    let koniec = Instant::now() + Duration::from_secs(5);
    let mut znaleziona: Option<Arc<SesjaNatywna>> = None;
    while Instant::now() < koniec {
        if let Some(s) = w
            .wej
            .sesje()
            .into_iter()
            .find(|s| !przed.contains(&s.numer()))
        {
            znaleziona = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let Some(sesja) = znaleziona else {
        return Err(BladProby::nowy(
            "OSError",
            "nie utworzono sesji wejścia",
        ));
    };
    let numer = sesja.numer();
    let klucz = sesja.klucz_ekranu().to_python_string();
    let klient = Arc::new(klient);
    let stop = Arc::new(AtomicBool::new(false));
    let klient_p = Arc::clone(&klient);
    let stop_p = Arc::clone(&stop);
    let most = Arc::clone(&probe.most);
    let _ = std::thread::Builder::new()
        .name(format!("proba-sesja-{numer}-wyjscie"))
        .spawn(move || {
            let _ = klient_p.ustaw_timeout(Some(0.2));
            while !stop_p.load(Ordering::SeqCst) {
                match klient_p.recv(65536, &mut || Ok(())) {
                    Ok(dane) if dane.is_empty() => break,
                    Ok(dane) => {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&dane);
                        most.zdarzenie(
                            "sesja_wyjscie",
                            json!({"sesja_id": numer, "dane": b64}),
                        );
                    }
                    Err(_) => {
                        if stop_p.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        });
    let wpis = Arc::new(SesjaProby {
        sesja,
        klient,
        stop,
    });
    w.sesje
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(numer, wpis);
    Ok(json!({
        "sesja_id": numer,
        "numer": numer,
        "klucz_ekranu": klucz,
    }))
}

fn znajdz_sesje(w: &WejscieProby, msg: &Value) -> Result<Arc<SesjaProby>, BladProby> {
    let id = msg
        .get("sesja_id")
        .and_then(crate::sterownik::jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak sesja_id"))?;
    w.sesje
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma sesji {id}")))
}

pub(crate) fn sesja_dane(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let s = znajdz_sesje(&w, msg)?;
    let dane = msg.get("dane").and_then(Value::as_str).unwrap_or("");
    let bajty = base64::engine::general_purpose::STANDARD
        .decode(dane.as_bytes())
        .map_err(|e| BladProby::nowy("ValueError", e.to_string()))?;
    s.klient
        .sendall(&bajty, &mut || Ok(()))
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    Ok(Value::Null)
}

pub(crate) fn sesja_klucz(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let s = znajdz_sesje(&w, msg)?;
    Ok(Value::String(s.sesja.klucz_ekranu().to_python_string()))
}

pub(crate) fn sesja_zamknij(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let id = msg
        .get("sesja_id")
        .and_then(crate::sterownik::jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak sesja_id"))?;
    let s = {
        let mut mapa = w.sesje.lock().unwrap_or_else(|e| e.into_inner());
        mapa.remove(&id)
    };
    let Some(s) = s else {
        return Ok(Value::Null);
    };
    s.stop.store(true, Ordering::SeqCst);
    s.klient.zamknij();
    let koniec = Instant::now() + Duration::from_secs(2);
    while Instant::now() < koniec
        && w.wej.sesje().iter().any(|x| x.numer() == id)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    if w.wej.sesje().iter().any(|x| x.numer() == id) {
        s.sesja.zamknij();
    }
    Ok(Value::Null)
}

pub(crate) fn dziennik(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let odp = w
        .wej
        .polecenie(&json!({"polecenie": "dziennik", "n": 200}), None)
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    Ok(odp.get("wpisy").cloned().unwrap_or_else(|| json!([])))
}

pub(crate) fn polecenie(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let p = msg.get("polecenie").cloned().unwrap_or_else(|| json!({}));
    let pid = msg
        .get("pid")
        .and_then(crate::sterownik::jako_i64_val)
        .and_then(|v| i32::try_from(v).ok());
    w.wej
        .polecenie(&p, pid)
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))
}

pub(crate) fn platnosci(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let plik = w.katalog.join("platnosci.json");
    let dane = match std::fs::read(&plik) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!([])),
        Err(e) => return Err(BladProby::nowy("OSError", e.to_string())),
    };
    let tekst = String::from_utf8(dane)
        .map_err(|_| BladProby::nowy("ValueError", "Niepoprawny JSON"))?;
    let tekst = jarvo_rdzen::przenosne::nowe_linie(&tekst);
    let wartosc = crate::zgoda::parsuj_json_python(&tekst).map_err(BladProby::z_zgody)?;
    let Value::Array(lista) = wartosc else {
        return Err(BladProby::nowy(
            "ValueError",
            "Niepoprawna historia prób płatności",
        ));
    };
    let mut wynik = Vec::with_capacity(lista.len());
    for wpis in lista {
        let Some(mapa) = wpis.as_object() else {
            return Err(BladProby::nowy(
                "ValueError",
                "Niepoprawna historia prób płatności",
            ));
        };
        let t_ok = match mapa.get("t") {
            Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f > 0.0 && f < 1e12),
            _ => false,
        };
        let strona_ok = matches!(mapa.get("strona"), Some(Value::String(s)) if !s.is_empty());
        let tytul_ok = matches!(mapa.get("tytul"), Some(Value::String(_)));
        let stan_ok = match mapa.get("stan") {
            None => true,
            Some(Value::String(s)) => s == "wynik_nieznany",
            Some(_) => false,
        };
        if !(t_ok && strona_ok && tytul_ok && stan_ok) {
            return Err(BladProby::nowy(
                "ValueError",
                "Niepoprawna historia prób płatności",
            ));
        }
        wynik.push(Value::Object(mapa.clone()));
    }
    Ok(Value::Array(wynik))
}

pub(crate) fn zapisz_platnosc(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let strona = msg.get("strona").and_then(Value::as_str).unwrap_or("");
    let tytul = msg.get("tytul").and_then(Value::as_str).unwrap_or("");
    let karta = msg.get("karta").and_then(Value::as_str).unwrap_or("");
    let z_sejfu = msg
        .get("z_sejfu")
        .map(crate::sterownik::prawda)
        .unwrap_or(false);
    let zadanie = msg.get("zadanie").and_then(Value::as_str).unwrap_or("");
    let zgoda: Option<Map<String, Value>> = msg
        .get("zgoda")
        .and_then(Value::as_object)
        .cloned();
    let polecenie = msg
        .get("polecenie")
        .and_then(Value::as_str)
        .map(str::to_owned);
    w.wej
        .zapisz_platnosc(
            strona,
            tytul,
            karta,
            z_sejfu,
            zadanie,
            zgoda.as_ref(),
            polecenie.as_deref(),
        )
        .map_err(BladProby::z_zgody)?;
    Ok(Value::Null)
}

fn klucz_z_napisu(s: &str) -> Option<KluczEkranu> {
    let t = s.trim();
    if let Ok(n) = t.parse::<u64>() {
        return Some(KluczEkranu::Sesja(n));
    }
    let inner = t.strip_prefix('(')?.strip_suffix(')')?;
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    let mut czesci: Vec<Option<String>> = Vec::new();
    while i < chars.len() {
        while i < chars.len() && (chars[i] == ',' || chars[i].is_whitespace()) {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '\'' || chars[i] == '"' {
            let q = chars[i];
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            czesci.push(Some(s));
        } else {
            let start = i;
            while i < chars.len() && chars[i] != ',' {
                i += 1;
            }
            let tok: String = chars[start..i].iter().collect();
            let tok = tok.trim();
            if tok == "None" {
                czesci.push(None);
            } else {
                czesci.push(Some(tok.to_owned()));
            }
        }
    }
    if czesci.len() >= 4 && czesci[0].as_deref() == Some("grupa") {
        return Some(KluczEkranu::Grupa {
            grupa: czesci[1].clone()?,
            karta: czesci[2].clone(),
            rozmowa: czesci[3].clone(),
        });
    }
    None
}

fn klucz_z_value(v: &Value) -> Option<KluczEkranu> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_u64().map(KluczEkranu::Sesja),
        Value::String(s) => klucz_z_napisu(s),
        Value::Array(a) if a.len() >= 4 && a[0].as_str() == Some("grupa") => {
            Some(KluczEkranu::Grupa {
                grupa: a[1].as_str()?.to_owned(),
                karta: a[2].as_str().map(str::to_owned),
                rozmowa: a[3].as_str().map(str::to_owned),
            })
        }
        Value::Object(m) => {
            if let Some(n) = m.get("sesja").and_then(crate::sterownik::jako_nr) {
                return Some(KluczEkranu::Sesja(n));
            }
            let grupa = m.get("grupa")?.as_str()?.to_owned();
            Some(KluczEkranu::Grupa {
                grupa,
                karta: m.get("karta").and_then(Value::as_str).map(str::to_owned),
                rozmowa: m.get("rozmowa").and_then(Value::as_str).map(str::to_owned),
            })
        }
        _ => None,
    }
}

pub(crate) fn karta_bez_klikania(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let klucz = msg.get("klucz").and_then(klucz_z_value);
    let nr = msg.get("nr").and_then(crate::sterownik::jako_nr);
    let adres = msg.get("adres").and_then(Value::as_str).unwrap_or("");
    Ok(Value::Bool(
        w.wej.karta_bez_klikania(klucz.as_ref(), nr, adres),
    ))
}

pub(crate) fn zamknij(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let w = znajdz(probe, msg)?;
    let sesje: Vec<Arc<SesjaProby>> = {
        let mut mapa = w.sesje.lock().unwrap_or_else(|e| e.into_inner());
        mapa.drain().map(|(_, v)| v).collect()
    };
    for s in sesje {
        s.stop.store(true, Ordering::SeqCst);
        s.klient.zamknij();
    }
    w.wej.zamknij_sesje();
    Ok(Value::Null)
}
