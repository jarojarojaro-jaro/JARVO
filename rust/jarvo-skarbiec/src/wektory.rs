//! Klient usługi wektorów (`KlientWektorow` z `wiedza/wiedza.py`): stan z `state/wektory.json`,
//! sprawdzenie `/zdrowie` po HTTP na 127.0.0.1 z tokenem w nagłówku `Authorization`.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{float_json, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

use crate::skarbiec::{MAX_ZNAKOW_WEKTORA, pid_zyje};

const WEKTORY_STAN: &str = "wektory.json";
/// Tyle przypomnienie czeka na usługę wektorów, zanim poszuka samymi słowami.
pub const WEKTORY_CZAS_S: f64 = 0.7;
const MAX_ODPOWIEDZI: usize = 32 << 20;

/// Wspólny styk osadzacza wektorów: `KlientWektorow` i klient z `hermes` w `jarvo-wiedza`.
pub trait Osadzacz: fmt::Debug {
    /// Identyfikator modelu; pusty oznacza brak wektorów.
    fn model(&self) -> String;

    /// Znormalizowane wektory tekstów albo `None`.
    fn osadz(&self, teksty: &[String], czas_s: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad>;

    /// Czy osadzacz ma ranking po stronie usługi (`najblizsze` w Pythonie).
    fn ma_najblizsze(&self) -> bool {
        false
    }

    /// Katalog stanu, z którego osadzacz czyta wektory (`stan` w Pythonie).
    fn stan(&self) -> Option<&Path> {
        None
    }

    /// Ranking notatek po stronie usługi (`najblizsze` w Pythonie).
    fn najblizsze(
        &self,
        _teksty: &[String],
        _n: usize,
        _zakres: &[String],
        _czas_s: Option<f64>,
    ) -> Result<Option<Vec<(String, f64)>>, Blad> {
        Ok(None)
    }
}

/// `w_zakresie(rel, zakres)`: ścieżka w zakresie agenta; pusty zakres = wszystko.
pub fn w_zakresie(rel: &str, zakres: &[String]) -> bool {
    if zakres.is_empty() {
        return true;
    }
    let przycieta = system::py_strip(rel);
    let bez_ukosnikow = przycieta.trim_matches('/');
    let rel = bez_ukosnikow.strip_suffix(".md").unwrap_or(bez_ukosnikow);
    zakres
        .iter()
        .any(|z| rel == z.trim_end_matches('/') || (z.ends_with('/') && rel.starts_with(z.as_str())))
}

/// Klient usługi wektorów (pola zmieniane przy błędzie przez `Cell`/`RefCell`, jak w Pythonie).
#[derive(Debug)]
pub struct KlientWektorow {
    czas_s: f64,
    stan: PathBuf,
    port: Cell<i64>,
    token: String,
    model: String,
    blad: RefCell<String>,
}

#[derive(Debug)]
pub enum BladHttp {
    Io(io::Error),
    Protokol(&'static str),
    Status(u16),
}

impl From<io::Error> for BladHttp {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn int_py(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Jedno zapytanie JSON do usługi instalacji na 127.0.0.1 (wektory, brama) z jej kluczem; odpowiedź 200 jako JSON.
pub fn zapytaj_lokalnie(
    port: u16,
    klucz: &str,
    metoda: &str,
    sciezka: &str,
    cialo: Option<&Value>,
    czas_s: f64,
) -> Result<Value, BladHttp> {
    let timeout = if czas_s.is_finite() && czas_s > 0.0 {
        Duration::try_from_secs_f64(czas_s).unwrap_or(Duration::MAX)
    } else {
        Duration::ZERO
    };
    let mut strumien = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout)?;
    if !timeout.is_zero() {
        let _ = strumien.set_read_timeout(Some(timeout));
        let _ = strumien.set_write_timeout(Some(timeout));
    }
    let bajty = cialo
        .map(serde_json::to_vec)
        .transpose()
        .map_err(|_| BladHttp::Protokol("TypeError"))?;
    let mut naglowki = format!(
        "{metoda} {sciezka} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {klucz}\r\nContent-Type: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n"
    );
    if let Some(b) = &bajty {
        naglowki.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    naglowki.push_str("\r\n");
    strumien.write_all(naglowki.as_bytes())?;
    if let Some(b) = &bajty {
        strumien.write_all(b)?;
    }
    strumien.flush()?;
    let (status, tresc) = czytaj_http(&mut strumien)?;
    if status != 200 {
        return Err(BladHttp::Status(status));
    }
    let tekst = String::from_utf8(tresc).map_err(|_| BladHttp::Protokol("UnicodeDecodeError"))?;
    serde_json::from_str(&tekst).map_err(|_| BladHttp::Protokol("JSONDecodeError"))
}

impl KlientWektorow {
    /// `KlientWektorow(stan, czas_s)` — tylko odczyt `state/wektory.json`, bez zapytań HTTP.
    pub fn nowy(stan: &Path, czas_s: Option<f64>) -> Self {
        let stan = system::realpath(stan.as_os_str()).unwrap_or_else(|_| system::pathlib(stan.as_os_str()));
        let plik = stan.join(WEKTORY_STAN);
        let mapa = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let mut port = mapa
            .get("port")
            .and_then(int_py)
            .filter(|p| *p > 0 && *p < 65536)
            .unwrap_or(0);
        let token = match mapa.get("token") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let mut model = match mapa.get("model") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let mut blad = String::new();
        if port != 0
            && let Some(pid) = mapa.get("pid").and_then(int_py)
            && !pid_zyje(pid)
        {
            port = 0;
            blad = format!("usługa wektorów nie działa (PID {pid})");
        }
        if !(port != 0 && !token.is_empty() && !model.is_empty()) {
            model.clear();
            if blad.is_empty() {
                blad = "usługa wektorów nie działa (brak state/wektory.json)".to_owned();
            }
        }
        Self {
            czas_s: czas_s.unwrap_or(WEKTORY_CZAS_S),
            stan,
            port: Cell::new(port),
            token,
            model,
            blad: RefCell::new(blad),
        }
    }

    /// Katalog stanu, z którego klient czyta `wektory.json` (jak `KlientWektorow.stan` w Pythonie).
    pub fn stan(&self) -> &Path {
        &self.stan
    }

    pub fn dostepny(&self) -> bool {
        self.port.get() != 0 && !self.token.is_empty() && !self.model.is_empty()
    }

    pub fn blad(&self) -> String {
        self.blad.borrow().clone()
    }

    pub fn model(&self) -> String {
        self.model.clone()
    }

    /// Ustawienie modelu w testach (`k.model = ...` w Pythonie).
    pub fn ustaw_model(&mut self, model: String) {
        self.model = model;
    }

    /// Ustawienie tokenu w testach (`k.token = ...` w Pythonie).
    pub fn ustaw_token(&mut self, token: String) {
        self.token = token;
    }

    fn zapisz_blad_io(&self, e: &io::Error) {
        let nazwa = match e.kind() {
            io::ErrorKind::ConnectionRefused => "ConnectionRefusedError",
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "TimeoutError",
            io::ErrorKind::ConnectionReset => "ConnectionResetError",
            io::ErrorKind::ConnectionAborted => "ConnectionAbortedError",
            io::ErrorKind::BrokenPipe => "BrokenPipeError",
            _ => "OSError",
        };
        if matches!(
            e.kind(),
            io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) {
            self.port.set(0);
        }
        *self.blad.borrow_mut() = format!("usługa wektorów: {nazwa}");
    }

    fn zapisz_blad(&self, nazwa: &str) {
        *self.blad.borrow_mut() = format!("usługa wektorów: {nazwa}");
    }

    pub fn zapytaj(&self, metoda: &str, sciezka: &str, cialo: Option<&Value>, czas_s: Option<f64>) -> Option<Value> {
        if !self.dostepny() {
            return None;
        }
        let port = u16::try_from(self.port.get()).ok().filter(|p| *p > 0)?;
        let czas = czas_s.unwrap_or(self.czas_s);
        match zapytaj_lokalnie(port, &self.token, metoda, sciezka, cialo, czas) {
            Ok(wynik) => Some(wynik).filter(Value::is_object),
            Err(BladHttp::Io(e)) => {
                self.zapisz_blad_io(&e);
                None
            }
            Err(BladHttp::Protokol(nazwa)) => {
                self.zapisz_blad(nazwa);
                None
            }
            Err(BladHttp::Status(status)) => {
                *self.blad.borrow_mut() = format!("usługa wektorów: HTTP {status}");
                None
            }
        }
    }

    /// `KlientWektorow.zdrowie(czas_s)` — `{"model", "wymiar", "pid", "od"}` albo None.
    pub fn zdrowie(&self, czas_s: Option<f64>) -> Option<Value> {
        let w = self.zapytaj("GET", "/zdrowie", None, czas_s)?;
        let pasuje = matches!(w.get("model"), Some(Value::String(s)) if s == &self.model);
        if pasuje { Some(w) } else { None }
    }

    /// `KlientWektorow.osadz(teksty, czas_s)` — znormalizowane wektory tekstów albo None.
    pub fn osadz(&self, teksty: &[String], czas_s: Option<f64>) -> Option<Vec<Vec<f32>>> {
        if teksty.is_empty() {
            return Some(Vec::new());
        }
        let mut mapa = serde_json::Map::new();
        mapa.insert(
            "teksty".to_owned(),
            Value::Array(teksty.iter().map(|t| Value::String(t.clone())).collect()),
        );
        let cialo = Value::Object(mapa);
        let w = self.zapytaj("POST", "/osadz", Some(&cialo), czas_s);
        let w = match w {
            Some(w) if w.get("model").and_then(Value::as_str) == Some(self.model.as_str()) => w,
            _ => {
                let pusty = self.blad.borrow().is_empty();
                if pusty {
                    *self.blad.borrow_mut() = "usługa wektorów: inny model niż w state/wektory.json".to_owned();
                }
                return None;
            }
        };
        let wymiar = match w.get("wymiar") {
            Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
            Some(Value::Number(n)) => n
                .as_i64()
                .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
                .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
            Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
            _ => None,
        };
        let Some(wymiar) = wymiar else {
            *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
            return None;
        };
        let Some(Value::String(b64)) = w.get("wektory") else {
            *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
            return None;
        };
        let Some(bajty) = dekoduj_base64(b64) else {
            *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
            return None;
        };
        let plaskie = wektor_z_bajtow(&bajty);
        if wymiar <= 0 || plaskie.len() != wymiar as usize * teksty.len() {
            *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
            return None;
        }
        let wymiar = wymiar as usize;
        Some(
            plaskie
                .chunks_exact(wymiar)
                .take(teksty.len())
                .map(|c| c.to_vec())
                .collect(),
        )
    }

    /// `KlientWektorow.najblizsze(teksty, n, zakres, czas_s)`: ranking z usługi (`/szukaj`) albo None.
    pub fn najblizsze(
        &self,
        teksty: &[String],
        n: usize,
        zakres: &[String],
        czas_s: Option<f64>,
    ) -> Option<Vec<(String, f64)>> {
        let cialo = json!({"teksty": teksty, "n": n, "zakres": zakres});
        let w = self.zapytaj("POST", "/szukaj", Some(&cialo), czas_s);
        let w = match w {
            Some(w) if w.get("model").and_then(Value::as_str) == Some(self.model.as_str()) => w,
            _ => {
                if self.blad.borrow().is_empty() {
                    *self.blad.borrow_mut() = "usługa wektorów: inny model niż w state/wektory.json".to_owned();
                }
                return None;
            }
        };
        let wyniki = match w.get("wyniki") {
            None | Some(Value::Null) => {
                *self.blad.borrow_mut() = "usługa wektorów: indeks bez wektorów tego modelu".to_owned();
                return None;
            }
            Some(wyniki) => wyniki,
        };
        let Value::Array(lista) = wyniki else {
            *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
            return None;
        };
        let mut out = Vec::new();
        for para in lista {
            let Value::Array(pola) = para else {
                *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
                return None;
            };
            if pola.len() != 2 {
                *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
                return None;
            }
            let s = tekst_pythona(&pola[0]);
            let Ok(x) = float_json(&pola[1]) else {
                *self.blad.borrow_mut() = "usługa wektorów: zła odpowiedź".to_owned();
                return None;
            };
            out.push((s, x));
        }
        Some(out)
    }
}

impl Osadzacz for KlientWektorow {
    fn model(&self) -> String {
        KlientWektorow::model(self)
    }

    fn osadz(&self, teksty: &[String], czas_s: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad> {
        Ok(KlientWektorow::osadz(self, teksty, czas_s))
    }

    fn ma_najblizsze(&self) -> bool {
        true
    }

    fn stan(&self) -> Option<&Path> {
        Some(KlientWektorow::stan(self))
    }

    fn najblizsze(
        &self,
        teksty: &[String],
        n: usize,
        zakres: &[String],
        czas_s: Option<f64>,
    ) -> Result<Option<Vec<(String, f64)>>, Blad> {
        Ok(KlientWektorow::najblizsze(self, teksty, n, zakres, czas_s))
    }
}

/// `tekst_wektora(tytul, streszczenie, tresc)`: tekst notatki dla modelu e5.
pub fn tekst_wektora(tytul: &str, streszczenie: &str, tresc: &str) -> String {
    let poczatek: String = tresc.chars().take(MAX_ZNAKOW_WEKTORA).collect();
    format!("passage: {tytul}. {streszczenie} {poczatek}")
}

/// `wektor_do_bajtow(v)`: float32 little-endian.
pub fn wektor_do_bajtow(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

/// `wektor_z_bajtow(b)`: float32 little-endian z bajtów, bez reszty niepełnego float-a.
pub fn wektor_z_bajtow(b: &[u8]) -> Vec<f32> {
    let dl = b.len() - b.len() % 4;
    b[..dl]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// Dekodowanie standardowego base64 (jak `base64.b64decode`) z pominięciem białych znaków.
pub fn dekoduj_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut pad = 0usize;
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            pad += 1;
            if pad > 2 {
                return None;
            }
            continue;
        }
        if pad > 0 {
            return None;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    if bits >= 6 {
        return None;
    }
    Some(out)
}

fn czytaj_wiecej(strumien: &mut TcpStream, bufor: &mut Vec<u8>) -> Result<usize, BladHttp> {
    let mut tmp = [0u8; 8192];
    loop {
        match strumien.read(&mut tmp) {
            Ok(0) => return Ok(0),
            Ok(n) => {
                bufor.extend_from_slice(&tmp[..n]);
                return Ok(n);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(BladHttp::Io(e)),
        }
    }
}

fn znajdz_naglowki(dane: &[u8]) -> Option<usize> {
    dane.windows(4).position(|w| w == b"\r\n\r\n")
}

struct Czytnik<'a> {
    strumien: &'a mut TcpStream,
    bufor: Vec<u8>,
    poz: usize,
}

impl<'a> Czytnik<'a> {
    fn nowy(strumien: &'a mut TcpStream, poczatek: Vec<u8>) -> Czytnik<'a> {
        Czytnik {
            strumien,
            bufor: poczatek,
            poz: 0,
        }
    }

    fn doladuj(&mut self) -> Result<bool, BladHttp> {
        let mut tmp = [0u8; 8192];
        loop {
            match self.strumien.read(&mut tmp) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.bufor.extend_from_slice(&tmp[..n]);
                    return Ok(true);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(BladHttp::Io(e)),
            }
        }
    }

    fn linia(&mut self) -> Result<String, BladHttp> {
        loop {
            if let Some(rel) = self.bufor[self.poz..].windows(2).position(|w| w == b"\r\n") {
                let koniec = self.poz + rel;
                let linia = String::from_utf8_lossy(&self.bufor[self.poz..koniec]).into_owned();
                self.poz = koniec + 2;
                return Ok(linia);
            }
            if !self.doladuj()? {
                if self.poz < self.bufor.len() {
                    let linia = String::from_utf8_lossy(&self.bufor[self.poz..]).into_owned();
                    self.poz = self.bufor.len();
                    return Ok(linia);
                }
                return Err(BladHttp::Protokol("IncompleteRead"));
            }
        }
    }

    fn dokladnie(&mut self, n: usize) -> Result<Vec<u8>, BladHttp> {
        while self.bufor.len() - self.poz < n {
            if !self.doladuj()? {
                return Err(BladHttp::Protokol("IncompleteRead"));
            }
        }
        let wynik = self.bufor[self.poz..self.poz + n].to_vec();
        self.poz += n;
        Ok(wynik)
    }

    fn do_konca(&mut self, limit: usize) -> Result<Vec<u8>, BladHttp> {
        while self.bufor.len() - self.poz < limit && self.doladuj()? {}
        let koniec = (self.poz + limit).min(self.bufor.len());
        let wynik = self.bufor[self.poz..koniec].to_vec();
        self.poz = koniec;
        Ok(wynik)
    }
}

fn czytaj_http(strumien: &mut TcpStream) -> Result<(u16, Vec<u8>), BladHttp> {
    let mut bufor = Vec::new();
    loop {
        if znajdz_naglowki(&bufor).is_some() {
            break;
        }
        if bufor.len() > 1 << 20 {
            return Err(BladHttp::Protokol("BadStatusLine"));
        }
        if czytaj_wiecej(strumien, &mut bufor)? == 0 {
            if bufor.is_empty() {
                return Err(BladHttp::Protokol("RemoteDisconnected"));
            }
            return Err(BladHttp::Protokol("IncompleteRead"));
        }
    }
    let koniec_naglowkow = znajdz_naglowki(&bufor).expect("nagłówki");
    let naglowki = &bufor[..koniec_naglowkow];
    let naglowki_tekst = String::from_utf8_lossy(naglowki);
    let mut linie = naglowki_tekst.split("\r\n");
    let status_linia = linie.next().unwrap_or("");
    let mut czesci = status_linia.split_whitespace();
    let wersja = czesci.next().unwrap_or("");
    let status = czesci.next().and_then(|s| s.parse::<u16>().ok());
    let Some(status) = status else {
        return Err(BladHttp::Protokol("BadStatusLine"));
    };
    if !wersja.starts_with("HTTP/") {
        return Err(BladHttp::Protokol("BadStatusLine"));
    }
    let mut dlugosc: Option<usize> = None;
    let mut chunked = false;
    for linia in linie {
        if linia.is_empty() {
            continue;
        }
        let Some((nazwa, wartosc)) = linia.split_once(':') else {
            continue;
        };
        let nazwa = nazwa.trim().to_ascii_lowercase();
        let wartosc = wartosc.trim();
        if nazwa == "content-length" {
            dlugosc = wartosc.parse::<usize>().ok();
        } else if nazwa == "transfer-encoding" && wartosc.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let poczatek = bufor[koniec_naglowkow + 4..].to_vec();
    let mut czytnik = Czytnik::nowy(strumien, poczatek);
    let body = if chunked {
        let mut wynik = Vec::new();
        loop {
            let linia = czytnik.linia()?;
            let rozmiar_hex = linia.split(';').next().unwrap_or("").trim();
            let rozmiar = usize::from_str_radix(rozmiar_hex, 16).map_err(|_| BladHttp::Protokol("BadStatusLine"))?;
            if rozmiar == 0 {
                loop {
                    let l = czytnik.linia()?;
                    if l.is_empty() {
                        break;
                    }
                }
                break;
            }
            let zostalo = MAX_ODPOWIEDZI.saturating_sub(wynik.len());
            if zostalo == 0 {
                break;
            }
            let czesc = czytnik.dokladnie(rozmiar)?;
            let ile = czesc.len().min(zostalo);
            wynik.extend_from_slice(&czesc[..ile]);
            if ile < czesc.len() {
                break;
            }
            let crlf = czytnik.dokladnie(2)?;
            if crlf != b"\r\n" {
                return Err(BladHttp::Protokol("BadStatusLine"));
            }
        }
        wynik
    } else if let Some(n) = dlugosc {
        let ile = n.min(MAX_ODPOWIEDZI);
        let mut wynik = czytnik.dokladnie(ile)?;
        if wynik.len() < ile {
            return Err(BladHttp::Protokol("IncompleteRead"));
        }
        if n > MAX_ODPOWIEDZI {
            wynik.truncate(MAX_ODPOWIEDZI);
        }
        wynik
    } else {
        czytnik.do_konca(MAX_ODPOWIEDZI)?
    };
    Ok((status, body))
}
