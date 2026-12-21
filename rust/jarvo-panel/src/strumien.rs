//! Strumień SSE aplikacji Jarvo (`hq/plugin/strumien.py`) i trasy `trasy_rozmow.py` 1662 i dalej bez prefiksu:
//! `GET /strumien` oraz `POST /strumien/{klient}/subskrypcje`. Kursor `<epoka>.<seq>`, pierścień zdarzeń,
//! routing po wątkach, reset po przepełnieniu kolejki, limit strumieni, pamięć subskrypcji i 25 s życia ramki.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_stream::stream;
use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use jarvo_rdzen::fundament::json::{parsuj, tekst_pythona};
use jarvo_rdzen::system::py_strip;
use serde_json::{Map, Number, Value};
use tokio::sync::Notify;
use tokio::time::timeout;

const POJEMNOSC: usize = 2000;
const WIEK_S: f64 = 300.0;
const BAJTY_MAKS: usize = 8 * 1024 * 1024;
const ZYCIE_S: f64 = 25.0;
const PING_S: f64 = 10.0;
const KOLEJKA: usize = 1000;
const POLACZENIA_MAKS: usize = 20;
const CIALO_MAKS: usize = 64_000;
const RETRY: &[u8] = b"retry: 1000\n\n";
const PING: &[u8] = b": ping\n\n";

type FabrykaHello = Arc<dyn Fn() -> Value + Send + Sync>;
type FunkcjaLogu = Arc<dyn Fn(&str) + Send + Sync>;

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn teraz_mono() -> f64 {
    static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
    POCZATEK.elapsed().as_secs_f64()
}

fn teraz_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn jako_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// JSON jak `json.dumps(..., ensure_ascii=False, separators=(",", ":"))` z kolejnością kluczy `preserve_order`.
fn json_kompakt(wartosc: &Value) -> String {
    let mut out = String::new();
    pisz_json(wartosc, &mut out);
    out
}

fn pisz_json(wartosc: &Value, out: &mut String) {
    match wartosc {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => out.push_str(&tekst_pythona(wartosc)),
        Value::String(s) => pisz_json_napis(s, out),
        Value::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pisz_json(x, out);
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            out.push('{');
            for (i, (k, v)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pisz_json_napis(k, out);
                out.push(':');
                pisz_json(v, out);
            }
            out.push('}');
        }
    }
}

fn pisz_json_napis(s: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let kod = c as u32;
                out.push_str("\\u00");
                out.push(HEX[((kod >> 4) & 0xf) as usize] as char);
                out.push(HEX[(kod & 0xf) as usize] as char);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn ramka(kursor: Option<&str>, typ: &str, dane: &Value) -> Bytes {
    let tekst = json_kompakt(dane);
    let mut out = String::with_capacity(tekst.len() + typ.len() + 32);
    if let Some(kursor) = kursor.filter(|k| !k.is_empty()) {
        out.push_str("id: ");
        out.push_str(kursor);
        out.push('\n');
    }
    out.push_str("event: ");
    out.push_str(typ);
    out.push_str("\ndata: ");
    out.push_str(&tekst);
    out.push_str("\n\n");
    Bytes::from(out.into_bytes())
}

fn pole_json(klucz: &str, wartosc: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
    Value::Object(mapa)
}

fn parsuj_kursor(kursor: Option<&str>) -> Option<(String, i64)> {
    let kursor = kursor?;
    if kursor.is_empty() || !kursor.contains('.') {
        return None;
    }
    let przyciety = py_strip(kursor);
    let (epoka, seq) = przyciety.rsplit_once('.')?;
    let seq = parsuj::<i64>(seq)?;
    Some((epoka.to_owned(), seq))
}

struct WpisBuforu {
    seq: u64,
    czas: f64,
    watek_id: Option<String>,
    ramka: Bytes,
}

struct Subskrypcja {
    watki: HashSet<String>,
    at: f64,
    url: Option<HashSet<String>>,
    kolejnosc: u64,
}

struct StanHub {
    seq: u64,
    bufor: VecDeque<WpisBuforu>,
    bajty: usize,
    polaczenia: HashMap<String, Arc<PolaczenieWewn>>,
    subskrypcje: HashMap<String, Subskrypcja>,
    zamkniety: bool,
    nastepna_kolejnosc_sub: u64,
    nastepna_kolejnosc_pol: u64,
}

struct HubWewn {
    pojemnosc: usize,
    wiek_s: f64,
    zycie_s: f64,
    ping_s: f64,
    stan: Mutex<StanHub>,
    hello: Mutex<FabrykaHello>,
    log: Mutex<FunkcjaLogu>,
}

#[derive(Clone)]
pub(crate) struct Hub {
    pub(crate) epoka: String,
    wewn: Arc<HubWewn>,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("epoka", &self.epoka)
            .finish_non_exhaustive()
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::z_ustawieniami(POJEMNOSC, WIEK_S, ZYCIE_S, PING_S)
    }
}

impl Hub {
    fn z_ustawieniami(pojemnosc: usize, wiek_s: f64, zycie_s: f64, ping_s: f64) -> Self {
        let mut bajty = [0u8; 3];
        if getrandom::getrandom(&mut bajty).is_err() {
            let czas = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            bajty.copy_from_slice(&czas.to_le_bytes()[..3]);
        }
        let epoka = format!("{:02x}{:02x}{:02x}", bajty[0], bajty[1], bajty[2]);
        let hello: FabrykaHello = Arc::new(|| Value::Object(Map::new()));
        let log: FunkcjaLogu = Arc::new(|_| {});
        Hub {
            epoka,
            wewn: Arc::new(HubWewn {
                pojemnosc,
                wiek_s,
                zycie_s,
                ping_s,
                stan: Mutex::new(StanHub {
                    seq: 0,
                    bufor: VecDeque::new(),
                    bajty: 0,
                    polaczenia: HashMap::new(),
                    subskrypcje: HashMap::new(),
                    zamkniety: false,
                    nastepna_kolejnosc_sub: 0,
                    nastepna_kolejnosc_pol: 0,
                }),
                hello: Mutex::new(hello),
                log: Mutex::new(log),
            }),
        }
    }

    fn hello_wynik(&self) -> Value {
        let hello = Arc::clone(&zablokuj(&self.wewn.hello));
        hello()
    }

    fn log_arc(&self) -> FunkcjaLogu {
        Arc::clone(&zablokuj(&self.wewn.log))
    }

    fn zbuduj_hello(&self, hello: Value, klient: &str, kursor: &str) -> Value {
        let mut mapa = match hello {
            Value::Object(mapa) => mapa,
            _ => Map::new(),
        };
        mapa.insert("epoka".to_owned(), Value::String(self.epoka.clone()));
        mapa.insert("klient".to_owned(), Value::String(klient.to_owned()));
        let czas = match Number::from_f64(teraz_epoch()) {
            Some(liczba) => liczba,
            None => Number::from(0_i64),
        };
        mapa.insert("czas".to_owned(), Value::Number(czas));
        mapa.insert("kursor".to_owned(), Value::String(kursor.to_owned()));
        Value::Object(mapa)
    }

    fn przytnij(&self, st: &mut StanHub, teraz: f64) {
        let granica = teraz - self.wewn.wiek_s;
        while !st.bufor.is_empty()
            && (st.bufor.len() > self.wewn.pojemnosc
                || st.bufor.front().is_some_and(|w| w.czas < granica)
                || st.bajty > BAJTY_MAKS)
        {
            if let Some(wpis) = st.bufor.pop_front() {
                st.bajty -= wpis.ramka.len();
            }
        }
    }

    fn zapomnij_stare(&self, st: &mut StanHub, teraz: f64) {
        let granica = teraz - 2.0 * self.wewn.zycie_s.max(1.0);
        let stare: Vec<String> = {
            let polaczenia = &st.polaczenia;
            st.subskrypcje
                .iter()
                .filter(|(klient, sub)| {
                    sub.at < granica && !polaczenia.contains_key(klient.as_str())
                })
                .map(|(klient, _)| klient.clone())
                .collect()
        };
        for klient in stare {
            st.subskrypcje.remove(&klient);
        }
    }

    fn przytnij_subskrypcje(&self, st: &mut StanHub, teraz: f64) {
        if st.subskrypcje.len() <= 200 {
            return;
        }
        self.zapomnij_stare(st, teraz);
        let dlugosc = st.subskrypcje.len();
        if dlugosc <= 200 {
            return;
        }
        let mut klucze: Vec<(String, f64, u64)> = st
            .subskrypcje
            .iter()
            .map(|(klient, sub)| (klient.clone(), sub.at, sub.kolejnosc))
            .collect();
        klucze.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.cmp(&b.2)));
        for (klient, _, _) in klucze.into_iter().take(dlugosc - 200) {
            st.subskrypcje.remove(&klient);
        }
    }

    /// Zdarzenie do pierścienia i do subskrybentów; bezpieczne z każdego wątku. Zwraca seq.
    #[allow(dead_code)]
    pub(crate) fn nadaj(&self, typ: &str, dane: Value, watek_id: Option<&str>) -> u64 {
        let mut st = zablokuj(&self.wewn.stan);
        st.seq += 1;
        let seq = st.seq;
        let kursor = format!("{}.{}", self.epoka, seq);
        let ramka_zdarzenia = ramka(Some(kursor.as_str()), typ, &dane);
        let teraz = teraz_mono();
        st.bufor.push_back(WpisBuforu {
            seq,
            czas: teraz,
            watek_id: watek_id.map(str::to_owned),
            ramka: ramka_zdarzenia.clone(),
        });
        st.bajty += ramka_zdarzenia.len();
        self.przytnij(&mut st, teraz);
        let seq_i = jako_i64(seq);
        for pol in st.polaczenia.values() {
            let pasuje = watek_id
                .is_none_or(|watek| zablokuj(&pol.stan).watki.contains(watek));
            if pasuje {
                pol.wstaw(ramka_zdarzenia.clone(), seq_i);
            }
        }
        seq
    }

    #[allow(dead_code)]
    pub(crate) fn kursor(&self) -> String {
        let st = zablokuj(&self.wewn.stan);
        format!("{}.{}", self.epoka, st.seq)
    }

    #[allow(dead_code)]
    pub(crate) fn liczba_polaczen(&self) -> usize {
        let st = zablokuj(&self.wewn.stan);
        st.polaczenia.len()
    }

    #[allow(dead_code)]
    pub(crate) fn subskrybowane_watki(&self) -> HashSet<String> {
        let mut st = zablokuj(&self.wewn.stan);
        self.zapomnij_stare(&mut st, teraz_mono());
        let mut wynik = HashSet::new();
        for pol in st.polaczenia.values() {
            let ps = zablokuj(&pol.stan);
            wynik.extend(ps.watki.iter().cloned());
        }
        for sub in st.subskrypcje.values() {
            wynik.extend(sub.watki.iter().cloned());
        }
        wynik
    }

    pub(crate) fn polacz<I, S>(&self, klient: &str, watki: I, od: Option<&str>) -> Polaczenie
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let wejscie: HashSet<String> = watki
            .into_iter()
            .map(|w| {
                let w: &str = w.as_ref();
                w.to_owned()
            })
            .collect();
        let hello_wynik = self.hello_wynik();
        let mut st = zablokuj(&self.wewn.stan);
        let teraz_kursor = format!("{}.{}", self.epoka, st.seq);
        let hello = self.zbuduj_hello(hello_wynik, klient, &teraz_kursor);
        if st.zamkniety {
            let stan_pol = StanPolaczenia {
                watki: wejscie,
                panele: Vec::new(),
                sesje: Vec::new(),
                kolejka: VecDeque::from([ramka(None, "hello", &hello)]),
                reset: false,
                reset_kursor: String::new(),
                reset_seq: -1,
                zamkniete: true,
            };
            let wewn = Arc::new(PolaczenieWewn {
                hub: Arc::downgrade(&self.wewn),
                epoka: self.epoka.clone(),
                klient: klient.to_owned(),
                otwarte_at: teraz_mono(),
                zycie_s: 0.0,
                ping_s: self.wewn.ping_s,
                kolejnosc: 0,
                stan: Mutex::new(stan_pol),
                sygnal: Notify::new(),
            });
            drop(st);
            return Polaczenie::nowe(self.clone(), wewn);
        }
        self.przytnij(&mut st, teraz_mono());
        self.zapomnij_stare(&mut st, teraz_mono());
        let url: HashSet<String> = wejscie.clone();
        let mut watki_eff = wejscie;
        if let Some(pamiec) = st.subskrypcje.get(klient) {
            if pamiec.url.as_ref() == Some(&url) {
                watki_eff = pamiec.watki.clone();
            } else if pamiec.url.is_none() {
                watki_eff.extend(pamiec.watki.iter().cloned());
            }
        }
        let teraz_sub = teraz_mono();
        if let Some(sub) = st.subskrypcje.get_mut(klient) {
            sub.watki = watki_eff.clone();
            sub.at = teraz_sub;
            sub.url = Some(url);
        } else {
            let kolejnosc = st.nastepna_kolejnosc_sub;
            st.nastepna_kolejnosc_sub += 1;
            st.subskrypcje.insert(
                klient.to_owned(),
                Subskrypcja {
                    watki: watki_eff.clone(),
                    at: teraz_sub,
                    url: Some(url),
                    kolejnosc,
                },
            );
        }
        self.przytnij_subskrypcje(&mut st, teraz_mono());
        let od_wartosc = od.filter(|s| !s.is_empty());
        let ma_od = od_wartosc.is_some();
        let kursor = parsuj_kursor(od_wartosc);
        let mut reset: Option<&'static str> = None;
        let mut powtorka: Vec<Bytes> = Vec::new();
        if ma_od && kursor.is_none() {
            reset = Some("za_stare");
        } else if let Some((epoka_k, seq_k)) = kursor.as_ref() {
            let najstarszy = st
                .bufor
                .front()
                .map_or_else(|| jako_i64(st.seq.saturating_add(1)), |w| jako_i64(w.seq));
            let seq_huba = jako_i64(st.seq);
            if epoka_k.as_str() != self.epoka.as_str() {
                reset = Some("epoka");
            } else if *seq_k > seq_huba || *seq_k < najstarszy - 1 {
                reset = Some("za_stare");
            } else {
                powtorka = st
                    .bufor
                    .iter()
                    .filter(|w| jako_i64(w.seq) > *seq_k)
                    .filter(|w| {
                        w.watek_id
                            .as_ref()
                            .is_none_or(|watek| watki_eff.contains(watek))
                    })
                    .map(|w| w.ramka.clone())
                    .collect();
            }
        }
        let mut poczatek = VecDeque::new();
        let kursor_hello = if kursor.is_none() && !ma_od {
            Some(teraz_kursor.as_str())
        } else {
            None
        };
        poczatek.push_back(ramka(kursor_hello, "hello", &hello));
        if let Some(powod) = reset {
            let dane = pole_json("powod", powod);
            poczatek.push_back(ramka(Some(teraz_kursor.as_str()), "reset", &dane));
        } else if kursor.is_some() {
            for r in powtorka {
                poczatek.push_back(r);
            }
            let dane = pole_json("kursor", &teraz_kursor);
            poczatek.push_back(ramka(Some(teraz_kursor.as_str()), "kursor", &dane));
        }
        let stare = st.polaczenia.get(klient).cloned();
        let kolejnosc = match stare.as_ref() {
            Some(poprzednie) => poprzednie.kolejnosc,
            None => {
                let k = st.nastepna_kolejnosc_pol;
                st.nastepna_kolejnosc_pol += 1;
                k
            }
        };
        let wewn = Arc::new(PolaczenieWewn {
            hub: Arc::downgrade(&self.wewn),
            epoka: self.epoka.clone(),
            klient: klient.to_owned(),
            otwarte_at: teraz_mono(),
            zycie_s: self.wewn.zycie_s,
            ping_s: self.wewn.ping_s,
            kolejnosc,
            stan: Mutex::new(StanPolaczenia {
                watki: watki_eff.clone(),
                panele: Vec::new(),
                sesje: Vec::new(),
                kolejka: poczatek,
                reset: false,
                reset_kursor: String::new(),
                reset_seq: -1,
                zamkniete: false,
            }),
            sygnal: Notify::new(),
        });
        st.polaczenia.insert(klient.to_owned(), Arc::clone(&wewn));
        let mut nadmiar: Vec<Arc<PolaczenieWewn>> = Vec::new();
        if st.polaczenia.len() > POLACZENIA_MAKS {
            let mut inni: Vec<Arc<PolaczenieWewn>> = st
                .polaczenia
                .values()
                .filter(|p| p.klient != klient)
                .cloned()
                .collect();
            inni.sort_by(|a, b| {
                a.otwarte_at
                    .total_cmp(&b.otwarte_at)
                    .then(a.kolejnosc.cmp(&b.kolejnosc))
            });
            let ile = st.polaczenia.len() - POLACZENIA_MAKS;
            for p in inni.into_iter().take(ile) {
                st.polaczenia.remove(&p.klient);
                nadmiar.push(p);
            }
        }
        let log = self.log_arc();
        drop(st);
        for p in &nadmiar {
            p.zamknij();
            log(&format!(
                "jarvo-hq: strumień {} zamknięty (limit {POLACZENIA_MAKS} strumieni)",
                p.klient
            ));
        }
        if let Some(stare) = stare {
            stare.zamknij();
        }
        let liczba_watkow = watki_eff.len();
        let od_tak = if ma_od { "tak" } else { "nie" };
        log(&format!(
            "jarvo-hq: strumień {klient} połączony (wątki {liczba_watkow}, od {od_tak})"
        ));
        Polaczenie::nowe(self.clone(), wewn)
    }

    pub(crate) fn subskrybuj<I, S>(
        &self,
        klient: &str,
        watki: I,
        panele: Vec<Value>,
        sesje: Vec<Value>,
    ) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let zbior: HashSet<String> = watki
            .into_iter()
            .map(|w| {
                let w: &str = w.as_ref();
                w.to_owned()
            })
            .collect();
        let mut st = zablokuj(&self.wewn.stan);
        let teraz = teraz_mono();
        if let Some(sub) = st.subskrypcje.get_mut(klient) {
            sub.watki = zbior.clone();
            sub.at = teraz;
        } else {
            let kolejnosc = st.nastepna_kolejnosc_sub;
            st.nastepna_kolejnosc_sub += 1;
            st.subskrypcje.insert(
                klient.to_owned(),
                Subskrypcja {
                    watki: zbior.clone(),
                    at: teraz,
                    url: None,
                    kolejnosc,
                },
            );
        }
        self.przytnij_subskrypcje(&mut st, teraz_mono());
        let Some(pol) = st.polaczenia.get(klient).cloned() else {
            return false;
        };
        let mut ps = zablokuj(&pol.stan);
        ps.watki = zbior;
        ps.panele = panele;
        ps.sesje = sesje;
        true
    }

    #[allow(dead_code)]
    pub(crate) fn rozlacz(&self, klient: &str, pol: Option<&Polaczenie>, powod: &str) {
        self.rozlacz_wewn(klient, pol.map(|p| &p.wewn), powod);
    }

    fn rozlacz_wewn(&self, klient: &str, pol: Option<&Arc<PolaczenieWewn>>, powod: &str) {
        let otwarte_at = {
            let mut st = zablokuj(&self.wewn.stan);
            let pasuje = match (st.polaczenia.get(klient), pol) {
                (Some(obecne), Some(pol)) => Arc::ptr_eq(obecne, pol),
                (Some(_), None) => true,
                (None, _) => false,
            };
            if !pasuje {
                return;
            }
            let Some(obecne) = st.polaczenia.remove(klient) else {
                return;
            };
            if let Some(sub) = st.subskrypcje.get_mut(klient) {
                sub.at = teraz_mono();
            }
            obecne.otwarte_at
        };
        let trwalo = teraz_mono() - otwarte_at;
        let powod = if powod.is_empty() { "koniec" } else { powod };
        let log = self.log_arc();
        log(&format!(
            "jarvo-hq: strumień {klient} rozłączony po {trwalo:.1} s ({powod})"
        ));
    }

    #[allow(dead_code)]
    pub(crate) fn rozlacz_wszystkie(&self) -> usize {
        let wszystkie: Vec<Arc<PolaczenieWewn>> = {
            let st = zablokuj(&self.wewn.stan);
            st.polaczenia.values().cloned().collect()
        };
        for p in &wszystkie {
            p.zamknij();
        }
        wszystkie.len()
    }

    #[allow(dead_code)]
    pub(crate) fn zamknij_wszystkie(&self) {
        let wszystkie: Vec<Arc<PolaczenieWewn>> = {
            let mut st = zablokuj(&self.wewn.stan);
            st.zamkniety = true;
            st.polaczenia.values().cloned().collect()
        };
        for p in &wszystkie {
            p.zamknij();
        }
    }

    #[allow(dead_code)]
    pub(crate) fn ustaw_hello<F>(&self, hello: F)
    where
        F: Fn() -> Value + Send + Sync + 'static,
    {
        *zablokuj(&self.wewn.hello) = Arc::new(hello);
    }

    #[allow(dead_code)]
    pub(crate) fn ustaw_log<F>(&self, log: F)
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        *zablokuj(&self.wewn.log) = Arc::new(log);
    }
}

struct StanPolaczenia {
    watki: HashSet<String>,
    #[allow(dead_code)]
    panele: Vec<Value>,
    #[allow(dead_code)]
    sesje: Vec<Value>,
    kolejka: VecDeque<Bytes>,
    reset: bool,
    reset_kursor: String,
    reset_seq: i64,
    zamkniete: bool,
}

struct PolaczenieWewn {
    hub: Weak<HubWewn>,
    epoka: String,
    klient: String,
    otwarte_at: f64,
    zycie_s: f64,
    ping_s: f64,
    kolejnosc: u64,
    stan: Mutex<StanPolaczenia>,
    sygnal: Notify,
}

impl PolaczenieWewn {
    #[allow(dead_code)]
    fn kursor_huba(&self) -> String {
        match self.hub.upgrade() {
            Some(hub) => {
                let st = zablokuj(&hub.stan);
                format!("{}.{}", self.epoka, st.seq)
            }
            None => format!("{}.0", self.epoka),
        }
    }

    #[allow(dead_code)]
    fn wstaw(&self, ramka: Bytes, seq: i64) {
        let kursor_huba = if seq < 0 { Some(self.kursor_huba()) } else { None };
        let mut st = zablokuj(&self.stan);
        if st.zamkniete {
            return;
        }
        if seq >= 0 && seq <= st.reset_seq {
            return;
        }
        if st.kolejka.len() >= KOLEJKA {
            st.kolejka.clear();
            st.reset = true;
            st.reset_seq = st.reset_seq.max(seq);
            st.reset_kursor = if seq >= 0 {
                format!("{}.{}", self.epoka, seq)
            } else {
                kursor_huba.unwrap_or_else(|| format!("{}.0", self.epoka))
            };
        } else {
            st.kolejka.push_back(ramka);
        }
        drop(st);
        self.sygnal.notify_one();
    }

    fn zamknij(&self) {
        let mut st = zablokuj(&self.stan);
        if st.zamkniete {
            return;
        }
        st.zamkniete = true;
        drop(st);
        self.sygnal.notify_one();
    }
}

enum AkcjaStrumienia {
    Reset(String),
    Ramka(Bytes),
    Zamkniete,
    Koniec,
    Ping,
    Czekaj(f64),
}

pub(crate) struct Polaczenie {
    hub: Hub,
    wewn: Arc<PolaczenieWewn>,
    powod: Mutex<&'static str>,
    zakonczone: AtomicBool,
}

impl std::fmt::Debug for Polaczenie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Polaczenie")
            .field("klient", &self.wewn.klient)
            .finish_non_exhaustive()
    }
}

impl Polaczenie {
    fn nowe(hub: Hub, wewn: Arc<PolaczenieWewn>) -> Self {
        Polaczenie {
            hub,
            wewn,
            powod: Mutex::new("czas"),
            zakonczone: AtomicBool::new(false),
        }
    }

    fn zakoncz(&self, powod: &'static str) {
        *zablokuj(&self.powod) = powod;
        self.zakonczone.store(true, Ordering::SeqCst);
        self.hub
            .rozlacz_wewn(self.wewn.klient.as_str(), Some(&self.wewn), powod);
    }

    /// `retry`, `hello`, powtórka, na żywo, `: ping` co 10 s; koniec po 25 s albo przy zamknięciu.
    pub(crate) fn strumien(self) -> Body {
        let wewn = Arc::clone(&self.wewn);
        let polaczenie = self;
        Body::from_stream(stream! {
            let koniec_at = teraz_mono() + wewn.zycie_s;
            let mut ping_at = teraz_mono() + wewn.ping_s;
            yield Ok::<Bytes, io::Error>(Bytes::from_static(RETRY));
            loop {
                let teraz = teraz_mono();
                let akcja = {
                    let mut st = zablokuj(&wewn.stan);
                    if st.reset {
                        st.reset = false;
                        AkcjaStrumienia::Reset(st.reset_kursor.clone())
                    } else if let Some(ramka) = st.kolejka.pop_front() {
                        AkcjaStrumienia::Ramka(ramka)
                    } else if st.zamkniete {
                        AkcjaStrumienia::Zamkniete
                    } else if teraz >= koniec_at {
                        AkcjaStrumienia::Koniec
                    } else if teraz >= ping_at {
                        AkcjaStrumienia::Ping
                    } else {
                        let pozostalo = koniec_at.min(ping_at) - teraz;
                        let sekundy = if pozostalo.is_finite() && pozostalo >= 0.01 {
                            pozostalo
                        } else {
                            0.01
                        };
                        AkcjaStrumienia::Czekaj(sekundy)
                    }
                };
                match akcja {
                    AkcjaStrumienia::Reset(kursor) => {
                        let dane = pole_json("powod", "przepelnienie");
                        yield Ok(ramka(Some(kursor.as_str()), "reset", &dane));
                    }
                    AkcjaStrumienia::Ramka(ramka) => yield Ok(ramka),
                    AkcjaStrumienia::Zamkniete => {
                        polaczenie.zakoncz("zamkniete");
                        break;
                    }
                    AkcjaStrumienia::Koniec => {
                        let dane = pole_json("powod", "czas");
                        yield Ok(ramka(None, "koniec", &dane));
                        polaczenie.zakoncz("czas");
                        break;
                    }
                    AkcjaStrumienia::Ping => {
                        yield Ok(Bytes::from_static(PING));
                        ping_at = teraz + wewn.ping_s;
                    }
                    AkcjaStrumienia::Czekaj(sekundy) => {
                        let _ = timeout(Duration::from_secs_f64(sekundy), wewn.sygnal.notified()).await;
                    }
                }
            }
        })
    }
}

impl Drop for Polaczenie {
    fn drop(&mut self) {
        let powod = if self.zakonczone.load(Ordering::SeqCst) {
            *zablokuj(&self.powod)
        } else {
            "klient"
        };
        self.hub
            .rozlacz_wewn(self.wewn.klient.as_str(), Some(&self.wewn), powod);
    }
}

fn wartosc_naglowka(wartosc: &HeaderValue) -> String {
    match wartosc.to_str() {
        Ok(s) => s.to_owned(),
        Err(_) => wartosc.as_bytes().iter().map(|&b| b as char).collect(),
    }
}

fn naglowek_str(naglowki: &HeaderMap, nazwa: &str) -> Option<String> {
    naglowki.get(nazwa).map(wartosc_naglowka)
}

fn parametry_zapytania(zapytanie: Option<&str>) -> (String, String, String) {
    let mut klient = String::new();
    let mut watki = String::new();
    let mut od = String::new();
    if let Some(zapytanie) = zapytanie {
        for (klucz, wartosc) in url::form_urlencoded::parse(zapytanie.as_bytes()) {
            let klucz: &str = klucz.as_ref();
            match klucz {
                "klient" => klient = wartosc.into_owned(),
                "watki" => watki = wartosc.into_owned(),
                "od" => od = wartosc.into_owned(),
                _ => {}
            }
        }
    }
    (klient, watki, od)
}

fn poprawny_klient(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("k_") else {
        return false;
    };
    (6..=64).contains(&ogon.len())
        && ogon
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn poprawny_watek(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("w_") else {
        return false;
    };
    ogon.len() == 21
        && ogon
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn poprawny_profil(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn poprawna_sesja(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
        })
}

fn klient_ze_sciezki(sciezka: &str) -> Option<String> {
    let bez_konca = sciezka.strip_suffix("/subskrypcje")?;
    let surowy = bez_konca.rsplit('/').next()?;
    if surowy.is_empty() {
        return None;
    }
    Some(percent_encoding::percent_decode_str(surowy).decode_utf8_lossy().into_owned())
}

fn nie_znaleziono() -> Response {
    let mut mapa = Map::new();
    mapa.insert("detail".to_owned(), Value::String("Not Found".to_owned()));
    crate::odpowiedz_json(404, &Value::Object(mapa))
}

struct SubskrypcjeBody {
    watki: Vec<String>,
    panele: Vec<Value>,
    sesje: Vec<Value>,
}

fn waliduj_watki(v: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Value::Array(lista) = v else {
        return Err("watki".to_owned());
    };
    if lista.len() > 200 {
        return Err("watki".to_owned());
    }
    let mut wynik = Vec::with_capacity(lista.len());
    for (i, x) in lista.iter().enumerate() {
        match x {
            Value::String(s) => wynik.push(s.clone()),
            _ => return Err(format!("watki.{i}")),
        }
    }
    Ok(wynik)
}

fn waliduj_liste_obiektow(
    v: Option<&Value>,
    nazwa: &str,
    maks: usize,
) -> Result<Vec<Value>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Value::Array(lista) = v else {
        return Err(nazwa.to_owned());
    };
    if lista.len() > maks {
        return Err(nazwa.to_owned());
    }
    for (i, x) in lista.iter().enumerate() {
        if !x.is_object() {
            return Err(format!("{nazwa}.{i}"));
        }
    }
    Ok(lista.clone())
}

fn waliduj_subskrypcje(bajty: &[u8]) -> Result<SubskrypcjeBody, String> {
    let wartosc: Value = if bajty.is_empty() {
        Value::Object(Map::new())
    } else {
        match serde_json::from_slice(bajty) {
            Ok(v) => v,
            Err(_) => return Err(String::new()),
        }
    };
    let Value::Object(mapa) = wartosc else {
        return Err(String::new());
    };
    let watki = waliduj_watki(mapa.get("watki"))?;
    let panele = waliduj_liste_obiektow(mapa.get("panele"), "panele", 50)?;
    let sesje = waliduj_liste_obiektow(mapa.get("sesje"), "sesje", 50)?;
    Ok(SubskrypcjeBody {
        watki,
        panele,
        sesje,
    })
}

fn blad_z_polem(pole: &str) -> Response {
    let (pl_pole, en_pole) = if pole.is_empty() {
        ("treść", "body")
    } else {
        (pole, pole)
    };
    let mut wewnatrz = Map::new();
    wewnatrz.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    wewnatrz.insert(
        "komunikat".to_owned(),
        Value::String(format!("Niepoprawne dane ({pl_pole}).")),
    );
    wewnatrz.insert(
        "komunikat_en".to_owned(),
        Value::String(format!("Invalid data ({en_pole}).")),
    );
    wewnatrz.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut mapa = Map::new();
    mapa.insert("blad".to_owned(), Value::Object(wewnatrz));
    crate::odpowiedz_json(422, &Value::Object(mapa))
}

fn poprawny_int(s: &str) -> bool {
    let s = py_strip(s);
    let mut znaki = s.chars().peekable();
    if matches!(znaki.peek().copied(), Some('+') | Some('-')) {
        znaki.next();
    }
    let mut ostatnia_cyfra = false;
    let mut jakakolwiek = false;
    while let Some(c) = znaki.next() {
        if c == '_' {
            if !ostatnia_cyfra
                || znaki
                    .peek()
                    .copied()
                    .and_then(jarvo_rdzen::fundament::json::wartosc_cyfry)
                    .is_none()
            {
                return false;
            }
            ostatnia_cyfra = false;
        } else if jarvo_rdzen::fundament::json::wartosc_cyfry(c).is_some() {
            ostatnia_cyfra = true;
            jakakolwiek = true;
        } else {
            return false;
        }
    }
    jakakolwiek && ostatnia_cyfra
}

fn dlugosc_ciala(naglowek: Option<&str>) -> i64 {
    let Some(s) = naglowek else {
        return 0;
    };
    if s.is_empty() {
        return 0;
    }
    match parsuj::<i128>(s) {
        Some(n) => n.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        None if poprawny_int(s) => {
            if py_strip(s).starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }
        None => 0,
    }
}

async fn czytaj_subskrypcje(naglowki: &HeaderMap, cialo: Body) -> Result<SubskrypcjeBody, Response> {
    let typ = naglowek_str(naglowki, "content-type").unwrap_or_default();
    let typ = typ.split(';').next().unwrap_or("");
    if py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    let za_duze = || {
        crate::blad(
            413,
            "za_duze",
            "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
            "The message is too large: send smaller or fewer images.",
        )
    };
    let dlugosc = naglowek_str(naglowki, "content-length");
    if dlugosc_ciala(dlugosc.as_deref()) > CIALO_MAKS as i64 {
        return Err(za_duze());
    }
    let bajty = match to_bytes(cialo, CIALO_MAKS).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    match waliduj_subskrypcje(&bajty) {
        Ok(body) => Ok(body),
        Err(pole) => Err(blad_z_polem(&pole)),
    }
}

fn sesja_pasuje(x: &Value) -> bool {
    let Some(obj) = x.as_object() else {
        return false;
    };
    let profil = match obj.get("profil") {
        Some(v) => tekst_pythona(v),
        None => String::new(),
    };
    let id = match obj.get("id") {
        Some(v) => tekst_pythona(v),
        None => String::new(),
    };
    poprawny_profil(&profil) && poprawna_sesja(&id)
}

async fn strumien_sse(State(hub): State<Hub>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let (klient, watki, od) = parametry_zapytania(request.uri().query());
    if !poprawny_klient(&klient) {
        return crate::blad(
            422,
            "zly_klient",
            "Brak identyfikatora karty przeglądarki.",
            "Missing browser client id.",
        );
    }
    let ws: Vec<String> = watki
        .split(',')
        .filter(|w| poprawny_watek(w))
        .take(200)
        .map(str::to_owned)
        .collect();
    let kursor_naglowek = request
        .headers()
        .get("last-event-id")
        .map(wartosc_naglowka);
    let kursor = match kursor_naglowek {
        Some(v) if !v.is_empty() => Some(v),
        _ if !od.is_empty() => Some(od),
        _ => None,
    };
    let pol = hub.polacz(&klient, ws, kursor.as_deref());
    let mut odp = Response::new(pol.strumien());
    *odp.status_mut() = StatusCode::OK;
    let naglowki = odp.headers_mut();
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    naglowki.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    odp
}

async fn subskrypcje(State(hub): State<Hub>, request: Request) -> Response {
    let Some(klient) = klient_ze_sciezki(request.uri().path()) else {
        return nie_znaleziono();
    };
    if klient.contains('/') {
        return nie_znaleziono();
    }
    if !poprawny_klient(&klient) {
        return crate::blad(
            422,
            "zly_klient",
            "Brak identyfikatora karty przeglądarki.",
            "Missing browser client id.",
        );
    }
    let (czesci, cialo) = request.into_parts();
    let body = match czytaj_subskrypcje(&czesci.headers, cialo).await {
        Ok(body) => body,
        Err(odp) => return odp,
    };
    let ws: Vec<String> = body
        .watki
        .into_iter()
        .filter(|w| poprawny_watek(w))
        .collect();
    let sesje: Vec<Value> = body.sesje.into_iter().filter(sesja_pasuje).collect();
    hub.subskrybuj(&klient, ws, body.panele, sesje);
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = StatusCode::NO_CONTENT;
    odp
}

pub(crate) fn router(hub: Hub) -> axum::Router {
    Router::new()
        .route("/strumien", get(strumien_sse))
        .route("/strumien/{klient}/subskrypcje", post(subskrypcje))
        .with_state(hub)
}
