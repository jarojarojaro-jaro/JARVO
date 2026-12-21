//! Panel w sieci Tailscale: `jarvo panel siec on|off|status|wyloguj` i `jarvo panel klucz`
//! (docs/HQ.md „Panel w sieci”, docs/NATYWNIE.md H10, I11 i N06).
//!
//! Panel Jarva słucha zawsze na 127.0.0.1:<port> bez hasła. Tryb sieci dokłada w tym samym procesie dashboardu drugi
//! nasłuch na adresie Tailscale (hq/plugin/siec.py), za bramką z logowaniem kluczem jednorazowym (klucz przyjmuje
//! sama bramka). Ten moduł tylko zapisuje ustawienia i sekret, wydaje klucze i pokazuje stan;
//! nasłuch włącza i wyłącza sam panel w ciągu kilku sekund, bez restartu (bez przerwy w rozmowach i pracy kart).
//!
//! `on`, `off`, `wyloguj` i `klucz` robi tylko właściciel albo operator w swoim terminalu: wywołane przez proces Jarva
//! (agent, rutyna, karta kanbana; jarvo/srodowisko.py proces_floty) kończą się odmową. `status` może każdy.
//! `jarvo status` pokazuje adres w sieci, a `jarvo doctor` ostrzega, gdy tryb jest włączony, a panel w sieci nie
//! odpowiada (Tailscale wyłączony, panel bez nowej wersji wtyczki), i zgłasza błąd, gdy odpowiada bez logowania.
//!
//! Zależności od modułów spoza rdzenia (wtyczka HQ `hq/plugin/siec.py`, `jarvo.instalator`, `jarvo.przy_uzyciu`)
//! idą przez interfejs zwrotny; wiązanie PyO3 woła rzeczywiste moduły Pythona. Wszystkie czekania sprawdzają
//! przerwanie (`py.check_signals`), więc Ctrl+C daje `KeyboardInterrupt`.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use crate::fundament::proces;
use crate::fundament::sciezka::{rodzic_pathlib, tekst_sciezki};
use crate::fundament::tekst::linie;
use crate::przenosne;
use crate::sciezki::{MACOS, Uklad, WINDOWS};
use crate::system;

/// Sieć Tailscale IPv4 (`100.64.0.0/10`).
pub const SIEC_TAILSCALE: &str = "100.64.0.0/10";
/// Sieć Tailscale IPv6 (`fd7a:115c:a1e0::/48`).
pub const SIEC_TAILSCALE_6: &str = "fd7a:115c:a1e0::/48";
/// Resolver Tailscale używany do wyznaczenia adresu trasy.
pub const RESOLVER_TAILSCALE: &str = "100.100.100.100";
/// Limit czasu `tailscale status --json`.
pub const CZAS_TAILSCALE: f64 = 15.0;
/// Domyślny czas czekania, aż panel odpowie w sieci.
pub const CZEKANIE_NA_PANEL: f64 = 15.0;
/// `subprocess.CREATE_NO_WINDOW` na Windows, inaczej 0.
pub const NO_WINDOW: u32 = if cfg!(windows) { 0x0800_0000 } else { 0 };
/// Nazwa trybu sieci w wynikach `jarvo doctor`.
pub const NAZWA: &str = "panel w sieci";

/// Pliki trybu sieci w `<dane>/jarvo` (kopia atrybutów `Sciezki` z wtyczki HQ).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sciezki {
    pub jarvo: PathBuf,
    pub ustawienia: PathBuf,
    pub sekret: PathBuf,
    pub klucze: PathBuf,
    pub stan: PathBuf,
}

/// Wynik `tailscale status --json` albo adres trasy: {"adres", "nazwa", "zrodlo"}.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tailscale {
    pub adres: String,
    pub nazwa: String,
    pub zrodlo: String,
}

impl Tailscale {
    /// Słownik w kolejności kluczy Pythona: adres, nazwa, zrodlo.
    pub fn do_json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("adres".to_owned(), Value::String(self.adres.clone()));
        mapa.insert("nazwa".to_owned(), Value::String(self.nazwa.clone()));
        mapa.insert("zrodlo".to_owned(), Value::String(self.zrodlo.clone()));
        Value::Object(mapa)
    }
}

/// Błąd operacji rdzenia albo wywołania zwrotnego; wiązanie PyO3 zwraca tu wyjątek Pythona.
pub trait BladOperacji: From<Blad> {
    /// Komunikat, gdy to `BladSieci` (`except BladSieci` w Pythonie).
    fn sieci(&self) -> Option<String>;
    /// `f"{type(e).__name__}: {e}"`, gdy to `Exception` (`except Exception` w `do_statusu`); `None` dla BaseException.
    fn opis_wyjatku(&self) -> Option<String>;
}

impl BladOperacji for Blad {
    fn sieci(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::Sieci,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }

    fn opis_wyjatku(&self) -> Option<String> {
        Some(format!("{}: {}", nazwa_rodzaju(self), self))
    }
}

fn nazwa_rodzaju(blad: &Blad) -> &'static str {
    match blad {
        Blad::System { .. } => "OSError",
        Blad::Utf8 { .. } => "UnicodeDecodeError",
        Blad::Json { .. } => "JSONDecodeError",
        Blad::Komunikat { rodzaj, .. } => {
            if matches!(
                rodzaj,
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
            ) {
                "OSError"
            } else if matches!(rodzaj, Rodzaj::Nieosiagalne) {
                "AssertionError"
            } else if matches!(rodzaj, Rodzaj::BrakDomu) {
                "RuntimeError"
            } else if matches!(rodzaj, Rodzaj::ZlaWartosc) {
                "ValueError"
            } else if matches!(rodzaj, Rodzaj::BrakKlucza) {
                "KeyError"
            } else if matches!(rodzaj, Rodzaj::ZlyTyp) {
                "TypeError"
            } else if matches!(rodzaj, Rodzaj::BrakAtrybutu) {
                "AttributeError"
            } else if matches!(rodzaj, Rodzaj::Uklad) {
                "BladUkladu"
            } else if matches!(rodzaj, Rodzaj::BrakNarzedzia) {
                "BrakNarzedzia"
            } else if matches!(rodzaj, Rodzaj::Venv) {
                "BladVenvu"
            } else if matches!(rodzaj, Rodzaj::Pobieranie) {
                "BladPobierania"
            } else if matches!(rodzaj, Rodzaj::BadZip) {
                "BadZipFile"
            } else if matches!(rodzaj, Rodzaj::Tar) {
                "ReadError"
            } else if matches!(rodzaj, Rodzaj::Tesseract) {
                "BladTesseracta"
            } else if matches!(rodzaj, Rodzaj::Hermes) {
                "BladHermesa"
            } else if matches!(rodzaj, Rodzaj::Sieci) {
                "BladSieci"
            } else if matches!(rodzaj, Rodzaj::Indeks) {
                "IndexError"
            } else {
                "Exception"
            }
        }
    }
}

fn blad_sieci(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Sieci, tekst)
}

/// Zapytanie HTTP GET /api/status na adresie sieci (zależność od `jarvo.instalator` albo `ot.zapytaj_http`).
pub trait Http<E> {
    /// `(kod, treść JSON albo None)` albo `None`, gdy nikt nie odpowiada.
    fn zapytaj_http(&mut self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, E>;
    /// Adresy panelu w sieci; domyślnie z ustawień.
    fn adresy(
        &mut self,
        ust: &Value,
        port: i64,
        sciezka: &str,
        bezposrednie: bool,
    ) -> Result<Vec<String>, E> {
        Ok(crate::panel_siec::adresy(ust, port, sciezka, bezposrednie))
    }
}

/// Czekanie przerywalne sygnałem Pythona (`py.check_signals`).
pub trait Procesy<E> {
    fn przerwanie(&mut self) -> Result<(), E>;
    fn spij(&mut self, sekundy: f64) -> Result<(), E>;
    /// Program CLI Tailscale; domyślnie z PATH albo miejsca instalacji aplikacji.
    fn program_tailscale(&mut self) -> Result<Option<String>, E> {
        Ok(crate::panel_siec::program_tailscale())
    }
}

/// Co moduł potrzebuje od otoczenia, wtyczki HQ i modułów spoza rdzenia.
pub trait Operacje<E: BladOperacji>: Http<E> + Procesy<E> {
    fn natywnie(&mut self) -> Result<bool, E>;
    fn port_panelu(&mut self) -> Result<i64, E>;
    fn env_procesu(&mut self) -> Result<Value, E>;
    fn wypisz(&mut self, tekst: &str) -> Result<(), E>;
    fn wypisz_blad(&mut self, tekst: &str) -> Result<(), E>;
    fn czekanie_na_panel(&mut self) -> Result<f64, E>;
    fn sprawdz_nasluch(&mut self, ust: &Value, port: i64) -> Result<(String, String), E>;
    fn tailscale(&mut self) -> Result<Tailscale, E>;
    fn formatuj_czas(&mut self, epoch: i64) -> Result<String, E>;
    fn sciezki(&mut self, dane: &Path) -> Result<Sciezki, E>;
    fn ustawienia(&mut self, sc: &Sciezki) -> Result<Value, E>;
    fn zapisz_ustawienia(
        &mut self,
        sc: &Sciezki,
        wlaczony: bool,
        adres: &str,
        nazwa: &str,
        https: bool,
    ) -> Result<(), E>;
    fn stan(&mut self, sc: &Sciezki) -> Result<Value, E>;
    fn nowy_sekret(&mut self, sc: &Sciezki) -> Result<(), E>;
    fn ma_sekret(&mut self, sc: &Sciezki) -> Result<bool, E>;
    fn wydaj_klucz(&mut self, sc: &Sciezki, waznosc: &str) -> Result<(String, i64), E>;
    fn adres_poprawny(&mut self, adres: &str) -> Result<bool, E>;
    fn nazwa_poprawna(&mut self, nazwa: &str) -> Result<bool, E>;
    /// `tailscale serve`; domyślnie prawdziwe polecenie.
    fn serve(&mut self, adres: &str, port: i64, wlacz: bool) -> Result<(bool, String), E>
    where
        Self: Sized,
    {
        crate::panel_siec::serve(self, adres, port, wlacz)
    }
}

fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn lista_tekstu(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        _ => Vec::new(),
    }
}

fn tekst_albo(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslny.to_owned(),
    }
}

fn wynik(nazwa: &str, stan: &str, opis: impl Into<String>, rada: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.into()));
    mapa.insert("rada".to_owned(), Value::String(rada.to_owned()));
    Value::Object(mapa)
}

/// CLI Tailscale: z PATH, a gdy go tam nie ma, z miejsca instalacji aplikacji (macOS, Windows).
pub fn program_tailscale() -> Option<String> {
    if let Some(znaleziony) = system::ktory(OsStr::new("tailscale"), None) {
        return Some(znaleziony.to_string_lossy().into_owned());
    }
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if MACOS {
        kandydaci.push(PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale"));
    }
    if WINDOWS {
        let program_files = std::env::var_os("ProgramFiles")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| OsString::from(r"C:\Program Files"));
        let p = PathBuf::from(program_files).join("Tailscale").join("tailscale.exe");
        kandydaci.push(system::pathlib(p.as_os_str()));
    }
    kandydaci
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Adres IPv4 i nazwa MagicDNS z `tailscale status --json` (`BladSieci`, gdy Tailscale nie działa).
fn tailscale_z_danych(dane: &Value) -> Result<Tailscale, Blad> {
    let Value::Object(mapa) = dane else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(dane)),
        ));
    };
    let stan = mapa.get("BackendState");
    if !matches!(stan, Some(Value::String(s)) if s == "Running") {
        let opis = match stan {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "?".to_owned(),
        };
        return Err(blad_sieci(format!(
            "Tailscale nie jest połączony (stan {opis}): połącz go (`tailscale up`) i spróbuj jeszcze raz."
        )));
    }
    let pusta = Map::new();
    let ja = match mapa.get("Self") {
        Some(Value::Object(m)) => m,
        _ => &pusta,
    };
    let adresy_val = ja
        .get("TailscaleIPs")
        .filter(|v| prawdziwa(v))
        .or_else(|| mapa.get("TailscaleIPs").filter(|v| prawdziwa(v)));
    let adresy_: Vec<String> = match adresy_val {
        None => Vec::new(),
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) => s.chars().map(|z| z.to_string()).collect(),
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let adres = adresy_.into_iter().find(|a| !a.contains(':')).unwrap_or_default();
    if adres.is_empty() {
        return Err(blad_sieci(
            "Tailscale nie podał adresu IPv4 tego komputera; podaj go sam: --adres 100.x.y.z",
        ));
    }
    let magic = mapa
        .get("CurrentTailnet")
        .and_then(Value::as_object)
        .and_then(|m| m.get("MagicDNSEnabled"))
        .is_some_and(prawdziwa);
    let nazwa = if magic {
        let dns = ja
            .get("DNSName")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        system::py_strip(&dns).trim_end_matches('.').to_lowercase()
    } else {
        String::new()
    };
    Ok(Tailscale {
        adres,
        nazwa,
        zrodlo: "tailscale status".to_owned(),
    })
}

/// Adres IPv4 i nazwa MagicDNS z `tailscale status --json` (`BladSieci`, gdy Tailscale nie działa).
pub fn z_tailscale_status(dane: &Value) -> Result<Value, Blad> {
    Ok(tailscale_z_danych(dane)?.do_json())
}

/// Adres źródłowy trasy do resolvera Tailscale (connect UDP nie wysyła pakietu); "" bez trasy.
pub fn adres_trasy() -> String {
    let Ok(s) = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))) else {
        return String::new();
    };
    let Ok(resolver) = RESOLVER_TAILSCALE.parse::<Ipv4Addr>() else {
        return String::new();
    };
    if s.connect(SocketAddr::from((resolver, 53))).is_err() {
        return String::new();
    }
    match s.local_addr() {
        Ok(a) => a.ip().to_string(),
        Err(_) => String::new(),
    }
}

fn nazwa_bledu_os(e: &io::Error) -> &'static str {
    if system::odmowa_dostepu(e) {
        return "PermissionError";
    }
    #[cfg(unix)]
    if let Some(kod) = e.raw_os_error() {
        if kod == libc::ENOENT {
            return "FileNotFoundError";
        }
        if kod == libc::ENOTDIR {
            return "NotADirectoryError";
        }
        if kod == libc::EISDIR {
            return "IsADirectoryError";
        }
        if kod == libc::EEXIST {
            return "FileExistsError";
        }
        if kod == libc::ECHILD {
            return "ChildProcessError";
        }
        if kod == libc::ECONNABORTED {
            return "ConnectionAbortedError";
        }
        if kod == libc::ECONNREFUSED {
            return "ConnectionRefusedError";
        }
        if kod == libc::ECONNRESET {
            return "ConnectionResetError";
        }
        if kod == libc::EINTR {
            return "InterruptedError";
        }
        if kod == libc::EPIPE {
            return "BrokenPipeError";
        }
        if kod == libc::ESRCH {
            return "ProcessLookupError";
        }
        if kod == libc::ETIMEDOUT {
            return "TimeoutError";
        }
        if kod == libc::EAGAIN || kod == libc::EWOULDBLOCK || kod == libc::EINPROGRESS {
            return "BlockingIOError";
        }
    }
    match e.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::WouldBlock => "BlockingIOError",
        io::ErrorKind::TimedOut => "TimeoutError",
        io::ErrorKind::ConnectionRefused => "ConnectionRefusedError",
        io::ErrorKind::ConnectionReset => "ConnectionResetError",
        io::ErrorKind::ConnectionAborted => "ConnectionAbortedError",
        io::ErrorKind::BrokenPipe => "BrokenPipeError",
        io::ErrorKind::Interrupted => "InterruptedError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        _ => "OSError",
    }
}

fn uruchom_proces<E: BladOperacji, P: Procesy<E>>(
    procesy: &mut P,
    program: &str,
    argumenty: &[OsString],
    limit: Duration,
) -> Result<io::Result<Option<Output>>, E> {
    let mut cmd = Command::new(program);
    cmd.args(argumenty);
    let wspolne = RefCell::new(procesy);
    let mut przerwanie = || -> Result<(), E> { wspolne.borrow_mut().przerwanie() };
    let mut sen = |sekundy: f64| -> Result<(), E> { wspolne.borrow_mut().spij(sekundy) };
    proces::wynik(&mut cmd, limit, false, None, &mut przerwanie, &mut sen)
}

/// {"adres", "nazwa", "zrodlo"} tego komputera w sieci Tailscale albo `BladSieci` z radą.
pub fn tailscale<E: BladOperacji, P: Procesy<E>>(procesy: &mut P) -> Result<Tailscale, E> {
    if let Some(program) = procesy.program_tailscale()? {
        if program.as_bytes().contains(&0) {
            return Err(E::from(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte")));
        }
        let argumenty = [
            OsString::from("status"),
            OsString::from("--json"),
            OsString::from("--peers=false"),
        ];
        let wynik = uruchom_proces(procesy, &program, &argumenty, Duration::from_secs_f64(CZAS_TAILSCALE))?;
        let r = match wynik {
            Ok(Some(r)) => r,
            Ok(None) => {
                return Err(E::from(blad_sieci(
                    "`tailscale status` nie odpowiedział (TimeoutExpired); podaj adres sam: --adres 100.x.y.z",
                )));
            }
            Err(e) => {
                return Err(E::from(blad_sieci(format!(
                    "`tailscale status` nie odpowiedział ({}); podaj adres sam: --adres 100.x.y.z",
                    nazwa_bledu_os(&e)
                ))));
            }
        };
        if proces::kod(r.status) == 0 {
            let tekst = proces::tekst(&r.stdout);
            let dane: Value = match serde_json::from_str(&tekst) {
                Ok(v) => v,
                Err(_) => {
                    return Err(E::from(blad_sieci(
                        "`tailscale status --json` dał nie-JSON; podaj adres sam: --adres 100.x.y.z",
                    )));
                }
            };
            return tailscale_z_danych(&dane).map_err(E::from);
        }
    }
    let adres = adres_trasy();
    if !adres.is_empty()
        && let Ok(ip) = adres.parse::<IpAddr>()
        && ip.is_ipv4()
        && jest_tailscale(ip)
    {
        return Ok(Tailscale {
            adres,
            nazwa: String::new(),
            zrodlo: format!("trasa do {RESOLVER_TAILSCALE}"),
        });
    }
    Err(E::from(blad_sieci(
        "Nie widzę Tailscale na tym komputerze: zainstaluj go i połącz (`tailscale up`), albo podaj adres sam: --adres 100.x.y.z",
    )))
}

fn jest_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            let o = v6.octets();
            o[..6] == [0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0]
        }
    }
}

fn parse_ip(adres: &str) -> Result<IpAddr, Blad> {
    adres.parse::<IpAddr>().map_err(|_| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} does not appear to be an IPv4 or IPv6 address",
                system::repr_napisu(adres)
            ),
        )
    })
}

/// `tailscale serve` na https://<nazwa MagicDNS>/ (port 443, tylko w tailnecie) do nasłuchu bramki
/// http://<adres>:<port>; certyfikat robi Tailscale. (ok, opis błędu).
pub fn serve<E: BladOperacji, P: Procesy<E>>(
    procesy: &mut P,
    adres: &str,
    port: i64,
    wlacz: bool,
) -> Result<(bool, String), E> {
    let Some(program) = procesy.program_tailscale()? else {
        return Ok((false, "brak CLI tailscale".to_owned()));
    };
    if program.as_bytes().contains(&0) || adres.as_bytes().contains(&0) {
        return Err(E::from(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte")));
    }
    let host = if adres.contains(':') {
        format!("[{adres}]")
    } else {
        adres.to_owned()
    };
    let cel = format!("http://{host}:{port}");
    let argumenty: Vec<OsString> = if wlacz {
        vec![
            OsString::from("serve"),
            OsString::from("--bg"),
            OsString::from("--https=443"),
            OsString::from(cel),
        ]
    } else {
        vec![
            OsString::from("serve"),
            OsString::from("--https=443"),
            OsString::from("off"),
        ]
    };
    let wynik = uruchom_proces(procesy, &program, &argumenty, Duration::from_secs(120))?;
    let r = match wynik {
        Ok(Some(r)) => r,
        Ok(None) => {
            return Ok((false, "`tailscale serve` nie odpowiedział (TimeoutExpired)".to_owned()));
        }
        Err(e) => {
            return Ok((
                false,
                format!("`tailscale serve` nie odpowiedział ({})", nazwa_bledu_os(&e)),
            ));
        }
    };
    let kod = proces::kod(r.status);
    if kod == 0 {
        return Ok((true, String::new()));
    }
    let stderr = proces::tekst(&r.stderr);
    let stdout = proces::tekst(&r.stdout);
    let zrodlo = if !stderr.is_empty() { stderr } else { stdout };
    let przyciete = system::py_strip(&zrodlo);
    let linie_ = linie(przyciete);
    let ostatni = linie_
        .last()
        .map(|s| (*s).to_owned())
        .unwrap_or_else(|| format!("kod {kod}"));
    Ok((
        false,
        format!(
            "{ostatni}; potrzebne: HTTPS Certificates w panelu Tailscale (DNS) i `sudo tailscale set --operator=$USER`"
        ),
    ))
}

/// Adresy panelu w sieci: z https (tailscale serve) tylko https://<nazwa>, bo http przekierowuje tam;
/// `bezposrednie` = nasłuch bramki po http (próba w `sprawdz_nasluch`).
pub fn adresy(ust: &Value, port: i64, sciezka: &str, bezposrednie: bool) -> Vec<String> {
    let https = ust.get("https").is_some_and(prawdziwa);
    if https
        && !bezposrednie
        && let Some(nazwa) = ust.get("nazwa").filter(|v| prawdziwa(v))
    {
        return vec![format!("https://{}{}", tekst_pythona(nazwa), sciezka)];
    }
    let hosty: Vec<String> = ["adres", "nazwa"]
        .into_iter()
        .filter_map(|klucz| ust.get(klucz))
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .collect();
    hosty
        .into_iter()
        .map(|h| {
            let host = if h.contains(':') { format!("[{h}]") } else { h };
            format!("http://{host}:{port}{sciezka}")
        })
        .collect()
}

/// Próba GET /api/status na adresie sieci: ("bramka", opis) = 401 od bramki panelu; ("otwarty", opis) =
/// odpowiedź bez logowania (błąd); ("brak", opis) = nikt nie odpowiada; ("inny", opis) = coś innego.
pub fn sprawdz_nasluch<E: BladOperacji, H: Http<E>>(
    http: &mut H,
    ust: &Value,
    port: i64,
) -> Result<(String, String), E> {
    let lista = http.adresy(ust, port, "/api/status", true)?;
    let Some(adres) = lista.into_iter().next() else {
        return Err(E::from(Blad::komunikat(Rodzaj::Indeks, "list index out of range")));
    };
    let Some((kod, tresc)) = http.zapytaj_http(&adres, 3.0)? else {
        return Ok(("brak".to_owned(), format!("{adres}: nikt nie odpowiada")));
    };
    if kod == 401
        && let Value::Object(mapa) = &tresc
        && matches!(mapa.get("jarvo"), Some(Value::String(s)) if s == "panel-siec")
    {
        return Ok((
            "bramka".to_owned(),
            "odpowiada, bez sesji 401 (logowanie kluczem)".to_owned(),
        ));
    }
    if kod == 200 {
        return Ok(("otwarty".to_owned(), format!("{adres} odpowiada 200 bez logowania")));
    }
    Ok((
        "inny".to_owned(),
        format!("{adres}: odpowiedź HTTP {kod} nie od bramki panelu Jarva"),
    ))
}

/// Ile ważnych kluczy jest w katalogu `<dane>/jarvo/wejscie` (pliki `.zuzyty` pomijane).
pub fn wazne_klucze(katalog: &Path) -> i64 {
    wazne_klucze_w(katalog, teraz_epoch())
}

/// Jak `wazne_klucze` z podanym czasem (do testów).
pub fn wazne_klucze_w(katalog: &Path, teraz: f64) -> i64 {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return 0;
    };
    let mut licznik = 0;
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name();
        if nazwa.to_string_lossy().ends_with(".zuzyty") {
            continue;
        }
        let Ok(tekst) = przenosne::czytaj_tekst(&wpis.path(), przenosne::Kodowanie::Utf8, 10) else {
            continue;
        };
        let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst) else {
            continue;
        };
        let wygasa = match mapa.get("wygasa") {
            None => Some(0i128),
            Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
            Some(Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    Some(i128::from(i))
                } else if let Some(u) = n.as_u64() {
                    Some(i128::from(u))
                } else {
                    None
                }
            }
            Some(_) => None,
        };
        if wygasa.is_some_and(|w| w as f64 > teraz) {
            licznik += 1;
        }
    }
    licznik
}

fn chron(p: &Path) -> Result<(), Blad> {
    przenosne::chron(p, Some(p.is_dir()))
}

fn bez_instalacji<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad) -> Result<Option<i32>, E> {
    if z.natywnie()? {
        return Ok(None);
    }
    z.wypisz_blad(&format!(
        "Jarvo nie jest zainstalowane natywnie w {}: panel w sieci działa w instalacji natywnej.",
        tekst_sciezki(&u.root)
    ))?;
    Ok(Some(1))
}

fn odmowa_floty<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad, co: &str) -> Result<Option<i32>, E> {
    let env = z.env_procesu()?;
    if let Some(znak) = crate::srodowisko::proces_floty(&env, &u.dane).map_err(E::from)? {
        z.wypisz_blad(&format!(
            "{co} tylko człowiek w swoim terminalu. To polecenie wywołał proces Jarva ({znak}): odmowa."
        ))?;
        return Ok(Some(1));
    }
    Ok(None)
}

/// Skrót dla `jarvo status` (bez CLI Tailscale): None, gdy to nie instalacja natywna.
pub fn do_statusu<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad) -> Result<Option<Value>, E> {
    if !z.natywnie()? {
        return Ok(None);
    }
    match opis_stanu(z, u, true) {
        Ok(v) => Ok(Some(v)),
        Err(e) => match e.opis_wyjatku() {
            Some(opis) => {
                let mut mapa = Map::new();
                mapa.insert("wlaczony".to_owned(), Value::Null);
                mapa.insert("blad".to_owned(), Value::String(opis));
                Ok(Some(Value::Object(mapa)))
            }
            None => Err(e),
        },
    }
}

/// Opis trybu sieci dla `jarvo status` z wyniku `do_statusu` albo `None`.
pub fn opis_do_statusu(r: Option<&Value>) -> Option<String> {
    let r = r?;
    let wlaczony = r.get("wlaczony");
    if wlaczony.is_none_or(Value::is_null) {
        let blad = r.get("blad").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        return Some(format!("nie sprawdzony ({blad})"));
    }
    if !wlaczony.is_some_and(prawdziwa) {
        return Some("wyłączony (jarvo panel siec on)".to_owned());
    }
    let adres = lista_tekstu(r.get("adresy")).join(" i ");
    let proba = r.get("proba");
    if matches!(proba, Some(Value::String(s)) if s == "bramka") {
        return Some(format!("{adres} (słucha, logowanie kluczem: jarvo panel klucz)"));
    }
    if matches!(proba, Some(Value::String(s)) if s == "otwarty") {
        return Some(format!("{adres} (BŁĄD: odpowiada bez logowania)"));
    }
    let powod = match r.get("blad") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => r
            .get("proba_opis")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned()),
    };
    Some(format!("{adres} (nie odpowiada: {powod})"))
}

/// Wyniki dla `jarvo doctor` (niczego nie zapisują). Tryb sieci jest opcjonalny.
pub fn sprawdzenia<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad) -> Result<Vec<Value>, E> {
    if !z.natywnie()? {
        return Ok(Vec::new());
    }
    let r = opis_stanu(z, u, true)?;
    if !r.get("wlaczony").is_some_and(prawdziwa) {
        return Ok(vec![wynik(
            NAZWA,
            "ok",
            "wyłączony (opcjonalny): panel tylko na 127.0.0.1; z Maca przez Tailscale: jarvo panel siec on",
            "",
        )]);
    }
    let adres = lista_tekstu(r.get("adresy")).join(" i ");
    if !r.get("sekret").is_some_and(prawdziwa) {
        return Ok(vec![wynik(
            NAZWA,
            "blad",
            format!("włączony ({adres}), ale bez sekretu sesji: nikt się nie zaloguje"),
            "jarvo panel siec on (zapisze sekret)",
        )]);
    }
    let proba = r.get("proba");
    if matches!(proba, Some(Value::String(s)) if s == "otwarty") {
        let opis = r
            .get("proba_opis")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        return Ok(vec![wynik(
            NAZWA,
            "blad",
            opis,
            "jarvo panel siec off i zgłoś błąd: panel w sieci ma odpowiadać 401 bez sesji",
        )]);
    }
    if !matches!(proba, Some(Value::String(s)) if s == "bramka") {
        let powod = match r.get("blad") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => r
                .get("proba_opis")
                .map(tekst_pythona)
                .unwrap_or_else(|| "None".to_owned()),
        };
        return Ok(vec![wynik(
            NAZWA,
            "uwaga",
            format!("włączony, ale nie odpowiada w sieci: {powod}"),
            "Sprawdź Tailscale (`tailscale status`; adres zmieniony = jarvo panel siec on), czy panel działa (jarvo up) i ma wersję z trybem sieci (jarvo update); stan: jarvo panel siec status",
        )]);
    }
    let ts = match z.tailscale() {
        Ok(ts) => Some(ts),
        Err(e) => {
            if e.sieci().is_some() {
                None
            } else {
                return Err(e);
            }
        }
    };
    if let Some(ts) = ts {
        let r_adres = r.get("adres").map(tekst_pythona).unwrap_or_default();
        if !ts.adres.is_empty() && ts.adres != r_adres {
            return Ok(vec![wynik(
                NAZWA,
                "uwaga",
                format!("słucha na {r_adres}, a Tailscale ma teraz {}", ts.adres),
                "jarvo panel siec on (weźmie nowy adres)",
            )]);
        }
    }
    let klucze = r.get("klucze").map(tekst_pythona).unwrap_or_else(|| "0".to_owned());
    Ok(vec![wynik(
        NAZWA,
        "ok",
        format!("{adres}: słucha z logowaniem kluczem ({klucze} ważnych kluczy)"),
        "",
    )])
}

/// Opis ustawień, nasłuchu i próby w sieci (bez CLI Tailscale).
pub fn opis_stanu<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad, proba: bool) -> Result<Value, E> {
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let ust = z.ustawienia(&sc)?;
    let port = z.port_panelu()?;
    let st = z.stan(&sc)?;
    let wlaczony = ust.get("wlaczony").cloned().unwrap_or(Value::Null);
    let adres = ust.get("adres").cloned().unwrap_or(Value::Null);
    let nazwa = ust.get("nazwa").cloned().unwrap_or(Value::Null);
    let mut wynik = Map::new();
    wynik.insert("wlaczony".to_owned(), wlaczony.clone());
    wynik.insert("adres".to_owned(), adres.clone());
    wynik.insert("nazwa".to_owned(), nazwa);
    wynik.insert("port".to_owned(), Value::Number(port.into()));
    let adresy_ = if prawdziwa(&adres) {
        z.adresy(&ust, port, "/jarvo", false)?
    } else {
        Vec::new()
    };
    wynik.insert(
        "adresy".to_owned(),
        Value::Array(adresy_.into_iter().map(Value::String).collect()),
    );
    wynik.insert("sekret".to_owned(), Value::Bool(sc.sekret.is_file()));
    wynik.insert(
        "nasluch".to_owned(),
        Value::Bool(matches!(st.get("nasluch"), Some(Value::Bool(true)))),
    );
    wynik.insert("blad".to_owned(), st.get("blad").cloned().unwrap_or(Value::Null));
    wynik.insert("od".to_owned(), st.get("od").cloned().unwrap_or(Value::Null));
    wynik.insert("klucze".to_owned(), Value::Number(wazne_klucze(&sc.klucze).into()));
    if prawdziwa(&wlaczony) && proba {
        let (stan, opis) = z.sprawdz_nasluch(&ust, port)?;
        wynik.insert("proba".to_owned(), Value::String(stan));
        wynik.insert("proba_opis".to_owned(), Value::String(opis));
    }
    Ok(Value::Object(wynik))
}

fn wybierz_tailscale<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, adres: Option<&str>) -> Result<Tailscale, E> {
    if let Some(a) = adres.filter(|s| !s.is_empty()) {
        if !z.adres_poprawny(a)? {
            return Err(E::from(blad_sieci(format!(
                "--adres {}: potrzebny konkretny adres IP tego komputera (nie 0.0.0.0, nie 127.0.0.1)",
                system::repr_napisu(a)
            ))));
        }
        return Ok(Tailscale {
            adres: system::py_strip(a).to_owned(),
            nazwa: String::new(),
            zrodlo: "--adres".to_owned(),
        });
    }
    z.tailscale()
}

fn sen_z_przerwaniem<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, sekundy: f64) -> Result<(), E> {
    if sekundy <= 0.0 || !sekundy.is_finite() {
        return z.przerwanie();
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    loop {
        z.przerwanie()?;
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        let krok = (koniec - teraz).min(Duration::from_millis(100));
        z.spij(krok.as_secs_f64())?;
    }
}

fn czekaj<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, ust: &Value, port: i64) -> Result<(String, String), E> {
    let limit = crate::fundament::limit_czasu(z.czekanie_na_panel()?);
    let start = Instant::now();
    loop {
        let (stan, opis) = z.sprawdz_nasluch(ust, port)?;
        if stan == "bramka" || stan == "otwarty" || start.elapsed() >= limit {
            return Ok((stan, opis));
        }
        sen_z_przerwaniem(z, 1.0)?;
    }
}

/// `jarvo panel siec on [--adres IP] [--nazwa NAZWA]`.
pub fn polecenie_on<E: BladOperacji, Z: Operacje<E>>(
    z: &mut Z,
    u: &Uklad,
    adres: Option<&str>,
    nazwa_arg: Option<&str>,
) -> Result<i32, E> {
    if let Some(k) = bez_instalacji(z, u)? {
        return Ok(k);
    }
    if let Some(k) = odmowa_floty(z, u, "Panel w sieci włącza")? {
        return Ok(k);
    }
    let ts = match wybierz_tailscale(z, adres) {
        Ok(ts) => ts,
        Err(e) => {
            if let Some(msg) = e.sieci() {
                z.wypisz_blad(&format!("BŁĄD: {msg}"))?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    let nazwa_zrodlo = nazwa_arg
        .filter(|s| !s.is_empty())
        .or_else(|| (!ts.nazwa.is_empty()).then_some(ts.nazwa.as_str()))
        .unwrap_or("");
    let nazwa = system::py_strip(nazwa_zrodlo).trim_end_matches('.').to_lowercase();
    if !nazwa.is_empty() && !z.nazwa_poprawna(&nazwa)? {
        z.wypisz_blad(&format!(
            "BŁĄD: --nazwa {} to nie nazwa hosta (np. serwer.tail1234.ts.net).",
            system::repr_napisu(&nazwa)
        ))?;
        return Ok(1);
    }
    let ip = parse_ip(&ts.adres)?;
    if !jest_tailscale(ip) {
        z.wypisz(&format!(
            "Uwaga: {} nie jest adresem Tailscale; panel będzie widoczny w tej sieci (z logowaniem).",
            ts.adres
        ))?;
    }
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let parent = rodzic_pathlib(&sc.ustawienia);
    fs::create_dir_all(&parent).map_err(|e| Blad::systemu(e, &parent))?;
    chron(&parent)?;
    if !z.ma_sekret(&sc)? {
        z.nowy_sekret(&sc)?;
        chron(&sc.sekret)?;
    }
    let ust_przed = z.ustawienia(&sc)?;
    let https = ust_przed.get("https").is_some_and(prawdziwa)
        && ust_przed.get("nazwa").map(tekst_pythona).as_deref() == Some(nazwa.as_str());
    z.zapisz_ustawienia(&sc, true, &ts.adres, &nazwa, https)?;
    let ust = z.ustawienia(&sc)?;
    let port = z.port_panelu()?;
    if https {
        let (ok, opis_serve) = z.serve(&ts.adres, port, true)?;
        if !ok {
            z.wypisz_blad(&format!("Uwaga: https nie działa ({opis_serve}); panel dalej po http."))?;
        }
    }
    let adresy_ = z.adresy(&ust, port, "/jarvo", false)?;
    z.wypisz(&format!(
        "Panel w sieci włączony ({}): {}",
        ts.zrodlo,
        adresy_.join(" i ")
    ))?;
    z.wypisz("Na 127.0.0.1 panel działa dalej bez hasła. W sieci każde urządzenie loguje się kluczem jednorazowym.")?;
    let (stan, opis) = czekaj(z, &ust, port)?;
    if stan == "bramka" {
        z.wypisz(&format!("Panel słucha w sieci: {opis}."))?;
    } else if stan == "otwarty" {
        z.wypisz_blad(&format!("BŁĄD: {opis}. Wyłącz: jarvo panel siec off, i zgłoś to."))?;
        return Ok(1);
    } else {
        let st = z.stan(&sc)?;
        let blad = tekst_albo(st.get("blad"), &opis);
        z.wypisz(&format!(
            "Panel jeszcze nie słucha w sieci ({blad}). Zacznie sam, gdy panel działa (jarvo up) i ma wersję wtyczki z trybem sieci (jarvo update); stan: jarvo panel siec status."
        ))?;
    }
    z.wypisz("Klucz dla właściciela: jarvo panel klucz")?;
    Ok(0)
}

/// `jarvo panel siec off`.
pub fn polecenie_off<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad) -> Result<i32, E> {
    if let Some(k) = bez_instalacji(z, u)? {
        return Ok(k);
    }
    if let Some(k) = odmowa_floty(z, u, "Panel w sieci wyłącza")? {
        return Ok(k);
    }
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let ust = z.ustawienia(&sc)?;
    if !ust.get("wlaczony").is_some_and(prawdziwa) {
        z.wypisz("Panel w sieci jest wyłączony.")?;
        return Ok(0);
    }
    let adres = ust.get("adres").map(tekst_pythona).unwrap_or_default();
    let nazwa = ust.get("nazwa").map(tekst_pythona).unwrap_or_default();
    let https = ust.get("https").is_some_and(prawdziwa);
    z.zapisz_ustawienia(&sc, false, &adres, &nazwa, https)?;
    z.wypisz("Panel w sieci wyłączony: panel zamknie nasłuch w ciągu kilku sekund; 127.0.0.1 działa jak dotąd. Zalogowane urządzenia tracą dostęp (po ponownym włączeniu sesje wracają; wylogowanie wszystkich: jarvo panel siec wyloguj).")?;
    Ok(0)
}

/// `jarvo panel siec https on|off`.
pub fn polecenie_https<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad, stan: &str) -> Result<i32, E> {
    if let Some(k) = bez_instalacji(z, u)? {
        return Ok(k);
    }
    if let Some(k) = odmowa_floty(z, u, "Panel pod https włącza")? {
        return Ok(k);
    }
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let ust = z.ustawienia(&sc)?;
    let wlacz = stan == "on";
    let wlaczony = ust.get("wlaczony").is_some_and(prawdziwa);
    let nazwa_ok = ust.get("nazwa").is_some_and(prawdziwa);
    if wlacz && !(wlaczony && nazwa_ok) {
        z.wypisz_blad("BŁĄD: najpierw panel w sieci z nazwą MagicDNS: jarvo panel siec on")?;
        return Ok(1);
    }
    let port = z.port_panelu()?;
    let adres = ust.get("adres").map(tekst_pythona).unwrap_or_default();
    let (ok, opis) = z.serve(&adres, port, wlacz)?;
    if !ok {
        z.wypisz_blad(&format!("BŁĄD: {opis}"))?;
        return Ok(1);
    }
    let nazwa = ust.get("nazwa").map(tekst_pythona).unwrap_or_default();
    z.zapisz_ustawienia(&sc, wlaczony, &adres, &nazwa, wlacz)?;
    let ust_po = z.ustawienia(&sc)?;
    let lista = z.adresy(&ust_po, port, "/jarvo", false)?;
    if wlacz {
        let url = lista
            .first()
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Indeks, "list index out of range"))?;
        z.wypisz(&format!(
            "Panel pod https: {url} (adres http przekierowuje tam w ciągu 5 s; obraz telefonu w podglądzie na żywo działa tylko tu)."
        ))?;
    } else {
        z.wypisz(&format!("Panel bez https: tylko {}", lista.join(" i ")))?;
    }
    Ok(0)
}

/// `jarvo panel siec wyloguj`.
pub fn polecenie_wyloguj<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad) -> Result<i32, E> {
    if let Some(k) = bez_instalacji(z, u)? {
        return Ok(k);
    }
    if let Some(k) = odmowa_floty(z, u, "Wszystkich z panelu w sieci wylogowuje")? {
        return Ok(k);
    }
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let parent = rodzic_pathlib(&sc.sekret);
    fs::create_dir_all(&parent).map_err(|e| Blad::systemu(e, &parent))?;
    z.nowy_sekret(&sc)?;
    chron(&sc.sekret)?;
    z.wypisz("Nowy sekret sesji: każde urządzenie w sieci jest wylogowane od razu. Nowe wejście: jarvo panel klucz.")?;
    Ok(0)
}

/// Długość ważności klucza w sekundach jako liczba dziesiętna (`30m` -> `"1800"`); zły tekst to `ValueError`.
pub fn waznosc(tekst: Option<&str>) -> Result<String, Blad> {
    let surowy = tekst.unwrap_or("");
    let blad = || {
        let pokaz = match tekst {
            Some(s) => s.to_owned(),
            None => "None".to_owned(),
        };
        Blad::komunikat(Rodzaj::ZlaWartosc, pokaz)
    };
    let oczyszczony = system::py_strip(surowy);
    let mut koniec_cyfr = 0;
    let mut cyfry = String::new();
    for (i, z) in oczyszczony.char_indices() {
        let Some(wartosc) = wartosc_cyfry(z) else {
            koniec_cyfr = i;
            break;
        };
        cyfry.push(char::from_digit(wartosc, 10).unwrap());
        koniec_cyfr = i + z.len_utf8();
    }
    if cyfry.is_empty() {
        return Err(blad());
    }
    let reszta = system::py_strip(&oczyszczony[koniec_cyfr..]);
    let mnoznik = match reszta {
        "" | "s" => 1u32,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return Err(blad()),
    };
    let bez_zer = cyfry.trim_start_matches('0');
    let cyfry = if bez_zer.is_empty() { "0" } else { bez_zer };
    Ok(pomnoz_dziesietnie(cyfry, mnoznik))
}

fn pomnoz_dziesietnie(cyfry: &str, mnoznik: u32) -> String {
    if mnoznik == 1 || cyfry == "0" {
        return cyfry.to_owned();
    }
    let mut wynik = Vec::with_capacity(cyfry.len() + 8);
    let mut przeniesienie = 0u32;
    for b in cyfry.bytes().rev() {
        let v = u32::from(b - b'0') * mnoznik + przeniesienie;
        wynik.push(b'0' + (v % 10) as u8);
        przeniesienie = v / 10;
    }
    while przeniesienie > 0 {
        wynik.push(b'0' + (przeniesienie % 10) as u8);
        przeniesienie /= 10;
    }
    wynik.reverse();
    wynik.into_iter().map(char::from).collect()
}

/// `jarvo panel klucz [--waznosc 1h]`.
pub fn polecenie_klucz<E: BladOperacji, Z: Operacje<E>>(
    z: &mut Z,
    u: &Uklad,
    waznosc_arg: Option<&str>,
) -> Result<i32, E> {
    if let Some(k) = bez_instalacji(z, u)? {
        return Ok(k);
    }
    if let Some(k) = odmowa_floty(z, u, "Klucz do panelu wydaje")? {
        return Ok(k);
    }
    let dane = u.jarvo_dane();
    let sc = z.sciezki(&dane)?;
    let ust = z.ustawienia(&sc)?;
    let wlaczony = ust.get("wlaczony").is_some_and(prawdziwa);
    if !wlaczony || !z.ma_sekret(&sc)? {
        z.wypisz_blad("BŁĄD: panel w sieci jest wyłączony, klucz nic by nie otworzył. Najpierw: jarvo panel siec on")?;
        return Ok(1);
    }
    let sekundy = match waznosc(waznosc_arg) {
        Ok(s) => s,
        Err(blad) => {
            if matches!(
                &blad,
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlaWartosc,
                    ..
                }
            ) {
                let pokaz = match waznosc_arg {
                    Some(s) => system::repr_napisu(s),
                    None => "None".to_owned(),
                };
                z.wypisz_blad(&format!("BŁĄD: --waznosc {pokaz}: np. 30m, 1h, 1d."))?;
                return Ok(2);
            }
            return Err(E::from(blad));
        }
    };
    let (kod_, wygasa) = z.wydaj_klucz(&sc, &sekundy)?;
    let port = z.port_panelu()?;
    let czas = z.formatuj_czas(wygasa)?;
    z.wypisz(&format!("Klucz jednorazowy (działa raz, ważny do {czas}): {kod_}"))?;
    z.wypisz("Link dla właściciela (klucz jest w części po #: nie idzie do serwera z adresem i nie trafia do logów):")?;
    for adres in z.adresy(&ust, port, "/login?next=%2Fjarvo", false)? {
        z.wypisz(&format!("  {adres}#klucz={kod_}"))?;
    }
    z.wypisz("Bez linku: otwórz adres panelu i wpisz klucz w polu „Klucz jednorazowy”. Po wejściu urządzenie zostaje zalogowane (sesja odnawia się sama; wygasa po 30 dniach bez wejścia albo po jarvo panel siec wyloguj).")?;
    Ok(0)
}

/// `jarvo panel siec status [--json]`.
pub fn polecenie_status<E: BladOperacji, Z: Operacje<E>>(z: &mut Z, u: &Uklad, json: bool) -> Result<i32, E> {
    let mut r = opis_stanu(z, u, true)?;
    match z.tailscale() {
        Ok(ts) => {
            if let Value::Object(mapa) = &mut r {
                mapa.insert("tailscale".to_owned(), ts.do_json());
            }
        }
        Err(e) => {
            if let Some(msg) = e.sieci() {
                if let Value::Object(mapa) = &mut r {
                    let mut blad = Map::new();
                    blad.insert("blad".to_owned(), Value::String(msg));
                    mapa.insert("tailscale".to_owned(), Value::Object(blad));
                }
            } else {
                return Err(e);
            }
        }
    }
    if json {
        z.wypisz(&dumps(&r, false, false, Some(2)))?;
        return Ok(0);
    }
    let wlaczony = r.get("wlaczony").is_some_and(prawdziwa);
    z.wypisz(&format!(
        "Panel w sieci: {}",
        if wlaczony { "włączony" } else { "wyłączony" }
    ))?;
    let adresy_ = lista_tekstu(r.get("adresy"));
    if !adresy_.is_empty() {
        z.wypisz(&format!("  adres:     {}", adresy_.join(" i ")))?;
    }
    if wlaczony {
        let nasluch = r.get("nasluch").is_some_and(prawdziwa);
        if nasluch {
            let od = tekst_albo(r.get("od"), "?");
            z.wypisz(&format!("  nasłuch:   słucha od {od}"))?;
        } else {
            let blad = tekst_albo(r.get("blad"), "panel nie działa albo nie ma wersji z trybem sieci");
            z.wypisz(&format!("  nasłuch:   nie słucha ({blad})"))?;
        }
        let proba_opis = r
            .get("proba_opis")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        z.wypisz(&format!("  próba:     {proba_opis}"))?;
        let klucze = r.get("klucze").map(tekst_pythona).unwrap_or_else(|| "0".to_owned());
        z.wypisz(&format!("  klucze:    {klucze} ważnych (nowy: jarvo panel klucz)"))?;
        if !r.get("sekret").is_some_and(prawdziwa) {
            z.wypisz("  sekret:    brak (jarvo panel siec on)")?;
        }
    } else {
        z.wypisz("  włączenie: jarvo panel siec on (adres z Tailscale), potem jarvo panel klucz")?;
    }
    let ts = r.get("tailscale").cloned().unwrap_or(Value::Null);
    if let Some(ts_adres_val) = ts.get("adres").filter(|v| prawdziwa(v)) {
        let ts_adres = tekst_pythona(ts_adres_val);
        let r_adres = r.get("adres");
        let inny = r_adres.is_some_and(prawdziwa) && r_adres.map(tekst_pythona).as_deref() != Some(ts_adres.as_str());
        let mut linia = format!("  Tailscale: {ts_adres}");
        if let Some(n) = ts.get("nazwa").filter(|v| prawdziwa(v)) {
            linia.push_str(&format!(" ({})", tekst_pythona(n)));
        }
        if inny {
            linia.push_str(": inny niż w ustawieniach, popraw: jarvo panel siec on");
        }
        z.wypisz(&linia)?;
    } else {
        let blad = ts.get("blad").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        z.wypisz(&format!("  Tailscale: {blad}"))?;
    }
    Ok(0)
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const ADRES: &str = "100.102.239.120";
    const NAZWA_HOSTA: &str = "server.tail37f4b1.ts.net";

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("Jarvo");
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    fn sciezki(t: &Katalog) -> Sciezki {
        let jarvo = t.sciezka().join("jarvo");
        Sciezki {
            ustawienia: jarvo.join("konfig").join("panel-siec.json"),
            sekret: jarvo.join("konfig").join("panel-siec.sekret"),
            klucze: jarvo.join("wejscie"),
            stan: jarvo.join("state").join("panel-siec.json"),
            jarvo,
        }
    }

    fn zapisz_sekret(f: &Fake) {
        let sc = &f.sciezki;
        fs::create_dir_all(sc.sekret.parent().unwrap()).unwrap();
        fs::write(&sc.sekret, "sekret\n").unwrap();
    }

    struct Fake {
        natywnie: bool,
        port: i64,
        env: Value,
        czekanie: f64,
        sprawdz: (String, String),
        tailscale_ok: Option<Tailscale>,
        tailscale_blad: Option<String>,
        czas: String,
        sciezki: Sciezki,
        ust: Value,
        stan: Value,
        ma_sekret: bool,
        nowe_sekrety: usize,
        wydany: (String, i64),
        adres_ok: bool,
        nazwa_ok: bool,
        blad_ustawien: Option<String>,
        zapisane: Vec<(bool, String, String, bool)>,
        wypis: Vec<String>,
        bledy: Vec<String>,
        przerwanie_bled: Option<String>,
        przerwania: usize,
        spij: Vec<f64>,
        http_odp: Option<(i64, Value)>,
        program: Option<String>,
        adresy_wynik: Option<Vec<String>>,
        serve_wynik: Option<(bool, String)>,
        wydana_waznosc: Option<String>,
    }

    impl Fake {
        fn nowy(t: &Katalog) -> Self {
            Fake {
                natywnie: true,
                port: 9119,
                env: json!({}),
                czekanie: 0.0,
                sprawdz: ("brak".to_owned(), "nikt nie odpowiada".to_owned()),
                tailscale_ok: Some(Tailscale {
                    adres: ADRES.to_owned(),
                    nazwa: NAZWA_HOSTA.to_owned(),
                    zrodlo: "tailscale status".to_owned(),
                }),
                tailscale_blad: None,
                czas: "2026-01-02 03:04".to_owned(),
                sciezki: sciezki(t),
                ust: json!({"wlaczony": false, "adres": "", "nazwa": "", "https": false, "kiedy": null}),
                stan: json!({}),
                ma_sekret: true,
                nowe_sekrety: 0,
                wydany: ("JRV-AAAA-BBBB-CCCC".to_owned(), 1000),
                adres_ok: true,
                nazwa_ok: true,
                blad_ustawien: None,
                zapisane: Vec::new(),
                wypis: Vec::new(),
                bledy: Vec::new(),
                przerwanie_bled: None,
                przerwania: 0,
                spij: Vec::new(),
                http_odp: None,
                program: None,
                adresy_wynik: None,
                serve_wynik: None,
                wydana_waznosc: None,
            }
        }
    }

    impl Http<Blad> for Fake {
        fn zapytaj_http(&mut self, _url: &str, _czas: f64) -> Result<Option<(i64, Value)>, Blad> {
            Ok(self.http_odp.clone())
        }

        fn adresy(
            &mut self,
            ust: &Value,
            port: i64,
            sciezka: &str,
            bezposrednie: bool,
        ) -> Result<Vec<String>, Blad> {
            if let Some(lista) = &self.adresy_wynik {
                return Ok(lista.clone());
            }
            Ok(adresy(ust, port, sciezka, bezposrednie))
        }
    }

    impl Procesy<Blad> for Fake {
        fn przerwanie(&mut self) -> Result<(), Blad> {
            self.przerwania += 1;
            if let Some(tekst) = &self.przerwanie_bled {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst.clone()));
            }
            Ok(())
        }

        fn spij(&mut self, sekundy: f64) -> Result<(), Blad> {
            self.spij.push(sekundy);
            Ok(())
        }

        fn program_tailscale(&mut self) -> Result<Option<String>, Blad> {
            Ok(self.program.clone())
        }
    }

    impl Operacje<Blad> for Fake {
        fn natywnie(&mut self) -> Result<bool, Blad> {
            Ok(self.natywnie)
        }

        fn port_panelu(&mut self) -> Result<i64, Blad> {
            Ok(self.port)
        }

        fn env_procesu(&mut self) -> Result<Value, Blad> {
            Ok(self.env.clone())
        }

        fn wypisz(&mut self, tekst: &str) -> Result<(), Blad> {
            self.wypis.push(tekst.to_owned());
            Ok(())
        }

        fn wypisz_blad(&mut self, tekst: &str) -> Result<(), Blad> {
            self.bledy.push(tekst.to_owned());
            Ok(())
        }

        fn czekanie_na_panel(&mut self) -> Result<f64, Blad> {
            Ok(self.czekanie)
        }

        fn sprawdz_nasluch(&mut self, _ust: &Value, _port: i64) -> Result<(String, String), Blad> {
            Ok(self.sprawdz.clone())
        }

        fn tailscale(&mut self) -> Result<Tailscale, Blad> {
            if let Some(tekst) = &self.tailscale_blad {
                return Err(blad_sieci(tekst.clone()));
            }
            Ok(self.tailscale_ok.clone().unwrap_or(Tailscale {
                adres: String::new(),
                nazwa: String::new(),
                zrodlo: String::new(),
            }))
        }

        fn formatuj_czas(&mut self, _epoch: i64) -> Result<String, Blad> {
            Ok(self.czas.clone())
        }

        fn sciezki(&mut self, _dane: &Path) -> Result<Sciezki, Blad> {
            Ok(self.sciezki.clone())
        }

        fn ustawienia(&mut self, _sc: &Sciezki) -> Result<Value, Blad> {
            if let Some(tekst) = &self.blad_ustawien {
                return Err(blad_sieci(tekst.clone()));
            }
            Ok(self.ust.clone())
        }

        fn zapisz_ustawienia(
            &mut self,
            _sc: &Sciezki,
            wlaczony: bool,
            adres: &str,
            nazwa: &str,
            https: bool,
        ) -> Result<(), Blad> {
            self.zapisane
                .push((wlaczony, adres.to_owned(), nazwa.to_owned(), https));
            self.ust = json!({
                "wlaczony": wlaczony,
                "adres": adres,
                "nazwa": nazwa,
                "https": https,
                "kiedy": null,
            });
            Ok(())
        }

        fn stan(&mut self, _sc: &Sciezki) -> Result<Value, Blad> {
            Ok(self.stan.clone())
        }

        fn nowy_sekret(&mut self, sc: &Sciezki) -> Result<(), Blad> {
            self.nowe_sekrety += 1;
            if let Some(parent) = sc.sekret.parent() {
                fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
            }
            fs::write(&sc.sekret, "sekret\n").map_err(|e| Blad::systemu(e, &sc.sekret))?;
            Ok(())
        }

        fn ma_sekret(&mut self, _sc: &Sciezki) -> Result<bool, Blad> {
            Ok(self.ma_sekret)
        }

        fn wydaj_klucz(&mut self, _sc: &Sciezki, waznosc: &str) -> Result<(String, i64), Blad> {
            self.wydana_waznosc = Some(waznosc.to_owned());
            Ok(self.wydany.clone())
        }

        fn adres_poprawny(&mut self, _adres: &str) -> Result<bool, Blad> {
            Ok(self.adres_ok)
        }

        fn nazwa_poprawna(&mut self, _nazwa: &str) -> Result<bool, Blad> {
            Ok(self.nazwa_ok)
        }

        fn serve(&mut self, adres: &str, port: i64, wlacz: bool) -> Result<(bool, String), Blad> {
            if let Some(wynik) = &self.serve_wynik {
                return Ok(wynik.clone());
            }
            crate::panel_siec::serve(self, adres, port, wlacz)
        }
    }

    #[test]
    fn waznosc_jednostki_i_bledy() {
        assert_eq!(waznosc(Some("30m")).unwrap(), "1800");
        assert_eq!(waznosc(Some(" 1h ")).unwrap(), "3600");
        assert_eq!(waznosc(Some("1 h")).unwrap(), "3600");
        assert_eq!(waznosc(Some("1\u{1c}h")).unwrap(), "3600");
        assert_eq!(waznosc(Some("2d")).unwrap(), "172800");
        assert_eq!(waznosc(Some("45")).unwrap(), "45");
        assert_eq!(waznosc(Some("0s")).unwrap(), "0");
        assert_eq!(waznosc(Some("000")).unwrap(), "0");
        assert_eq!(waznosc(Some("٣٠m")).unwrap(), "1800");
        assert_eq!(
            waznosc(Some("99999999999999999999h")).unwrap(),
            "359999999999999999996400"
        );
        for (tekst, oczekiwany) in [
            (Some("dużo"), "dużo"),
            (Some(""), ""),
            (None, "None"),
            (Some("1M"), "1M"),
            (Some("1_0h"), "1_0h"),
            (Some("1.5h"), "1.5h"),
            (Some("1h2"), "1h2"),
        ] {
            let blad = waznosc(tekst).unwrap_err();
            assert!(matches!(
                blad,
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlaWartosc,
                    ..
                }
            ));
            assert_eq!(blad.to_string(), oczekiwany);
        }
    }

    #[test]
    fn tailscale_status_wyciaga_adres_i_nazwe() {
        let dane = json!({
            "BackendState": "Running",
            "Self": {"TailscaleIPs": [ADRES, "fd7a:115c:a1e0::4e01:efde"], "DNSName": "Server.Tail37f4b1.ts.net."},
            "CurrentTailnet": {"MagicDNSEnabled": true},
        });
        let wynik = z_tailscale_status(&dane).unwrap();
        assert_eq!(
            wynik,
            json!({"adres": ADRES, "nazwa": NAZWA_HOSTA, "zrodlo": "tailscale status"})
        );
        let mut bez_magic = dane.clone();
        bez_magic["CurrentTailnet"]["MagicDNSEnabled"] = json!(false);
        assert_eq!(z_tailscale_status(&bez_magic).unwrap()["nazwa"], json!(""));
        let mut puste = dane.clone();
        puste["Self"]["TailscaleIPs"] = json!(["fd7a:115c:a1e0::4e01:efde"]);
        puste.as_object_mut().unwrap().remove("TailscaleIPs");
        let blad = z_tailscale_status(&puste).unwrap_err();
        assert!(blad.to_string().contains("nie podał adresu IPv4"));
        let blad = z_tailscale_status(&json!({"BackendState": "Stopped"})).unwrap_err();
        assert!(blad.to_string().contains("nie jest połączony (stan Stopped)"));
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Sieci,
                ..
            }
        ));
    }

    #[test]
    fn adresy_https_ipv6_i_puste() {
        let ust = json!({"https": true, "adres": ADRES, "nazwa": NAZWA_HOSTA});
        assert_eq!(
            adresy(&ust, 9119, "/jarvo", false),
            [format!("https://{NAZWA_HOSTA}/jarvo")]
        );
        assert_eq!(
            adresy(&ust, 9119, "/api/status", true),
            [
                format!("http://{ADRES}:9119/api/status"),
                format!("http://{NAZWA_HOSTA}:9119/api/status")
            ]
        );
        let ipv6 = json!({"adres": "fd7a:115c:a1e0::1", "nazwa": ""});
        assert_eq!(
            adresy(&ipv6, 9119, "/jarvo", false),
            ["http://[fd7a:115c:a1e0::1]:9119/jarvo"]
        );
        assert!(adresy(&json!({}), 9119, "/jarvo", false).is_empty());
    }

    #[test]
    fn sprawdz_nasluch_rozpoznaje_odpowiedzi() {
        let t = Katalog::nowy();
        let mut f = Fake::nowy(&t);
        let ust = json!({"adres": ADRES, "nazwa": ""});
        assert_eq!(
            sprawdz_nasluch(&mut f, &ust, 9119).unwrap(),
            (
                "brak".to_owned(),
                format!("http://{ADRES}:9119/api/status: nikt nie odpowiada")
            )
        );
        f.http_odp = Some((401, json!({"jarvo": "panel-siec"})));
        assert_eq!(sprawdz_nasluch(&mut f, &ust, 9119).unwrap().0, "bramka");
        f.http_odp = Some((200, json!({"hermes_home": "/x"})));
        assert_eq!(sprawdz_nasluch(&mut f, &ust, 9119).unwrap().0, "otwarty");
        f.http_odp = Some((401, json!({"detail": "Unauthorized"})));
        assert_eq!(sprawdz_nasluch(&mut f, &ust, 9119).unwrap().0, "inny");
    }

    #[test]
    fn wazne_klucze_licza_tylko_wazne_i_niezuzyte() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("klucze");
        assert_eq!(wazne_klucze_w(&katalog, 1000.0), 0);
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("a"), r#"{"wygasa": 2000}"#).unwrap();
        fs::write(katalog.join("b"), r#"{"wygasa": 500}"#).unwrap();
        fs::write(katalog.join("c.zuzyty"), r#"{"wygasa": 3000}"#).unwrap();
        fs::write(katalog.join("d"), "nie-json").unwrap();
        fs::write(katalog.join("e"), "[1, 2]").unwrap();
        fs::write(katalog.join("f"), r#"{"wygasa": "2000"}"#).unwrap();
        fs::write(katalog.join("g"), b"\xef\xbb\xbf{\"wygasa\": 3000}").unwrap();
        fs::write(katalog.join("h"), b"{\"wygasa\": 3000}\xff").unwrap();
        fs::write(katalog.join("i"), r#"{"wygasa": 3000.0}"#).unwrap();
        fs::write(katalog.join("j"), r#"{"wygasa": true}"#).unwrap();
        assert_eq!(wazne_klucze_w(&katalog, 1000.0), 1);
    }

    #[test]
    fn polecenie_on_zapisuje_albo_odmawia() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut f = Fake::nowy(&t);
        f.natywnie = false;
        assert_eq!(polecenie_on(&mut f, &u, None, None).unwrap(), 1);
        assert!(f.bledy[0].contains("nie jest zainstalowane natywnie"));
        assert!(f.zapisane.is_empty());

        let mut f = Fake::nowy(&t);
        f.env = json!({"HERMES_KANBAN_TASK": "1"});
        assert_eq!(polecenie_on(&mut f, &u, None, None).unwrap(), 1);
        assert!(f.bledy[0].contains("odmowa"));
        assert!(f.zapisane.is_empty());

        let mut f = Fake::nowy(&t);
        f.adres_ok = false;
        assert_eq!(polecenie_on(&mut f, &u, Some("0.0.0.0"), None).unwrap(), 1);
        assert!(f.bledy[0].contains("--adres '0.0.0.0'"));
        assert!(f.zapisane.is_empty());

        let mut f = Fake::nowy(&t);
        f.nazwa_ok = false;
        assert_eq!(
            polecenie_on(&mut f, &u, Some("100.64.0.7"), Some("Zła Nazwa")).unwrap(),
            1
        );
        assert!(f.bledy[0].contains("--nazwa 'zła nazwa'"));

        let mut f = Fake::nowy(&t);
        f.ma_sekret = false;
        assert_eq!(polecenie_on(&mut f, &u, Some("100.64.0.7"), None).unwrap(), 0);
        assert_eq!(f.zapisane, [(true, "100.64.0.7".to_owned(), String::new(), false)]);
        assert_eq!(f.nowe_sekrety, 1);
        assert!(f.wypis[0].contains("Panel w sieci włączony (--adres): http://100.64.0.7:9119/jarvo"));
        assert!(f.wypis.iter().any(|w| w.contains("Panel jeszcze nie słucha")));
        assert_eq!(f.wypis.last().unwrap(), "Klucz dla właściciela: jarvo panel klucz");
    }

    #[test]
    fn polecenie_klucz_i_status_json() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        f.ma_sekret = false;
        assert_eq!(polecenie_klucz(&mut f, &u, Some("1h")).unwrap(), 1);
        assert!(f.bledy[0].contains("klucz nic by nie otworzył"));
        assert_eq!(polecenie_klucz(&mut f, &u, Some("dużo")).unwrap(), 1);
        assert!(f.bledy[1].contains("klucz nic by nie otworzył"));

        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        assert_eq!(polecenie_klucz(&mut f, &u, Some("dużo")).unwrap(), 2);
        assert_eq!(f.bledy[0], "BŁĄD: --waznosc 'dużo': np. 30m, 1h, 1d.");
        assert_eq!(polecenie_klucz(&mut f, &u, Some("30m")).unwrap(), 0);
        assert_eq!(f.wydana_waznosc.as_deref(), Some("1800"));
        assert!(f.wypis[0].contains("ważny do 2026-01-02 03:04"));
        assert!(f.wypis.iter().any(|w| w.contains(&format!(
            "http://{ADRES}:9119/login?next=%2Fjarvo#klucz=JRV-AAAA-BBBB-CCCC"
        ))));
        assert!(f.wypis.iter().any(|w| w.contains(&format!(
            "http://{NAZWA_HOSTA}:9119/login?next=%2Fjarvo#klucz=JRV-AAAA-BBBB-CCCC"
        ))));
        assert_eq!(polecenie_klucz(&mut f, &u, Some("99999999999999999999h")).unwrap(), 0);
        assert_eq!(f.wydana_waznosc.as_deref(), Some("359999999999999999996400"));

        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        f.sprawdz = (
            "bramka".to_owned(),
            "odpowiada, bez sesji 401 (logowanie kluczem)".to_owned(),
        );
        assert_eq!(polecenie_status(&mut f, &u, true).unwrap(), 0);
        let r: Value = serde_json::from_str(&f.wypis[0]).unwrap();
        assert_eq!(r["wlaczony"], json!(true));
        assert_eq!(r["adres"], json!(ADRES));
        assert_eq!(r["proba"], json!("bramka"));
        assert_eq!(r["tailscale"]["adres"], json!(ADRES));
    }

    #[test]
    fn sprawdzenia_i_do_statusu_obsluguja_stany_i_bledy() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut f = Fake::nowy(&t);
        f.natywnie = false;
        assert!(sprawdzenia(&mut f, &u).unwrap().is_empty());
        assert!(do_statusu(&mut f, &u).unwrap().is_none());

        let mut f = Fake::nowy(&t);
        let w = sprawdzenia(&mut f, &u).unwrap();
        assert_eq!(w[0]["stan"], json!("ok"));
        assert!(
            opis_do_statusu(do_statusu(&mut f, &u).unwrap().as_ref())
                .unwrap()
                .contains("wyłączony")
        );

        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        f.ma_sekret = false;
        assert_eq!(sprawdzenia(&mut f, &u).unwrap()[0]["stan"], json!("blad"));

        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        zapisz_sekret(&f);
        f.sprawdz = (
            "bramka".to_owned(),
            "odpowiada, bez sesji 401 (logowanie kluczem)".to_owned(),
        );
        let w = sprawdzenia(&mut f, &u).unwrap();
        assert_eq!(w[0]["stan"], json!("ok"));
        f.tailscale_ok = Some(Tailscale {
            adres: "100.99.1.1".to_owned(),
            nazwa: String::new(),
            zrodlo: "tailscale status".to_owned(),
        });
        let w = sprawdzenia(&mut f, &u).unwrap();
        assert_eq!(w[0]["stan"], json!("uwaga"));
        assert!(
            w[0]["opis"]
                .as_str()
                .unwrap()
                .contains("a Tailscale ma teraz 100.99.1.1")
        );

        let mut f = Fake::nowy(&t);
        f.blad_ustawien = Some("wpadka".to_owned());
        let r = do_statusu(&mut f, &u).unwrap().unwrap();
        assert_eq!(r["wlaczony"], Value::Null);
        assert_eq!(r["blad"], json!("BladSieci: wpadka"));
        assert!(
            opis_do_statusu(Some(&r))
                .unwrap()
                .contains("nie sprawdzony (BladSieci: wpadka)")
        );
    }

    #[test]
    fn przerwanie_czekania_wraca_bledem() {
        let t = Katalog::nowy();
        let mut f = Fake::nowy(&t);
        f.czekanie = 1.0;
        f.przerwanie_bled = Some("Ctrl+C".to_owned());
        let ust = json!({"adres": ADRES, "nazwa": ""});
        let blad = czekaj(&mut f, &ust, 9119).unwrap_err();
        assert_eq!(blad.to_string(), "Ctrl+C");
        assert!(f.przerwania >= 1);
        assert!(f.spij.is_empty());
    }

    #[test]
    fn pusta_lista_adresow_daje_indeks() {
        let t = Katalog::nowy();
        let mut f = Fake::nowy(&t);
        let blad = sprawdz_nasluch(&mut f, &json!({}), 9119).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Indeks,
                ..
            }
        ));
        assert_eq!(blad.to_string(), "list index out of range");

        let u = uklad(&t);
        let mut f = Fake::nowy(&t);
        f.ust = json!({"wlaczony": true, "adres": ADRES, "nazwa": NAZWA_HOSTA, "https": false, "kiedy": null});
        f.serve_wynik = Some((true, String::new()));
        f.adresy_wynik = Some(Vec::new());
        let blad = polecenie_https(&mut f, &u, "on").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Indeks,
                ..
            }
        ));
        assert_eq!(blad.to_string(), "list index out of range");
        assert!(f.wypis.is_empty());
        assert_eq!(f.zapisane.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn nazwa_bledu_os_jak_python() {
        for (kod, nazwa) in [
            (libc::ENOENT, "FileNotFoundError"),
            (libc::EACCES, "PermissionError"),
            (libc::EPERM, "PermissionError"),
            (libc::ENOTDIR, "NotADirectoryError"),
            (libc::EISDIR, "IsADirectoryError"),
            (libc::EEXIST, "FileExistsError"),
            (libc::EPIPE, "BrokenPipeError"),
        ] {
            assert_eq!(nazwa_bledu_os(&io::Error::from_raw_os_error(kod)), nazwa);
        }
    }

    #[cfg(unix)]
    #[test]
    fn tailscale_i_serve_podaja_nazwy_wyjatkow() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let plik = t.sciezka().join("plik");
        fs::write(&plik, "x").unwrap();
        let mut f = Fake::nowy(&t);
        f.program = Some(plik.join("tailscale").to_string_lossy().into_owned());
        let blad = tailscale(&mut f).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Sieci,
                ..
            }
        ));
        assert!(blad.to_string().contains("(NotADirectoryError)"));
        let (ok, opis) = serve(&mut f, ADRES, 9119, true).unwrap();
        assert!(!ok);
        assert!(opis.contains("(NotADirectoryError)"));

        let skrypt = t.sciezka().join("tailscale-bez-praw");
        fs::write(&skrypt, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o644)).unwrap();
        f.program = Some(skrypt.to_string_lossy().into_owned());
        let blad = tailscale(&mut f).unwrap_err();
        assert!(blad.to_string().contains("(PermissionError)"));
        let (ok, opis) = serve(&mut f, ADRES, 9119, false).unwrap();
        assert!(!ok);
        assert!(opis.contains("(PermissionError)"));
    }
}
