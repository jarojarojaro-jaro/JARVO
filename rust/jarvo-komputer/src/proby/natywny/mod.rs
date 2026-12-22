//! Testowy styk Komputera natywnie (feature `proby`): protokół JSON Lines na stdin/stdout dla testów pytest.
//! Wszystkie operacje i stan są w prawdziwym Ruście (`crate::sterownik`, `crate::wejscie`, `crate::usluga`,
//! `crate::bramka`, `crate::zgoda`, `crate::wtyczka`); ten moduł przekazuje wywołania i dane wstrzyknięte w teście.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Map, Value};

pub(crate) mod bramka;
pub(crate) mod cdp;
pub(crate) mod realny;
pub(crate) mod sterownik;
pub(crate) mod usluga;
pub(crate) mod wejscie;
pub(crate) mod zgoda;

pub(crate) type Blad = (String, String);

pub(crate) fn blad_typu(tekst: impl Into<String>) -> Blad {
    ("TypeError".to_owned(), tekst.into())
}

pub(crate) fn blad_wartosci(tekst: impl Into<String>) -> Blad {
    ("ValueError".to_owned(), tekst.into())
}

pub(crate) fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| blad_typu(format!("brak tekstu {klucz}")))
}

pub(crate) fn tekst_opcjonalny<'a>(
    wiadomosc: &'a Value,
    klucz: &str,
) -> Result<Option<&'a str>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(blad_typu(format!("zły tekst {klucz}"))),
    }
}

pub(crate) fn liczba_u64(wiadomosc: &Value, klucz: &str) -> Result<u64, Blad> {
    let v = wiadomosc
        .get(klucz)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))?;
    if let Some(u) = v.as_u64() {
        return Ok(u);
    }
    if let Some(i) = v.as_i64() {
        return u64::try_from(i).map_err(|_| blad_wartosci("liczba poza zakresem"));
    }
    Err(blad_typu(format!("zła liczba {klucz}")))
}

pub(crate) fn liczba_i64(wiadomosc: &Value, klucz: &str) -> Result<i64, Blad> {
    let v = wiadomosc
        .get(klucz)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))?;
    if let Some(i) = v.as_i64() {
        return Ok(i);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).map_err(|_| blad_wartosci("liczba poza zakresem"));
    }
    if let Some(f) = v.as_f64() {
        if f.is_finite() {
            return Ok(f.trunc() as i64);
        }
    }
    Err(blad_typu(format!("zła liczba {klucz}")))
}

pub(crate) fn liczba_f64(wiadomosc: &Value, klucz: &str) -> Result<f64, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_f64)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))
}

pub(crate) fn liczba_f64_opcjonalna(
    wiadomosc: &Value,
    klucz: &str,
) -> Result<Option<f64>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .map(Some)
            .ok_or_else(|| blad_wartosci(format!("zła liczba {klucz}"))),
        Some(_) => Err(blad_typu(format!("zła liczba {klucz}"))),
    }
}

pub(crate) fn logiczna(wiadomosc: &Value, klucz: &str, domyslnie: bool) -> bool {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_bool)
        .unwrap_or(domyslnie)
}

pub(crate) fn prawda(v: &Value) -> bool {
    jarvo_rdzen::fundament::json::prawdziwa(v)
}

/// Blokada otoczenia dla prób, które podmieniają zmienne procesu (jak `proby/zgoda.rs`).
pub(crate) static OTOCZENIE: Mutex<()> = Mutex::new(());

pub(crate) fn z_otoczeniem<T>(env: Option<&Map<String, Value>>, f: impl FnOnce() -> T) -> T {
    let zapamietane: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> =
        std::env::vars_os().collect();
    // SAFETY: trzymamy blokadę OTOCZENIE (wołający trzyma ją wokół tej funkcji).
    unsafe {
        if let Some(mapa) = env {
            let klucze: Vec<std::ffi::OsString> =
                std::env::vars_os().map(|(k, _)| k).collect();
            for klucz in klucze {
                if !mapa.contains_key(klucz.to_string_lossy().as_ref()) {
                    std::env::remove_var(klucz);
                }
            }
            for (klucz, wartosc) in mapa {
                if let Some(tekst) = wartosc.as_str() {
                    std::env::set_var(klucz.as_str(), tekst);
                }
            }
        }
    }
    let wynik = f();
    // SAFETY: przywracamy dokładnie zapamiętane otoczenie.
    unsafe {
        let klucze: Vec<std::ffi::OsString> =
            std::env::vars_os().map(|(k, _)| k).collect();
        for klucz in klucze {
            std::env::remove_var(&klucz);
        }
        for (klucz, wartosc) in zapamietane {
            if let Some(wartosc) = wartosc {
                std::env::set_var(&klucz, wartosc);
            }
        }
    }
    wynik
}

pub(crate) struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<u64, SyncSender<Option<Value>>>>,
    nastepne_pytanie: AtomicU64,
    zamkniete: AtomicBool,
}

impl Most {
    pub(crate) fn nowy() -> Self {
        Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            nastepne_pytanie: AtomicU64::new(1),
            zamkniete: AtomicBool::new(false),
        }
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
        match odbiorca.recv_timeout(Duration::from_secs(60)) {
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
            if wiadomosc.get("blad").is_some() {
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

pub(crate) struct Stan {
    pub(crate) most: Arc<Most>,
    pub(crate) wejscia: Mutex<HashMap<u64, Arc<wejscie::WejscieTest>>>,
    pub(crate) serwery: Mutex<HashMap<u64, Vec<Arc<crate::kanaly::Serwer>>>>,
    pub(crate) sterowniki: Mutex<HashMap<u64, Arc<sterownik::SterownikProby>>>,
    pub(crate) realne: Mutex<HashMap<u64, Arc<crate::sterownik::Sterownik>>>,
    pub(crate) sesje_test: Mutex<HashMap<u64, wejscie::SesjaTest>>,
    pub(crate) uslugi: Mutex<HashMap<u64, Arc<usluga::UslugaTest>>>,
    pub(crate) nastepne_wejscie: AtomicU64,
    pub(crate) nastepne_sterownik: AtomicU64,
    pub(crate) nastepne_realny: AtomicU64,
    pub(crate) nastepne_usluga: AtomicU64,
    pub(crate) nastepne_sesja_tmp: AtomicU64,
}

impl Stan {
    fn nowy(most: Arc<Most>) -> Self {
        Self {
            most,
            wejscia: Mutex::new(HashMap::new()),
            serwery: Mutex::new(HashMap::new()),
            sterowniki: Mutex::new(HashMap::new()),
            realne: Mutex::new(HashMap::new()),
            sesje_test: Mutex::new(HashMap::new()),
            uslugi: Mutex::new(HashMap::new()),
            nastepne_wejscie: AtomicU64::new(1),
            nastepne_sterownik: AtomicU64::new(1),
            nastepne_realny: AtomicU64::new(1),
            nastepne_usluga: AtomicU64::new(1),
            nastepne_sesja_tmp: AtomicU64::new(1),
        }
    }
}

fn stale(stan: &Stan) -> Value {
    let _ = stan;
    let oknowe: Vec<Value> = crate::sterownik::OKNOWE
        .iter()
        .map(|s| Value::String((*s).to_owned()))
        .collect();
    json!({
        "CZEKANIE_WARUNKU_MAKS": crate::sterownik::CZEKANIE_WARUNKU_MAKS,
        "KARTA": crate::wejscie::KARTA,
        "DOKONCZENIE_PLATNOSCI_S": crate::zgoda::DOKONCZENIE_PLATNOSCI_S,
        "WAZNOSC_PLATNOSCI_S": crate::zgoda::WAZNOSC_PLATNOSCI_S,
        "OKNOWE": oknowe,
        "CUDZE_OKNO": crate::sterownik::CUDZE_OKNO,
        "PASEK": crate::sterownik::PASEK,
        "POSTOJ_PO": crate::usluga::POSTOJ_PO,
        "CO_ILE_FOKUS": crate::usluga::CO_ILE_FOKUS,
        "CISZA_SESJI": crate::usluga::CISZA_SESJI,
        "PORT_PANELU": crate::usluga::PORT_PANELU,
    })
}

fn obsluz_zadanie(op: &str, w: &Value, stan: &Arc<Stan>) -> Result<Value, Blad> {
    match op {
        "koniec" => Ok(Value::Null),
        "pid" => Ok(json!(std::process::id())),
        "czas" => Ok(json!(crate::sterownik::czas())),
        "stale" => Ok(stale(stan)),
        "wzor_grupy" => {
            let t = tekst(w, "tekst")?;
            Ok(Value::Bool(crate::wejscie::WZOR_GRUPY.is_match(t)))
        }
        _ => {
            if let Some(v) = zgoda::obsluz(op, w, stan)? {
                return Ok(v);
            }
            if let Some(v) = sterownik::obsluz(op, w, stan)? {
                return Ok(v);
            }
            if let Some(v) = realny::obsluz(op, w, stan)? {
                return Ok(v);
            }
            if let Some(v) = wejscie::obsluz(op, w, stan)? {
                return Ok(v);
            }
            if let Some(v) = usluga::obsluz(op, w, stan)? {
                return Ok(v);
            }
            if let Some(v) = bramka::obsluz(op, w, stan)? {
                return Ok(v);
            }
            Err(("ValueError".to_owned(), format!("nieznana operacja {op}")))
        }
    }
}

pub(crate) fn main() -> i32 {
    if std::env::var("JARVO_PROBA_NATYWNY_CDP").is_ok() {
        return cdp::main();
    }
    let most = Arc::new(Most::nowy());
    let stan = Arc::new(Stan::nowy(Arc::clone(&most)));
    let stdin = io::stdin();
    let mut linie = stdin.lock().lines();
    let mut watki = Vec::new();
    while let Some(linia) = linie.next() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        if linia.trim().is_empty() {
            continue;
        }
        let wiadomosc: Value = match serde_json::from_str(&linia) {
            Ok(w) => w,
            Err(_) => continue,
        };
        let typ = wiadomosc
            .get("typ")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match typ.as_str() {
            "odpowiedz" => most.przyjmij_odpowiedz(&wiadomosc),
            "zadanie" => {
                let id = wiadomosc.get("id").and_then(Value::as_u64).unwrap_or(0);
                let op = wiadomosc
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if op == "koniec" {
                    most.zamknij_pytania();
                    most.odpowiedz(id, Value::Null);
                    break;
                }
                let most_k = Arc::clone(&most);
                let stan_k = Arc::clone(&stan);
                let w_k = wiadomosc.clone();
                watki.push(thread::spawn(move || {
                    match obsluz_zadanie(&op, &w_k, &stan_k) {
                        Ok(wynik) => most_k.odpowiedz(id, wynik),
                        Err((rodzaj, tekst)) => most_k.blad(id, &rodzaj, &tekst),
                    }
                }));
            }
            _ => {}
        }
    }
    most.zamknij_pytania();
    for watek in watki {
        let _ = watek.join();
    }
    0
}

