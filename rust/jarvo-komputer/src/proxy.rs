//! Proxy HTTP filtrujące Komputera Jarva (CONNECT i zwykłe żądania z pełnym adresem), bez asyncio:
//! wątek nasłuchu, osobny wątek na każde połączenie i twarde terminy. Przekład 1:1 z `komputer/filtr.py`
//! (klasa `Proxy`, wyrocznia c69cbc2b + 28ae79c3).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::fundament::limit_czasu;
use unicode_normalization::UnicodeNormalization;

use crate::filtr::{
    adresy_tego_komputera, edytor_panelu, host_port, na_latyn1, z_latyn1, zablokuj, Filtr, Statystyki,
    CZAS_BEZCZYNNOSCI, CZAS_NAGLOWKA, CZAS_POLACZENIA, MAKS_NAGLOWEK, PANEL_HOSTY,
};

pub struct OpcjeProxy {
    pub filtr: Option<Filtr>,
    pub host: String,
    pub port: u16,
    pub log: Option<Arc<dyn Fn(&str) + Send + Sync>>,
    pub rozwiaz: Option<Arc<dyn Fn(&str, u16) -> Vec<String> + Send + Sync>>,
    pub panel: Option<u16>,
    pub podglad: Option<Arc<dyn Fn() -> Option<u16> + Send + Sync>>,
}

impl Default for OpcjeProxy {
    fn default() -> Self {
        Self {
            filtr: None,
            host: "127.0.0.1".to_owned(),
            port: 0,
            log: None,
            rozwiaz: None,
            panel: None,
            podglad: None,
        }
    }
}

impl fmt::Debug for OpcjeProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpcjeProxy")
            .field("filtr", &self.filtr)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("log", &self.log.is_some())
            .field("rozwiaz", &self.rozwiaz.is_some())
            .field("panel", &self.panel)
            .field("podglad", &self.podglad.is_some())
            .finish()
    }
}

struct StanWspolny {
    filtr: Filtr,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    statystyki: Statystyki,
    rozwiaz: Option<Arc<dyn Fn(&str, u16) -> Vec<String> + Send + Sync>>,
    panel: Option<u16>,
    podglad: Arc<dyn Fn() -> Option<u16> + Send + Sync>,
    panel_odrzucone: Mutex<HashSet<String>>,
    stop: AtomicBool,
    aktywne: Mutex<HashMap<u64, Vec<TcpStream>>>,
    nastepny_id: AtomicU64,
}

pub struct Proxy {
    wspolny: Arc<StanWspolny>,
    pub host: String,
    pub port: u16,
    pub statystyki: Statystyki,
    watek: Option<thread::JoinHandle<()>>,
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("statystyki", &self.statystyki)
            .finish()
    }
}

impl Proxy {
    pub fn nowy(opcje: OpcjeProxy) -> Self {
        let OpcjeProxy {
            filtr,
            host,
            port,
            log,
            rozwiaz,
            panel,
            podglad,
        } = opcje;
        let filtr = filtr.unwrap_or_else(|| {
            let mut f = Filtr::default();
            f.wlasne = adresy_tego_komputera();
            f
        });
        let log: Arc<dyn Fn(&str) + Send + Sync> = match log {
            Some(l) => l,
            None => Arc::new(|_: &str| {}) as Arc<dyn Fn(&str) + Send + Sync>,
        };
        let podglad: Arc<dyn Fn() -> Option<u16> + Send + Sync> = match podglad {
            Some(p) => p,
            None => Arc::new(|| None::<u16>) as Arc<dyn Fn() -> Option<u16> + Send + Sync>,
        };
        let statystyki = Statystyki::default();
        let wspolny = Arc::new(StanWspolny {
            filtr,
            log,
            statystyki: statystyki.clone(),
            rozwiaz,
            panel,
            podglad,
            panel_odrzucone: Mutex::new(HashSet::new()),
            stop: AtomicBool::new(false),
            aktywne: Mutex::new(HashMap::new()),
            nastepny_id: AtomicU64::new(1),
        });
        Self {
            wspolny,
            host,
            port,
            statystyki,
            watek: None,
        }
    }

    pub fn domyslny() -> Self {
        Self::nowy(OpcjeProxy::default())
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn filtr(&self) -> &Filtr {
        &self.wspolny.filtr
    }

    pub fn start(&mut self) -> Result<u16, String> {
        if self.watek.is_some() {
            self.zatrzymaj();
        }
        let listener = TcpListener::bind((self.host.as_str(), self.port))
            .map_err(|e| format!("proxy Komputera: {}", blad_io_py(&e)))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("proxy Komputera: {}", blad_io_py(&e)))?;
        let adres = listener
            .local_addr()
            .map_err(|e| format!("proxy Komputera: {}", blad_io_py(&e)))?;
        self.port = adres.port();
        self.wspolny.stop.store(false, Ordering::SeqCst);
        let wspolny = self.wspolny.clone();
        let watek = thread::Builder::new()
            .name("komputer-proxy".to_owned())
            .spawn(move || akceptuj(listener, wspolny))
            .map_err(|e| format!("proxy Komputera: {}", blad_io_py(&e)))?;
        self.watek = Some(watek);
        Ok(self.port)
    }

    pub fn zatrzymaj(&mut self) {
        let Some(watek) = self.watek.take() else {
            return;
        };
        self.wspolny.stop.store(true, Ordering::SeqCst);
        self.wspolny.zamknij_aktywne();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !watek.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if watek.is_finished() {
            let _ = watek.join();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let pusta = { zablokuj(&self.wspolny.aktywne).is_empty() };
            if pusta || Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Default for Proxy {
    fn default() -> Self {
        Self::domyslny()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.zatrzymaj();
    }
}

fn blad_io_py(e: &io::Error) -> String {
    let tekst = e.to_string();
    if let Some(kod) = e.raw_os_error() {
        let koncowka = format!(" (os error {kod})");
        let reszta = tekst.strip_suffix(&koncowka).unwrap_or(&tekst);
        #[cfg(windows)]
        return format!("[WinError {kod}] {reszta}");
        #[cfg(not(windows))]
        return format!("[Errno {kod}] {reszta}");
    }
    tekst
}

fn akceptuj(listener: TcpListener, wspolny: Arc<StanWspolny>) {
    loop {
        if wspolny.stop.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((strumien, _adres)) => {
                let id = wspolny.nastepny_id.fetch_add(1, Ordering::SeqCst);
                {
                    let mut mapa = zablokuj(&wspolny.aktywne);
                    let wpis = mapa.entry(id).or_default();
                    if let Ok(kopia) = strumien.try_clone() {
                        wpis.push(kopia);
                    }
                }
                let wsp = wspolny.clone();
                let wynik = thread::Builder::new()
                    .name(format!("komputer-proxy-{id}"))
                    .spawn(move || {
                        obsluz_klienta(strumien, wsp.clone(), id);
                        wsp.usun(id);
                    });
                if wynik.is_err() {
                    wspolny.usun(id);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                if wspolny.stop.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn obsluz_klienta(klient: TcpStream, wspolny: Arc<StanWspolny>, id: u64) {
    let klient = Arc::new(klient);
    let _ = wspolny.obsluz(&klient, id);
    let _ = klient.shutdown(Shutdown::Both);
}

impl StanWspolny {
    fn loguj(&self, tekst: &str) {
        (self.log.as_ref())(tekst);
    }

    fn podglad_port(&self) -> Option<u16> {
        (self.podglad.as_ref())()
    }

    fn zarejestruj(&self, id: u64, strumien: &TcpStream) {
        let mut mapa = zablokuj(&self.aktywne);
        let wpis = mapa.entry(id).or_default();
        if let Ok(kopia) = strumien.try_clone() {
            wpis.push(kopia);
        }
    }

    fn usun(&self, id: u64) {
        let mut mapa = zablokuj(&self.aktywne);
        mapa.remove(&id);
    }

    fn zamknij_aktywne(&self) {
        let mapa = zablokuj(&self.aktywne);
        for lista in mapa.values() {
            for strumien in lista {
                let _ = strumien.shutdown(Shutdown::Both);
            }
        }
    }

    fn adresy(&self, host: &str, port: u16) -> Result<Vec<String>, ()> {
        if let Some(rozwiaz) = &self.rozwiaz {
            return Ok((rozwiaz.as_ref())(host, port));
        }
        if host.parse::<IpAddr>().is_ok() {
            return Ok(vec![host.to_owned()]);
        }
        if let Some((adres, _)) = host.split_once('%') {
            if matches!(adres.parse::<IpAddr>(), Ok(IpAddr::V6(_))) {
                return Ok(vec![host.to_owned()]);
            }
        }
        self.rozwiaz_dns(host, port)
    }

    fn rozwiaz_dns(&self, host: &str, port: u16) -> Result<Vec<String>, ()> {
        let host = host.to_owned();
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("komputer-proxy-dns".to_owned())
            .spawn(move || {
                let wynik = (host.as_str(), port)
                    .to_socket_addrs()
                    .map(|iter| {
                        let mut widziane = HashSet::new();
                        let mut lista = Vec::new();
                        for adres in iter {
                            let ip = adres.ip().to_string();
                            if widziane.insert(ip.clone()) {
                                lista.push(ip);
                            }
                        }
                        lista
                    })
                    .map_err(|_| ());
                let _ = tx.send(wynik);
            });
        let deadline = Instant::now() + limit_czasu(CZAS_POLACZENIA);
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(());
            }
            let teraz = Instant::now();
            if teraz >= deadline {
                return Err(());
            }
            let krok = (deadline - teraz).min(Duration::from_millis(100));
            match rx.recv_timeout(krok) {
                Ok(wynik) => return wynik,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(()),
            }
        }
    }

    fn polacz(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let adresy = match self.adresy(host, port) {
            Ok(adresy) => adresy,
            Err(()) => return Err("nazwa nie istnieje".to_owned()),
        };
        let mut powod: Option<String> = None;
        let mut ostatni_blad = false;
        for ip in adresy {
            if self.stop.load(Ordering::SeqCst) {
                return Err("nie udało się połączyć".to_owned());
            }
            if let Some(p) = self.filtr.powod(&ip, port) {
                if powod.is_none() {
                    powod = Some(p);
                }
                continue;
            }
            let bez_zakresu = ip.split('%').next().unwrap_or(ip.as_str());
            let adres: IpAddr = match bez_zakresu.parse() {
                Ok(a) => a,
                Err(_) => {
                    ostatni_blad = true;
                    continue;
                }
            };
            let sockaddr = SocketAddr::new(adres, port);
            match TcpStream::connect_timeout(&sockaddr, limit_czasu(CZAS_POLACZENIA)) {
                Ok(strumien) => {
                    if self.stop.load(Ordering::SeqCst) {
                        let _ = strumien.shutdown(Shutdown::Both);
                        return Err("nie udało się połączyć".to_owned());
                    }
                    return Ok(strumien);
                }
                Err(_) => {
                    ostatni_blad = true;
                }
            }
        }
        if let Some(powod) = powod {
            if !powod.is_empty() && !ostatni_blad {
                return Err(format!("!{powod}"));
            }
        }
        Err("nie udało się połączyć".to_owned())
    }

    fn odpowiedz(&self, w: &TcpStream, kod: u16, tekst: &str, opis: &str) {
        let opis_tekst = if opis.is_empty() { tekst } else { opis };
        let tresc = format!(
            "<!doctype html><meta charset=utf-8><title>Komputer Jarva</title><p>Komputer Jarva: {opis_tekst}</p>"
        );
        let bajty_tresci = tresc.as_bytes();
        let naglowek = format!(
            "HTTP/1.1 {kod} {tekst}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nX-Jarvo-Filtr: {kod}\r\n\r\n",
            bajty_tresci.len()
        );
        let mut calosc = naglowek.into_bytes();
        calosc.extend_from_slice(bajty_tresci);
        let _ = w.set_write_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let _ = pisz_cala(w, &calosc);
    }

    fn odmowa(&self, w: &TcpStream, host: &str, port: u16, wynik: &str) {
        if let Some(powod) = wynik.strip_prefix('!') {
            self.statystyki
                .blokada(&format!("{host}:{port}"), powod);
            self.loguj(&format!("filtr: odrzucone {host}:{port} ({powod})"));
            self.odpowiedz(
                w,
                403,
                "Forbidden",
                &format!("połączenie z {host}:{port} zablokowane ({powod})"),
            );
        } else {
            self.odpowiedz(
                w,
                502,
                "Bad Gateway",
                &format!("{host}:{port}: {wynik}"),
            );
        }
    }

    fn obsluz(&self, klient: &Arc<TcpStream>, id: u64) -> Result<(), ()> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(());
        }
        let _ = klient.set_write_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let (naglowek, pozostale) = czytaj_naglowek(klient, MAKS_NAGLOWEK, CZAS_NAGLOWKA)?;
        let tekst = z_latyn1(&naglowek);
        let linie: Vec<&str> = tekst.split("\r\n").collect();
        let pierwsza = linie.first().copied().unwrap_or("");
        let czesci_linii: Vec<&str> = pierwsza.splitn(3, ' ').collect();
        if czesci_linii.len() < 3 {
            self.odpowiedz(klient, 400, "Bad Request", "złe żądanie");
            return Ok(());
        }
        let metoda = czesci_linii[0];
        let cel = czesci_linii[1];
        let wersja = czesci_linii[2];
        let metoda_upper = metoda.to_uppercase();
        if metoda_upper == "CONNECT" {
            let (host, port) = match host_port(cel, 443) {
                Ok(v) => v,
                Err(_) => {
                    self.odpowiedz(klient, 400, "Bad Request", "zły adres");
                    return Ok(());
                }
            };
            let mut upstream = match self.polacz(&host, port) {
                Ok(s) => s,
                Err(wynik) => {
                    self.odmowa(klient, &host, port, &wynik);
                    return Ok(());
                }
            };
            self.zarejestruj(id, &upstream);
            if self.stop.load(Ordering::SeqCst) {
                let _ = upstream.shutdown(Shutdown::Both);
                return Ok(());
            }
            if pisz_cala(klient, b"HTTP/1.1 200 Connection Established\r\n\r\n").is_err() {
                let _ = upstream.shutdown(Shutdown::Both);
                return Ok(());
            }
            self.statystyki.przepuszczono();
            let upstream = Arc::new(upstream);
            self.przepompuj(klient.clone(), pozostale, upstream);
            return Ok(());
        }
        let czesci = match podziel_url(cel) {
            Ok(c) => c,
            Err(()) => return Ok(()),
        };
        if czesci.scheme.to_lowercase() != "http" || czesci.hostname.is_none() {
            self.odpowiedz(
                klient,
                400,
                "Bad Request",
                "proxy przyjmuje tylko http:// i CONNECT",
            );
            return Ok(());
        }
        let host = czesci.hostname.clone().unwrap_or_default();
        let port = match czesci.port {
            Some(0) | None => 80u16,
            Some(p) => p,
        };
        let upgrade = linie
            .iter()
            .skip(1)
            .any(|l| l.to_lowercase().starts_with("upgrade:"));
        let host_lower = host.to_lowercase();
        let host_panelu = PANEL_HOSTY
            .iter()
            .any(|h| host_lower.as_str() == *h);
        let podglad = if host_panelu {
            self.podglad_port()
        } else {
            None
        };
        let preview = podglad.is_some_and(|p| port == p)
            && !upgrade
            && (metoda_upper == "GET" || metoda_upper == "HEAD");
        let mut upstream: Option<TcpStream> = None;
        let mut wynik: Option<String> = None;
        if preview {
            match polacz_loopback(port) {
                Ok(s) => upstream = Some(s),
                Err(_) => wynik = Some("podgląd stron Jarva nie odpowiada".to_owned()),
            }
        } else if self.panel == Some(port) && host_panelu {
            let sciezka_panelu = if czesci.path.is_empty() {
                "/"
            } else {
                czesci.path.as_str()
            };
            if upgrade || !edytor_panelu(metoda, sciezka_panelu) {
                let powod = "panel Jarva poza edytorem filmów (przeglądarka Jarva dostaje tylko /jarvo#/?n=edytor&p=<film>)";
                let skrocona: String = sciezka_panelu.chars().take(80).collect();
                let sciezka = format!("{metoda_upper} {skrocona}");
                let nowa = {
                    let mut odrzucone = zablokuj(&self.panel_odrzucone);
                    odrzucone.insert(sciezka.clone())
                };
                if nowa {
                    self.loguj(&format!(
                        "filtr: odrzucone {host}:{port} {sciezka} ({powod})"
                    ));
                }
                self.statystyki
                    .blokada(&format!("{host}:{port}"), powod);
                self.odpowiedz(
                    klient,
                    403,
                    "Forbidden",
                    &format!("połączenie z {host}:{port} zablokowane ({powod})"),
                );
                return Ok(());
            }
            match polacz_loopback(port) {
                Ok(s) => upstream = Some(s),
                Err(_) => wynik = Some("panel Jarva nie odpowiada".to_owned()),
            }
        } else {
            match self.polacz(&host, port) {
                Ok(s) => upstream = Some(s),
                Err(w) => wynik = Some(w),
            }
        }
        let Some(upstream) = upstream else {
            let wynik = wynik.unwrap_or_else(|| "nie udało się połączyć".to_owned());
            self.odmowa(klient, &host, port, &wynik);
            return Ok(());
        };
        self.zarejestruj(id, &upstream);
        if self.stop.load(Ordering::SeqCst) {
            let _ = upstream.shutdown(Shutdown::Both);
            return Ok(());
        }
        let sciezka = if czesci.path.is_empty() {
            "/".to_owned()
        } else {
            czesci.path.clone()
        };
        let sciezka = if czesci.query.is_empty() {
            sciezka
        } else {
            format!("{sciezka}?{}", czesci.query)
        };
        let mut naglowki: Vec<String> = Vec::with_capacity(linie.len() + 1);
        naglowki.push(format!("{metoda} {sciezka} {wersja}"));
        for linia in linie.iter().skip(1) {
            if linia.is_empty() {
                continue;
            }
            let nazwa = linia.split_once(':').map(|(n, _)| n).unwrap_or(*linia);
            let nazwa = jarvo_rdzen::system::py_strip(nazwa).to_lowercase();
            if nazwa.starts_with("proxy-")
                || ((nazwa == "connection" || nazwa == "keep-alive") && !upgrade)
            {
                continue;
            }
            naglowki.push((*linia).to_owned());
        }
        if !upgrade {
            naglowki.push("Connection: close".to_owned());
        }
        let zadanie = format!("{}\r\n\r\n", naglowki.join("\r\n"));
        let Some(bajty) = na_latyn1(&zadanie) else {
            let _ = upstream.shutdown(Shutdown::Both);
            return Ok(());
        };
        let _ = upstream.set_write_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        if pisz_cala(&upstream, &bajty).is_err() {
            let _ = upstream.shutdown(Shutdown::Both);
            return Ok(());
        }
        self.statystyki.przepuszczono();
        let upstream = Arc::new(upstream);
        self.przepompuj(klient.clone(), pozostale, upstream);
        Ok(())
    }

    fn przepompuj(&self, klient: Arc<TcpStream>, pozostale: Vec<u8>, upstream: Arc<TcpStream>) {
        let _ = klient.set_read_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let _ = klient.set_write_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let _ = upstream.set_read_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let _ = upstream.set_write_timeout(Some(limit_czasu(CZAS_BEZCZYNNOSCI)));
        let k1 = klient.clone();
        let u1 = upstream.clone();
        let w1 = thread::Builder::new()
            .name("komputer-proxy-kierunek".to_owned())
            .spawn(move || kierunek(k1.as_ref(), u1.as_ref(), pozostale));
        let k2 = klient.clone();
        let u2 = upstream.clone();
        let w2 = thread::Builder::new()
            .name("komputer-proxy-kierunek".to_owned())
            .spawn(move || kierunek(u2.as_ref(), k2.as_ref(), Vec::new()));
        if w1.is_err() || w2.is_err() {
            let _ = klient.shutdown(Shutdown::Both);
            let _ = upstream.shutdown(Shutdown::Both);
        }
        if let Ok(watek) = w1 {
            let _ = watek.join();
        }
        if let Ok(watek) = w2 {
            let _ = watek.join();
        }
        let _ = upstream.shutdown(Shutdown::Both);
        let _ = klient.shutdown(Shutdown::Both);
    }
}

fn polacz_loopback(port: u16) -> io::Result<TcpStream> {
    let adres = SocketAddr::from(([127u8, 0, 0, 1], port));
    TcpStream::connect_timeout(&adres, limit_czasu(CZAS_POLACZENIA))
}

fn czytaj(stream: &TcpStream, bufor: &mut [u8]) -> io::Result<usize> {
    let mut czytelnik = stream;
    czytelnik.read(bufor)
}

fn pisz_cala(stream: &TcpStream, dane: &[u8]) -> io::Result<()> {
    let mut pisarz = stream;
    pisarz.write_all(dane)
}

fn kierunek(odczyt: &TcpStream, zapis: &TcpStream, poczatek: Vec<u8>) {
    if !poczatek.is_empty() && pisz_cala(zapis, &poczatek).is_err() {
        let _ = zapis.shutdown(Shutdown::Write);
        return;
    }
    let mut bufor = [0u8; 1 << 16];
    loop {
        match czytaj(odczyt, &mut bufor) {
            Ok(0) => break,
            Ok(n) => {
                if pisz_cala(zapis, &bufor[..n]).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = zapis.shutdown(Shutdown::Write);
}

fn czytaj_naglowek(stream: &TcpStream, limit: usize, czas_s: f64) -> Result<(Vec<u8>, Vec<u8>), ()> {
    let deadline = Instant::now() + limit_czasu(czas_s);
    let mut bufor: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 1 << 16];
    loop {
        if let Some(pozycja) = bufor
            .windows(4)
            .position(|w| w == b"\r\n\r\n".as_slice())
        {
            if pozycja > limit {
                return Err(());
            }
            let naglowek = bufor[..pozycja + 4].to_vec();
            let pozostale = bufor[pozycja + 4..].to_vec();
            return Ok((naglowek, pozostale));
        }
        if bufor.len() >= 4 && bufor.len() - 3 > limit {
            return Err(());
        }
        let teraz = Instant::now();
        if teraz >= deadline {
            return Err(());
        }
        let pozostalo = deadline - teraz;
        if stream.set_read_timeout(Some(pozostalo)).is_err() {
            return Err(());
        }
        match czytaj(stream, &mut tmp) {
            Ok(0) => return Err(()),
            Ok(n) => bufor.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(()),
        }
    }
}

struct CzesciUrl {
    scheme: String,
    hostname: Option<String>,
    port: Option<u16>,
    path: String,
    query: String,
}

fn podziel_url(cel: &str) -> Result<CzesciUrl, ()> {
    let bez_sterujacych: String = cel
        .trim_start_matches(|c: char| (c as u32) <= 0x20)
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut url = bez_sterujacych.as_str();
    let mut scheme = String::new();
    if let Some(i) = url.find(':') {
        if i > 0 {
            let pierwszy = url.as_bytes()[0];
            if pierwszy.is_ascii_alphabetic()
                && url[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            {
                scheme = url[..i].to_lowercase();
                url = &url[i + 1..];
            }
        }
    }
    let mut netloc: Option<&str> = None;
    if let Some(reszta) = url.strip_prefix("//") {
        let koniec = reszta
            .find(|c| matches!(c, '/' | '?' | '#'))
            .unwrap_or(reszta.len());
        netloc = Some(&reszta[..koniec]);
        url = &reszta[koniec..];
    }
    if let Some(netloc) = netloc {
        let ma_otwarty = netloc.contains('[');
        let ma_zamkniety = netloc.contains(']');
        if ma_otwarty != ma_zamkniety {
            return Err(());
        }
        if ma_otwarty && ma_zamkniety {
            sprawdz_netloc_z_nawiasami(netloc)?;
        }
        sprawdz_netloc_unicode(netloc)?;
    }
    let przed_fragmentem = url.split_once('#').map(|(a, _)| a).unwrap_or(url);
    let (sciezka, query) = przed_fragmentem
        .split_once('?')
        .map(|(a, b)| (a, b))
        .unwrap_or((przed_fragmentem, ""));
    let (hostname, port) = match netloc {
        Some(netloc) => hostinfo(netloc)?,
        None => (None, None),
    };
    Ok(CzesciUrl {
        scheme,
        hostname,
        port,
        path: sciezka.to_owned(),
        query: query.to_owned(),
    })
}

fn sprawdz_host_w_nawiasach(hostname: &str) -> Result<(), ()> {
    if let Some(reszta) = hostname.strip_prefix('v') {
        let (hex, po) = match reszta.split_once('.') {
            Some((h, p)) => (h, p),
            None => return Err(()),
        };
        if hex.is_empty()
            || po.is_empty()
            || !hex.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(());
        }
        return Ok(());
    }
    let bez_zakresu = hostname.split('%').next().unwrap_or(hostname);
    match bez_zakresu.parse::<IpAddr>() {
        Ok(IpAddr::V6(_)) => Ok(()),
        _ => Err(()),
    }
}

fn sprawdz_netloc_z_nawiasami(netloc: &str) -> Result<(), ()> {
    let hostinfo = netloc
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(netloc);
    match hostinfo.split_once('[') {
        Some((przed, reszta)) => {
            if !przed.is_empty() {
                return Err(());
            }
            let (hostname, po) = match reszta.split_once(']') {
                Some((h, r)) => (h, r),
                None => (reszta, ""),
            };
            if !po.is_empty() && !po.starts_with(':') {
                return Err(());
            }
            sprawdz_host_w_nawiasach(hostname)
        }
        None => {
            let hostname = hostinfo
                .split_once(':')
                .map(|(h, _)| h)
                .unwrap_or(hostinfo);
            sprawdz_host_w_nawiasach(hostname)
        }
    }
}

fn sprawdz_netloc_unicode(netloc: &str) -> Result<(), ()> {
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let n: String = netloc
        .chars()
        .filter(|c| !matches!(c, '@' | ':' | '#' | '?'))
        .collect();
    let nfkc: String = n.as_str().nfkc().collect();
    if n == nfkc {
        return Ok(());
    }
    if nfkc
        .chars()
        .any(|c| matches!(c, '/' | '?' | '#' | '@' | ':'))
    {
        return Err(());
    }
    Ok(())
}

fn hostinfo(netloc: &str) -> Result<(Option<String>, Option<u16>), ()> {
    let hostinfo = netloc
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(netloc);
    let (hostname, port_tekst): (&str, Option<&str>) =
        if let Some((_, po_otwarciu)) = hostinfo.split_once('[') {
            let (hostname, po_zamknieciu) = match po_otwarciu.split_once(']') {
                Some((h, r)) => (h, r),
                None => (po_otwarciu, ""),
            };
            let port = po_zamknieciu
                .split_once(':')
                .map(|(_, p)| p);
            (hostname, port)
        } else {
            match hostinfo.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (hostinfo, None),
            }
        };
    let port_tekst = port_tekst.filter(|p| !p.is_empty());
    let hostname = if hostname.is_empty() {
        None
    } else {
        let (glowna, reszta) = match hostname.split_once('%') {
            Some((h, z)) => (h, format!("%{z}")),
            None => (hostname, String::new()),
        };
        Some(format!("{}{}", glowna.to_lowercase(), reszta))
    };
    let port = match port_tekst {
        None => None,
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            let numer: u32 = p.parse().map_err(|_| ())?;
            if numer > 65535 {
                return Err(());
            }
            Some(numer as u16)
        }
    };
    Ok((hostname, port))
}
