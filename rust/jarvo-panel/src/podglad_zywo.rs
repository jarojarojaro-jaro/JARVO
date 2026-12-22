//! Podgląd na żywo telefonów floty, Komputera i pulpitu (`hq/plugin/podglad_zywo.py`): WebSocket
//! `GET /podglad/ws` bez prefiksu. Autoryzację (token sesji, Host, Origin) robi middleware `wejscie.rs`
//! przed przekazaniem połączenia. Protokół: klient wysyła `patrz`/`stop`/`ping` oraz `przejmij`/`oddaj`/
//! `wejscie` dla Komputera, serwer odsyła tekstowe komunikaty JSON i binarne ramki (H.264 albo JPEG).
//! Bez Pythona: stan czytany z plików instalacji, obraz z adb + scrcpy-server, kanału `ster` usługi
//! Komputera, `ffmpeg` (X11) i natywnego HTTP PhoneUse.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use futures_util::SinkExt;
use futures_util::StreamExt;
use futures_util::future::poll_fn;
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, repr_float, tekst_pythona, wczytaj_json};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::otoczenie::{Otoczenie, Proces};
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::system;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Number, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::mpsc::{self, UnboundedSender};

const SCRCPY_WERSJA: &str = "5.1";
const NARZEDZIE_SERWERA: &str = "scrcpy-server";
const PLIK_SERWERA: &str = "scrcpy-server.jar";
const NA_TELEFONIE: &str = "/data/local/tmp/jarvo-scrcpy-server-5.1.jar";
const USUN_STARE_SERWERY: &str = "for f in /data/local/tmp/jarvo-scrcpy-server-*.jar; do [ \"$f\" = /data/local/tmp/jarvo-scrcpy-server-5.1.jar ] || rm -f \"$f\"; done";
const BRAK_SERWERA: &str = "jarvo-brak-scrcpy-server";
const OPCJE_SCRCPY: [&str; 16] = [
    "log_level=warn",
    "video=true",
    "audio=false",
    "control=false",
    "tunnel_forward=true",
    "video_codec=h264",
    "max_size=1280",
    "max_fps=60",
    "video_bit_rate=4000000",
    "video_codec_options=i-frame-interval:int=2",
    "send_device_meta=true",
    "send_stream_meta=true",
    "send_frame_meta=true",
    "send_dummy_byte=true",
    "power_on=false",
    "cleanup=false",
];
const WYGASZENIE: f64 = 10.0;
const MAKS_GOP: usize = 6 << 20;
const MAKS_PAKIET: usize = 16 << 20;
const MAKS_KOLEJKI: usize = 6 << 20;
const CO_ILE_EKRAN: f64 = 5.0;
const CO_ILE_AGENT: f64 = 1.0;
const OKNO_AGENTA: f64 = 20.0;
const CZAS_MAPY: f64 = 60.0;
const KOMPUTER: &str = "komputer";
const PULPIT: &str = "pulpit";
const KLATKI_KOMPUTERA: u32 = 3;
const KLATKI_PULPITU: f64 = 3.0;
const MAKS_PULPITU: u32 = 1280;
const JAKOSC_PULPITU: u32 = 70;
const CO_ILE_ZRZUT_TELEFONU: f64 = 3.0;
const SZER_ZRZUTU_TELEFONU: u32 = 540;
const DZIALANIA_WLASCICIELA: [&str; 9] = [
    "klik", "kolko", "klawisz", "tekst", "adres", "wstecz", "dalej", "odswiez", "dialog",
];
const KONFIG: u8 = 1;
const KLUCZ: u8 = 2;
const DELTA: u8 = 3;
const JPEG: u8 = 4;
const FLAGA_SESJI: u64 = 1 << 63;
const FLAGA_KONFIG: u64 = 1 << 62;
const FLAGA_KLUCZ: u64 = 1 << 61;
const MASKA_PTS: u64 = FLAGA_KLUCZ - 1;
const PORT_CIALA: u16 = 18888;
const MAKS_GNIAZDA: usize = 100;
const USTAWIENIA: [&str; 4] = ["JARVO_PANEL_PORT", "JARVO_API_PORT", "JARVO_LEKKA", "JARVO_DODATKI"];

static NAZWA_TELEFONU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_-]{0,63}\n?\z").expect("wzór nazwy telefonu")
});
static WYMIARY_FFMPEG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)x(\d+)").expect("wzór wymiarów"));
static NASTEPNY_WIDZ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
enum BladZrodla {
    Blad(String),
    Niedostepny(String),
}

impl BladZrodla {
    fn opis(&self) -> &str {
        match self {
            BladZrodla::Blad(s) | BladZrodla::Niedostepny(s) => s,
        }
    }
}

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn opis_io(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn blad_os_z(e: &io::Error, opis: &str) -> String {
    match e.raw_os_error() {
        Some(kod) => format!("[Errno {kod}] {}: '{opis}'", system::opis_bledu(kod)),
        None => e.to_string(),
    }
}

struct FormatterPythona;

impl serde_json::ser::Formatter for FormatterPythona {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        writer.write_all(repr_float(value).as_bytes())
    }
}

fn json_kompakt(v: &Value) -> String {
    let mut cialo = Vec::new();
    let mut serializator = serde_json::Serializer::with_formatter(&mut cialo, FormatterPythona);
    v.serialize(&mut serializator).expect("serializacja JSON do pamięci");
    String::from_utf8(cialo).expect("JSON jest UTF-8")
}

fn wartosc_f64(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn czas_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn przyciete(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn ostatnie_znaki(s: &str, n: usize) -> String {
    let liczba = s.chars().count();
    if liczba <= n {
        s.to_owned()
    } else {
        s.chars().skip(liczba - n).collect()
    }
}

fn liczba_g(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

fn base64_dekoduj(s: &str) -> Result<Vec<u8>, String> {
    let mut wynik = Vec::with_capacity(s.len() * 3 / 4);
    let mut bufor: u32 = 0;
    let mut bity: u32 = 0;
    let mut padding = 0usize;
    for b in s.bytes() {
        if b == b'=' {
            padding += 1;
            continue;
        }
        if matches!(b, b'\n' | b'\r' | b' ' | b'\t') {
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("zły znak base64".to_owned()),
        };
        bufor = (bufor << 6) | u32::from(v);
        bity += 6;
        if bity >= 8 {
            bity -= 8;
            wynik.push((bufor >> bity) as u8);
            bufor = bufor & ((1 << bity) - 1);
        }
    }
    if padding > 2 || bity >= 6 {
        return Err("złe wypełnienie base64".to_owned());
    }
    Ok(wynik)
}

fn int_z_wartosci(v: &Value) -> Result<i64, String> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| "liczba za duża".to_owned())
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err("zła liczba".to_owned())
            }
        }
        Value::String(s) => parsuj::<i64>(system::py_strip(s)).ok_or_else(|| {
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(s))
        }),
        Value::Null | Value::Array(_) | Value::Object(_) => {
            Err("int() argument must be a string or a number".to_owned())
        }
    }
}

fn int_albo_zero(v: Option<&Value>) -> Result<i64, String> {
    match v {
        Some(w) if prawdziwa(w) => int_z_wartosci(w),
        _ => Ok(0),
    }
}

fn float_z_wartosci(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parsuj::<f64>(system::py_strip(s)),
        _ => None,
    }
}

fn ramka(typ: u8, czas_ms: f64, pts: i64, dane: &[u8]) -> Vec<u8> {
    let mut wynik = Vec::with_capacity(17 + dane.len());
    wynik.push(typ);
    wynik.extend_from_slice(&czas_ms.to_be_bytes());
    wynik.extend_from_slice(&pts.to_be_bytes());
    wynik.extend_from_slice(dane);
    wynik
}

fn tekst_stanu(uid: &str, stan: &str, opis: &str) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("stan".to_owned()));
    mapa.insert("u".to_owned(), Value::String(uid.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
    json_kompakt(&Value::Object(mapa))
}

fn tekst_ekran(uid: &str, wlaczony: Value, zablokowany: Value, szer: Value, wys: Value) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("ekran".to_owned()));
    mapa.insert("u".to_owned(), Value::String(uid.to_owned()));
    mapa.insert("wlaczony".to_owned(), wlaczony);
    mapa.insert("zablokowany".to_owned(), zablokowany);
    mapa.insert("szer".to_owned(), szer);
    mapa.insert("wys".to_owned(), wys);
    json_kompakt(&Value::Object(mapa))
}

fn tekst_sesji(uid: &str, w: u32, h: u32) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("sesja".to_owned()));
    mapa.insert("u".to_owned(), Value::String(uid.to_owned()));
    mapa.insert("w".to_owned(), Value::from(u64::from(w)));
    mapa.insert("h".to_owned(), Value::from(u64::from(h)));
    mapa.insert("kodek".to_owned(), Value::String("h264".to_owned()));
    json_kompakt(&Value::Object(mapa))
}

fn tekst_klatki(uid: &str, opis: &Map<String, Value>) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("klatka".to_owned()));
    mapa.insert("u".to_owned(), Value::String(uid.to_owned()));
    for klucz in ["w_css", "h_css", "tytul", "url", "przejete"] {
        mapa.insert(klucz.to_owned(), opis.get(klucz).cloned().unwrap_or(Value::Null));
    }
    json_kompakt(&Value::Object(mapa))
}

fn tekst_agenta(agent: Option<String>) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("agent".to_owned()));
    mapa.insert("agent".to_owned(), agent.map(Value::String).unwrap_or(Value::Null));
    json_kompakt(&Value::Object(mapa))
}

fn tekst_pong(t: Value, s: f64) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("pong".to_owned()));
    mapa.insert("t".to_owned(), t);
    mapa.insert("s".to_owned(), wartosc_f64(s));
    json_kompakt(&Value::Object(mapa))
}

fn tekst_witaj(czas: f64, urzadzenia: Map<String, Value>) -> String {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("witaj".to_owned()));
    mapa.insert("czas".to_owned(), wartosc_f64(czas));
    for (k, v) in urzadzenia {
        mapa.insert(k, v);
    }
    json_kompakt(&Value::Object(mapa))
}

#[derive(Clone)]
enum Wiadomosc {
    Tekst(String),
    Binarny(Vec<u8>),
}

impl Wiadomosc {
    fn rozmiar(&self) -> usize {
        match self {
            Wiadomosc::Tekst(s) => s.chars().count(),
            Wiadomosc::Binarny(b) => b.len(),
        }
    }
}

struct StanWidza {
    kolejka: VecDeque<Wiadomosc>,
    bajty: usize,
    czeka_na_klucz: bool,
    waker: Option<Waker>,
}

struct Widz {
    id: u64,
    maks: usize,
    stan: Mutex<StanWidza>,
}

impl Widz {
    fn nowy(maks: usize) -> Self {
        Self {
            id: NASTEPNY_WIDZ.fetch_add(1, Ordering::Relaxed),
            maks,
            stan: Mutex::new(StanWidza {
                kolejka: VecDeque::new(),
                bajty: 0,
                czeka_na_klucz: false,
                waker: None,
            }),
        }
    }

    fn push_locked(stan: &mut StanWidza, wiad: Wiadomosc) {
        stan.bajty += wiad.rozmiar();
        stan.kolejka.push_back(wiad);
    }

    fn daj(&self, wiad: Wiadomosc) {
        let waker = {
            let mut stan = zablokuj(&self.stan);
            Self::push_locked(&mut stan, wiad);
            stan.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn daj_tekst(&self, tekst: String) {
        self.daj(Wiadomosc::Tekst(tekst));
    }

    fn daj_binarny(&self, dane: Vec<u8>) {
        self.daj(Wiadomosc::Binarny(dane));
    }

    fn bajty(&self) -> usize {
        zablokuj(&self.stan).bajty
    }

    fn ustaw_czeka_na_klucz(&self, wartosc: bool) {
        zablokuj(&self.stan).czeka_na_klucz = wartosc;
    }

    fn porzuc_zaleglosci(&self) {
        let waker = {
            let mut stan = zablokuj(&self.stan);
            let mut zostaje = VecDeque::new();
            while let Some(wiad) = stan.kolejka.pop_front() {
                if matches!(&wiad, Wiadomosc::Tekst(_)) {
                    zostaje.push_back(wiad);
                }
            }
            stan.bajty = 0;
            for wiad in zostaje {
                stan.bajty += wiad.rozmiar();
                stan.kolejka.push_back(wiad);
            }
            if stan.kolejka.is_empty() { None } else { stan.waker.take() }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn wideo(&self, typ: u8, r: &[u8], config: Option<&[u8]>) {
        let waker = {
            let mut stan = zablokuj(&self.stan);
            if stan.czeka_na_klucz {
                if typ != KLUCZ {
                    return;
                }
                stan.czeka_na_klucz = false;
                if let Some(c) = config {
                    Self::push_locked(&mut stan, Wiadomosc::Binarny(c.to_vec()));
                }
                Self::push_locked(&mut stan, Wiadomosc::Binarny(r.to_vec()));
            } else if typ != KONFIG && stan.bajty + r.len() > self.maks {
                let mut zostaje = VecDeque::new();
                while let Some(wiad) = stan.kolejka.pop_front() {
                    if matches!(&wiad, Wiadomosc::Tekst(_)) {
                        zostaje.push_back(wiad);
                    }
                }
                stan.bajty = 0;
                for wiad in zostaje {
                    stan.bajty += wiad.rozmiar();
                    stan.kolejka.push_back(wiad);
                }
                if typ != KLUCZ {
                    stan.czeka_na_klucz = true;
                    return;
                }
                if let Some(c) = config {
                    Self::push_locked(&mut stan, Wiadomosc::Binarny(c.to_vec()));
                }
                Self::push_locked(&mut stan, Wiadomosc::Binarny(r.to_vec()));
            } else {
                Self::push_locked(&mut stan, Wiadomosc::Binarny(r.to_vec()));
            }
            stan.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    async fn wez(&self) -> Wiadomosc {
        poll_fn(|cx| {
            let mut stan = zablokuj(&self.stan);
            if let Some(wiad) = stan.kolejka.pop_front() {
                stan.bajty = stan.bajty.saturating_sub(wiad.rozmiar());
                Poll::Ready(wiad)
            } else {
                stan.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

struct Gop {
    maks: usize,
    sesja: Option<String>,
    config: Option<Vec<u8>>,
    klatki: Vec<Vec<u8>>,
    rozmiar: usize,
}

impl Gop {
    fn nowy(maks: usize) -> Self {
        Self {
            maks,
            sesja: None,
            config: None,
            klatki: Vec::new(),
            rozmiar: 0,
        }
    }

    fn nowa_sesja(&mut self, opis: String) {
        self.sesja = Some(opis);
        self.config = None;
        self.klatki.clear();
        self.rozmiar = 0;
    }

    fn dodaj(&mut self, typ: u8, r: &[u8]) {
        if typ == KONFIG {
            self.config = Some(r.to_vec());
            self.klatki.clear();
            self.rozmiar = 0;
        } else if typ == KLUCZ {
            self.klatki = vec![r.to_vec()];
            self.rozmiar = r.len();
        } else if !self.klatki.is_empty() {
            self.klatki.push(r.to_vec());
            self.rozmiar += r.len();
            if self.rozmiar > self.maks {
                self.klatki.clear();
                self.rozmiar = 0;
            }
        }
    }

    fn na_start(&self) -> Vec<Wiadomosc> {
        let mut wynik = Vec::new();
        if let Some(sesja) = &self.sesja
            && !sesja.is_empty()
        {
            wynik.push(Wiadomosc::Tekst(sesja.clone()));
        }
        if let Some(config) = &self.config {
            wynik.push(Wiadomosc::Binarny(config.clone()));
            for klatka in &self.klatki {
                wynik.push(Wiadomosc::Binarny(klatka.clone()));
            }
        }
        wynik
    }

    fn wyczysc(&mut self) {
        self.nowa_sesja(String::new());
        self.sesja = None;
    }
}

enum Zdarzenie {
    Stan(String, String),
    Sesja(u32, u32),
    Pakiet {
        konfig: bool,
        klucz: bool,
        pts: u64,
        dane: Vec<u8>,
    },
    Jpeg {
        dane: Vec<u8>,
        opis: Map<String, Value>,
    },
}

type ZrodloFuture = Pin<Box<dyn Future<Output = Result<(), BladZrodla>> + Send>>;
type ZrodloFn = Arc<dyn Fn(UnboundedSender<Result<Zdarzenie, BladZrodla>>) -> ZrodloFuture + Send + Sync>;
type CzujnikFuture = Pin<Box<dyn Future<Output = ()> + Send>>;
type CzujnikFn = Arc<dyn Fn(Arc<Strumien>) -> CzujnikFuture + Send + Sync>;

struct StanStrumienia {
    widzowie: HashMap<u64, Arc<Widz>>,
    gop: Gop,
    jpeg: Vec<Wiadomosc>,
    stan: String,
    ekran: Option<String>,
    zadanie: Option<tokio::task::JoinHandle<()>>,
    czujnik: Option<tokio::task::JoinHandle<()>>,
    stop: Option<tokio::task::JoinHandle<()>>,
}

struct Strumien {
    uid: String,
    wygaszenie: Duration,
    zrodlo: ZrodloFn,
    czujnik: Option<CzujnikFn>,
    stan: Mutex<StanStrumienia>,
}

impl Strumien {
    fn nowy(uid: String, zrodlo: ZrodloFn, czujnik: Option<CzujnikFn>, wygaszenie: Duration) -> Self {
        let stan = tekst_stanu(&uid, "laczy", "");
        Self {
            uid,
            wygaszenie,
            zrodlo,
            czujnik,
            stan: Mutex::new(StanStrumienia {
                widzowie: HashMap::new(),
                gop: Gop::nowy(MAKS_GOP),
                jpeg: Vec::new(),
                stan,
                ekran: None,
                zadanie: None,
                czujnik: None,
                stop: None,
            }),
        }
    }

    fn dolacz(self: &Arc<Self>, widz: Arc<Widz>) {
        let czujnik = self.czujnik.clone();
        let mut stan = zablokuj(&self.stan);
        if let Some(stop) = stan.stop.take() {
            stop.abort();
        }
        stan.widzowie.insert(widz.id, Arc::clone(&widz));
        widz.daj_tekst(stan.stan.clone());
        if let Some(ekran) = &stan.ekran {
            widz.daj_tekst(ekran.clone());
        }
        for wiad in stan.gop.na_start() {
            widz.daj(wiad);
        }
        for wiad in &stan.jpeg {
            widz.daj(wiad.clone());
        }
        let dziala = stan.zadanie.as_ref().is_some_and(|z| !z.is_finished());
        if !dziala {
            let ja = Arc::clone(self);
            stan.zadanie = Some(tokio::spawn(async move { petla(ja).await }));
            if let Some(cz) = czujnik {
                let ja2 = Arc::clone(self);
                stan.czujnik = Some(tokio::spawn(async move { cz(ja2).await }));
            }
        }
    }

    fn odlacz(self: &Arc<Self>, id: u64) {
        let mut stan = zablokuj(&self.stan);
        stan.widzowie.remove(&id);
        let dziala = stan.zadanie.as_ref().is_some_and(|z| !z.is_finished());
        if stan.widzowie.is_empty() && dziala && stan.stop.is_none() {
            let slaby = Arc::downgrade(self);
            let wygaszenie = self.wygaszenie;
            let zadanie = tokio::spawn(async move {
                tokio::time::sleep(wygaszenie).await;
                if let Some(strumien) = slaby.upgrade() {
                    strumien.zatrzymaj();
                }
            });
            stan.stop = Some(zadanie);
        }
    }

    fn zatrzymaj(self: &Arc<Self>) {
        let mut stan = zablokuj(&self.stan);
        if let Some(stop) = stan.stop.take() {
            stop.abort();
        }
        if !stan.widzowie.is_empty() {
            return;
        }
        if let Some(zadanie) = stan.zadanie.take() {
            zadanie.abort();
        }
        if let Some(czujnik) = stan.czujnik.take() {
            czujnik.abort();
        }
        stan.gop.wyczysc();
        stan.jpeg.clear();
        stan.ekran = None;
        stan.stan = tekst_stanu(&self.uid, "laczy", "");
    }

    fn ustaw_stan(&self, stan: &str, opis: &str) {
        let nowy = tekst_stanu(&self.uid, stan, opis);
        let widzowie = {
            let mut s = zablokuj(&self.stan);
            if nowy == s.stan {
                return;
            }
            s.stan = nowy.clone();
            s.widzowie.values().cloned().collect::<Vec<_>>()
        };
        for widz in widzowie {
            widz.daj_tekst(nowy.clone());
        }
    }

    fn ustaw_ekran(&self, wlaczony: Value, zablokowany: Value, szer: Value, wys: Value) {
        let nowy = tekst_ekran(&self.uid, wlaczony, zablokowany, szer, wys);
        let widzowie = {
            let mut s = zablokuj(&self.stan);
            if s.ekran.as_deref() == Some(nowy.as_str()) {
                return;
            }
            s.ekran = Some(nowy.clone());
            s.widzowie.values().cloned().collect::<Vec<_>>()
        };
        for widz in widzowie {
            widz.daj_tekst(nowy.clone());
        }
    }

    fn gop_wyczysc(&self) {
        zablokuj(&self.stan).gop.wyczysc();
    }

    fn zdarzenie(&self, ev: Zdarzenie) {
        match ev {
            Zdarzenie::Stan(stan, opis) => self.ustaw_stan(&stan, &opis),
            Zdarzenie::Sesja(w, h) => {
                let opis = tekst_sesji(&self.uid, w, h);
                let widzowie = {
                    let mut s = zablokuj(&self.stan);
                    s.gop.nowa_sesja(opis.clone());
                    s.widzowie.values().cloned().collect::<Vec<_>>()
                };
                for widz in widzowie {
                    widz.daj_tekst(opis.clone());
                }
            }
            Zdarzenie::Pakiet { konfig, klucz, pts, dane } => {
                let typ = if konfig { KONFIG } else if klucz { KLUCZ } else { DELTA };
                let r = ramka(typ, czas_epoch() * 1000.0, pts as i64, &dane);
                let (config, widzowie) = {
                    let mut s = zablokuj(&self.stan);
                    s.gop.dodaj(typ, &r);
                    let config = s.gop.config.clone();
                    let widzowie = s.widzowie.values().cloned().collect::<Vec<_>>();
                    (config, widzowie)
                };
                for widz in widzowie {
                    widz.wideo(typ, &r, config.as_deref());
                }
                if typ != KONFIG {
                    self.ustaw_stan("dziala", "");
                }
            }
            Zdarzenie::Jpeg { dane, opis } => {
                let nr = int_albo_zero(opis.get("nr")).unwrap_or(0);
                let r = ramka(JPEG, czas_epoch() * 1000.0, nr, &dane);
                let o = tekst_klatki(&self.uid, &opis);
                let widzowie = {
                    let mut s = zablokuj(&self.stan);
                    s.jpeg = vec![Wiadomosc::Tekst(o.clone()), Wiadomosc::Binarny(r.clone())];
                    s.widzowie.values().cloned().collect::<Vec<_>>()
                };
                for widz in widzowie {
                    if widz.bajty() > widz.maks {
                        widz.porzuc_zaleglosci();
                    }
                    widz.daj_tekst(o.clone());
                    widz.daj_binarny(r.clone());
                }
                self.ustaw_stan("dziala", "");
            }
        }
    }
}

async fn petla(strumien: Arc<Strumien>) {
    let mut proba: u32 = 0;
    loop {
        let (tx, mut rx) = mpsc::unbounded_channel::<Result<Zdarzenie, BladZrodla>>();
        let fabryka = Arc::clone(&strumien.zrodlo);
        let mut zrodlo = fabryka(tx);
        let wynik = loop {
            tokio::select! {
                res = &mut zrodlo => {
                    let wynik = match res {
                        Ok(()) => BladZrodla::Blad("strumień się skończył".to_owned()),
                        Err(e) => e,
                    };
                    while let Ok(ev) = rx.try_recv() {
                        if let Ok(ev) = ev {
                            let reset = matches!(&ev, Zdarzenie::Pakiet { .. } | Zdarzenie::Jpeg { .. });
                            strumien.zdarzenie(ev);
                            if reset {
                                proba = 0;
                            }
                        }
                    }
                    break wynik;
                }
                ev = rx.recv() => {
                    match ev {
                        Some(Ok(ev)) => {
                            let reset = matches!(&ev, Zdarzenie::Pakiet { .. } | Zdarzenie::Jpeg { .. });
                            strumien.zdarzenie(ev);
                            if reset {
                                proba = 0;
                            }
                        }
                        Some(Err(e)) => break e,
                        None => tokio::task::yield_now().await,
                    }
                }
            }
        };
        match wynik {
            BladZrodla::Niedostepny(opis) => {
                strumien.ustaw_stan("niedostepny", &opis);
                tokio::time::sleep(Duration::from_secs_f64(30.0)).await;
            }
            BladZrodla::Blad(opis) => {
                proba += 1;
                strumien.gop_wyczysc();
                strumien.ustaw_stan("poza_siecia", &przyciete(&opis, 200));
                let sekundy = 15.0_f64.min(0.5 * 2_f64.powi(proba.min(5) as i32));
                tokio::time::sleep(Duration::from_secs_f64(sekundy)).await;
            }
        }
    }
}

#[derive(Debug)]
enum ZdarzenieScrcpy {
    Sesja(u32, u32),
    Pakiet {
        konfig: bool,
        klucz: bool,
        pts: u64,
        dane: Vec<u8>,
    },
}

enum Etap {
    Proba,
    Urzadzenie,
    Kodek,
    Naglowek,
}

struct ParserScrcpy {
    bufor: Vec<u8>,
    etap: Etap,
}

impl ParserScrcpy {
    fn nowy(bajt_proby: bool) -> Self {
        Self {
            bufor: Vec::new(),
            etap: if bajt_proby { Etap::Proba } else { Etap::Urzadzenie },
        }
    }

    fn dodaj(&mut self, dane: &[u8]) -> Result<Vec<ZdarzenieScrcpy>, String> {
        self.bufor.extend_from_slice(dane);
        let mut wynik = Vec::new();
        let mut poz = 0usize;
        loop {
            let zostalo = self.bufor.len() - poz;
            match self.etap {
                Etap::Proba => {
                    if zostalo < 1 {
                        break;
                    }
                    poz += 1;
                    self.etap = Etap::Urzadzenie;
                }
                Etap::Urzadzenie => {
                    if zostalo < 64 {
                        break;
                    }
                    poz += 64;
                    self.etap = Etap::Kodek;
                }
                Etap::Kodek => {
                    if zostalo < 4 {
                        break;
                    }
                    let kod = u32::from_be_bytes(self.bufor[poz..poz + 4].try_into().unwrap());
                    poz += 4;
                    match kod {
                        0 => return Err("telefon wyłączył obraz".to_owned()),
                        1 => return Err("błąd konfiguracji na telefonie".to_owned()),
                        0x6832_3634 | 0x6832_3635 | 0x0061_7631 => {}
                        _ => return Err(format!("nieznany kodek {kod:#x}")),
                    }
                    self.etap = Etap::Naglowek;
                }
                Etap::Naglowek => {
                    if zostalo < 12 {
                        break;
                    }
                    let pierwsze = u64::from_be_bytes(self.bufor[poz..poz + 8].try_into().unwrap());
                    if pierwsze & FLAGA_SESJI != 0 {
                        let w = u32::from_be_bytes(self.bufor[poz + 4..poz + 8].try_into().unwrap());
                        let h = u32::from_be_bytes(self.bufor[poz + 8..poz + 12].try_into().unwrap());
                        wynik.push(ZdarzenieScrcpy::Sesja(w, h));
                        poz += 12;
                        continue;
                    }
                    let rozmiar =
                        u32::from_be_bytes(self.bufor[poz + 8..poz + 12].try_into().unwrap()) as usize;
                    if rozmiar > MAKS_PAKIET {
                        return Err(format!("pakiet {rozmiar} B"));
                    }
                    if zostalo < 12 + rozmiar {
                        break;
                    }
                    let dane_p = self.bufor[poz + 12..poz + 12 + rozmiar].to_vec();
                    let konfig = pierwsze & FLAGA_KONFIG != 0;
                    let klucz = pierwsze & FLAGA_KLUCZ != 0;
                    let pts = if konfig { 0 } else { pierwsze & MASKA_PTS };
                    wynik.push(ZdarzenieScrcpy::Pakiet { konfig, klucz, pts, dane: dane_p });
                    poz += 12 + rozmiar;
                }
            }
        }
        if poz > 0 {
            self.bufor.drain(..poz);
        }
        Ok(wynik)
    }
}

#[derive(Clone, Default)]
struct EkranInfo {
    wlaczony: Value,
    zablokowany: Value,
    szer: Value,
    wys: Value,
}

#[derive(Clone, Default)]
struct TelefonInfo {
    rodzaj: Option<String>,
    serial: Option<String>,
    ekran: Option<EkranInfo>,
}

#[derive(Default)]
struct KonfigTelefonu {
    rodzaj: Option<String>,
    serial: Option<String>,
    host: Option<String>,
    port: u16,
    token: Option<String>,
}

struct Telefony {
    phoneuse: PathBuf,
    stan_phoneuse: PathBuf,
    przydzialy: Map<String, Value>,
    adresy: Map<String, Value>,
    http: Option<reqwest::Client>,
    mapa: tokio::sync::Mutex<Option<(Instant, Vec<(String, TelefonInfo)>)>>,
}

impl Telefony {
    fn z_konfiguracji(stan: &Path) -> Option<Self> {
        let tekst = std::fs::read_to_string(stan.join("telefon.json")).ok()?;
        let dane: Value = serde_json::from_str(&tekst).ok()?;
        let mapa = dane.as_object()?;
        if !mapa.get("wlaczony").is_some_and(prawdziwa)
            || !mapa.get("serwer").is_some_and(prawdziwa)
        {
            return None;
        }
        let dom = mapa
            .get("dom")
            .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
            .filter(|s| !s.is_empty());
        let dom_path = dom
            .map(PathBuf::from)
            .unwrap_or_else(|| system::dom().unwrap_or_else(|_| PathBuf::from(".")));
        let phoneuse = dom_path.join(".phoneuse");
        let stan_phoneuse = std::env::var("PHONEUSE_STATE_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| phoneuse.join("state"));
        let mut przydzialy = Map::new();
        if let Some(Value::Object(profile)) = mapa.get("profile") {
            for (profil, telefon) in profile {
                if let Value::String(nazwa) = telefon
                    && NAZWA_TELEFONU.is_match(nazwa)
                {
                    przydzialy.insert(profil.clone(), Value::String(nazwa.clone()));
                }
            }
        }
        let adresy = match mapa.get("adresy") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .no_proxy()
            .build()
            .ok();
        Some(Self {
            phoneuse,
            stan_phoneuse,
            przydzialy,
            adresy,
            http,
            mapa: tokio::sync::Mutex::new(None),
        })
    }

    fn nazwy(&self) -> Vec<String> {
        let mut inne = BTreeSet::new();
        if let Ok(wpisy) = std::fs::read_dir(self.phoneuse.join("phones")) {
            for wpis in wpisy.flatten() {
                let nazwa = wpis.file_name();
                let nazwa = nazwa.to_string_lossy();
                if nazwa.starts_with('.') {
                    continue;
                }
                if let Some(stem) = nazwa.strip_suffix(".env")
                    && !stem.is_empty()
                {
                    inne.insert(stem.to_owned());
                }
            }
        }
        let mut wynik = vec!["first".to_owned()];
        for nazwa in inne {
            if nazwa != "first" {
                wynik.push(nazwa);
            }
        }
        wynik
    }

    fn wczytaj_env(&self, nazwa: &str) -> Option<KonfigTelefonu> {
        let tekst = std::fs::read_to_string(self.phoneuse.join("phones").join(format!("{nazwa}.env"))).ok()?;
        let mut konfig = KonfigTelefonu::default();
        for linia in tekst.lines() {
            let linia = linia.trim();
            if linia.is_empty() || linia.starts_with('#') {
                continue;
            }
            let linia = linia.strip_prefix("export ").unwrap_or(linia);
            let Some((klucz, wartosc)) = linia.split_once('=') else {
                continue;
            };
            let klucz = klucz.trim().to_ascii_lowercase();
            let mut wartosc = wartosc.trim();
            if wartosc.len() >= 2
                && ((wartosc.starts_with('"') && wartosc.ends_with('"'))
                    || (wartosc.starts_with('\'') && wartosc.ends_with('\'')))
            {
                wartosc = &wartosc[1..wartosc.len() - 1];
            }
            let wartosc = wartosc.trim();
            if wartosc.is_empty() {
                continue;
            }
            if konfig.token.is_none() && klucz.contains("token") {
                konfig.token = Some(wartosc.to_owned());
            }
            if konfig.rodzaj.is_none()
                && (klucz.contains("kind")
                    || klucz.contains("rodzaj")
                    || klucz.contains("type")
                    || klucz.contains("platform"))
            {
                let maly = wartosc.to_lowercase();
                konfig.rodzaj = Some(if maly.contains("ios") || maly.contains("iphone") {
                    "ios".to_owned()
                } else if maly.contains("android") {
                    "android".to_owned()
                } else {
                    maly
                });
            }
            if konfig.serial.is_none()
                && (klucz.contains("serial")
                    || klucz == "adb"
                    || (klucz.contains("adb")
                        && !klucz.contains("path")
                        && !klucz.contains("bin")
                        && !klucz.contains("exe")
                        && !klucz.contains("key")))
            {
                konfig.serial = Some(wartosc.to_owned());
            }
            if klucz.contains("port")
                && let Ok(port) = wartosc.parse::<u16>()
                && port != 0
            {
                konfig.port = port;
            }
            if konfig.host.is_none()
                && !klucz.contains("token")
                && (klucz.contains("host")
                    || klucz_zawiera(
                        &klucz,
                        &["url", "ip", "adres", "address", "addr", "server", "serwer"],
                    ))
            {
                ustaw_host(&mut konfig, wartosc);
            }
        }
        Some(konfig)
    }

    fn konfig(&self, nazwa: &str) -> KonfigTelefonu {
        let z_pliku = self.wczytaj_env(nazwa);
        let ma_plik = z_pliku.is_some();
        let mut konfig = z_pliku.unwrap_or_default();
        if konfig.port == 0 {
            konfig.port = PORT_CIALA;
        }
        if let Some(adres) = self.adresy.get(nazwa)
            && prawdziwa(adres)
        {
            let tekst = tekst_pythona(adres);
            if konfig.serial.is_none() {
                konfig.serial = Some(tekst.clone());
            }
            if konfig.rodzaj.is_none() {
                konfig.rodzaj = Some("android".to_owned());
            }
            if konfig.host.is_none() {
                let host = tekst.rsplit_once(':').map_or(tekst.as_str(), |(h, _)| h);
                let host = system::py_strip(host);
                if !host.is_empty() {
                    konfig.host = Some(host.to_owned());
                }
            }
        }
        if ma_plik && konfig.host.is_none() {
            konfig.host = Some("127.0.0.1".to_owned());
        }
        konfig
    }

    fn token_globalny(&self) -> Option<String> {
        let tekst = std::fs::read_to_string(self.phoneuse.join("body_token")).ok()?;
        let token = system::py_strip(&tekst).to_owned();
        if token.is_empty() { None } else { Some(token) }
    }

    async fn get_phoneuse(
        &self,
        nazwa: &str,
        sciezka: &str,
        czas: Duration,
    ) -> Result<(u16, Vec<u8>), String> {
        let konfig = self.konfig(nazwa);
        let host = konfig
            .host
            .ok_or_else(|| format!("PhoneUse nie zna telefonu {nazwa}: brak adresu"))?;
        let token = konfig.token.or_else(|| self.token_globalny());
        let klient = self
            .http
            .as_ref()
            .ok_or_else(|| "brak klienta HTTP".to_owned())?;
        let url = format!("http://{host}:{}{sciezka}", konfig.port);
        for proba in 0..=2 {
            let mut zadanie = klient.get(url.as_str()).timeout(czas);
            if let Some(token) = &token {
                zadanie = match proba {
                    0 => zadanie.header("Authorization", format!("Bearer {token}")),
                    1 => zadanie.header("X-Token", token.as_str()),
                    _ => zadanie.header("X-PhoneUse-Token", token.as_str()),
                };
            }
            let odp = zadanie.send().await.map_err(|e| e.to_string())?;
            let status = odp.status().as_u16();
            let dane = odp.bytes().await.map_err(|e| e.to_string())?.to_vec();
            if (status == 401 || status == 403) && token.is_some() && proba < 2 {
                continue;
            }
            if status == 401 || status == 403 {
                return Err(format!("HTTP {status}"));
            }
            return Ok((status, dane));
        }
        Err("HTTP 401".to_owned())
    }

    async fn ping_ekran(&self, nazwa: &str) -> Option<EkranInfo> {
        let (_, dane) = self
            .get_phoneuse(nazwa, "/ping", Duration::from_secs(4))
            .await
            .ok()?;
        let dane: Value = serde_json::from_slice(&dane).ok()?;
        let mapa = dane.as_object()?;
        let wlaczony = mapa.get("screen_on").cloned().unwrap_or(Value::Null);
        let zablokowany = mapa.get("locked").cloned().unwrap_or(Value::Null);
        let caps = mapa.get("caps").filter(|v| prawdziwa(v));
        let screen = match caps {
            None => None,
            Some(Value::Object(m)) => match m.get("screen") {
                None => None,
                Some(v) if !prawdziwa(v) => None,
                Some(Value::Object(s)) => Some(s),
                Some(_) => return None,
            },
            Some(_) => return None,
        };
        let (szer, wys) = match screen {
            Some(s) => (
                s.get("w").cloned().unwrap_or(Value::Null),
                s.get("h").cloned().unwrap_or(Value::Null),
            ),
            None => (Value::Null, Value::Null),
        };
        Some(EkranInfo {
            wlaczony,
            zablokowany,
            szer,
            wys,
        })
    }

    async fn zapytaj(&self, ping: Option<&str>) -> Result<Vec<(String, TelefonInfo)>, BladZrodla> {
        let mut wynik = Vec::new();
        for nazwa in self.nazwy() {
            let konfig = self.konfig(&nazwa);
            let mut info = TelefonInfo {
                rodzaj: konfig.rodzaj,
                serial: konfig.serial,
                ekran: None,
            };
            if ping == Some(nazwa.as_str()) && info.rodzaj.as_deref() == Some("android") {
                info.ekran = self.ping_ekran(&nazwa).await;
            }
            if NAZWA_TELEFONU.is_match(&nazwa) {
                wynik.push((nazwa, info));
            }
        }
        Ok(wynik)
    }

    async fn mapa(&self) -> Result<Vec<(String, TelefonInfo)>, BladZrodla> {
        let mut cache = self.mapa.lock().await;
        if let Some((kiedy, dane)) = cache.as_ref() {
            if kiedy.elapsed().as_secs_f64() <= CZAS_MAPY {
                return Ok(dane.clone());
            }
        }
        let dane = self.zapytaj(None).await?;
        *cache = Some((Instant::now(), dane.clone()));
        Ok(dane)
    }

    async fn ekran(&self, nazwa: &str) -> Result<Option<EkranInfo>, BladZrodla> {
        let dane = self.zapytaj(Some(nazwa)).await?;
        let ekran = dane
            .iter()
            .find(|(n, _)| n.as_str() == nazwa)
            .and_then(|(_, i)| i.ekran.clone());
        *self.mapa.lock().await = Some((Instant::now(), dane));
        Ok(ekran)
    }

    fn zajety(&self, teraz: Option<f64>) -> Option<String> {
        let teraz = teraz.unwrap_or_else(czas_epoch);
        let mut najlepszy: Option<String> = None;
        let mut czas = 0.0_f64;
        let wpisy = std::fs::read_dir(&self.stan_phoneuse).ok()?;
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            let Some(stem) = nazwa.strip_suffix(".busy") else {
                continue;
            };
            if !NAZWA_TELEFONU.is_match(stem) {
                continue;
            }
            let Ok(meta) = wpis.metadata() else {
                continue;
            };
            let Ok(mtime) = meta.modified() else {
                continue;
            };
            let t = match mtime.duration_since(UNIX_EPOCH) {
                Ok(d) => d.as_secs_f64(),
                Err(e) => -e.duration().as_secs_f64(),
            };
            if teraz - t <= OKNO_AGENTA && t > czas {
                najlepszy = Some(stem.to_owned());
                czas = t;
            }
        }
        najlepszy
    }
}

fn klucz_zawiera(klucz: &str, czesci: &[&str]) -> bool {
    czesci.iter().any(|c| klucz.contains(c))
}

fn ustaw_host(konfig: &mut KonfigTelefonu, wartosc: &str) {
    let mut v = wartosc.trim();
    if let Some((_, reszta)) = v.split_once("://") {
        v = reszta;
    }
    let v = v.split('/').next().unwrap_or(v);
    if let Some((host, port)) = v.rsplit_once(':') {
        if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(port) = port.parse::<u16>()
                && port != 0
            {
                konfig.port = port;
            }
            konfig.host = Some(host.to_owned());
            return;
        }
    }
    if !v.is_empty() {
        konfig.host = Some(v.to_owned());
    }
}

struct Pulpit {
    root: PathBuf,
    ekran: String,
    xauthority: Option<PathBuf>,
    zamek: Option<PathBuf>,
}

impl Pulpit {
    fn z_otoczenia(root: &Path) -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let ekran = std::env::var("JARVO_PULPIT_DISPLAY")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()))
            .or_else(|| {
                if Path::new("/tmp/.X11-unix/X0").exists() {
                    Some(":0".to_owned())
                } else {
                    None
                }
            })?;
        let dom = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| system::dom().ok());
        let xa = std::env::var("XAUTHORITY")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| dom.map(|d| d.join(".Xauthority")));
        let xauthority = xa.filter(|p| p.is_file());
        Some(Self {
            root: root.to_path_buf(),
            ekran,
            xauthority,
            zamek: Some(root.join("stan").join("pulpit").join("zamek.json")),
        })
    }

    fn srodowisko(&self) -> Vec<(String, OsString)> {
        let mut wynik = Vec::new();
        for nazwa in ["PATH", "HOME", "LANG", "LC_ALL", "USER"] {
            if let Some(v) = std::env::var_os(nazwa) {
                wynik.push((nazwa.to_owned(), v));
            }
        }
        wynik.push(("DISPLAY".to_owned(), OsString::from(self.ekran.as_str())));
        if let Some(xa) = &self.xauthority {
            wynik.push(("XAUTHORITY".to_owned(), xa.as_os_str().to_os_string()));
        }
        wynik
    }

    fn ffmpeg(&self) -> Option<PathBuf> {
        if let Some(p) = jarvo_rdzen::przenosne::program(OsStr::new("ffmpeg"), None) {
            return Some(PathBuf::from(p));
        }
        let narz = jarvo_rdzen::srodowisko::narzedzia_stanu(&self.root.join("stan"));
        let mapa = narz.as_object()?;
        let nazwa = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        for wpis in mapa.values() {
            let Some(m) = wpis.as_object() else {
                continue;
            };
            let Some(Value::Array(biny)) = m.get("bin") else {
                continue;
            };
            for b in biny {
                if let Value::String(katalog) = b {
                    let p = Path::new(katalog).join(nazwa);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    fn zajety(&self, teraz: f64) -> Option<String> {
        let zamek = self.zamek.as_ref()?;
        let tekst = std::fs::read_to_string(zamek).ok()?;
        let dane: Value = serde_json::from_str(&tekst).ok()?;
        let mapa = dane.as_object()?;
        let czas_wart = mapa.get("czas").cloned().unwrap_or(Value::Null);
        let czas = if prawdziwa(&czas_wart) {
            float_z_wartosci(&czas_wart)?
        } else {
            0.0
        };
        let kto_wart = mapa.get("kto").cloned().unwrap_or(Value::Null);
        let kto = if prawdziwa(&kto_wart) {
            tekst_pythona(&kto_wart)
        } else {
            "agent".to_owned()
        };
        if (0.0..=OKNO_AGENTA).contains(&(teraz - czas)) {
            Some(kto.chars().take(80).collect())
        } else {
            None
        }
    }
}

struct Komputer {
    root: PathBuf,
}

impl Komputer {
    fn katalog_stanu(&self) -> PathBuf {
        self.root.join("stan").join("komputer")
    }

    fn pid_uslugi(&self) -> Option<i64> {
        let tekst = std::fs::read_to_string(self.katalog_stanu().join("usluga.json")).ok()?;
        let dane: Value = serde_json::from_str(&tekst).ok()?;
        let pid = dane.as_object()?.get("pid")?;
        match pid {
            Value::Number(n) => n.as_i64().filter(|p| *p > 0),
            Value::Bool(b) if *b => Some(1),
            _ => None,
        }
    }

    fn skrot(root: &Path) -> String {
        let rozw = system::rozwin_dom(root.as_os_str()).unwrap_or_else(|_| root.to_path_buf());
        let pelna = match system::realpath(rozw.as_os_str()) {
            Ok(p) => p,
            Err(_) => match system::abspath(rozw.as_os_str()) {
                Ok(p) => p,
                Err(_) => rozw,
            },
        };
        let norm = system::normcase(pelna.as_os_str());
        let tekst = norm.to_string_lossy();
        sha256_hex(tekst.as_bytes()).chars().take(16).collect()
    }

    #[cfg(windows)]
    fn adres(&self) -> String {
        format!(r"\\.\pipe\jarvo-komputer-ster-{}", Self::skrot(&self.root))
    }

    #[cfg(not(windows))]
    fn adres(&self) -> String {
        let skrot = Self::skrot(&self.root);
        let katalog = self.katalog_stanu();
        let kandydat = katalog.join("ster.sock");
        if kandydat.as_os_str().as_encoded_bytes().len() <= MAKS_GNIAZDA {
            return tekst_sciezki(&kandydat);
        }
        let uid = uid_procesu();
        let mut p = kandydat;
        for baza in [std::env::temp_dir(), PathBuf::from("/tmp")] {
            p = baza.join(format!("jarvo-{uid}-{skrot}-k")).join("ster.sock");
            if p.as_os_str().as_encoded_bytes().len() <= MAKS_GNIAZDA {
                break;
            }
        }
        tekst_sciezki(&p)
    }

    fn token(&self) -> Result<String, BladZrodla> {
        let tekst = std::fs::read_to_string(self.katalog_stanu().join("wlasciciel.klucz"))
            .map_err(|_| BladZrodla::Niedostepny("Brak tokenu właściciela Komputera.".to_owned()))?;
        Ok(system::py_strip(&tekst).to_owned())
    }

    async fn zapytaj(
        &self,
        polecenie: &Value,
        czas: Duration,
        maks: usize,
    ) -> Result<Value, BladZrodla> {
        if self.pid_uslugi().is_none() {
            return Err(BladZrodla::Niedostepny(
                "Komputer Jarva jest wyłączony (jarvo komputer on).".to_owned(),
            ));
        }
        let token = self.token()?;
        let mut pelne = polecenie.clone();
        if let Value::Object(mapa) = &mut pelne {
            mapa.insert("token".to_owned(), Value::String(token));
        }
        let adres = self.adres();
        let dane = format!("{}\n", dumps(&pelne, false, false, None));
        let linia = kanal_wyslij(&adres, dane.as_bytes(), czas, maks).await?;
        let linia = match linia.iter().position(|&b| b == b'\n') {
            Some(i) => &linia[..i],
            None => &linia[..],
        };
        if linia.is_empty() {
            return Ok(Value::Object(Map::new()));
        }
        let odp: Value = serde_json::from_slice(linia)
            .map_err(|_| BladZrodla::Blad("Komputer odpowiedział nie po JSON-owemu.".to_owned()))?;
        if odp.is_object() {
            Ok(odp)
        } else {
            let mut mapa = Map::new();
            mapa.insert("ok".to_owned(), Value::Bool(false));
            mapa.insert("blad".to_owned(), Value::String("zła odpowiedź".to_owned()));
            Ok(Value::Object(mapa))
        }
    }
}

#[cfg(unix)]
fn uid_procesu() -> u32 {
    use std::os::unix::fs::MetadataExt;
    let p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    std::fs::metadata(p).map(|m| m.uid()).unwrap_or(0)
}

#[cfg(unix)]
async fn kanal_polacz(adres: &str) -> Result<tokio::net::UnixStream, BladZrodla> {
    if !Path::new(adres).exists() {
        return Err(BladZrodla::Blad(
            "Komputer Jarva nie działa (brak gniazda usługi).".to_owned(),
        ));
    }
    tokio::net::UnixStream::connect(adres)
        .await
        .map_err(|e| BladZrodla::Blad(format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e))))
}

#[cfg(windows)]
async fn kanal_polacz(
    adres: &str,
) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, BladZrodla> {
    tokio::net::windows::named_pipe::ClientOptions::new()
        .open(adres)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                BladZrodla::Blad("Komputer Jarva nie działa (brak kanału usługi).".to_owned())
            } else {
                BladZrodla::Blad(format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e)))
            }
        })
}

async fn kanal_wyslij(
    adres: &str,
    dane: &[u8],
    czas: Duration,
    maks: usize,
) -> Result<Vec<u8>, BladZrodla> {
    let wynik = tokio::time::timeout(czas, async {
        let mut strumien = kanal_polacz(adres).await?;
        strumien
            .write_all(dane)
            .await
            .map_err(|e| BladZrodla::Blad(format!("Kanał Komputera przerwany ({}).", opis_io(&e))))?;
        let mut wynik = Vec::new();
        let mut bufor = [0u8; 1 << 16];
        loop {
            let n = strumien
                .read(&mut bufor)
                .await
                .map_err(|e| BladZrodla::Blad(format!("Kanał Komputera przerwany ({}).", opis_io(&e))))?;
            if n == 0 {
                break;
            }
            wynik.extend_from_slice(&bufor[..n]);
            if wynik.contains(&b'\n') {
                break;
            }
            if wynik.len() >= maks {
                break;
            }
        }
        Ok::<Vec<u8>, BladZrodla>(wynik)
    })
    .await;
    match wynik {
        Ok(wynik) => wynik,
        Err(_) => Err(BladZrodla::Blad(format!(
            "Komputer nie odpowiedział w {} s.",
            liczba_g(czas.as_secs_f64())
        ))),
    }
}

async fn zrodlo_komputera(
    komputer: &Komputer,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
) -> Result<(), BladZrodla> {
    let _ = tx.send(Ok(Zdarzenie::Stan("laczy".to_owned(), String::new())));
    let mut po: Option<Value> = None;
    loop {
        let mut polecenie = Map::new();
        polecenie.insert("polecenie".to_owned(), Value::String("klatka".to_owned()));
        polecenie.insert("po".to_owned(), po.clone().unwrap_or(Value::Null));
        polecenie.insert("czekaj".to_owned(), Value::from(5u64));
        polecenie.insert("maks".to_owned(), Value::from(1280u64));
        polecenie.insert("klatki".to_owned(), Value::from(u64::from(KLATKI_KOMPUTERA)));
        let odp = komputer
            .zapytaj(&Value::Object(polecenie), Duration::from_secs_f64(10.0), 32 << 20)
            .await?;
        let mapa = odp
            .as_object()
            .ok_or_else(|| BladZrodla::Blad("zła odpowiedź".to_owned()))?;
        if !mapa.get("ok").is_some_and(prawdziwa) {
            let blad = mapa
                .get("blad")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| "Komputer nie dał klatki".to_owned());
            return Err(BladZrodla::Blad(blad));
        }
        let klatka = mapa
            .get("klatka")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let k = klatka
            .as_object()
            .ok_or_else(|| BladZrodla::Blad("zła odpowiedź".to_owned()))?;
        if k.get("bez_zmian").is_some_and(prawdziwa) {
            continue;
        }
        let dane = k.get("dane");
        let ma_dane = dane.is_some_and(prawdziwa);
        if ma_dane {
            let Some(Value::String(dane_s)) = dane else {
                return Err(BladZrodla::Blad("zła odpowiedź".to_owned()));
            };
            let jpeg = base64_dekoduj(dane_s).map_err(BladZrodla::Blad)?;
            let mut opis = Map::new();
            if let Some(v) = k.get("nr") {
                opis.insert("nr".to_owned(), v.clone());
            }
            if let Some(v) = k.get("szer_css") {
                opis.insert("w_css".to_owned(), v.clone());
            }
            if let Some(v) = k.get("wys_css") {
                opis.insert("h_css".to_owned(), v.clone());
            }
            if let Some(v) = k.get("tytul") {
                opis.insert("tytul".to_owned(), v.clone());
            }
            if let Some(v) = k.get("url") {
                opis.insert("url".to_owned(), v.clone());
            }
            opis.insert(
                "przejete".to_owned(),
                Value::Bool(mapa.get("przejete").is_some_and(prawdziwa)),
            );
            let _ = tx.send(Ok(Zdarzenie::Jpeg { dane: jpeg, opis }));
        }
        if let Some(v) = k.get("nr") {
            match v {
                Value::Number(n) if n.is_i64() || n.is_u64() => po = Some(v.clone()),
                Value::Bool(_) => po = Some(v.clone()),
                _ => {}
            }
        }
        if !ma_dane {
            tokio::time::sleep(Duration::from_secs_f64(0.5)).await;
        }
    }
}

fn spawn_czytnik_linii<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    czytnik: R,
    ogon: Arc<Mutex<VecDeque<String>>>,
    limit: usize,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut linie = BufReader::new(czytnik).lines();
        while let Ok(Some(linia)) = linie.next_line().await {
            let mut g = zablokuj(&ogon);
            g.push_back(system::py_strip(&linia).to_owned());
            while g.len() > limit {
                g.pop_front();
            }
        }
    })
}

fn ogon_zawiera(ogon: &Arc<Mutex<VecDeque<String>>>, igla: &str) -> bool {
    zablokuj(ogon).iter().any(|l| l == igla)
}

fn ogon_tekst(ogon: &Arc<Mutex<VecDeque<String>>>) -> String {
    zablokuj(ogon).iter().cloned().collect::<Vec<_>>().join(" ")
}

async fn uruchom(program: &str, args: &[&str], czas: Duration) -> Result<String, BladZrodla> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let dziecko = cmd
        .spawn()
        .map_err(|e| BladZrodla::Blad(blad_os_z(&e, program)))?;
    let wynik = tokio::time::timeout(czas, dziecko.wait_with_output()).await;
    let out = match wynik {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(BladZrodla::Blad(format!("{e}"))),
        Err(_) => {
            let nazwa = Path::new(program)
                .file_name()
                .and_then(OsStr::to_str)
                .unwrap_or(program);
            let arg = args.get(2).copied().unwrap_or("");
            return Err(BladZrodla::Blad(format!(
                "{nazwa} {arg}: brak odpowiedzi w {} s",
                liczba_g(czas.as_secs_f64())
            )));
        }
    };
    let kod = proces::kod(out.status);
    if kod != 0 {
        let dane = if !out.stderr.is_empty() { out.stderr } else { out.stdout };
        let tekst = String::from_utf8_lossy(&dane);
        let oczyszczone = system::py_strip(&tekst).to_owned();
        let opis = if oczyszczone.is_empty() {
            format!("kod {kod}")
        } else {
            ostatnie_znaki(&oczyszczone, 200)
        };
        return Err(BladZrodla::Blad(opis));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn losowy_scid() -> u32 {
    let n = NASTEPNY_WIDZ.fetch_add(1, Ordering::Relaxed);
    let czas = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mieszanka = czas ^ ((u64::from(std::process::id())) << 32) ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let skrot = sha256_hex(&mieszanka.to_le_bytes());
    let mut wartosc = u32::from_str_radix(&skrot[..8], 16).unwrap_or(1);
    wartosc &= 0x7fff_ffff;
    if wartosc == 0 { 1 } else { wartosc }
}

struct ForwardGuard {
    adb: String,
    serial: String,
    port: u16,
    aktywny: bool,
}

impl ForwardGuard {
    fn usun_w_tle(&mut self) {
        if !self.aktywny {
            return;
        }
        self.aktywny = false;
        let adres = format!("tcp:{}", self.port);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let adb = self.adb.clone();
            let serial = self.serial.clone();
            let zadanie = async move {
                let _ = uruchom(
                    &adb,
                    &["-s", serial.as_str(), "forward", "--remove", adres.as_str()],
                    Duration::from_secs(5),
                )
                .await;
            };
            let _ = handle.spawn(zadanie);
        } else {
            let _ = std::process::Command::new(&self.adb)
                .args(["-s", self.serial.as_str(), "forward", "--remove", adres.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

impl Drop for ForwardGuard {
    fn drop(&mut self) {
        self.usun_w_tle();
    }
}

async fn zakoncz_proces(
    dziecko: &mut tokio::process::Child,
    czyt1: tokio::task::JoinHandle<()>,
    czyt2: tokio::task::JoinHandle<()>,
) {
    if matches!(dziecko.try_wait(), Ok(None)) {
        let _ = dziecko.kill().await;
    }
    let _ = dziecko.wait().await;
    czyt1.abort();
    czyt2.abort();
    let _ = czyt1.await;
    let _ = czyt2.await;
}

async fn czytaj_strumien(
    czytnik: &mut TcpStream,
    ogon: &Arc<Mutex<VecDeque<String>>>,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
) -> Result<(), BladZrodla> {
    let mut parser = ParserScrcpy::nowy(false);
    let mut bufor = vec![0u8; 1 << 18];
    loop {
        let n = czytnik
            .read(&mut bufor)
            .await
            .map_err(|e| BladZrodla::Blad(e.to_string()))?;
        if n == 0 {
            let tekst = ogon_tekst(ogon);
            let powod = if tekst.is_empty() {
                "koniec strumienia".to_owned()
            } else {
                ostatnie_znaki(&tekst, 200)
            };
            return Err(BladZrodla::Blad(format!("telefon zamknął obraz: {powod}")));
        }
        for ev in parser.dodaj(&bufor[..n]).map_err(BladZrodla::Blad)? {
            match ev {
                ZdarzenieScrcpy::Sesja(w, h) => {
                    let _ = tx.send(Ok(Zdarzenie::Sesja(w, h)));
                }
                ZdarzenieScrcpy::Pakiet { konfig, klucz, pts, dane } => {
                    let _ = tx.send(Ok(Zdarzenie::Pakiet { konfig, klucz, pts, dane }));
                }
            }
        }
    }
}

async fn scrcpy_glowna(
    adb: &str,
    serial: &str,
    serwer: &Path,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
    forward: &mut Option<ForwardGuard>,
) -> Result<(), BladZrodla> {
    let scid = losowy_scid();
    let rozmiar = std::fs::metadata(serwer)
        .map_err(|e| BladZrodla::Blad(blad_os_z(&e, &tekst_sciezki(serwer))))?
        .len();
    let arg_scid = format!("localabstract:scrcpy_{scid:08x}");
    let port_tekst = uruchom(
        adb,
        &["-s", serial, "forward", "tcp:0", arg_scid.as_str()],
        Duration::from_secs(30),
    )
    .await?;
    let port: u16 = system::py_strip(&port_tekst).parse::<u16>().map_err(|_| {
        BladZrodla::Blad(format!(
            "invalid literal for int() with base 10: {}",
            system::repr_napisu(&port_tekst)
        ))
    })?;
    *forward = Some(ForwardGuard {
        adb: adb.to_owned(),
        serial: serial.to_owned(),
        port,
        aktywny: true,
    });
    let opcje = OPCJE_SCRCPY.join(" ");
    let polecenie = format!(
        "if [ \"$(stat -c %s {NA_TELEFONIE} 2>/dev/null)\" = \"{rozmiar}\" ]; then CLASSPATH={NA_TELEFONIE} exec app_process / com.genymobile.scrcpy.Server {SCRCPY_WERSJA} scid={scid:08x} {opcje}; else echo {BRAK_SERWERA}; fi"
    );
    let serwer_tekst = tekst_sciezki(serwer);
    let mut czytnik: Option<TcpStream> = None;
    for proba in 0..2 {
        let mut cmd = Command::new(adb);
        cmd.args(["-s", serial, "shell", polecenie.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut dziecko = cmd
            .spawn()
            .map_err(|e| BladZrodla::Blad(blad_os_z(&e, adb)))?;
        let stdout = dziecko.stdout.take().unwrap();
        let stderr = dziecko.stderr.take().unwrap();
        let ogon = Arc::new(Mutex::new(VecDeque::<String>::new()));
        let czyt1 = spawn_czytnik_linii(stdout, Arc::clone(&ogon), 10);
        let czyt2 = spawn_czytnik_linii(stderr, Arc::clone(&ogon), 10);
        let koniec = Instant::now() + Duration::from_secs(10);
        while czytnik.is_none() {
            let zakonczony = matches!(dziecko.try_wait(), Ok(Some(_)));
            if zakonczony || ogon_zawiera(&ogon, BRAK_SERWERA) || Instant::now() > koniec {
                break;
            }
            let polaczenie = tokio::time::timeout(Duration::from_secs(3), async {
                let mut c =
                    TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).await?;
                let mut b = [0u8; 1];
                c.read_exact(&mut b).await?;
                Ok::<TcpStream, io::Error>(c)
            })
            .await;
            match polaczenie {
                Ok(Ok(c)) => czytnik = Some(c),
                _ => tokio::time::sleep(Duration::from_secs_f64(0.05)).await,
            }
        }
        if czytnik.is_some() {
            let mut c = czytnik.take().unwrap();
            let wynik = czytaj_strumien(&mut c, &ogon, tx).await;
            zakoncz_proces(&mut dziecko, czyt1, czyt2).await;
            return wynik;
        }
        let brak = ogon_zawiera(&ogon, BRAK_SERWERA);
        zakoncz_proces(&mut dziecko, czyt1, czyt2).await;
        if proba == 0 && brak {
            zablokuj(&ogon).clear();
            uruchom(
                adb,
                &["-s", serial, "push", serwer_tekst.as_str(), NA_TELEFONIE],
                Duration::from_secs(60),
            )
            .await?;
            uruchom(
                adb,
                &["-s", serial, "shell", USUN_STARE_SERWERY],
                Duration::from_secs(30),
            )
            .await?;
            continue;
        }
        let tekst = ogon_tekst(&ogon);
        let powod = if tekst.is_empty() {
            "brak odpowiedzi".to_owned()
        } else {
            ostatnie_znaki(&tekst, 200)
        };
        return Err(BladZrodla::Blad(format!("scrcpy-server nie wstał: {powod}")));
    }
    Err(BladZrodla::Blad("scrcpy-server nie wstał: brak odpowiedzi".to_owned()))
}

async fn zrodlo_scrcpy(
    adb: &str,
    serial: &str,
    serwer: &Path,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
) -> Result<(), BladZrodla> {
    let _ = tx.send(Ok(Zdarzenie::Stan("laczy".to_owned(), String::new())));
    let mut forward: Option<ForwardGuard> = None;
    let wynik = scrcpy_glowna(adb, serial, serwer, tx, &mut forward).await;
    if let Some(mut guard) = forward.take() {
        guard.aktywny = false;
        let adres = format!("tcp:{}", guard.port);
        let _ = uruchom(
            adb,
            &["-s", serial, "forward", "--remove", adres.as_str()],
            Duration::from_secs(5),
        )
        .await;
    }
    wynik
}

async fn zrodlo_zrzutow_telefonu(
    telefony: &Telefony,
    nazwa: &str,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
) -> Result<(), BladZrodla> {
    let _ = tx.send(Ok(Zdarzenie::Stan("laczy".to_owned(), String::new())));
    if telefony.konfig(nazwa).host.is_none() {
        return Err(BladZrodla::Niedostepny(format!(
            "PhoneUse nie zna telefonu {nazwa}: brak adresu"
        )));
    }
    let mut poprzedni: Option<Vec<u8>> = None;
    let mut bledy = 0u32;
    let mut ogon: VecDeque<String> = VecDeque::new();
    let mut nr: i64 = 0;
    let sciezka = format!("/shot?w={SZER_ZRZUTU_TELEFONU}&q=60");
    loop {
        let start = Instant::now();
        let wynik = async {
            let (status, dane) = telefony
                .get_phoneuse(nazwa, &sciezka, Duration::from_secs(15))
                .await
                .map_err(|e| ("Error".to_owned(), e))?;
            let d: Value = serde_json::from_slice(&dane)
                .map_err(|e| ("ValueError".to_owned(), e.to_string()))?;
            let mapa = d.as_object().ok_or_else(|| {
                ("AttributeError".to_owned(), "odpowiedź nie jest słownikiem".to_owned())
            })?;
            let jpeg_b64 = mapa
                .get("jpeg_b64")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let Some(jpeg_b64) = jpeg_b64 else {
                let powod = mapa
                    .get("error")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| format!("HTTP {status}, bez obrazu"));
                return Err(("RuntimeError".to_owned(), przyciete(&powod, 150)));
            };
            let jpg = base64_dekoduj(jpeg_b64).map_err(|e| ("Error".to_owned(), e))?;
            let src_w =
                int_albo_zero(mapa.get("src_w")).map_err(|e| ("ValueError".to_owned(), e))?;
            let src_h =
                int_albo_zero(mapa.get("src_h")).map_err(|e| ("ValueError".to_owned(), e))?;
            Ok::<(Vec<u8>, i64, i64), (String, String)>((jpg, src_w, src_h))
        }
        .await;
        match wynik {
            Ok((jpg, src_w, src_h)) => {
                bledy = 0;
                if poprzedni.as_deref() != Some(jpg.as_slice()) {
                    poprzedni = Some(jpg.clone());
                    nr += 1;
                    let mut opis = Map::new();
                    opis.insert("nr".to_owned(), Value::from(nr));
                    opis.insert(
                        "w_css".to_owned(),
                        if src_w == 0 { Value::Null } else { Value::from(src_w) },
                    );
                    opis.insert(
                        "h_css".to_owned(),
                        if src_h == 0 { Value::Null } else { Value::from(src_h) },
                    );
                    let _ = tx.send(Ok(Zdarzenie::Jpeg { dane: jpg, opis }));
                }
            }
            Err((typ, msg)) => {
                bledy += 1;
                ogon.push_back(format!("zrzut: {typ}: {}", przyciete(&msg, 150)));
                while ogon.len() > 5 {
                    ogon.pop_front();
                }
                if bledy >= 3 {
                    let zlaczone = ogon.iter().cloned().collect::<Vec<_>>().join(" ");
                    let powod = if zlaczone.is_empty() {
                        "kod 5".to_owned()
                    } else {
                        ostatnie_znaki(&zlaczone, 200)
                    };
                    return Err(BladZrodla::Blad(powod));
                }
            }
        }
        let elapsed = start.elapsed().as_secs_f64();
        tokio::time::sleep(Duration::from_secs_f64((CO_ILE_ZRZUT_TELEFONU - elapsed).max(0.0)))
            .await;
    }
}

fn znajdz_soi(dane: &[u8]) -> Option<usize> {
    if dane.len() < 2 {
        return None;
    }
    (0..dane.len() - 1).find(|&i| dane[i] == 0xFF && dane[i + 1] == 0xD8)
}

fn znajdz_eoi(dane: &[u8]) -> Option<usize> {
    if dane.len() < 2 {
        return None;
    }
    (2..dane.len() - 1).find(|&i| dane[i] == 0xFF && dane[i + 1] == 0xD9)
}

fn wymiary_jpeg(dane: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 8 < dane.len() {
        if dane[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = dane[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if matches!(marker, 0xC0..=0xC3) {
            let h = u32::from(u16::from_be_bytes([dane[i + 5], dane[i + 6]]));
            let w = u32::from(u16::from_be_bytes([dane[i + 7], dane[i + 8]]));
            return Some((w, h));
        }
        if i + 3 >= dane.len() {
            break;
        }
        let dl = usize::from(u16::from_be_bytes([dane[i + 2], dane[i + 3]]));
        if dl < 2 {
            break;
        }
        i += 2 + dl;
    }
    None
}

async fn zrodlo_pulpitu(
    pulpit: &Pulpit,
    tx: &UnboundedSender<Result<Zdarzenie, BladZrodla>>,
) -> Result<(), BladZrodla> {
    let _ = tx.send(Ok(Zdarzenie::Stan("laczy".to_owned(), String::new())));
    let program = pulpit.ffmpeg().ok_or_else(|| {
        BladZrodla::Niedostepny("Brak ffmpeg do podglądu pulpitu.".to_owned())
    })?;
    let q = (100u32.saturating_sub(JAKOSC_PULPITU) * 31 / 100).max(2);
    let filtr = format!("scale=w='min({MAKS_PULPITU},iw)':h=-2:flags=bilinear");
    let fps = liczba_g(KLATKI_PULPITU);
    let q_tekst = q.to_string();
    let ekran = pulpit.ekran.as_str();
    let mut cmd = Command::new(&program);
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "info",
        "-f",
        "x11grab",
        "-framerate",
        fps.as_str(),
        "-i",
        ekran,
        "-an",
        "-vf",
        filtr.as_str(),
        "-q:v",
        q_tekst.as_str(),
        "-f",
        "image2pipe",
        "-vcodec",
        "mjpeg",
        "-",
    ]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd.env_clear();
    for (k, v) in pulpit.srodowisko() {
        cmd.env(k, v);
    }
    let mut dziecko = cmd.spawn().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            BladZrodla::Niedostepny("Brak ffmpeg do podglądu pulpitu.".to_owned())
        } else {
            BladZrodla::Blad(format!("{e}"))
        }
    })?;
    let mut stdout = dziecko
        .stdout
        .take()
        .ok_or_else(|| BladZrodla::Blad("brak potoku obrazu".to_owned()))?;
    let stderr = dziecko
        .stderr
        .take()
        .ok_or_else(|| BladZrodla::Blad("brak potoku błędów".to_owned()))?;
    let ogon = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let wymiary = Arc::new(Mutex::new(None::<(u32, u32)>));
    let ogon_cz = Arc::clone(&ogon);
    let wymiary_cz = Arc::clone(&wymiary);
    let mut czytnik = tokio::spawn(async move {
        let mut linie = BufReader::new(stderr).lines();
        while let Ok(Some(linia)) = linie.next_line().await {
            {
                let mut w = zablokuj(&wymiary_cz);
                if w.is_none()
                    && linia.contains("Video:")
                    && !linia.contains("mjpeg")
                    && let Some(kaps) = WYMIARY_FFMPEG.captures(&linia)
                    && let (Ok(szer), Ok(wys)) =
                        (kaps[1].parse::<u32>(), kaps[2].parse::<u32>())
                {
                    *w = Some((szer, wys));
                }
            }
            let mut g = zablokuj(&ogon_cz);
            g.push_back(system::py_strip(&linia).to_owned());
            while g.len() > 5 {
                g.pop_front();
            }
        }
    });
    let mut zgromadzone: Vec<u8> = Vec::new();
    let mut bufor = vec![0u8; 1 << 16];
    let mut poprzedni: Option<Vec<u8>> = None;
    let mut nr: i64 = 0;
    loop {
        let n = stdout
            .read(&mut bufor)
            .await
            .map_err(|e| BladZrodla::Blad(e.to_string()))?;
        if n == 0 {
            let czekanie = tokio::time::timeout(Duration::from_secs(2), dziecko.wait()).await;
            let status = match czekanie {
                Ok(Ok(status)) => Some(status),
                _ => {
                    let _ = dziecko.kill().await;
                    dziecko.wait().await.ok()
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(2), &mut czytnik).await;
            czytnik.abort();
            let kod = status.map(proces::kod).unwrap_or(-1);
            let ogon_s = ogon_tekst(&ogon);
            let powod = if ogon_s.is_empty() {
                format!("kod {kod}")
            } else {
                ostatnie_znaki(&ogon_s, 200)
            };
            let maly = ogon_s.to_lowercase();
            if maly.contains("cannot open display")
                || maly.contains("unable to open display")
                || maly.contains("could not connect to display")
                || maly.contains("cannot connect to display")
                || maly.contains("failed to open display")
                || maly.contains("authorization required")
            {
                return Err(BladZrodla::Niedostepny(powod));
            }
            return Err(BladZrodla::Blad(powod));
        }
        zgromadzone.extend_from_slice(&bufor[..n]);
        loop {
            let start = match znajdz_soi(&zgromadzone) {
                Some(i) => i,
                None => {
                    if zgromadzone.len() > 1 {
                        let od = zgromadzone.len() - 1;
                        zgromadzone.drain(..od);
                    }
                    break;
                }
            };
            if start > 0 {
                zgromadzone.drain(..start);
            }
            let Some(koniec) = znajdz_eoi(&zgromadzone) else {
                break;
            };
            let jpeg: Vec<u8> = zgromadzone.drain(..koniec + 2).collect();
            if poprzedni.as_deref() == Some(jpeg.as_slice()) {
                continue;
            }
            poprzedni = Some(jpeg.clone());
            let wym = *zablokuj(&wymiary);
            let (w, h) = match wym {
                Some((w, h)) => (w, h),
                None => {
                    let mut znalezione = None;
                    for _ in 0..200 {
                        if let Some(v) = *zablokuj(&wymiary) {
                            znalezione = Some(v);
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    znalezione.or_else(|| wymiary_jpeg(&jpeg)).unwrap_or((0, 0))
                }
            };
            if w == 0 || h == 0 {
                continue;
            }
            nr += 1;
            let mut opis = Map::new();
            opis.insert("nr".to_owned(), Value::from(nr));
            opis.insert("w_css".to_owned(), Value::from(u64::from(w)));
            opis.insert("h_css".to_owned(), Value::from(u64::from(h)));
            opis.insert(
                "tytul".to_owned(),
                pulpit
                    .zajety(czas_epoch())
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            );
            let _ = tx.send(Ok(Zdarzenie::Jpeg { dane: jpeg, opis }));
        }
    }
}

struct Podglad {
    telefony: Option<Arc<Telefony>>,
    komputer: Option<Arc<Komputer>>,
    pulpit: Option<Arc<Pulpit>>,
    app: Option<PathBuf>,
    narzedzia_cache: tokio::sync::Mutex<Option<(String, PathBuf)>>,
    strumienie: Mutex<HashMap<String, Arc<Strumien>>>,
    polaczenia: Mutex<HashMap<u64, Arc<Widz>>>,
    agent: Mutex<Option<String>>,
    agent_zadanie: Mutex<Option<tokio::task::JoinHandle<()>>>,
    wygaszenie: Duration,
}

impl Podglad {
    fn pusty() -> Self {
        Self {
            telefony: None,
            komputer: None,
            pulpit: None,
            app: None,
            narzedzia_cache: tokio::sync::Mutex::new(None),
            strumienie: Mutex::new(HashMap::new()),
            polaczenia: Mutex::new(HashMap::new()),
            agent: Mutex::new(None),
            agent_zadanie: Mutex::new(None),
            wygaszenie: Duration::from_secs_f64(WYGASZENIE),
        }
    }

    fn z_otoczenia(_home: PathBuf) -> Self {
        let env = Proces;
        let (Some(root_raw), Some(app_raw)) =
            (env.zmienna("JARVO_ROOT"), env.zmienna("JARVO_REPO"))
        else {
            return Self::pusty();
        };
        let root = PathBuf::from(root_raw);
        let app = PathBuf::from(app_raw);
        if !app.join("jarvo").join("przy_uzyciu.py").is_file() {
            return Self::pusty();
        }
        let telefony = Telefony::z_konfiguracji(&root.join("stan")).map(Arc::new);
        let komputer = if app.join("komputer").join("kanal.py").is_file() {
            Some(Arc::new(Komputer { root: root.clone() }))
        } else {
            None
        };
        let pulpit = Pulpit::z_otoczenia(&root).map(Arc::new);
        Self {
            telefony,
            komputer,
            pulpit,
            app: Some(app),
            narzedzia_cache: tokio::sync::Mutex::new(None),
            strumienie: Mutex::new(HashMap::new()),
            polaczenia: Mutex::new(HashMap::new()),
            agent: Mutex::new(None),
            agent_zadanie: Mutex::new(None),
            wygaszenie: Duration::from_secs_f64(WYGASZENIE),
        }
    }

    async fn narzedzia(&self) -> Result<(String, PathBuf), String> {
        let mut cache = self.narzedzia_cache.lock().await;
        if let Some(v) = cache.as_ref() {
            return Ok(v.clone());
        }
        let app = self
            .app
            .clone()
            .ok_or_else(|| "podgląd H.264 działa w instalacji natywnej Jarva".to_owned())?;
        let wynik = tokio::task::spawn_blocking(move || narzedzia_natywne(&app))
            .await
            .map_err(|e| format!("{e}"))?;
        if let Ok(v) = &wynik {
            *cache = Some(v.clone());
        }
        wynik
    }

    fn strumien(self: &Arc<Self>, uid: &str) -> Arc<Strumien> {
        let mut mapa = zablokuj(&self.strumienie);
        if let Some(strumien) = mapa.get(uid) {
            return Arc::clone(strumien);
        }
        let slaby = Arc::downgrade(self);
        let uid_owned = uid.to_owned();
        let zrodlo: ZrodloFn = Arc::new(move |tx: UnboundedSender<Result<Zdarzenie, BladZrodla>>| {
            let slaby = slaby.clone();
            let uid = uid_owned.clone();
            let fut: ZrodloFuture = Box::pin(async move {
                let Some(podglad) = slaby.upgrade() else {
                    return Err(BladZrodla::Blad("podgląd zamknięty".to_owned()));
                };
                podglad.zrodlo_dla(&uid, tx).await
            });
            fut
        });
        let czujnik: Option<CzujnikFn> = if uid != KOMPUTER && uid != PULPIT {
            self.telefony.as_ref().map(|telefony| {
                let telefony = Arc::clone(telefony);
                let f: CzujnikFn = Arc::new(move |strumien: Arc<Strumien>| {
                    let telefony = Arc::clone(&telefony);
                    let fut: CzujnikFuture = Box::pin(async move {
                        loop {
                            if let Ok(Some(ekran)) = telefony.ekran(&strumien.uid).await {
                                strumien.ustaw_ekran(
                                    ekran.wlaczony,
                                    ekran.zablokowany,
                                    ekran.szer,
                                    ekran.wys,
                                );
                            }
                            tokio::time::sleep(Duration::from_secs_f64(CO_ILE_EKRAN)).await;
                        }
                    });
                    fut
                });
                f
            })
        } else {
            None
        };
        let strumien = Arc::new(Strumien::nowy(
            uid.to_owned(),
            zrodlo,
            czujnik,
            self.wygaszenie,
        ));
        mapa.insert(uid.to_owned(), Arc::clone(&strumien));
        strumien
    }

    async fn zrodlo_dla(
        &self,
        uid: &str,
        tx: UnboundedSender<Result<Zdarzenie, BladZrodla>>,
    ) -> Result<(), BladZrodla> {
        if uid == KOMPUTER {
            let Some(komputer) = &self.komputer else {
                return Err(BladZrodla::Niedostepny(
                    "Komputer Jarva nie działa w tej instalacji.".to_owned(),
                ));
            };
            return zrodlo_komputera(komputer, &tx).await;
        }
        if uid == PULPIT {
            let Some(pulpit) = &self.pulpit else {
                return Err(BladZrodla::Niedostepny(
                    "Ten komputer nie ma pulpitu X11 dla agentów (docs/PULPIT.md).".to_owned(),
                ));
            };
            return zrodlo_pulpitu(pulpit, &tx).await;
        }
        let _ = tx.send(Ok(Zdarzenie::Stan("laczy".to_owned(), String::new())));
        let Some(telefony) = &self.telefony else {
            return Err(BladZrodla::Niedostepny(
                "Telefony przez PhoneUse są wyłączone (jarvo telefon on).".to_owned(),
            ));
        };
        let mapa = telefony.mapa().await?;
        let Some((_, info)) = mapa.iter().find(|(n, _)| n.as_str() == uid) else {
            return Err(BladZrodla::Niedostepny(format!(
                "PhoneUse nie zna telefonu {uid}."
            )));
        };
        let mut dlaczego = String::new();
        if info.rodzaj.as_deref() == Some("ios") {
            dlaczego = "iPhone nie daje obrazu przez adb".to_owned();
        } else if info.serial.as_deref().is_none_or(str::is_empty) {
            dlaczego = "telefon nie ma połączenia adb w PhoneUse".to_owned();
        }
        if dlaczego.is_empty() && self.app.is_none() {
            dlaczego = "podgląd H.264 działa w instalacji natywnej Jarva".to_owned();
        }
        if dlaczego.is_empty() {
            match self.narzedzia().await {
                Ok((adb, serwer)) => {
                    let serial = info.serial.clone().unwrap_or_default();
                    return zrodlo_scrcpy(&adb, &serial, &serwer, &tx).await;
                }
                Err(blad) => dlaczego = blad,
            }
        }
        zrodlo_zrzutow_telefonu(telefony, uid, &tx).await
    }

    async fn urzadzenia(&self) -> Map<String, Value> {
        let mut telefony = Vec::new();
        let mapa_telefonow = match &self.telefony {
            Some(t) => t.mapa().await.ok(),
            None => None,
        };
        if let Some(mapa) = mapa_telefonow {
            for (id, info) in mapa {
                let mut wpis = Map::new();
                wpis.insert("id".to_owned(), Value::String(id));
                let rodzaj = info
                    .rodzaj
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "android".to_owned());
                wpis.insert("rodzaj".to_owned(), Value::String(rodzaj));
                telefony.push(Value::Object(wpis));
            }
        }
        let mut mapa = Map::new();
        mapa.insert("telefony".to_owned(), Value::Array(telefony));
        mapa.insert("komputer".to_owned(), Value::Bool(self.komputer.is_some()));
        mapa.insert("pulpit".to_owned(), Value::Bool(self.pulpit.is_some()));
        mapa.insert(
            "agent".to_owned(),
            zablokuj(&self.agent)
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        let przydzialy = self
            .telefony
            .as_ref()
            .map(|t| Value::Object(t.przydzialy.clone()))
            .unwrap_or_else(|| Value::Object(Map::new()));
        mapa.insert("przydzialy".to_owned(), przydzialy);
        mapa
    }

    async fn ster(&self, d: &Map<String, Value>) -> Value {
        let co = d.get("typ").cloned().unwrap_or(Value::Null);
        let mut out = Map::new();
        out.insert("typ".to_owned(), Value::String("ster".to_owned()));
        out.insert("co".to_owned(), co.clone());
        out.insert("ok".to_owned(), Value::Bool(false));
        let Some(komputer) = &self.komputer else {
            out.insert(
                "blad".to_owned(),
                Value::String("Komputer Jarva nie działa w tej instalacji.".to_owned()),
            );
            return Value::Object(out);
        };
        let polecenie = if co.as_str() == Some("wejscie") {
            let z = d.get("z").cloned().unwrap_or(Value::Null);
            let dobre = z
                .as_object()
                .and_then(|m| m.get("typ"))
                .and_then(Value::as_str)
                .is_some_and(|t| DZIALANIA_WLASCICIELA.contains(&t));
            if !dobre {
                out.insert("blad".to_owned(), Value::String("nieznane działanie".to_owned()));
                return Value::Object(out);
            }
            let mut p = Map::new();
            p.insert("polecenie".to_owned(), Value::String("wejscie".to_owned()));
            p.insert("zdarzenie".to_owned(), z);
            Value::Object(p)
        } else {
            let co_polecenia = if co.as_str() == Some("przejmij") {
                "przejmij"
            } else {
                "wznow"
            };
            let mut p = Map::new();
            p.insert(
                "polecenie".to_owned(),
                Value::String(co_polecenia.to_owned()),
            );
            Value::Object(p)
        };
        let odp = match komputer
            .zapytaj(&polecenie, Duration::from_secs_f64(10.0), 32 << 20)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                let opis = e.opis();
                let blad = if opis.is_empty() {
                    "Error".to_owned()
                } else {
                    przyciete(opis, 200)
                };
                out.insert("blad".to_owned(), Value::String(blad));
                return Value::Object(out);
            }
        };
        let mapa = match odp.as_object() {
            Some(m) => m,
            None => {
                out.insert("blad".to_owned(), Value::String("zła odpowiedź".to_owned()));
                return Value::Object(out);
            }
        };
        let ok = mapa.get("ok").map(prawdziwa).unwrap_or(true);
        out.insert("ok".to_owned(), Value::Bool(ok));
        out.insert(
            "blad".to_owned(),
            mapa.get("blad").cloned().unwrap_or(Value::Null),
        );
        if co.as_str() != Some("wejscie") {
            let przejete = if ok {
                mapa.get("przejete").is_some_and(prawdziwa)
            } else {
                co.as_str() != Some("przejmij")
            };
            out.insert("przejete".to_owned(), Value::Bool(przejete));
        }
        Value::Object(out)
    }
}

async fn sledz_agenta(podglad: Arc<Podglad>) {
    loop {
        if zablokuj(&podglad.polaczenia).is_empty() {
            break;
        }
        let agent = podglad.telefony.as_ref().and_then(|t| t.zajety(None));
        let zmiana = {
            let mut obecny = zablokuj(&podglad.agent);
            if *obecny != agent {
                *obecny = agent.clone();
                true
            } else {
                false
            }
        };
        if zmiana {
            let wiad = tekst_agenta(agent);
            let widzowie: Vec<Arc<Widz>> = zablokuj(&podglad.polaczenia)
                .values()
                .cloned()
                .collect();
            for widz in widzowie {
                widz.daj_tekst(wiad.clone());
            }
        }
        tokio::time::sleep(Duration::from_secs_f64(CO_ILE_AGENT)).await;
    }
    *zablokuj(&podglad.agent_zadanie) = None;
}

async fn obsluz(socket: WebSocket, podglad: Arc<Podglad>) {
    let (mut wysyl, mut odbior) = socket.split();
    let widz = Arc::new(Widz::nowy(MAKS_KOLEJKI));
    zablokuj(&podglad.polaczenia).insert(widz.id, Arc::clone(&widz));
    if podglad.telefony.is_some() {
        let mut zadanie = zablokuj(&podglad.agent_zadanie);
        if zadanie.as_ref().is_some_and(|z| z.is_finished()) {
            *zadanie = None;
        }
        if zadanie.is_none() {
            let agent = podglad.telefony.as_ref().and_then(|t| t.zajety(None));
            *zablokuj(&podglad.agent) = agent;
            let p = Arc::clone(&podglad);
            *zadanie = Some(tokio::spawn(async move {
                sledz_agenta(p).await;
            }));
        }
    }
    let widz_nadawcy = Arc::clone(&widz);
    let nadajnik = tokio::spawn(async move {
        loop {
            let wiad = widz_nadawcy.wez().await;
            let wiad = match wiad {
                Wiadomosc::Tekst(s) => Message::Text(s.into()),
                Wiadomosc::Binarny(b) => Message::Binary(Bytes::from(b)),
            };
            if wysyl.send(wiad).await.is_err() {
                break;
            }
        }
        let _ = wysyl.close().await;
    });
    let czas = czas_epoch() * 1000.0;
    let urzadzenia = podglad.urzadzenia().await;
    widz.daj_tekst(tekst_witaj(czas, urzadzenia));
    let mut biezacy: Option<Arc<Strumien>> = None;
    loop {
        let wiad = match odbior.next().await {
            Some(Ok(Message::Text(t))) => t.as_str().to_owned(),
            Some(Ok(Message::Binary(_))) => continue,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Close(_))) => break,
            Some(Err(_)) => break,
            None => break,
        };
        let d: Value = if wiad.is_empty() {
            Value::Object(Map::new())
        } else {
            match serde_json::from_str(&wiad) {
                Ok(v) => v,
                Err(_) => continue,
            }
        };
        let Some(mapa) = d.as_object() else {
            continue;
        };
        let typ = mapa.get("typ").and_then(Value::as_str).map(str::to_owned);
        match typ.as_deref() {
            Some("ping") => {
                let t = mapa.get("t").cloned().unwrap_or(Value::Null);
                widz.daj_tekst(tekst_pong(t, czas_epoch() * 1000.0));
            }
            Some("patrz") => {
                let u: Option<String> = match mapa.get("u") {
                    Some(Value::Null) | None => {
                        let agent = zablokuj(&podglad.agent).clone();
                        if let Some(agent) = agent {
                            Some(agent)
                        } else {
                            let urzadzenia = podglad.urzadzenia().await;
                            urzadzenia
                                .get("telefony")
                                .and_then(Value::as_array)
                                .and_then(|a| a.first())
                                .and_then(|v| v.get("id"))
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        }
                    }
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(_) => None,
                };
                let Some(u) = u else {
                    continue;
                };
                if u != KOMPUTER && u != PULPIT && !NAZWA_TELEFONU.is_match(&u) {
                    continue;
                }
                if let Some(stary) = biezacy.take() {
                    stary.odlacz(widz.id);
                }
                widz.porzuc_zaleglosci();
                widz.ustaw_czeka_na_klucz(false);
                let strumien = podglad.strumien(&u);
                strumien.dolacz(Arc::clone(&widz));
                biezacy = Some(strumien);
            }
            Some("stop") => {
                if let Some(stary) = biezacy.take() {
                    stary.odlacz(widz.id);
                }
                widz.porzuc_zaleglosci();
            }
            Some("przejmij") | Some("oddaj") | Some("wejscie") => {
                let odp = podglad.ster(mapa).await;
                widz.daj_tekst(json_kompakt(&odp));
            }
            _ => {}
        }
    }
    nadajnik.abort();
    if let Some(stary) = biezacy {
        stary.odlacz(widz.id);
    }
    zablokuj(&podglad.polaczenia).remove(&widz.id);
}

async fn podglad_ws(ws: WebSocketUpgrade, State(podglad): State<Arc<Podglad>>) -> Response {
    ws.on_upgrade(move |socket| obsluz(socket, podglad))
}

pub(crate) fn router(home: PathBuf) -> Router {
    let podglad = Arc::new(Podglad::z_otoczenia(home));
    Router::new()
        .route("/podglad/ws", get(podglad_ws))
        .with_state(podglad)
}

fn uklad_natywny() -> Result<Uklad, String> {
    let mut u = sciezki::uklad(&Proces).map_err(|e| e.to_string())?;
    let zapis = wczytaj_json(&u.stan.join("srodowisko.json"));
    if let Some(Value::String(s)) = zapis.as_object().and_then(|m| m.get("UV_CACHE_DIR"))
        && system::isabs(OsStr::new(s))
    {
        let p = system::pathlib(OsStr::new(s));
        if jarvo_rdzen::fundament::sciezka::nazwa_path(&p) == "uv" {
            let cache = jarvo_rdzen::fundament::sciezka::rodzic_pathlib(&p);
            let a = system::abspath(cache.as_os_str()).map_err(|e| e.to_string())?;
            let b = system::abspath(u.cache.as_os_str()).map_err(|e| e.to_string())?;
            if system::normcase(a.as_os_str()) != system::normcase(b.as_os_str()) {
                u.cache = system::pathlib(cache.as_os_str());
            }
        }
    }
    Ok(u)
}

fn manifest_plik(app: &Path, nazwa: &str) -> Result<(String, Value), String> {
    let lock = jarvo_rdzen::manifest::sciezka_locka(app);
    let narz = jarvo_rdzen::manifest::wczytaj(app).map_err(|e| {
        format!(
            "manifest narzędzi {} jest nieczytelny ({e}): uruchom instalację Jarva jeszcze raz",
            tekst_sciezki(&lock)
        )
    })?;
    let platforma = sciezki::platforma(None, None).map_err(|e| format!("{nazwa}: {e}"))?;
    let plik = match jarvo_rdzen::manifest::plik(&narz, nazwa, &platforma) {
        Ok(v) => v,
        Err(jarvo_rdzen::manifest::BladPliku::BrakNarzedzia(k)) => return Err(k),
        Err(jarvo_rdzen::manifest::BladPliku::Wartosc(e)) => {
            return Err(format!(
                "{nazwa}: wpis w manifeście {} jest niepełny ({e}): uruchom instalację Jarva jeszcze raz",
                tekst_sciezki(&lock)
            ));
        }
    };
    let wersja = jarvo_rdzen::manifest::wersja(&narz, nazwa).map_err(|e| {
        format!(
            "{nazwa}: wpis w manifeście {} jest niepełny ({e}): uruchom instalację Jarva jeszcze raz",
            tekst_sciezki(&lock)
        )
    })?;
    let ma_sume = plik
        .as_object()
        .and_then(|m| m.get("sha256"))
        .is_some_and(prawdziwa);
    if !ma_sume {
        return Err(format!(
            "{nazwa}: wpis w manifeście bez pliku z sumą dla tej platformy"
        ));
    }
    Ok((wersja, plik))
}

fn gotowy_katalog(katalog: &Path, plik: &Value) -> bool {
    let suma = match plik.as_object().and_then(|m| m.get("sha256")) {
        Some(Value::String(s)) => s,
        _ => return false,
    };
    match std::fs::read_to_string(katalog.join(".jarvo-suma")) {
        Ok(tekst) => system::py_strip(&tekst) == suma.as_str(),
        Err(_) => false,
    }
}

fn spis_narzedzia(wersja: &str, plik: &Value, katalog: &Path) -> Result<Value, String> {
    let mapa = plik
        .as_object()
        .ok_or_else(|| "wpis narzędzia nie jest słownikiem".to_owned())?;
    let katalog_tekst = tekst_sciezki(katalog);
    let mut bin = Vec::new();
    if let Some(Value::Array(lista)) = mapa.get("bin") {
        for b in lista {
            if let Value::String(s) = b {
                bin.push(Value::String(tekst_sciezki(&zlacz(katalog, s.as_str()))));
            }
        }
    }
    let mut env = Map::new();
    if let Some(Value::Object(mapa_env)) = mapa.get("env") {
        for (k, v) in mapa_env {
            env.insert(
                k.clone(),
                Value::String(tekst_pythona(v).replace("{katalog}", &katalog_tekst)),
            );
        }
    }
    let mut wynik = Map::new();
    wynik.insert("wersja".to_owned(), Value::String(wersja.to_owned()));
    wynik.insert("katalog".to_owned(), Value::String(katalog_tekst));
    wynik.insert("bin".to_owned(), Value::Array(bin));
    wynik.insert("env".to_owned(), Value::Object(env));
    Ok(Value::Object(wynik))
}

fn wpis_narzedzia(u: &Uklad, klucz: &str) -> Option<Value> {
    match jarvo_rdzen::srodowisko::narzedzia(u) {
        Value::Object(mut mapa) => mapa.remove(klucz).filter(|v| v.is_object()),
        _ => None,
    }
}

fn zapisz_wpis(u: &Uklad, klucz: &str, nowy: &Value) -> Result<bool, String> {
    let zamek = jarvo_rdzen::przenosne::Zamek::new(&u.stan.join("narzedzia.lock"), true);
    let _blokada = zamek.zajmij(&mut || Ok(())).map_err(|e| e.to_string())?;
    let mut dane = match jarvo_rdzen::srodowisko::narzedzia(u) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if dane.get(klucz) == Some(nowy) {
        return Ok(false);
    }
    dane.insert(klucz.to_owned(), nowy.clone());
    let tekst = format!("{}\n", dumps(&Value::Object(dane), false, true, Some(2)));
    jarvo_rdzen::przenosne::zapisz_atomowo(
        &u.stan.join("narzedzia.json"),
        tekst.as_bytes(),
        None,
        20,
    )
    .map_err(|e| e.to_string())?;
    let cel = u.stan.join("srodowisko.json");
    if cel.is_file() {
        let ust = wczytaj_json(&u.stan.join("ustawienia.json"));
        let mut baza = Map::new();
        if let Value::Object(m) = ust {
            for k in USTAWIENIA {
                if let Some(v) = m.get(k).filter(|v| prawdziwa(v)) {
                    let s = system::py_strip(&tekst_pythona(v)).to_owned();
                    if !s.is_empty() {
                        baza.insert(k.to_owned(), Value::String(s));
                    }
                }
            }
        }
        let narz = jarvo_rdzen::srodowisko::narzedzia(u);
        let env = jarvo_rdzen::srodowisko::srodowisko(
            u,
            &Value::Object(baza),
            None,
            Some(&narz),
            None,
        )
        .map_err(|e| e.to_string())?;
        jarvo_rdzen::srodowisko::zapisz(u, &env, Some(&narz), None).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

fn wpis_pliku(plik: &Value) -> Result<jarvo_rdzen::pobieracz::WpisPliku, String> {
    let mapa = plik
        .as_object()
        .ok_or_else(|| "wpis pliku nie jest słownikiem".to_owned())?;
    let tekst = |klucz: &str| -> Result<String, String> {
        match mapa.get(klucz) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Err(format!("{klucz}: oczekiwano tekstu, jest {}", tekst_pythona(inne))),
            None => Err(format!("brak {klucz}")),
        }
    };
    let opcjonalny_tekst = |klucz: &str| -> Option<String> {
        mapa.get(klucz).and_then(|v| {
            if prawdziwa(v) {
                Some(tekst_pythona(v))
            } else {
                None
            }
        })
    };
    let liczba = |klucz: &str| -> i64 {
        mapa.get(klucz)
            .and_then(|v| if prawdziwa(v) { int_z_wartosci(v).ok() } else { None })
            .unwrap_or(0)
    };
    let mut usun = Vec::new();
    if let Some(Value::Array(lista)) = mapa.get("usun") {
        for v in lista {
            if let Value::String(s) = v {
                usun.push(s.clone());
            }
        }
    }
    let mut zmien_nazwe = Vec::new();
    if let Some(Value::Object(m)) = mapa.get("zmien_nazwe") {
        for (k, v) in m {
            if let Value::String(s) = v {
                zmien_nazwe.push((k.clone(), s.clone()));
            }
        }
    }
    Ok(jarvo_rdzen::pobieracz::WpisPliku {
        url: tekst("url")?,
        sha256: tekst("sha256")?,
        rozmiar: mapa.get("rozmiar").and_then(|v| {
            if prawdziwa(v) {
                int_z_wartosci(v).ok()
            } else {
                None
            }
        }),
        format: opcjonalny_tekst("format"),
        usun_poziom: liczba("usun_poziom"),
        nazwa_pliku: opcjonalny_tekst("nazwa_pliku"),
        usun,
        zmien_nazwe,
    })
}

fn narzedzia_natywne(app: &Path) -> Result<(String, PathBuf), String> {
    let u = uklad_natywny()?;
    let katalog_pt = match manifest_plik(app, "platform-tools") {
        Ok((wersja, plik)) => {
            let katalog = u
                .program
                .join("narzedzia")
                .join("platform-tools")
                .join(jarvo_rdzen::pobieracz::katalog_wersji(&wersja));
            if gotowy_katalog(&katalog, &plik) {
                Some(katalog)
            } else {
                None
            }
        }
        Err(_) => None,
    };
    let Some(katalog_pt) = katalog_pt else {
        return Err(
            "Brak adb Jarva. Zainstaluje go polecenie jarvo android (z licencją Google).".to_owned(),
        );
    };
    let adb = katalog_pt.join(if cfg!(windows) { "adb.exe" } else { "adb" });
    let adb_tekst = tekst_sciezki(&adb);
    if !u.program.join("current.json").is_file() {
        return Err(format!(
            "Nie pobrałem scrcpy-server: scrcpy-server: brak instalacji natywnej Jarva w {} (instalacja przy pierwszym użyciu działa tylko w niej)",
            tekst_sciezki(&u.root)
        ));
    }
    let (wersja, plik) = manifest_plik(app, NARZEDZIE_SERWERA)
        .map_err(|e| format!("Nie pobrałem scrcpy-server: {e}"))?;
    let katalog = u
        .program
        .join("narzedzia")
        .join(NARZEDZIE_SERWERA)
        .join(jarvo_rdzen::pobieracz::katalog_wersji(&wersja));
    let spis = spis_narzedzia(&wersja, &plik, &katalog)
        .map_err(|e| format!("Nie pobrałem scrcpy-server: {e}"))?;
    if !gotowy_katalog(&katalog, &plik) {
        let zamek = jarvo_rdzen::przenosne::Zamek::new(&u.stan.join("przy-uzyciu.lock"), true);
        let _blokada = zamek
            .zajmij(&mut || Ok(()))
            .map_err(|e| format!("Nie pobrałem scrcpy-server: {e}"))?;
        if !gotowy_katalog(&katalog, &plik) {
            let wpis = wpis_pliku(&plik)
                .map_err(|e| format!("Nie pobrałem scrcpy-server: {e}"))?;
            let mut wyjscie = jarvo_rdzen::pobieracz::Stderr;
            let mut opcje = jarvo_rdzen::pobieracz::OpcjeInstalacji::<jarvo_rdzen::blad::Blad> {
                pasek: false,
                wyjscie: &mut wyjscie,
                usun_archiwum: true,
                postep: None,
            };
            jarvo_rdzen::pobieracz::zainstaluj::<jarvo_rdzen::blad::Blad>(
                NARZEDZIE_SERWERA,
                &wersja,
                &wpis,
                &u.program.join("narzedzia"),
                &u.cache.join("pobrane"),
                &mut opcje,
                &mut || Ok(()),
            )
            .map_err(|e| {
                let tekst = e.to_string();
                let bez = tekst.trim_end_matches('.');
                format!(
                    "Nie pobrałem scrcpy-server: {bez}. Przy błędzie sieci spróbuj jeszcze raz (pobieranie wznowi się); inna suma albo uszkodzone archiwum to sprawa do zgłoszenia, nie do obejścia."
                )
            })?;
        }
    }
    if wpis_narzedzia(&u, NARZEDZIE_SERWERA).as_ref() != Some(&spis) {
        zapisz_wpis(&u, NARZEDZIE_SERWERA, &spis).map_err(|e| {
            format!(
                "Nie pobrałem scrcpy-server: scrcpy-server: instalacja w {} albo zapis w {} się nie udał ({e}): sprawdź miejsce na dysku i uprawnienia, potem spróbuj jeszcze raz",
                tekst_sciezki(&katalog),
                tekst_sciezki(&u.stan)
            )
        })?;
    }
    Ok((adb_tekst, katalog.join(PLIK_SERWERA)))
}
