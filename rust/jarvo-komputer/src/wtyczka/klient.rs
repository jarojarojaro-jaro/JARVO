//! Klient MCP rozmowy z bramką Komputera: proces `bramka mcp` na sesję, JSON Lines, timeouty i sprzątanie.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jarvo_rdzen::fundament::json::dumps;
use serde_json::{Map, Value};

use super::ekran::Env;
use super::kanal;
use super::stale::*;

#[derive(Debug)]
pub(crate) struct DaneKlienta {
    pub(crate) migawka: Option<Value>,
    pub(crate) poczta_3ds: Option<(Value, Value, Instant)>,
    pub(crate) elementy: HashMap<i64, Value>,
    pub(crate) adres: String,
    pub(crate) nagranie: Vec<Value>,
    pub(crate) naprawa: Option<Value>,
}

#[derive(Debug)]
struct Odpowiedzi {
    mapa: HashMap<i64, Value>,
    koniec: bool,
}

#[derive(Debug)]
struct Dziecko {
    proces: Child,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    stderr_watek: Option<JoinHandle<()>>,
}

pub(crate) struct Klient {
    stdin: Mutex<Option<ChildStdin>>,
    dziecko: Mutex<Dziecko>,
    odp: Arc<Mutex<Odpowiedzi>>,
    cv: Arc<Condvar>,
    pub(crate) dane: Mutex<DaneKlienta>,
    pub(crate) ostatnio: Mutex<Instant>,
    n: AtomicU64,
    pub(crate) lock: Mutex<()>,
}

fn id_na_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 {
                    Some(f as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn format_0f(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    let r = x.round_ties_even();
    if r == 0.0 && x.is_sign_negative() {
        "-0".to_owned()
    } else {
        format!("{r:.0}")
    }
}

fn blad_rpc(tekst: &str) -> Value {
    let mut struktura = Map::new();
    struktura.insert("ok".to_owned(), Value::Bool(false));
    struktura.insert("code".to_owned(), Value::String("rpc".to_owned()));
    struktura.insert("message".to_owned(), Value::String(tekst.to_owned()));
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String("text".to_owned()));
    element.insert("text".to_owned(), Value::String(tekst.to_owned()));
    let mut mapa = Map::new();
    mapa.insert("isError".to_owned(), Value::Bool(true));
    mapa.insert("content".to_owned(), Value::Array(vec![Value::Object(element)]));
    mapa.insert(
        "structuredContent".to_owned(),
        Value::Object(struktura),
    );
    Value::Object(mapa)
}

impl Klient {
    pub(crate) fn nowy(polecenie: &[String], rozmowa: &str, env: &Env) -> Result<Arc<Klient>, BladW> {
        let Some(program) = polecenie.first() else {
            return Err(BladW::Os("list index out of range".to_owned()));
        };
        let mut cmd = Command::new(program);
        cmd.args(&polecenie[1..]);
        env.ustaw_dziecko(&mut cmd, Some(rozmowa));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut proces = cmd
            .spawn()
            .map_err(|e| BladW::Os(tekst_bledu_os(e, Path::new(program))))?;
        let Some(stdin) = proces.stdin.take() else {
            return Err(BladW::Os("brak potoku wejścia procesu".to_owned()));
        };
        let Some(stdout) = proces.stdout.take() else {
            return Err(BladW::Os("brak potoku wyjścia procesu".to_owned()));
        };
        let Some(stderr) = proces.stderr.take() else {
            return Err(BladW::Os("brak potoku błędów procesu".to_owned()));
        };

        let stderr_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
        let buf_stderr = Arc::clone(&stderr_buf);
        let stderr_watek = thread::Builder::new()
            .name("jarvo-komputer-stderr".to_owned())
            .spawn(move || {
                let mut r = stderr;
                let mut bufor = [0u8; 8192];
                loop {
                    match r.read(&mut bufor) {
                        Ok(0) => break,
                        Ok(n) => {
                            let mut g = buf_stderr.lock().unwrap_or_else(|e| e.into_inner());
                            g.extend_from_slice(&bufor[..n]);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .ok();

        let odp = Arc::new(Mutex::new(Odpowiedzi {
            mapa: HashMap::new(),
            koniec: false,
        }));
        let cv = Arc::new(Condvar::new());
        let odp_czytnik = Arc::clone(&odp);
        let cv_czytnik = Arc::clone(&cv);
        let _ = thread::Builder::new()
            .name("jarvo-komputer-mcp".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut linia: Vec<u8> = Vec::new();
                loop {
                    linia.clear();
                    match reader.read_until(b'\n', &mut linia) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                    let dane: &[u8] = &linia;
                    let dane = dane.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(dane);
                    let Ok(msg) = serde_json::from_slice::<Value>(dane) else {
                        continue;
                    };
                    let Some(obj) = msg.as_object() else {
                        continue;
                    };
                    let Some(idv) = obj.get("id") else {
                        continue;
                    };
                    let Some(id) = id_na_i64(idv) else {
                        continue;
                    };
                    {
                        let mut g = odp_czytnik.lock().unwrap_or_else(|e| e.into_inner());
                        g.mapa.insert(id, msg.clone());
                    }
                    cv_czytnik.notify_all();
                }
                {
                    let mut g = odp_czytnik.lock().unwrap_or_else(|e| e.into_inner());
                    g.koniec = true;
                }
                cv_czytnik.notify_all();
            });

        Ok(Arc::new(Klient {
            stdin: Mutex::new(Some(stdin)),
            dziecko: Mutex::new(Dziecko {
                proces,
                stderr_buf,
                stderr_watek,
            }),
            odp,
            cv,
            dane: Mutex::new(DaneKlienta {
                migawka: None,
                poczta_3ds: None,
                elementy: HashMap::new(),
                adres: String::new(),
                nagranie: Vec::new(),
                naprawa: None,
            }),
            ostatnio: Mutex::new(Instant::now()),
            n: AtomicU64::new(0),
            lock: Mutex::new(()),
        }))
    }

    pub(crate) fn narzedzie(&self, nazwa: &str, args: &Value, czas: f64) -> Result<Value, BladW> {
        let ident = self.n.fetch_add(1, Ordering::SeqCst) as i64 + 1;
        let mut params = Map::new();
        params.insert("name".to_owned(), Value::String(nazwa.to_owned()));
        params.insert("arguments".to_owned(), args.clone());
        let mut zadanie = Map::new();
        zadanie.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
        zadanie.insert("id".to_owned(), Value::from(ident));
        zadanie.insert("method".to_owned(), Value::String("tools/call".to_owned()));
        zadanie.insert("params".to_owned(), Value::Object(params));
        let mut dane = dumps(&Value::Object(zadanie), false, false, None).into_bytes();
        dane.push(b'\n');
        {
            let mut g = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
            let Some(stdin) = g.as_mut() else {
                return Err(BladW::Klient(BladKlienta::Polaczenie(
                    "write to closed file".to_owned(),
                )));
            };
            if let Err(e) = stdin.write_all(&dane).and_then(|_| stdin.flush()) {
                return Err(BladW::Klient(BladKlienta::Polaczenie(
                    tekst_bledu_bez_sciezki(e),
                )));
            }
        }
        let deadline = if czas.is_finite() && czas > 0.0 {
            Instant::now().checked_add(Duration::from_secs_f64(czas))
        } else {
            Some(Instant::now())
        };
        let (msg, koniec) = {
            let mut g = self.odp.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(m) = g.mapa.remove(&ident) {
                    break (Some(m), g.koniec);
                }
                if g.koniec {
                    break (None, true);
                }
                match deadline {
                    None => {
                        let (ng, _) = self
                            .cv
                            .wait_timeout(g, Duration::from_millis(50))
                            .unwrap_or_else(|e| e.into_inner());
                        g = ng;
                    }
                    Some(d) => {
                        let teraz = Instant::now();
                        if teraz >= d {
                            break (None, g.koniec);
                        }
                        let zostalo = d - teraz;
                        let krok = zostalo.min(Duration::from_millis(50));
                        let (ng, _) = self
                            .cv
                            .wait_timeout(g, krok)
                            .unwrap_or_else(|e| e.into_inner());
                        g = ng;
                    }
                }
            }
        };
        *self.ostatnio.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        let Some(msg) = msg else {
            return if koniec {
                Err(BladW::Klient(BladKlienta::Polaczenie(
                    "rozmowa z Komputerem się skończyła".to_owned(),
                )))
            } else {
                Err(BladW::Klient(BladKlienta::Timeout(format!(
                    "Komputer nie odpowiedział w {} s",
                    format_0f(czas)
                ))))
            };
        };
        if let Some(Value::Object(err)) = msg.get("error") {
            let tekst = match err.get("message") {
                Some(v) if prawda(v) => tekst_py(Some(v)),
                _ => "błąd wejścia".to_owned(),
            };
            return Ok(blad_rpc(&tekst));
        }
        if let Some(Value::Object(res)) = msg.get("result") {
            Ok(Value::Object(res.clone()))
        } else {
            Ok(Value::Object(Map::new()))
        }
    }

    pub(crate) fn zyje(&self) -> bool {
        {
            let g = self.odp.lock().unwrap_or_else(|e| e.into_inner());
            if g.koniec {
                return false;
            }
        }
        let mut d = self.dziecko.lock().unwrap_or_else(|e| e.into_inner());
        matches!(d.proces.try_wait(), Ok(None))
    }

    pub(crate) fn powod_konca(&self) -> String {
        let mut d = self.dziecko.lock().unwrap_or_else(|e| e.into_inner());
        let start = Instant::now();
        let mut zakonczone = false;
        loop {
            match d.proces.try_wait() {
                Ok(Some(_)) => {
                    zakonczone = true;
                    break;
                }
                Ok(None) => {}
                Err(_) => return String::new(),
            }
            if start.elapsed() >= Duration::from_secs(2) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if !zakonczone {
            return String::new();
        }
        if let Some(h) = d.stderr_watek.take() {
            let _ = h.join();
        }
        let bajty = d
            .stderr_buf
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        drop(d);
        let tekst = String::from_utf8_lossy(&bajty);
        let oczyszczony = jarvo_rdzen::system::py_strip(tekst.as_ref());
        skroc_znaki(oczyszczony, 300)
    }

    pub(crate) fn zamknij(&self) {
        {
            let mut g = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
            *g = None;
        }
        let start = Instant::now();
        {
            let mut d = self.dziecko.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                match d.proces.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if start.elapsed() >= Duration::from_secs(5) {
                            let _ = d.proces.kill();
                            let _ = d.proces.wait();
                            break;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        }
        {
            let mut g = self.odp.lock().unwrap_or_else(|e| e.into_inner());
            g.koniec = true;
        }
        self.cv.notify_all();
    }
}

struct StanKlientow {
    klienci: Mutex<HashMap<String, Arc<Klient>>>,
    sprzatanie: AtomicBool,
}

static STAN: LazyLock<StanKlientow> = LazyLock::new(|| StanKlientow {
    klienci: Mutex::new(HashMap::new()),
    sprzatanie: AtomicBool::new(false),
});

pub(crate) fn sprzataj() {
    let teraz = Instant::now();
    let stare: Vec<Arc<Klient>> = {
        let mut mapa = STAN.klienci.lock().unwrap_or_else(|e| e.into_inner());
        let mut klucze: Vec<String> = Vec::new();
        for (k, c) in mapa.iter() {
            let wolny = c.lock.try_lock().is_ok();
            if !wolny {
                continue;
            }
            let ostatnio = *c.ostatnio.lock().unwrap_or_else(|e| e.into_inner());
            let przestarzaly = teraz.saturating_duration_since(ostatnio).as_secs_f64() > BEZCZYNNOSC;
            if przestarzaly || !c.zyje() {
                klucze.push(k.clone());
            }
        }
        let mut wynik = Vec::new();
        for k in klucze {
            if let Some(c) = mapa.remove(&k) {
                wynik.push(c);
            }
        }
        wynik
    };
    for c in stare {
        c.zamknij();
    }
}

fn uruchom_sprzatanie() {
    if !STAN.sprzatanie.swap(true, Ordering::SeqCst) {
        let _ = thread::Builder::new()
            .name("jarvo-komputer-sprzatanie".to_owned())
            .spawn(|| -> () {
                loop {
                    thread::sleep(Duration::from_secs(60));
                    sprzataj();
                }
            });
    }
}

pub(crate) fn klient(klucz: &str, rozmowa: &str, env: &Env) -> Result<Arc<Klient>, BladW> {
    uruchom_sprzatanie();
    sprzataj();
    let mut mapa = STAN.klienci.lock().unwrap_or_else(|e| e.into_inner());
    let istniejacy = mapa.get(klucz).cloned();
    if let Some(c) = istniejacy {
        if c.zyje() {
            return Ok(c);
        }
    }
    let polecenie = kanal::wywolanie_bramki(env)?;
    let nowy = Klient::nowy(&polecenie, rozmowa, env)?;
    mapa.insert(klucz.to_owned(), Arc::clone(&nowy));
    Ok(nowy)
}

pub(crate) fn znajdz(klucz: &str) -> Option<Arc<Klient>> {
    let mapa = STAN.klienci.lock().unwrap_or_else(|e| e.into_inner());
    mapa.get(klucz).cloned()
}

pub(crate) fn porzuc(klucz: &str, c: &Arc<Klient>) {
    {
        let mut mapa = STAN.klienci.lock().unwrap_or_else(|e| e.into_inner());
        if mapa.get(klucz).is_some_and(|x| Arc::ptr_eq(x, c)) {
            mapa.remove(klucz);
        }
    }
    c.zamknij();
}

pub(crate) fn zamknij_wszystkie() {
    let klienci: Vec<Arc<Klient>> = {
        let mut mapa = STAN.klienci.lock().unwrap_or_else(|e| e.into_inner());
        mapa.drain().map(|(_, c)| c).collect()
    };
    for c in klienci {
        c.zamknij();
    }
}
