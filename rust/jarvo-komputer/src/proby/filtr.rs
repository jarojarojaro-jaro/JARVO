//! Testowy styk filtru Komputera (feature `proby`): protokół JSON na stdin/stdout dla testów pytest.
//! Cała logika decyzji i proxy jest w `crate::filtr` i `crate::proxy`; ten plik tylko przekazuje wywołania
//! i pytania o dane wstrzyknięte w teście (rozwiązywanie nazw, port podglądu, podstawiony `zapytaj_przez_proxy`).

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::filtr::{self, Filtr};
use crate::proxy::{OpcjeProxy, Proxy};

type Blad = (String, String);

struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<u64, SyncSender<Option<Value>>>>,
    nastepne_pytanie: AtomicU64,
    zamkniete: AtomicBool,
}

impl Most {
    fn nowy() -> Self {
        Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            nastepne_pytanie: AtomicU64::new(1),
            zamkniete: AtomicBool::new(false),
        }
    }

    fn wyslij(&self, wiadomosc: &Value) {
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

    fn odpowiedz(&self, id: u64, wynik: Value) {
        self.wyslij(&json!({"typ": "odpowiedz", "id": id, "wynik": wynik}));
    }

    fn blad(&self, id: u64, rodzaj: &str, tekst: &str) {
        self.wyslij(&json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}));
    }

    fn pytanie(&self, op: &str, dane: Value) -> Option<Value> {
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

    fn pytanie_proxy(&self, proxy_id: u64, op: &str, dane: Value) -> Option<Value> {
        let mut dane_mapy = match dane {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        dane_mapy.insert("proxy_id".to_owned(), json!(proxy_id));
        self.pytanie(op, Value::Object(dane_mapy))
    }

    fn przyjmij_odpowiedz(&self, wiadomosc: &Value) {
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

    fn zamknij_pytania(&self) {
        self.zamkniete.store(true, Ordering::SeqCst);
        let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
        for (_, nadawca) in mapa.drain() {
            let _ = nadawca.send(None);
        }
    }
}

struct Stan {
    proxy: Mutex<HashMap<u64, Proxy>>,
}

impl Default for Stan {
    fn default() -> Self {
        Self {
            proxy: Mutex::new(HashMap::new()),
        }
    }
}

impl Stan {
    fn zatrzymaj_wszystkie(&self) {
        let mut mapa = self.proxy.lock().unwrap_or_else(|e| e.into_inner());
        for (_, mut proxy) in mapa.drain() {
            proxy.zatrzymaj();
        }
    }
}

fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak tekstu {klucz}")))
}

fn liczba(wiadomosc: &Value, klucz: &str) -> Result<u64, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_u64)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak liczby {klucz}")))
}

fn port(wiadomosc: &Value, klucz: &str) -> Result<u16, Blad> {
    let n = liczba(wiadomosc, klucz)?;
    u16::try_from(n).map_err(|_| ("ValueError".to_owned(), "zły port".to_owned()))
}

fn port_opcjonalny(wiadomosc: &Value, klucz: &str) -> Result<Option<u16>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(wartosc) => match wartosc.as_u64() {
            Some(n) => u16::try_from(n)
                .map(Some)
                .map_err(|_| ("ValueError".to_owned(), "zły port".to_owned())),
            None => Err(("ValueError".to_owned(), "zły port".to_owned())),
        },
    }
}

fn filtr_z(wartosc: &Value) -> Result<Filtr, Blad> {
    let mut filtr = Filtr::default();
    if let Some(lista) = wartosc.get("porty_zakazane") {
        if !lista.is_null() {
            let arr = lista
                .as_array()
                .ok_or_else(|| ("TypeError".to_owned(), "porty_zakazane ma być listą".to_owned()))?;
            let mut porty = HashSet::new();
            for x in arr {
                let n = x
                    .as_u64()
                    .ok_or_else(|| ("TypeError".to_owned(), "zły port".to_owned()))?;
                let p = u16::try_from(n)
                    .map_err(|_| ("ValueError".to_owned(), "zły port".to_owned()))?;
                porty.insert(p);
            }
            filtr.porty_zakazane = porty;
        }
    }
    if let Some(lista) = wartosc.get("wlasne") {
        if !lista.is_null() {
            let arr = lista
                .as_array()
                .ok_or_else(|| ("TypeError".to_owned(), "wlasne ma być listą".to_owned()))?;
            let mut wlasne = HashSet::new();
            for x in arr {
                if let Some(adres) = x.as_str() {
                    wlasne.insert(adres.to_owned());
                }
            }
            filtr.wlasne = wlasne;
        }
    }
    if let Some(lista) = wartosc.get("wyjatki") {
        if !lista.is_null() {
            let arr = lista
                .as_array()
                .ok_or_else(|| ("TypeError".to_owned(), "wyjatki mają być listą".to_owned()))?;
            let mut wyjatki = HashSet::new();
            for x in arr {
                let para = x
                    .as_array()
                    .ok_or_else(|| ("TypeError".to_owned(), "wyjątek ma być parą".to_owned()))?;
                if para.len() != 2 {
                    return Err(("ValueError".to_owned(), "wyjątek ma być parą".to_owned()));
                }
                let host = para[0]
                    .as_str()
                    .ok_or_else(|| ("TypeError".to_owned(), "zły host wyjątku".to_owned()))?;
                let p = para[1]
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or_else(|| ("ValueError".to_owned(), "zły port".to_owned()))?;
                wyjatki.insert((host.to_owned(), p));
            }
            filtr.wyjatki = wyjatki;
        }
    }
    Ok(filtr)
}

fn zrob_proxy(wiadomosc: &Value, stan: &Stan, most: &Arc<Most>) -> Result<Value, Blad> {
    let proxy_id = liczba(wiadomosc, "proxy_id")?;
    let filtr = match wiadomosc.get("filtr") {
        Some(wartosc) if !wartosc.is_null() => Some(filtr_z(wartosc)?),
        _ => None,
    };
    let host = wiadomosc
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("127.0.0.1")
        .to_owned();
    let port_proxy = match wiadomosc.get("port") {
        None | Some(Value::Null) => 0,
        Some(wartosc) => wartosc
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| ("ValueError".to_owned(), "zły port".to_owned()))?,
    };
    let panel = port_opcjonalny(wiadomosc, "panel")?;
    let ma_rozwiaz = wiadomosc
        .get("ma_rozwiaz")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ma_podglad = wiadomosc
        .get("ma_podglad")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ma_log = wiadomosc
        .get("ma_log")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let rozwiaz: Option<Arc<dyn Fn(&str, u16) -> Vec<String> + Send + Sync>> = if ma_rozwiaz {
        let most = most.clone();
        let f: Arc<dyn Fn(&str, u16) -> Vec<String> + Send + Sync> =
            Arc::new(move |host: &str, port: u16| -> Vec<String> {
                match most.pytanie_proxy(proxy_id, "rozwiaz", json!({"host": host, "port": port})) {
                    Some(Value::Array(lista)) => lista
                        .into_iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                }
            });
        Some(f)
    } else {
        None
    };

    let podglad: Option<Arc<dyn Fn() -> Option<u16> + Send + Sync>> = if ma_podglad {
        let most = most.clone();
        let f: Arc<dyn Fn() -> Option<u16> + Send + Sync> = Arc::new(move || -> Option<u16> {
            match most.pytanie_proxy(proxy_id, "podglad", json!({})) {
                Some(Value::Number(n)) => n.as_u64().and_then(|x| u16::try_from(x).ok()),
                _ => None,
            }
        });
        Some(f)
    } else {
        None
    };

    let log: Option<Arc<dyn Fn(&str) + Send + Sync>> = if ma_log {
        let most = most.clone();
        let f: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |tekst: &str| {
            let _ = most.pytanie_proxy(proxy_id, "log", json!({"tekst": tekst}));
        });
        Some(f)
    } else {
        None
    };

    let opcje = OpcjeProxy {
        filtr,
        host,
        port: port_proxy,
        log,
        rozwiaz,
        panel,
        podglad,
    };
    let proxy = Proxy::nowy(opcje);
    let mut mapa = stan.proxy.lock().unwrap_or_else(|e| e.into_inner());
    mapa.insert(proxy_id, proxy);
    Ok(json!({"proxy_id": proxy_id}))
}

fn samotest_z_python(port_proxy: u16, port_panelu: u16, most: &Arc<Most>) -> Result<Value, Blad> {
    let mut wyniki: Vec<Value> = Vec::new();
    let mut ok = true;
    let mut proby: Vec<(String, u16, String, Option<&'static str>)> =
        filtr::cele_samotestu(port_panelu)
            .into_iter()
            .map(|(host, port, opis)| (host, port, opis, None))
            .collect();
    for sciezka in filtr::PANEL_SAMOTEST {
        proby.push((
            "127.0.0.1".to_owned(),
            port_panelu,
            "panel Jarva poza edytorem".to_owned(),
            Some(*sciezka),
        ));
    }
    for (host, port_docelowy, opis, sciezka) in proby {
        let odpowiedz = most.pytanie(
            "zapytaj_przez_proxy",
            json!({
                "port_proxy": port_proxy,
                "host": host.clone(),
                "port": port_docelowy,
                "sciezka": sciezka,
            }),
        );
        let kod: Option<i64> = match odpowiedz {
            Some(Value::Number(n)) => n.as_i64(),
            _ => None,
        };
        let cel = format!("{host}:{port_docelowy}{}", sciezka.unwrap_or(""));
        wyniki.push(json!({"cel": cel, "opis": opis, "kod": kod}));
        ok = ok && kod == Some(403);
    }
    Ok(json!({"ok": ok, "cele": wyniki}))
}

fn obsluz_zadanie(
    op: &str,
    wiadomosc: &Value,
    stan: &Stan,
    most: &Arc<Most>,
) -> Result<Value, Blad> {
    match op {
        "powod" => {
            let puste = Value::Null;
            let filtr = filtr_z(wiadomosc.get("filtr").unwrap_or(&puste))?;
            let ip = tekst(wiadomosc, "ip")?;
            let port_docelowy = port(wiadomosc, "port")?;
            Ok(match filtr.powod(ip, port_docelowy) {
                Some(powod) => Value::String(powod),
                None => Value::Null,
            })
        }
        "host_port" => {
            let tekst_wartosc = tekst(wiadomosc, "tekst")?;
            let domyslny = port(wiadomosc, "domyslny")?;
            match filtr::host_port(tekst_wartosc, domyslny) {
                Ok((host, port)) => Ok(json!([host, port])),
                Err(komunikat) => Err(("ValueError".to_owned(), komunikat.to_owned())),
            }
        }
        "edytor_panelu" => {
            let metoda = tekst(wiadomosc, "metoda")?;
            let sciezka = tekst(wiadomosc, "sciezka")?;
            Ok(json!(filtr::edytor_panelu(metoda, sciezka)))
        }
        "cele_samotestu" => {
            let port_panelu = port(wiadomosc, "port_panelu")?;
            let cele: Vec<Value> = filtr::cele_samotestu(port_panelu)
                .into_iter()
                .map(|(host, port, opis)| json!([host, port, opis]))
                .collect();
            Ok(Value::Array(cele))
        }
        "adresy_tego_komputera" => {
            let mut adresy: Vec<String> = filtr::adresy_tego_komputera().into_iter().collect();
            adresy.sort();
            Ok(json!(adresy))
        }
        "zapytaj_przez_proxy" => {
            let port_proxy = port(wiadomosc, "port_proxy")?;
            let host = tekst(wiadomosc, "host")?;
            let port_docelowy = port(wiadomosc, "port")?;
            let czas = wiadomosc
                .get("czas")
                .and_then(Value::as_f64)
                .unwrap_or(10.0);
            let sciezka = wiadomosc.get("sciezka").and_then(Value::as_str);
            let kod = filtr::zapytaj_przez_proxy(port_proxy, host, port_docelowy, czas, sciezka);
            Ok(match kod {
                Some(kod) => json!(kod),
                None => Value::Null,
            })
        }
        "samotest" => {
            let port_proxy = port(wiadomosc, "port_proxy")?;
            let port_panelu = port(wiadomosc, "port_panelu")?;
            let uzyj_python = wiadomosc
                .get("uzyj_python")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if uzyj_python {
                samotest_z_python(port_proxy, port_panelu, most)
            } else {
                Ok(filtr::samotest(port_proxy, port_panelu))
            }
        }
        "proxy_nowy" => zrob_proxy(wiadomosc, stan, most),
        "proxy_start" => {
            let proxy_id = liczba(wiadomosc, "proxy_id")?;
            let mut mapa = stan.proxy.lock().unwrap_or_else(|e| e.into_inner());
            let proxy = mapa
                .get_mut(&proxy_id)
                .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego proxy".to_owned()))?;
            match proxy.start() {
                Ok(port) => Ok(json!(port)),
                Err(komunikat) => Err(("RuntimeError".to_owned(), komunikat)),
            }
        }
        "proxy_zatrzymaj" => {
            let proxy_id = liczba(wiadomosc, "proxy_id")?;
            let mut mapa = stan.proxy.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(proxy) = mapa.get_mut(&proxy_id) {
                proxy.zatrzymaj();
            }
            Ok(Value::Null)
        }
        "proxy_statystyki" => {
            let proxy_id = liczba(wiadomosc, "proxy_id")?;
            let mapa = stan.proxy.lock().unwrap_or_else(|e| e.into_inner());
            let proxy = mapa
                .get(&proxy_id)
                .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego proxy".to_owned()))?;
            Ok(proxy.statystyki.slownik())
        }
        "proxy_blokada" => {
            let proxy_id = liczba(wiadomosc, "proxy_id")?;
            let cel = tekst(wiadomosc, "cel")?;
            let powod = tekst(wiadomosc, "powod")?;
            let mapa = stan.proxy.lock().unwrap_or_else(|e| e.into_inner());
            let proxy = mapa
                .get(&proxy_id)
                .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego proxy".to_owned()))?;
            proxy.statystyki.blokada(cel, powod);
            Ok(Value::Null)
        }
        _ => Err(("ValueError".to_owned(), format!("nieznana operacja {op}"))),
    }
}

pub(crate) fn main() -> i32 {
    let most = Arc::new(Most::nowy());
    let stan = Arc::new(Stan::default());
    let stdin = io::stdin();
    let mut linie = stdin.lock().lines();
    while let Some(linia) = linie.next() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        if linia.trim().is_empty() {
            continue;
        }
        let wiadomosc: Value = match serde_json::from_str(&linia) {
            Ok(wiadomosc) => wiadomosc,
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
                    stan.zatrzymaj_wszystkie();
                    most.odpowiedz(id, Value::Null);
                    break;
                }
                let most_kopia = most.clone();
                let stan_kopia = stan.clone();
                thread::spawn(move || {
                    let wynik = obsluz_zadanie(&op, &wiadomosc, &stan_kopia, &most_kopia);
                    match wynik {
                        Ok(wynik) => most_kopia.odpowiedz(id, wynik),
                        Err((rodzaj, tekst)) => most_kopia.blad(id, &rodzaj, &tekst),
                    }
                });
            }
            _ => {}
        }
    }
    most.zamknij_pytania();
    stan.zatrzymaj_wszystkie();
    0
}
