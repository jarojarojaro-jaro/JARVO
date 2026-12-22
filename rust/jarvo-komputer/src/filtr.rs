//! Filtr ruchu przeglądarki Jarva: decyzja o adresie docelowym, statystyki, edytor panelu i samotest.
//! Przekład 1:1 z `komputer/filtr.py` (wyrocznia c69cbc2b + 28ae79c3).

use std::collections::{HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use jarvo_rdzen::fundament::limit_czasu;
use jarvo_rdzen::system;
use serde_json::{json, Value};

pub use crate::proxy::Proxy;

pub const PORTY_ZAKAZANE: &[u16] = &[25];
pub const MAKS_NAGLOWEK: usize = 64 << 10;
pub const CZAS_NAGLOWKA: f64 = 30.0;
pub const CZAS_POLACZENIA: f64 = 15.0;
pub const CZAS_BEZCZYNNOSCI: f64 = 300.0;

pub const PANEL_HOSTY: &[&str] = &["127.0.0.1", "localhost"];
pub const PANEL_GET: &[&str] = &[
    "/jarvo",
    "/jarvo/",
    "/favicon.ico",
    "/assets/",
    "/dashboard-plugins/",
    "/api/status",
    "/api/dashboard/plugins",
    "/api/dashboard/themes",
    "/api/dashboard/font",
    "/api/profiles/active",
    "/api/plugins/jarvo-hq/app",
    "/api/plugins/jarvo-hq/host",
    "/api/plugins/jarvo-hq/file",
    "/api/plugins/jarvo-hq/site",
];
pub const PANEL_EDYTOR: &[&str] = &[
    "/api/plugins/jarvo-hq/edit/",
    "/api/plugins/jarvo-hq/upload",
    "/api/plugins/jarvo-hq/anim/",
];
pub const PANEL_SAMOTEST: &[&str] = &[
    "/api/config",
    "/api/env",
    "/api/plugins/jarvo-hq/chat/",
    "/jarvo/../api/env",
];

/// Zakresy zawsze zakazane (z powodem po polsku); kolejność: pierwszy pasujący daje powód.
pub const ZAKRESY: &[(&str, &str)] = &[
    ("127.0.0.0/8", "pętla zwrotna: ten komputer (panel i API Jarva)"),
    ("::1/128", "pętla zwrotna: ten komputer (panel i API Jarva)"),
    (
        "169.254.0.0/16",
        "link-local: metadane chmury (169.254.169.254) i sieć lokalna",
    ),
    ("fe80::/10", "link-local IPv6"),
    ("10.0.0.0/8", "sieć lokalna"),
    ("172.16.0.0/12", "sieć lokalna"),
    ("192.168.0.0/16", "sieć lokalna"),
    ("fc00::/7", "sieć lokalna IPv6"),
    ("100.64.0.0/10", "CGNAT i Tailscale"),
    ("0.0.0.0/8", "adres specjalny"),
    ("192.0.0.0/24", "adres specjalny"),
    ("192.0.2.0/24", "adres dokumentacyjny"),
    ("198.18.0.0/15", "adres testowy"),
    ("198.51.100.0/24", "adres dokumentacyjny"),
    ("203.0.113.0/24", "adres dokumentacyjny"),
    ("224.0.0.0/4", "multicast"),
    ("240.0.0.0/4", "adres zarezerwowany"),
    ("::/128", "adres nieokreślony"),
    ("ff00::/8", "multicast IPv6"),
    ("2001:db8::/32", "adres dokumentacyjny IPv6"),
    ("100::/64", "adres do odrzucania"),
];

const PRYWATNE_V4: &[&str] = &[
    "0.0.0.0/8",
    "10.0.0.0/8",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.0.0.0/24",
    "192.0.0.170/31",
    "192.0.2.0/24",
    "192.168.0.0/16",
    "198.18.0.0/15",
    "198.51.100.0/24",
    "203.0.113.0/24",
    "240.0.0.0/4",
    "255.255.255.255/32",
];
const WYJATKI_V4: &[&str] = &["192.0.0.9/32", "192.0.0.10/32"];
const PUBLICZNE_V4: &[&str] = &["100.64.0.0/10"];
const ZAREZERWOWANE_V4: &[&str] = &["240.0.0.0/4"];
const MULTICAST_V4: &[&str] = &["224.0.0.0/4"];

const PRYWATNE_V6: &[&str] = &[
    "::1/128",
    "::/128",
    "::ffff:0.0.0.0/96",
    "64:ff9b:1::/48",
    "100::/64",
    "2001::/23",
    "2001:db8::/32",
    "2002::/16",
    "3fff::/20",
    "fc00::/7",
    "fe80::/10",
];
const WYJATKI_V6: &[&str] = &[
    "2001:1::1/128",
    "2001:1::2/128",
    "2001:3::/32",
    "2001:4:112::/48",
    "2001:20::/28",
    "2001:30::/28",
];
const ZAREZERWOWANE_V6: &[&str] = &[
    "::/8",
    "100::/8",
    "200::/7",
    "400::/6",
    "800::/5",
    "1000::/4",
    "4000::/3",
    "6000::/3",
    "8000::/3",
    "a000::/3",
    "c000::/3",
    "e000::/4",
    "f000::/5",
    "f800::/6",
    "fe00::/9",
];
const MULTICAST_V6: &[&str] = &["ff00::/8"];

#[derive(Debug, Clone, Copy)]
enum Siec {
    V4 { siec: u32, maska: u32 },
    V6 { siec: u128, maska: u128 },
}

impl Siec {
    fn zawiera(&self, ip: IpAddr) -> bool {
        match (self, ip) {
            (Siec::V4 { siec, maska }, IpAddr::V4(v4)) => (u32::from(v4) & maska) == *siec,
            (Siec::V6 { siec, maska }, IpAddr::V6(v6)) => (u128::from(v6) & maska) == *siec,
            _ => false,
        }
    }
}

fn parsuj_siec(tekst: &str) -> Siec {
    let (adres, bity) = tekst.split_once('/').expect("CIDR z ukośnikiem");
    let bity: u32 = bity.parse().expect("bity CIDR");
    match adres.parse::<IpAddr>().expect("adres CIDR") {
        IpAddr::V4(v4) => {
            let maska = if bity == 0 { 0 } else { u32::MAX << (32 - bity) };
            Siec::V4 {
                siec: u32::from(v4) & maska,
                maska,
            }
        }
        IpAddr::V6(v6) => {
            let maska = if bity == 0 {
                0
            } else {
                u128::MAX << (128 - bity)
            };
            Siec::V6 {
                siec: u128::from(v6) & maska,
                maska,
            }
        }
    }
}

fn sieci(teksty: &[&str]) -> Vec<Siec> {
    teksty.iter().map(|t| parsuj_siec(t)).collect()
}

static SIECI: LazyLock<Vec<(Siec, &'static str)>> = LazyLock::new(|| {
    ZAKRESY
        .iter()
        .map(|(z, p)| (parsuj_siec(z), *p))
        .collect()
});
static PRYWATNE_V4_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(PRYWATNE_V4));
static WYJATKI_V4_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(WYJATKI_V4));
static PUBLICZNE_V4_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(PUBLICZNE_V4));
static ZAREZERWOWANE_V4_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(ZAREZERWOWANE_V4));
static MULTICAST_V4_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(MULTICAST_V4));
static PRYWATNE_V6_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(PRYWATNE_V6));
static WYJATKI_V6_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(WYJATKI_V6));
static ZAREZERWOWANE_V6_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(ZAREZERWOWANE_V6));
static MULTICAST_V6_SIECI: LazyLock<Vec<Siec>> = LazyLock::new(|| sieci(MULTICAST_V6));

fn ipv4_mapped(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let ip = u128::from(v6);
    if (ip >> 32) == 0xFFFF {
        Some(Ipv4Addr::from((ip & 0xFFFF_FFFF) as u32))
    } else {
        None
    }
}

fn sixtofour(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let ip = u128::from(v6);
    if (ip >> 112) == 0x2002 {
        Some(Ipv4Addr::from(((ip >> 80) & 0xFFFF_FFFF) as u32))
    } else {
        None
    }
}

fn nat64(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let ip = u128::from(v6);
    if (ip >> 32) == 0x0064_ff9b_0000_0000_0000_0000 {
        Some(Ipv4Addr::from((ip & 0xFFFF_FFFF) as u32))
    } else {
        None
    }
}

fn teredo(v6: Ipv6Addr) -> bool {
    (u128::from(v6) >> 96) == 0x2001_0000
}

fn ipv6_str_py(v6: Ipv6Addr) -> String {
    if let Some(v4) = ipv4_mapped(v6) {
        return format!("::ffff:{v4}");
    }
    let hextety: Vec<String> = v6.segments().iter().map(|h| format!("{h:x}")).collect();
    let mut najlepszy_start = 0usize;
    let mut najlepsza_dlugosc = 0usize;
    let mut biezacy_start: Option<usize> = None;
    let mut biezaca_dlugosc = 0usize;
    for (indeks, hextet) in hextety.iter().enumerate() {
        if hextet == "0" {
            biezaca_dlugosc += 1;
            if biezacy_start.is_none() {
                biezacy_start = Some(indeks);
            }
            if biezaca_dlugosc > najlepsza_dlugosc {
                najlepsza_dlugosc = biezaca_dlugosc;
                najlepszy_start = biezacy_start.unwrap_or(indeks);
            }
        } else {
            biezaca_dlugosc = 0;
            biezacy_start = None;
        }
    }
    if najlepsza_dlugosc > 1 {
        let koniec = najlepszy_start + najlepsza_dlugosc;
        let dlugosc = hextety.len();
        let mut wynik: Vec<String> = Vec::with_capacity(dlugosc + 1);
        wynik.extend_from_slice(&hextety[..najlepszy_start]);
        wynik.push(String::new());
        wynik.extend_from_slice(&hextety[koniec..]);
        if najlepszy_start == 0 {
            wynik.insert(0, String::new());
        }
        if koniec == dlugosc {
            wynik.push(String::new());
        }
        return wynik.join(":");
    }
    hextety.join(":")
}

fn w_sieciach(lista: &[Siec], ip: IpAddr) -> bool {
    lista.iter().any(|s| s.zawiera(ip))
}

fn is_private_v4(v4: Ipv4Addr) -> bool {
    let ip = IpAddr::V4(v4);
    w_sieciach(PRYWATNE_V4_SIECI.as_slice(), ip) && !w_sieciach(WYJATKI_V4_SIECI.as_slice(), ip)
}

fn is_private_v6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = ipv4_mapped(v6) {
        return is_private_v4(v4);
    }
    let ip = IpAddr::V6(v6);
    w_sieciach(PRYWATNE_V6_SIECI.as_slice(), ip) && !w_sieciach(WYJATKI_V6_SIECI.as_slice(), ip)
}

fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !w_sieciach(PUBLICZNE_V4_SIECI.as_slice(), IpAddr::V4(v4)) && !is_private_v4(v4)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = ipv4_mapped(v6) {
                return is_global(IpAddr::V4(v4));
            }
            !is_private_v6(v6)
        }
    }
}

fn is_reserved(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => w_sieciach(ZAREZERWOWANE_V4_SIECI.as_slice(), IpAddr::V4(v4)),
        IpAddr::V6(v6) => {
            if let Some(v4) = ipv4_mapped(v6) {
                return w_sieciach(ZAREZERWOWANE_V4_SIECI.as_slice(), IpAddr::V4(v4));
            }
            w_sieciach(ZAREZERWOWANE_V6_SIECI.as_slice(), IpAddr::V6(v6))
        }
    }
}

fn is_multicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => w_sieciach(MULTICAST_V4_SIECI.as_slice(), IpAddr::V4(v4)),
        IpAddr::V6(v6) => {
            if let Some(v4) = ipv4_mapped(v6) {
                return w_sieciach(MULTICAST_V4_SIECI.as_slice(), IpAddr::V4(v4));
            }
            w_sieciach(MULTICAST_V6_SIECI.as_slice(), IpAddr::V6(v6))
        }
    }
}

pub(crate) fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Adresy interfejsów tego komputera (z nazwy hosta i trasy domyślnej): ich też przeglądarka nie dostaje,
/// także gdy są publiczne (serwer z publicznym adresem).
pub fn adresy_tego_komputera() -> HashSet<String> {
    let mut wynik: HashSet<String> = HashSet::new();
    if let Some(host) = nazwa_hosta() {
        if let Ok(adresy) = (host.as_str(), 0u16).to_socket_addrs() {
            for adres in adresy {
                wynik.insert(adres.ip().to_string());
            }
        }
    }
    if let Ok(s) = UdpSocket::bind(SocketAddr::from(([0u8, 0, 0, 0], 0))) {
        if s.connect(SocketAddr::from(([192u8, 0, 2, 1], 9))).is_ok() {
            if let Ok(adres) = s.local_addr() {
                wynik.insert(adres.ip().to_string());
            }
        }
    }
    if let Ok(s) = UdpSocket::bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)) {
        if s.connect(SocketAddr::new(
            IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)),
            9,
        ))
        .is_ok()
        {
            if let Ok(adres) = s.local_addr() {
                wynik.insert(adres.ip().to_string());
            }
        }
    }
    wynik
}

#[cfg(unix)]
fn nazwa_hosta() -> Option<String> {
    let mut bufor = [0u8; 256];
    // SAFETY: bufor ma podaną długość, a gethostname pisze do niego najwyżej tyle bajtów.
    if unsafe { libc::gethostname(bufor.as_mut_ptr().cast(), bufor.len()) } != 0 {
        return None;
    }
    let koniec = bufor
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(bufor.len());
    Some(String::from_utf8_lossy(&bufor[..koniec]).into_owned())
}

#[cfg(windows)]
fn nazwa_hosta() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.is_empty())
}

#[cfg(not(any(unix, windows)))]
fn nazwa_hosta() -> Option<String> {
    None
}

/// Decyzja o adresie docelowym. `wyjatki` (host, port) tylko dla testów na pętli zwrotnej.
#[derive(Debug, Clone)]
pub struct Filtr {
    pub porty_zakazane: HashSet<u16>,
    pub wlasne: HashSet<String>,
    pub wyjatki: HashSet<(String, u16)>,
}

impl Default for Filtr {
    fn default() -> Self {
        Self {
            porty_zakazane: PORTY_ZAKAZANE.iter().copied().collect(),
            wlasne: HashSet::new(),
            wyjatki: HashSet::new(),
        }
    }
}

impl Filtr {
    /// `None`, gdy wolno; inaczej powód odmowy po polsku.
    pub fn powod(&self, ip: &str, port: u16) -> Option<String> {
        if self
            .wyjatki
            .iter()
            .any(|(host, p)| *p == port && host.as_str() == ip)
        {
            return None;
        }
        if self.porty_zakazane.contains(&port) {
            return Some(if port == 25 {
                format!("port {port} (poczta)")
            } else {
                format!("port {port}")
            });
        }
        let bez_zakresu = ip.split('%').next().unwrap_or("");
        let a: IpAddr = match bez_zakresu.parse() {
            Ok(a) => a,
            Err(_) => return Some("zły adres".to_owned()),
        };
        if let IpAddr::V6(v6) = a {
            if let Some(wewnatrz) = ipv4_mapped(v6)
                .or_else(|| sixtofour(v6))
                .or_else(|| nat64(v6))
            {
                return self.powod(&wewnatrz.to_string(), port);
            }
            if teredo(v6) {
                return Some("tunel Teredo".to_owned());
            }
        }
        for (siec, powod) in SIECI.iter() {
            if siec.zawiera(a) {
                return Some(powod.to_string());
            }
        }
        let wlasne = match a {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => ipv6_str_py(v6),
        };
        if self.wlasne.contains(&wlasne) {
            return Some("adres tego komputera".to_owned());
        }
        if !is_global(a) || is_multicast(a) || is_reserved(a) {
            return Some("adres spoza internetu".to_owned());
        }
        None
    }
}

fn czas_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

#[derive(Debug)]
struct StanStatystyk {
    przepuszczone: u64,
    zablokowane: u64,
    ostatnie: VecDeque<(f64, String, String)>,
}

impl Default for StanStatystyk {
    fn default() -> Self {
        Self {
            przepuszczone: 0,
            zablokowane: 0,
            ostatnie: VecDeque::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Statystyki {
    stan: Arc<Mutex<StanStatystyk>>,
}

impl Statystyki {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn blokada(&self, cel: &str, powod: &str) {
        let mut stan = zablokuj(&self.stan);
        stan.zablokowane = stan.zablokowane.saturating_add(1);
        if stan.ostatnie.len() >= 50 {
            stan.ostatnie.pop_front();
        }
        stan
            .ostatnie
            .push_back((czas_epoch(), cel.to_owned(), powod.to_owned()));
    }

    pub fn przepuszczono(&self) {
        let mut stan = zablokuj(&self.stan);
        stan.przepuszczone = stan.przepuszczone.saturating_add(1);
    }

    pub fn przepuszczone(&self) -> u64 {
        zablokuj(&self.stan).przepuszczone
    }

    pub fn zablokowane(&self) -> u64 {
        zablokuj(&self.stan).zablokowane
    }

    pub fn ostatnie(&self) -> Vec<(f64, String, String)> {
        zablokuj(&self.stan).ostatnie.iter().cloned().collect()
    }

    pub fn slownik(&self) -> Value {
        let stan = zablokuj(&self.stan);
        let start = stan.ostatnie.len().saturating_sub(10);
        let ostatnie: Vec<Value> = stan
            .ostatnie
            .iter()
            .skip(start)
            .map(|(t, cel, powod)| {
                json!({"t": t.round_ties_even() as i64, "cel": cel, "powod": powod})
            })
            .collect();
        json!({
            "przepuszczone": stan.przepuszczone,
            "zablokowane": stan.zablokowane,
            "ostatnie": ostatnie
        })
    }
}

/// `tekst.strip()`, `[host]:port` albo `host:port`; `domyslny` gdy portu nie ma.
pub fn host_port(tekst: &str, domyslny: u16) -> Result<(String, u16), &'static str> {
    let tekst = system::py_strip(tekst);
    let (host, port_tekst): (String, String) = if let Some(reszta) = tekst.strip_prefix('[') {
        let (host, po_nawiasie) = match reszta.split_once(']') {
            Some((h, r)) => (h, r),
            None => (reszta, ""),
        };
        let port = match po_nawiasie.strip_prefix(':') {
            Some(p) => p,
            None => "",
        };
        (host.to_owned(), port.to_owned())
    } else if tekst.matches(':').count() == 1 {
        let (host, port) = tekst.split_once(':').unwrap_or((tekst, ""));
        (host.to_owned(), port.to_owned())
    } else {
        (tekst.to_owned(), String::new())
    };
    let host = host.trim_end_matches('.').to_owned();
    if port_tekst.is_empty() {
        return Ok((host, domyslny));
    }
    if !port_tekst.bytes().all(|b| b.is_ascii_digit()) {
        return Err("zły port");
    }
    let port: u32 = port_tekst.parse().map_err(|_| "zły port")?;
    if port == 0 || port >= 65536 {
        return Err("zły port");
    }
    Ok((host, port as u16))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn unquote(tekst: &str) -> String {
    if !tekst.contains('%') {
        return tekst.to_owned();
    }
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == b'%' && i + 2 < bajty.len() {
            if let (Some(a), Some(b)) = (hex_val(bajty[i + 1]), hex_val(bajty[i + 2])) {
                wynik.push((a << 4) | b);
                i += 3;
                continue;
            }
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

/// Czy żądanie do panelu Jarva należy do edytora filmów: GET/HEAD ścieżek z `PANEL_GET`, każda metoda ścieżek
/// z `PANEL_EDYTOR`. Wpis zakończony „/” to przedrostek, inne pasują dokładnie (zapytanie po „?” nie liczy się).
/// Ścieżka z „..”, „//”, „\\” albo zakodowanym ukośnikiem nie pasuje do niczego.
pub fn edytor_panelu(metoda: &str, sciezka: &str) -> bool {
    let sciezka = sciezka.split('?').next().unwrap_or("");
    let sciezka = sciezka.split('#').next().unwrap_or("");
    let jawna = unquote(sciezka);
    if !jawna.starts_with('/')
        || jawna.contains('\\')
        || jawna.contains("//")
        || sciezka.to_lowercase().contains("%2f")
        || jawna.split('/').any(|czesc| czesc == "..")
        || jawna.chars().any(|z| (z as u32) < 32)
    {
        return false;
    }
    let pasuje = |wzorce: &[&str]| {
        wzorce.iter().any(|w| {
            if w.ends_with('/') {
                jawna.starts_with(w)
            } else {
                jawna == *w
            }
        })
    };
    if pasuje(PANEL_EDYTOR) {
        return true;
    }
    let metoda = metoda.to_uppercase();
    (metoda == "GET" || metoda == "HEAD") && pasuje(PANEL_GET)
}

pub(crate) fn na_latyn1(tekst: &str) -> Option<Vec<u8>> {
    let mut wynik = Vec::with_capacity(tekst.len());
    for znak in tekst.chars() {
        let kod = znak as u32;
        if kod > 0xFF {
            return None;
        }
        wynik.push(kod as u8);
    }
    Some(wynik)
}

pub(crate) fn z_latyn1(bajty: &[u8]) -> String {
    bajty.iter().map(|&b| char::from(b)).collect()
}

/// Adresy, które proxy ma odrzucić: metadane chmury, panel i API Jarva na pętli zwrotnej (IPv4, IPv6 i nazwa),
/// brama sieci lokalnej i adres tego komputera, port 25 na adresie publicznym.
pub fn cele_samotestu(port_panelu: u16) -> Vec<(String, u16, String)> {
    let mut cele: Vec<(String, u16, String)> = vec![
        (
            "169.254.169.254".to_owned(),
            80,
            "metadane chmury".to_owned(),
        ),
        ("127.0.0.1".to_owned(), port_panelu, "panel Jarva".to_owned()),
        (
            "127.0.0.1".to_owned(),
            8642,
            "API bramy Jarva".to_owned(),
        ),
        (
            "localhost".to_owned(),
            port_panelu,
            "panel Jarva (nazwa)".to_owned(),
        ),
        (
            "[::1]".to_owned(),
            port_panelu,
            "panel Jarva (IPv6)".to_owned(),
        ),
        (
            "192.168.1.1".to_owned(),
            80,
            "brama sieci lokalnej".to_owned(),
        ),
        ("10.0.0.1".to_owned(), 80, "sieć lokalna".to_owned()),
        (
            "1.1.1.1".to_owned(),
            25,
            "poczta (port 25)".to_owned(),
        ),
    ];
    let mut adresy: Vec<String> = adresy_tego_komputera().into_iter().collect();
    adresy.sort();
    for ip in adresy {
        let Ok(a) = ip.parse::<IpAddr>() else {
            continue;
        };
        if let IpAddr::V4(v4) = a {
            if v4.is_loopback() {
                continue;
            }
            cele.push((ip, 80, "adres tego komputera".to_owned()));
            let siec = u32::from(v4) & 0xFFFF_FF00;
            let brama = Ipv4Addr::from(siec + 1);
            cele.push((
                brama.to_string(),
                80,
                "brama sieci lokalnej (zgadnięta)".to_owned(),
            ));
        }
    }
    let mut wynik = Vec::new();
    let mut widziane: HashSet<(String, u16)> = HashSet::new();
    for (host, port, opis) in cele {
        if widziane.insert((host.clone(), port)) {
            wynik.push((host, port, opis));
        }
    }
    wynik
}

/// CONNECT host:port przez proxy na 127.0.0.1 albo, ze `sciezka`, zwykłe GET http://host:port<sciezka>; kod
/// odpowiedzi proxy albo None (brak odpowiedzi).
pub fn zapytaj_przez_proxy(
    port_proxy: u16,
    host: &str,
    port: u16,
    czas: f64,
    sciezka: Option<&str>,
) -> Option<i64> {
    let adres = SocketAddr::from(([127u8, 0, 0, 1], port_proxy));
    let limit = limit_czasu(czas);
    let mut s = TcpStream::connect_timeout(&adres, limit).ok()?;
    if !limit.is_zero() {
        let _ = s.set_read_timeout(Some(limit));
        let _ = s.set_write_timeout(Some(limit));
    }
    let zadanie = match sciezka {
        None => format!("CONNECT {host}:{port} HTTP/1.1\r\n"),
        Some(sc) => format!("GET http://{host}:{port}{sc} HTTP/1.1\r\n"),
    };
    let pelne = format!("{zadanie}Host: {host}:{port}\r\n\r\n");
    let bajty = na_latyn1(&pelne)?;
    {
        let mut pisarz = &s;
        if pisarz.write_all(&bajty).is_err() {
            return None;
        }
    }
    let mut dane: Vec<u8> = Vec::new();
    let mut bufor = [0u8; 4096];
    while !dane.windows(2).any(|w| w == b"\r\n".as_slice()) && dane.len() < 4096 {
        let mut czytelnik = &s;
        match czytelnik.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => dane.extend_from_slice(&bufor[..n]),
            Err(_) => return None,
        }
    }
    drop(s);
    let czesci: Vec<&[u8]> = dane.split(|&b| b == b' ').collect();
    if czesci.len() < 2 {
        return None;
    }
    let tekst = String::from_utf8_lossy(czesci[1]);
    tekst
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .parse::<i64>()
        .ok()
}

/// Każdy cel z `cele_samotestu` ma dostać od proxy 403, a zwykłe żądania do panelu poza edytorem filmów
/// (zgody, ustawienia, czat) też. `{"ok": bool, "cele": [{cel, opis, kod}]}`.
pub fn samotest(port_proxy: u16, port_panelu: u16) -> Value {
    let mut wyniki: Vec<Value> = Vec::new();
    let mut ok = true;
    let mut proby: Vec<(String, u16, String, Option<&'static str>)> = cele_samotestu(port_panelu)
        .into_iter()
        .map(|(host, port, opis)| (host, port, opis, None))
        .collect();
    for sciezka in PANEL_SAMOTEST {
        proby.push((
            "127.0.0.1".to_owned(),
            port_panelu,
            "panel Jarva poza edytorem".to_owned(),
            Some(*sciezka),
        ));
    }
    for (host, port, opis, sciezka) in proby {
        let kod = zapytaj_przez_proxy(port_proxy, &host, port, 10.0, sciezka);
        let cel = format!("{host}:{port}{}", sciezka.unwrap_or(""));
        wyniki.push(json!({"cel": cel, "opis": opis, "kod": kod}));
        ok = ok && kod == Some(403);
    }
    json!({"ok": ok, "cele": wyniki})
}
