//! Mapa kodu (graf wywołań) dla dużego, istniejącego repo: kto woła funkcję, co się posypie po zmianie.
//!
//! Silnik codebase-memory-mcp jest pobierany przy pierwszym użyciu, sprawdzany sumą SHA-256 i rozpakowywany do
//! katalogu narzędzi floty. Mapa i ustawienia leżą tam, bez procesu w tle i bez klucza API.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use flate2::read::GzDecoder;
use serde_json::{Map, Value};
use tar::Archive;

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{parsuj, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use crate::fundament::proces;
use crate::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, z_nazwa, zlacz, zlacz_wiele};
use crate::fundament::siec::{BladHttp, Klient};
use crate::fundament::skrot::sha256_hex;
use crate::fundament::tekst::linie;
use crate::przenosne;
use crate::system;

pub const VERSION: &str = "0.11.0";
pub const SHA256: [(&str, &str); 2] = [
    (
        "amd64",
        "1f9e8293eb2bc5c05cfa27a7e8fc033da6d729ffad525ccfcdaa3fd606306683",
    ),
    (
        "arm64",
        "d62eeb224d5ee3eba3070938ec62cf1033f10b041ec1c4b2fb67f7aef390cc7b",
    ),
];
pub const URL: &str = "https://github.com/DeusData/codebase-memory-mcp/releases/download/v{v}/codebase-memory-mcp-linux-{a}-portable.tar.gz";

pub const OPIS: &str = r#"Mapa kodu (graf wywołań) dla dużego, istniejącego repo: kto woła funkcję, co się posypie po zmianie.

    graf_kodu.py indeks <repo>                        # zbuduj albo odśwież mapę (na początku zadania i po większych zmianach)
    graf_kodu.py kto-wola <repo> <funkcja> [--glebokosc 2]   # wywołujący (skąd się tu trafia)
    graf_kodu.py co-wola <repo> <funkcja> [--glebokosc 2]    # wywoływane (co ta funkcja uruchamia)
    graf_kodu.py szukaj <repo> <wzorzec> [--rodzaj Function|Class|Method]
    graf_kodu.py architektura <repo>                  # języki, pakiety, trasy HTTP, najgorętsze miejsca
    graf_kodu.py wplyw <repo>                         # zmiany z git diff → dotknięte funkcje i ryzyko
    graf_kodu.py surowo <narzędzie> [argumenty…]      # dowolne narzędzie codebase-memory-mcp (np. query_graph)

Silnik: codebase-memory-mcp (MIT, DeusData) w przypiętej wersji, pobierany przy pierwszym użyciu
(~41 MB, po rozpakowaniu ~300 MB) z sumą SHA-256. Wszystko lokalnie: bez klucza API, bez tokenów modelu,
bez procesu w tle (obserwator plików i UI wyłączone). Mapa i ustawienia leżą w katalogu narzędzi floty.

Graf to wskazówka, nie wyrocznia: nazwy rozwiązuje statycznie, więc przy dwóch funkcjach o tej samej nazwie
w różnych modułach może pomylić wywołania, a importów dynamicznych nie widzi. Przed zmianą potwierdź w pliku.
"#;

const PODPOLECENIA: [&str; 7] = [
    "indeks",
    "kto-wola",
    "co-wola",
    "szukaj",
    "architektura",
    "wplyw",
    "surowo",
];
const WYBOR_PODPOLECEN: &str = "{indeks,kto-wola,co-wola,szukaj,architektura,wplyw,surowo}";

/// Wynik `subprocess.CompletedProcess` z `run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikProcesu {
    pub args: Vec<String>,
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

fn zmienna<'a>(env: &'a [(String, String)], nazwa: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == nazwa).map(|(_, v)| v.as_str())
}

fn ogon(s: &str, max: usize) -> String {
    let ile = s.chars().count();
    if ile <= max {
        s.to_owned()
    } else {
        s.chars().skip(ile - max).collect()
    }
}

fn ustaw_parę(pary: &mut Vec<(String, String)>, klucz: &str, wartosc: String) {
    if let Some(para) = pary.iter_mut().find(|(k, _)| k == klucz) {
        para.1 = wartosc;
    } else {
        pary.push((klucz.to_owned(), wartosc));
    }
}

/// Katalog narzędzia na trwałym dysku floty (przeżywa aktualizacje obrazu).
pub fn home(env: &[(String, String)]) -> Result<PathBuf, Blad> {
    if let Some(wartosc) = zmienna(env, "JARVO_GRAF_KODU").filter(|w| !w.is_empty()) {
        return Ok(system::pathlib(OsStr::new(wartosc)));
    }
    // jak narzedzia.py: wspólny katalog narzędzi floty (HERMES_HOME profilu to nie jest katalog danych floty)
    let root = match zmienna(env, "JARVO_NARZEDZIA").filter(|w| !w.is_empty()) {
        Some(wartosc) => system::pathlib(OsStr::new(wartosc)),
        None => {
            let dom = system::dom()?;
            let baza = zlacz_wiele(&dom, &[".cache", "jarvo-narzedzia"]);
            system::pathlib(baza.as_os_str())
        }
    };
    Ok(zlacz(&root, "graf-kodu"))
}

fn arch_z_maszyny(maszyna: &str) -> Result<String, Blad> {
    let m = maszyna.to_lowercase();
    match m.as_str() {
        "x86_64" | "amd64" => Ok("amd64".to_owned()),
        "aarch64" | "arm64" => Ok("arm64".to_owned()),
        _ => Err(Blad::komunikat(
            Rodzaj::SystemExit,
            format!("graf kodu: nieobsługiwana architektura {m}"),
        )),
    }
}

/// Architektura wydania silnika: `amd64` albo `arm64`.
pub fn arch() -> Result<String, Blad> {
    arch_z_maszyny(&system::maszyna())
}

fn env_pary(env: &[(String, String)]) -> Result<Vec<(String, String)>, Blad> {
    let h = home(env)?;
    let katalog_domu = zlacz(&h, "home");
    fs::create_dir_all(&katalog_domu).map_err(|e| Blad::systemu(e, &katalog_domu))?;
    let dom_tekst = tekst_sciezki(&katalog_domu);
    let cache_tekst = tekst_sciezki(&zlacz(&h, "cache"));
    let mut pary = env.to_vec();
    ustaw_parę(&mut pary, "HOME", dom_tekst);
    ustaw_parę(&mut pary, "CBM_CACHE_DIR", cache_tekst);
    Ok(pary)
}

/// Środowisko silnika z własnym HOME i katalogiem cache w katalogu narzędzia.
pub fn env(env: &[(String, String)]) -> Result<Value, Blad> {
    let pary = env_pary(env)?;
    let mut mapa = Map::new();
    for (klucz, wartosc) in pary {
        mapa.insert(klucz, Value::String(wartosc));
    }
    Ok(Value::Object(mapa))
}

fn url_dla(architektura: &str) -> String {
    URL.replace("{v}", VERSION).replace("{a}", architektura)
}

fn pisz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|_| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pisz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stderr().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|_| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn blad_tar(e: io::Error) -> Blad {
    Blad::komunikat(Rodzaj::Tar, e.to_string())
}

fn czytaj_wszystko<R: Read, E: From<Blad>>(
    czytnik: &mut R,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    rodzaj: Rodzaj,
) -> Result<Vec<u8>, E> {
    let mut dane = Vec::new();
    let mut bufor = [0u8; 64 * 1024];
    loop {
        przerwanie()?;
        match czytnik.read(&mut bufor) {
            Ok(0) => return Ok(dane),
            Ok(n) => dane.extend_from_slice(&bufor[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(E::from(Blad::komunikat(rodzaj, e.to_string()))),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Wypakowane {
    binarka: Option<Vec<u8>>,
    licencja: Option<Vec<u8>>,
    powiadomienia: Option<Vec<u8>>,
}

fn wypakuj_z_tar<E: From<Blad>>(dane: &[u8], przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<Wypakowane, E> {
    let dekoder = GzDecoder::new(io::Cursor::new(dane));
    let mut archiwum = Archive::new(dekoder);
    let wpisy = archiwum.entries().map_err(|e| E::from(blad_tar(e)))?;
    let mut wynik = Wypakowane::default();
    for wpis in wpisy {
        przerwanie()?;
        let mut wpis = wpis.map_err(|e| E::from(blad_tar(e)))?;
        if !wpis.header().entry_type().is_file() {
            continue;
        }
        let sciezka = wpis.path().map_err(|e| E::from(blad_tar(e)))?;
        let nazwa = nazwa_path(sciezka.as_ref());
        let cel = match nazwa.as_str() {
            "codebase-memory-mcp" if wynik.binarka.is_none() => 0,
            "LICENSE" if wynik.licencja.is_none() => 1,
            "THIRD_PARTY_NOTICES.md" if wynik.powiadomienia.is_none() => 2,
            _ => continue,
        };
        let zawartosc = czytaj_wszystko(&mut wpis, przerwanie, Rodzaj::Tar)?;
        match cel {
            0 => wynik.binarka = Some(zawartosc),
            1 => wynik.licencja = Some(zawartosc),
            _ => wynik.powiadomienia = Some(zawartosc),
        }
    }
    Ok(wynik)
}

fn z_io<'a, E>(
    przerwanie: &'a mut dyn FnMut() -> Result<(), E>,
    przerwano: &'a mut Option<E>,
) -> impl FnMut() -> io::Result<()> + 'a {
    move || {
        przerwanie().map_err(|e| {
            *przerwano = Some(e);
            io::ErrorKind::Interrupted.into()
        })
    }
}

fn opis_http(kod: u16) -> &'static str {
    match kod {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a Teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

fn tekst_http(kod: u16) -> String {
    format!("HTTP Error {kod}: {}", opis_http(kod))
}

enum ZdarzeniePobierania {
    Porcja(Vec<u8>),
    Koniec,
    Blad(String),
}

fn watek_pobierania(klient: Klient, url: String, nadawca: mpsc::SyncSender<ZdarzeniePobierania>) {
    let odpowiedz = match klient.pobierz(&url, "graf-kodu/0.11.0", &[], 0) {
        Ok(odpowiedz) => odpowiedz,
        Err(BladHttp::Status(kod)) => {
            let _ = nadawca.send(ZdarzeniePobierania::Blad(tekst_http(kod)));
            return;
        }
        Err(BladHttp::Transport(tekst)) => {
            let _ = nadawca.send(ZdarzeniePobierania::Blad(tekst));
            return;
        }
    };
    let mut czytnik = odpowiedz.into_reader();
    let mut bufor = [0u8; 64 * 1024];
    loop {
        match czytnik.read(&mut bufor) {
            Ok(0) => {
                let _ = nadawca.send(ZdarzeniePobierania::Koniec);
                break;
            }
            Ok(n) => {
                if nadawca.send(ZdarzeniePobierania::Porcja(bufor[..n].to_vec())).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = nadawca.send(ZdarzeniePobierania::Blad(e.to_string()));
                break;
            }
        }
    }
}

fn pobierz_z_przerwaniem<E: From<Blad>>(
    url: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Result<Vec<u8>, String>, E> {
    przerwanie()?;
    let klient = match Klient::z_limitem(Duration::from_secs(300)) {
        Ok(klient) => klient,
        Err(blad) => return Ok(Err(blad.to_string())),
    };
    let (nadawca, odbiorca) = mpsc::sync_channel(1);
    let adres = url.to_owned();
    thread::spawn(move || watek_pobierania(klient, adres, nadawca));
    let mut dane = Vec::new();
    loop {
        match odbiorca.recv_timeout(crate::fundament::KROK_PRZERWANIA) {
            Ok(ZdarzeniePobierania::Porcja(porcja)) => dane.extend_from_slice(&porcja),
            Ok(ZdarzeniePobierania::Koniec) => return Ok(Ok(dane)),
            Ok(ZdarzeniePobierania::Blad(tekst)) => return Ok(Err(tekst)),
            Err(mpsc::RecvTimeoutError::Timeout) => przerwanie()?,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Err("połączenie przerwane".to_owned())),
        }
    }
}

/// Program w przypiętej wersji, pobierany raz i sprawdzany sumą SHA-256.
pub fn binary(env: &[(String, String)]) -> Result<PathBuf, Blad> {
    binary_z_przerwaniem(env, &mut || Ok(()))
}

pub fn binary_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<PathBuf, E> {
    let h = home(env).map_err(E::from)?;
    let b = zlacz_wiele(&h, &[VERSION, "codebase-memory-mcp"]);
    if b.is_file() {
        return Ok(b);
    }
    let a = arch().map_err(E::from)?;
    let url = url_dla(&a);
    pisz_stderr(&format!(
        "graf kodu: pobieram codebase-memory-mcp {VERSION} ({a}, ~41 MB)…\n"
    ))
    .map_err(E::from)?;
    let dane = match pobierz_z_przerwaniem(&url, przerwanie)? {
        Ok(dane) => dane,
        Err(tekst) => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::SystemExit,
                format!("graf kodu: nie pobrano programu ({tekst}); bez sieci pracuj zwykłym wyszukiwaniem (grep)"),
            )));
        }
    };
    instaluj_archiwum(env, b, &a, &dane, przerwanie)
}

fn instaluj_archiwum<E: From<Blad>>(
    env: &[(String, String)],
    b: PathBuf,
    a: &str,
    dane: &[u8],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<PathBuf, E> {
    let oczekiwana = SHA256
        .iter()
        .find(|(platforma, _)| *platforma == a)
        .map(|(_, suma)| *suma)
        .unwrap_or("");
    if sha256_hex(dane) != oczekiwana {
        return Err(E::from(Blad::komunikat(
            Rodzaj::SystemExit,
            "graf kodu: suma SHA-256 się nie zgadza, nie instaluję (plik podmieniony albo uszkodzony)",
        )));
    }
    let katalog = rodzic_pathlib(&b);
    fs::create_dir_all(&katalog).map_err(|e| E::from(Blad::systemu(e, &katalog)))?;
    let wypakowane = wypakuj_z_tar(dane, przerwanie)?;
    let binarka = match wypakowane.binarka {
        Some(binarka) => binarka,
        None => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::Tar,
                "nie ma pliku codebase-memory-mcp w archiwum",
            )));
        }
    };
    let tmp = z_nazwa(&b, ".codebase-memory-mcp.part").map_err(E::from)?;
    let mut przerwano = None;
    let zapis = {
        let mut io_przerwanie = z_io(przerwanie, &mut przerwano);
        przenosne::zapisz_program(&tmp, &binarka, 0o755, &mut io_przerwanie)
    };
    if let Err(blad) = zapis {
        return Err(przerwano.take().unwrap_or_else(|| E::from(blad)));
    }
    for (nazwa, dodatki) in [
        ("LICENSE", wypakowane.licencja),
        ("THIRD_PARTY_NOTICES.md", wypakowane.powiadomienia),
    ] {
        if let Some(dodatki) = dodatki {
            let cel = zlacz(&katalog, nazwa);
            let zapis = if let Ok(tekst) = std::str::from_utf8(&dodatki) {
                przenosne::zapisz_tekst(&cel, tekst, None)
            } else {
                przenosne::zapisz_atomowo(&cel, &dodatki, Some(0o644), 20)
            };
            zapis.map_err(E::from)?;
        }
    }
    przenosne::zamien(&tmp, &b).map_err(|e| E::from(Blad::systemu2(e, &tmp, &b)))?;
    for (klucz, wartosc) in [
        ("watcher_enabled", "false"),
        ("auto_index", "false"),
        ("ui_enabled", "false"),
    ] {
        run_z_przerwaniem(
            env,
            &[
                "config".to_owned(),
                "set".to_owned(),
                klucz.to_owned(),
                wartosc.to_owned(),
            ],
            true,
            przerwanie,
        )?;
    }
    Ok(b)
}

/// Wywołanie silnika z przechwyconym wyjściem, limitem 1800 s i przerwaniem sygnałem.
pub fn run(env: &[(String, String)], args: &[String], quiet: bool) -> Result<WynikProcesu, Blad> {
    run_z_przerwaniem(env, args, quiet, &mut || Ok(()))
}

pub fn run_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    args: &[String],
    quiet: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<WynikProcesu, E> {
    let h = home(env).map_err(E::from)?;
    let program = zlacz_wiele(&h, &[VERSION, "codebase-memory-mcp"]);
    let pary = env_pary(env).map_err(E::from)?;
    let mut pelne = Vec::with_capacity(args.len() + 1);
    pelne.push(tekst_sciezki(&program));
    pelne.extend(args.iter().cloned());
    let mut cmd = Command::new(&program);
    cmd.args(args);
    cmd.env_clear();
    cmd.envs(pary.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let mut sen = |s: f64| proces::spij::<E>(s);
    let wynik = proces::wynik(
        &mut cmd,
        Duration::from_secs(1800),
        proces::ma_konsole(),
        None,
        przerwanie,
        &mut sen,
    )?;
    let wynik = match wynik {
        Ok(Some(wynik)) => wynik,
        Ok(None) => {
            return Err(E::from(Blad::komunikat(Rodzaj::Timeout, tekst_timeout(&pelne))));
        }
        Err(e) => return Err(E::from(Blad::systemu(e, &program))),
    };
    let returncode = proces::kod(wynik.status);
    let stdout = proces::tekst(&wynik.stdout);
    let stderr = proces::tekst(&wynik.stderr);
    if !quiet && returncode != 0 {
        let zrodlo = if stderr.is_empty() { &stdout } else { &stderr };
        let przyciete = ogon(system::py_strip(zrodlo), 800);
        return Err(E::from(Blad::komunikat(
            Rodzaj::SystemExit,
            format!("graf kodu: {przyciete}"),
        )));
    }
    Ok(WynikProcesu {
        args: pelne,
        returncode,
        stdout,
        stderr,
    })
}

fn tekst_timeout(pelne: &[String]) -> String {
    serde_json::to_string(pelne).unwrap_or_else(|_| "[]".to_owned())
}

fn znajdz_projekt(out: &str, repo: &Path) -> Option<String> {
    let repo_norm = system::normcase(system::pathlib(repo.as_os_str()).as_os_str());
    for linia in linie(out) {
        let czesci: Vec<&str> = system::py_split(linia).collect();
        if czesci.len() >= 2 {
            let kandydat = system::pathlib(OsStr::new(czesci[1]));
            if system::normcase(kandydat.as_os_str()) == repo_norm {
                return Some(czesci[0].to_owned());
            }
        }
    }
    None
}

/// Nazwa projektu w mapie dla katalogu repo albo None, gdy jeszcze nie zindeksowany.
pub fn project(env: &[(String, String)], repo: &Path) -> Result<Option<String>, Blad> {
    project_z_przerwaniem(env, repo, &mut || Ok(()))
}

pub fn project_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    repo: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Option<String>, E> {
    let wynik = run_z_przerwaniem(env, &["cli".to_owned(), "list_projects".to_owned()], false, przerwanie)?;
    Ok(znajdz_projekt(&wynik.stdout, repo))
}

pub fn ensure(env: &[(String, String)], repo: &Path, refresh: bool) -> Result<String, Blad> {
    ensure_z_przerwaniem(env, repo, refresh, &mut || Ok(()))
}

pub fn ensure_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    repo: &Path,
    refresh: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<String, E> {
    binary_z_przerwaniem(env, przerwanie)?;
    let nazwa = if refresh {
        None
    } else {
        project_z_przerwaniem(env, repo, przerwanie)?
    };
    if let Some(nazwa) = nazwa.filter(|n| !n.is_empty()) {
        return Ok(nazwa);
    }
    pisz_stderr(&format!("graf kodu: indeksuję {}…\n", tekst_sciezki(repo))).map_err(E::from)?;
    let wynik = run_z_przerwaniem(
        env,
        &[
            "cli".to_owned(),
            "--quiet".to_owned(),
            "index_repository".to_owned(),
            "--repo-path".to_owned(),
            tekst_sciezki(repo),
        ],
        false,
        przerwanie,
    )?;
    let nazwa = project_z_przerwaniem(env, repo, przerwanie)?;
    match nazwa.filter(|n| !n.is_empty()) {
        Some(nazwa) => Ok(nazwa),
        None => {
            let przyciete = ogon(system::py_strip(&wynik.stdout), 400);
            Err(E::from(Blad::komunikat(
                Rodzaj::SystemExit,
                format!("graf kodu: indeks się nie udał: {przyciete}"),
            )))
        }
    }
}

fn odpowiedz_trace(repo: &Path, funkcja: &str, out: &str, returncode: i32) -> Result<String, Blad> {
    let d: Value = match serde_json::from_str(out) {
        Ok(d) => d,
        Err(_) => {
            if returncode != 0 {
                return Err(Blad::komunikat(
                    Rodzaj::SystemExit,
                    format!("graf kodu: {}", ogon(out, 800)),
                ));
            }
            return Ok(out.to_owned());
        }
    };
    let mapa = match &d {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    if matches!(mapa.get("error"), Some(Value::String(s)) if s.as_str() == "function not found") {
        return Ok(format!(
            "Nie ma funkcji „{funkcja}” w mapie. Znajdź pełną nazwę: graf_kodu.py szukaj {} '.*{funkcja}.*' \
             (albo mapa jest nieaktualna: graf_kodu.py indeks).",
            tekst_sciezki(repo)
        ));
    }
    if matches!(mapa.get("status"), Some(Value::String(s)) if s.as_str() == "ambiguous") {
        let opts = match mapa.get("suggestions") {
            Some(v) if prawdziwa(v) => match v {
                Value::Array(lista) => {
                    let mut opts = Vec::with_capacity(lista.len());
                    for sugestia in lista {
                        let m = match sugestia {
                            Value::Object(m) => m,
                            inne => {
                                return Err(Blad::komunikat(
                                    Rodzaj::BrakAtrybutu,
                                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                                ));
                            }
                        };
                        let nazwa = m
                            .get("qualified_name")
                            .map(tekst_pythona)
                            .unwrap_or_else(|| "None".to_owned());
                        opts.push(format!("  {nazwa}"));
                    }
                    opts
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        return Ok(format!(
            "Kilka funkcji o tej nazwie, podaj pełną nazwę:\n{}",
            opts.join("\n")
        ));
    }
    Ok(out.to_owned())
}

pub fn trace(
    env: &[(String, String)],
    repo: &Path,
    funkcja: &str,
    kierunek: &str,
    glebokosc: i32,
) -> Result<String, Blad> {
    trace_z_przerwaniem(env, repo, funkcja, kierunek, glebokosc, &mut || Ok(()))
}

pub fn trace_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    repo: &Path,
    funkcja: &str,
    kierunek: &str,
    glebokosc: i32,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<String, E> {
    let nazwa = ensure_z_przerwaniem(env, repo, false, przerwanie)?;
    let wynik = run_z_przerwaniem(
        env,
        &[
            "cli".to_owned(),
            "trace_path".to_owned(),
            "--project".to_owned(),
            nazwa,
            "--function-name".to_owned(),
            funkcja.to_owned(),
            "--direction".to_owned(),
            kierunek.to_owned(),
            "--depth".to_owned(),
            glebokosc.to_string(),
        ],
        true,
        przerwanie,
    )?;
    let stdout = system::py_strip(&wynik.stdout);
    let stderr = system::py_strip(&wynik.stderr);
    let out = if stdout.is_empty() { stderr } else { stdout };
    odpowiedz_trace(repo, funkcja, out, wynik.returncode).map_err(E::from)
}

#[derive(Debug, PartialEq, Eq)]
enum Polecenie {
    Indeks {
        repo: String,
    },
    KtoWola {
        repo: String,
        funkcja: String,
        glebokosc: i32,
    },
    CoWola {
        repo: String,
        funkcja: String,
        glebokosc: i32,
    },
    Szukaj {
        repo: String,
        wzorzec: String,
        rodzaj: Option<String>,
    },
    Architektura {
        repo: String,
    },
    Wplyw {
        repo: String,
    },
    Surowo {
        narzedzie: String,
        reszta: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Eq)]
enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

fn szerokosc(env: &[(String, String)]) -> usize {
    match zmienna(env, "COLUMNS").and_then(|s| s.parse::<usize>().ok()) {
        Some(kolumny) if kolumny > 0 => kolumny.saturating_sub(2),
        _ => 78,
    }
}

fn formatuj_uzycie(prefiks: &str, czesci: &[&str], szerokosc: usize) -> String {
    let mut wynik = prefiks.to_owned();
    let mut dlugosc = prefiks.chars().count();
    let kontynuacja = " ".repeat(prefiks.chars().count() + 1);
    for czesc in czesci {
        let dodatek = 1 + czesc.chars().count();
        if dlugosc + dodatek > szerokosc && dlugosc > prefiks.chars().count() {
            wynik.push('\n');
            wynik.push_str(&kontynuacja);
            wynik.push_str(czesc);
            dlugosc = kontynuacja.len() + czesc.chars().count();
        } else {
            wynik.push(' ');
            wynik.push_str(czesc);
            dlugosc += dodatek;
        }
    }
    wynik
}

fn uzycie_glowne(prog: &str, szerokosc: usize) -> String {
    let prefiks = format!("usage: {prog}");
    let wybor = format!("{WYBOR_PODPOLECEN} ...");
    formatuj_uzycie(&prefiks, &["[-h]", &wybor], szerokosc)
}

fn uzycie_podpolecenia(prog: &str, pod: &str, szerokosc: usize) -> String {
    let prefiks = format!("usage: {prog} {pod}");
    let czesci: &[&str] = match pod {
        "indeks" | "architektura" | "wplyw" => &["[-h]", "repo"],
        "kto-wola" | "co-wola" => &["[-h]", "[--glebokosc {1,2,3,4,5}]", "repo", "funkcja"],
        "szukaj" => &["[-h]", "[--rodzaj RODZAJ]", "repo", "wzorzec"],
        "surowo" => &["[-h]", "narzedzie", "..."],
        _ => &["[-h]"],
    };
    formatuj_uzycie(&prefiks, czesci, szerokosc)
}

fn linia_pomocy(inwokacja: &str, pomoc: &str, kolumna: usize) -> String {
    if pomoc.is_empty() {
        return format!("  {inwokacja}\n");
    }
    let prefiks = format!("  {inwokacja}");
    let spacje = kolumna.saturating_sub(prefiks.chars().count());
    format!("{prefiks}{}{pomoc}\n", " ".repeat(spacje))
}

fn pomoc_glowna(prog: &str, szerokosc: usize) -> String {
    let uzycie = uzycie_glowne(prog, szerokosc);
    let opis = OPIS.trim_end_matches('\n');
    let kolumna = (WYBOR_PODPOLECEN.chars().count() + 4).min(24);
    format!(
        "{uzycie}\n\n{opis}\n\npositional arguments:\n  {WYBOR_PODPOLECEN}\n\noptions:\n{}",
        linia_pomocy("-h, --help", "show this help message and exit", kolumna)
    )
}

fn pomoc_podpolecenia(prog: &str, pod: &str, szerokosc: usize) -> String {
    let uzycie = uzycie_podpolecenia(prog, pod, szerokosc);
    let (pozycyjne, opcje) = match pod {
        "indeks" | "architektura" | "wplyw" => (
            "  repo\n".to_owned(),
            linia_pomocy("-h, --help", "show this help message and exit", 14),
        ),
        "kto-wola" | "co-wola" => (
            "  repo\n  funkcja\n".to_owned(),
            format!(
                "{}{}",
                linia_pomocy("-h, --help", "show this help message and exit", 24),
                linia_pomocy("--glebokosc {1,2,3,4,5}", "", 24)
            ),
        ),
        "szukaj" => (
            format!(
                "  repo\n{}",
                linia_pomocy("wzorzec", "wyrażenie regularne nazwy, np. '.*Handler.*'", 19)
            ),
            format!(
                "{}{}",
                linia_pomocy("-h, --help", "show this help message and exit", 19),
                linia_pomocy("--rodzaj RODZAJ", "Function, Method, Class, Route…", 19)
            ),
        ),
        "surowo" => (
            "  narzedzie\n  reszta\n".to_owned(),
            linia_pomocy("-h, --help", "show this help message and exit", 14),
        ),
        _ => (String::new(), String::new()),
    };
    format!("{uzycie}\n\npositional arguments:\n{pozycyjne}\noptions:\n{opcje}")
}

fn blad_argumentow(prog: &str, pod: Option<&str>, szerokosc: usize, tekst: &str) -> WynikParsowania {
    let uzycie = match pod {
        Some(pod) => uzycie_podpolecenia(prog, pod, szerokosc),
        None => uzycie_glowne(prog, szerokosc),
    };
    let kto = match pod {
        Some(pod) => format!("{prog} {pod}"),
        None => prog.to_owned(),
    };
    WynikParsowania::Blad(format!("{uzycie}\n{kto}: error: {tekst}\n"))
}

fn podziel_dluga(arg: &str) -> (&str, Option<&str>) {
    match arg.split_once('=') {
        Some((nazwa, wartosc)) => (nazwa, Some(wartosc)),
        None => (arg, None),
    }
}

fn dopasuj_dluga<'a>(nazwa: &str, opcje: &[&'a str]) -> Result<Option<&'a str>, Vec<&'a str>> {
    if !nazwa.starts_with("--") || nazwa.len() <= 2 {
        return Ok(None);
    }
    let trafione: Vec<&'a str> = opcje.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
    match trafione.len() {
        0 => Ok(None),
        1 => Ok(Some(trafione[0])),
        _ => Err(trafione),
    }
}

fn wyglada_na_opcje(arg: &str) -> bool {
    if !arg.starts_with('-') || arg == "-" {
        return false;
    }
    let reszta = &arg[1..];
    let same_cyfry = |s: &str| !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some());
    if same_cyfry(reszta) {
        return false;
    }
    if let Some((cala, ulamek)) = reszta.split_once('.') {
        let cala_ok = cala.is_empty() || same_cyfry(cala);
        if cala_ok && same_cyfry(ulamek) {
            return false;
        }
    }
    true
}

fn parsuj_argumenty(prog: &str, args: &[String], szerokosc: usize) -> WynikParsowania {
    let mut i = 0;
    let mut po_kresce = false;
    let mut cmd: Option<String> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < args.len() {
        let arg = &args[i];
        if !po_kresce {
            if arg == "--" {
                po_kresce = true;
                i += 1;
                continue;
            }
            if arg == "-h" {
                return WynikParsowania::Pomoc(pomoc_glowna(prog, szerokosc));
            }
            if arg.starts_with("--") {
                let (nazwa, wartosc) = podziel_dluga(arg);
                match dopasuj_dluga(nazwa, &["--help"]) {
                    Err(trafione) => {
                        return blad_argumentow(
                            prog,
                            None,
                            szerokosc,
                            &format!("ambiguous option: {arg} could match {}", trafione.join(", ")),
                        );
                    }
                    Ok(None) => {
                        nieznane.push(arg.clone());
                        i += 1;
                        continue;
                    }
                    Ok(Some(_)) => {
                        if let Some(wartosc) = wartosc {
                            return blad_argumentow(
                                prog,
                                None,
                                szerokosc,
                                &format!(
                                    "argument -h/--help: ignored explicit argument {}",
                                    system::repr_napisu(wartosc)
                                ),
                            );
                        }
                        return WynikParsowania::Pomoc(pomoc_glowna(prog, szerokosc));
                    }
                }
            }
            if arg.starts_with('-') && arg != "-" {
                nieznane.push(arg.clone());
                i += 1;
                continue;
            }
        }
        cmd = Some(arg.clone());
        i += 1;
        break;
    }
    let Some(cmd) = cmd else {
        return blad_argumentow(prog, None, szerokosc, "the following arguments are required: cmd");
    };
    if !PODPOLECENIA.contains(&cmd.as_str()) {
        return blad_argumentow(
            prog,
            None,
            szerokosc,
            &format!(
                "argument cmd: invalid choice: {} (choose from indeks, kto-wola, co-wola, szukaj, architektura, \
                 wplyw, surowo)",
                system::repr_napisu(&cmd)
            ),
        );
    }
    let reszta = &args[i..];
    if cmd == "surowo" {
        parsuj_surowo(prog, &cmd, reszta, szerokosc, &nieznane)
    } else {
        parsuj_zwykle(prog, &cmd, reszta, szerokosc, &nieznane)
    }
}

fn parsuj_surowo(prog: &str, pod: &str, reszta: &[String], szerokosc: usize, nieznane: &[String]) -> WynikParsowania {
    let mut narzedzie: Option<String> = None;
    let mut pozostale: Vec<String> = Vec::new();
    let mut wszystkie_nieznane: Vec<String> = nieznane.to_vec();
    let mut po_kresce = false;
    let mut i = 0;
    while i < reszta.len() {
        let arg = &reszta[i];
        if narzedzie.is_none() {
            if !po_kresce {
                if arg == "--" {
                    po_kresce = true;
                    i += 1;
                    continue;
                }
                if arg == "-h" {
                    return WynikParsowania::Pomoc(pomoc_podpolecenia(prog, pod, szerokosc));
                }
                if arg.starts_with("--") {
                    let (nazwa, wartosc) = podziel_dluga(arg);
                    match dopasuj_dluga(nazwa, &["--help"]) {
                        Err(trafione) => {
                            return blad_argumentow(
                                prog,
                                Some(pod),
                                szerokosc,
                                &format!("ambiguous option: {arg} could match {}", trafione.join(", ")),
                            );
                        }
                        Ok(None) => {
                            wszystkie_nieznane.push(arg.clone());
                            i += 1;
                            continue;
                        }
                        Ok(Some(_)) => {
                            if let Some(wartosc) = wartosc {
                                return blad_argumentow(
                                    prog,
                                    Some(pod),
                                    szerokosc,
                                    &format!(
                                        "argument -h/--help: ignored explicit argument {}",
                                        system::repr_napisu(wartosc)
                                    ),
                                );
                            }
                            return WynikParsowania::Pomoc(pomoc_podpolecenia(prog, pod, szerokosc));
                        }
                    }
                }
                if arg.starts_with('-') && arg != "-" {
                    wszystkie_nieznane.push(arg.clone());
                    i += 1;
                    continue;
                }
            }
            narzedzie = Some(arg.clone());
            i += 1;
            continue;
        }
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        pozostale.push(arg.clone());
        i += 1;
    }
    let Some(narzedzie) = narzedzie else {
        return blad_argumentow(
            prog,
            Some(pod),
            szerokosc,
            "the following arguments are required: narzedzie",
        );
    };
    if !wszystkie_nieznane.is_empty() {
        return blad_argumentow(
            prog,
            None,
            szerokosc,
            &format!("unrecognized arguments: {}", wszystkie_nieznane.join(" ")),
        );
    }
    WynikParsowania::Polecenie(Polecenie::Surowo {
        narzedzie,
        reszta: pozostale,
    })
}

fn parsuj_zwykle(prog: &str, pod: &str, reszta: &[String], szerokosc: usize, nieznane: &[String]) -> WynikParsowania {
    let (nazwy_pozycyjnych, ma_glebokosc, ma_rodzaj): (&[&str], bool, bool) = match pod {
        "indeks" | "architektura" | "wplyw" => (&["repo"], false, false),
        "kto-wola" | "co-wola" => (&["repo", "funkcja"], true, false),
        "szukaj" => (&["repo", "wzorzec"], false, true),
        _ => (&[], false, false),
    };
    let mut opcje: Vec<&str> = vec!["--help"];
    if ma_glebokosc {
        opcje.push("--glebokosc");
    }
    if ma_rodzaj {
        opcje.push("--rodzaj");
    }
    let mut wszystkie_nieznane: Vec<String> = nieznane.to_vec();
    let mut pozycyjne: Vec<String> = Vec::new();
    let mut glebokosc = 2i32;
    let mut rodzaj: Option<String> = None;
    let mut po_kresce = false;
    let mut i = 0;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce {
            if arg == "--" {
                po_kresce = true;
                i += 1;
                continue;
            }
            if arg == "-h" {
                return WynikParsowania::Pomoc(pomoc_podpolecenia(prog, pod, szerokosc));
            }
            if arg.starts_with("--") {
                let (nazwa, wartosc_w_opcji) = podziel_dluga(arg);
                match dopasuj_dluga(nazwa, &opcje) {
                    Err(trafione) => {
                        return blad_argumentow(
                            prog,
                            Some(pod),
                            szerokosc,
                            &format!("ambiguous option: {arg} could match {}", trafione.join(", ")),
                        );
                    }
                    Ok(None) => {
                        wszystkie_nieznane.push(arg.clone());
                        i += 1;
                        continue;
                    }
                    Ok(Some("--help")) => {
                        if let Some(wartosc) = wartosc_w_opcji {
                            return blad_argumentow(
                                prog,
                                Some(pod),
                                szerokosc,
                                &format!(
                                    "argument -h/--help: ignored explicit argument {}",
                                    system::repr_napisu(wartosc)
                                ),
                            );
                        }
                        return WynikParsowania::Pomoc(pomoc_podpolecenia(prog, pod, szerokosc));
                    }
                    Ok(Some("--glebokosc")) => {
                        let (wartosc, nastepny) = match wartosc_w_opcji {
                            Some(wartosc) => (wartosc.to_owned(), i + 1),
                            None => match reszta.get(i + 1) {
                                Some(nastepny) if !wyglada_na_opcje(nastepny) => (nastepny.clone(), i + 2),
                                _ => {
                                    return blad_argumentow(
                                        prog,
                                        Some(pod),
                                        szerokosc,
                                        "argument --glebokosc: expected one argument",
                                    );
                                }
                            },
                        };
                        let liczba = match parsuj::<i32>(&wartosc) {
                            Some(liczba) => liczba,
                            None => {
                                return blad_argumentow(
                                    prog,
                                    Some(pod),
                                    szerokosc,
                                    &format!(
                                        "argument --glebokosc: invalid int value: {}",
                                        system::repr_napisu(&wartosc)
                                    ),
                                );
                            }
                        };
                        if !(1..=5).contains(&liczba) {
                            return blad_argumentow(
                                prog,
                                Some(pod),
                                szerokosc,
                                &format!(
                                    "argument --glebokosc: invalid choice: {} (choose from 1, 2, 3, 4, 5)",
                                    system::repr_napisu(&wartosc)
                                ),
                            );
                        }
                        glebokosc = liczba;
                        i = nastepny;
                        continue;
                    }
                    Ok(Some("--rodzaj")) => {
                        let (wartosc, nastepny) = match wartosc_w_opcji {
                            Some(wartosc) => (wartosc.to_owned(), i + 1),
                            None => match reszta.get(i + 1) {
                                Some(nastepny) if !wyglada_na_opcje(nastepny) => (nastepny.clone(), i + 2),
                                _ => {
                                    return blad_argumentow(
                                        prog,
                                        Some(pod),
                                        szerokosc,
                                        "argument --rodzaj: expected one argument",
                                    );
                                }
                            },
                        };
                        rodzaj = Some(wartosc);
                        i = nastepny;
                        continue;
                    }
                    Ok(Some(_)) => {
                        wszystkie_nieznane.push(arg.clone());
                        i += 1;
                        continue;
                    }
                }
            }
            if arg.starts_with('-') && arg != "-" {
                wszystkie_nieznane.push(arg.clone());
                i += 1;
                continue;
            }
        }
        pozycyjne.push(arg.clone());
        i += 1;
    }
    let brakujace: Vec<&str> = nazwy_pozycyjnych
        .iter()
        .enumerate()
        .filter(|(indeks, _)| *indeks >= pozycyjne.len())
        .map(|(_, nazwa)| *nazwa)
        .collect();
    if !brakujace.is_empty() {
        return blad_argumentow(
            prog,
            Some(pod),
            szerokosc,
            &format!("the following arguments are required: {}", brakujace.join(", ")),
        );
    }
    let mut nadmiarowe = wszystkie_nieznane;
    if pozycyjne.len() > nazwy_pozycyjnych.len() {
        nadmiarowe.extend(pozycyjne[nazwy_pozycyjnych.len()..].iter().cloned());
    }
    if !nadmiarowe.is_empty() {
        return blad_argumentow(
            prog,
            None,
            szerokosc,
            &format!("unrecognized arguments: {}", nadmiarowe.join(" ")),
        );
    }
    let polecenie = match pod {
        "indeks" => Polecenie::Indeks {
            repo: pozycyjne[0].clone(),
        },
        "kto-wola" => Polecenie::KtoWola {
            repo: pozycyjne[0].clone(),
            funkcja: pozycyjne[1].clone(),
            glebokosc,
        },
        "co-wola" => Polecenie::CoWola {
            repo: pozycyjne[0].clone(),
            funkcja: pozycyjne[1].clone(),
            glebokosc,
        },
        "szukaj" => Polecenie::Szukaj {
            repo: pozycyjne[0].clone(),
            wzorzec: pozycyjne[1].clone(),
            rodzaj,
        },
        "architektura" => Polecenie::Architektura {
            repo: pozycyjne[0].clone(),
        },
        _ => Polecenie::Wplyw {
            repo: pozycyjne[0].clone(),
        },
    };
    WynikParsowania::Polecenie(polecenie)
}

fn repozytorium<E: From<Blad>>(repo_tekst: &str) -> Result<PathBuf, E> {
    let wejscie = system::pathlib(OsStr::new(repo_tekst));
    let repo = system::realpath(wejscie.as_os_str()).map_err(|e| E::from(Blad::systemu(e, &wejscie)))?;
    if !repo.is_dir() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::SystemExit,
            format!("graf kodu: nie ma katalogu {}", tekst_sciezki(&repo)),
        )));
    }
    Ok(repo)
}

fn wykonaj_polecenie<E: From<Blad>>(
    env: &[(String, String)],
    polecenie: Polecenie,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<i32, E> {
    match polecenie {
        Polecenie::Surowo { narzedzie, reszta } => {
            binary_z_przerwaniem(env, przerwanie)?;
            let mut args = vec!["cli".to_owned(), narzedzie];
            args.extend(reszta);
            let wynik = run_z_przerwaniem(env, &args, false, przerwanie)?;
            pisz_stdout(&format!("{}\n", wynik.stdout)).map_err(E::from)?;
        }
        Polecenie::Indeks { repo } => {
            let repo = repozytorium::<E>(&repo)?;
            let nazwa = ensure_z_przerwaniem(env, &repo, true, przerwanie)?;
            pisz_stdout(&format!("Mapa gotowa: projekt {nazwa} ({})\n", tekst_sciezki(&repo))).map_err(E::from)?;
        }
        Polecenie::KtoWola {
            repo,
            funkcja,
            glebokosc,
        } => {
            let repo = repozytorium::<E>(&repo)?;
            let wynik = trace_z_przerwaniem(env, &repo, &funkcja, "inbound", glebokosc, przerwanie)?;
            pisz_stdout(&format!("{wynik}\n")).map_err(E::from)?;
        }
        Polecenie::CoWola {
            repo,
            funkcja,
            glebokosc,
        } => {
            let repo = repozytorium::<E>(&repo)?;
            let wynik = trace_z_przerwaniem(env, &repo, &funkcja, "outbound", glebokosc, przerwanie)?;
            pisz_stdout(&format!("{wynik}\n")).map_err(E::from)?;
        }
        Polecenie::Szukaj { repo, wzorzec, rodzaj } => {
            let repo = repozytorium::<E>(&repo)?;
            let nazwa = ensure_z_przerwaniem(env, &repo, false, przerwanie)?;
            let mut args = vec![
                "cli".to_owned(),
                "search_graph".to_owned(),
                "--project".to_owned(),
                nazwa,
                "--name-pattern".to_owned(),
                wzorzec,
            ];
            if let Some(rodzaj) = rodzaj.filter(|r| !r.is_empty()) {
                args.push("--label".to_owned());
                args.push(rodzaj);
            }
            let wynik = run_z_przerwaniem(env, &args, false, przerwanie)?;
            pisz_stdout(&format!("{}\n", wynik.stdout)).map_err(E::from)?;
        }
        Polecenie::Architektura { repo } => {
            let repo = repozytorium::<E>(&repo)?;
            let nazwa = ensure_z_przerwaniem(env, &repo, false, przerwanie)?;
            let wynik = run_z_przerwaniem(
                env,
                &[
                    "cli".to_owned(),
                    "get_architecture".to_owned(),
                    "--project".to_owned(),
                    nazwa,
                ],
                false,
                przerwanie,
            )?;
            pisz_stdout(&format!("{}\n", wynik.stdout)).map_err(E::from)?;
        }
        Polecenie::Wplyw { repo } => {
            let repo = repozytorium::<E>(&repo)?;
            let nazwa = ensure_z_przerwaniem(env, &repo, false, przerwanie)?;
            let wynik = run_z_przerwaniem(
                env,
                &[
                    "cli".to_owned(),
                    "detect_changes".to_owned(),
                    "--project".to_owned(),
                    nazwa,
                ],
                false,
                przerwanie,
            )?;
            pisz_stdout(&format!("{}\n", wynik.stdout)).map_err(E::from)?;
        }
    }
    Ok(0)
}

pub fn main(env: &[(String, String)], argv0: &str, args: &[String]) -> Result<i32, Blad> {
    main_z_przerwaniem(env, argv0, args, &mut || Ok(()))
}

pub fn main_z_przerwaniem<E: From<Blad>>(
    env: &[(String, String)],
    argv0: &str,
    args: &[String],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<i32, E> {
    let prog = system::basename(OsStr::new(argv0)).to_string_lossy().into_owned();
    let szerokosc = szerokosc(env);
    match parsuj_argumenty(&prog, args, szerokosc) {
        WynikParsowania::Pomoc(tekst) => {
            pisz_stdout(&tekst).map_err(E::from)?;
            Err(E::from(Blad::komunikat(Rodzaj::WyjscieKod, "0")))
        }
        WynikParsowania::Blad(tekst) => {
            pisz_stderr(&tekst).map_err(E::from)?;
            Err(E::from(Blad::komunikat(Rodzaj::WyjscieKod, "2")))
        }
        WynikParsowania::Polecenie(polecenie) => wykonaj_polecenie(env, polecenie, przerwanie),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[test]
    fn arch_mapuje_maszyny_i_odrzuca_nieznane() {
        assert_eq!(arch_z_maszyny("x86_64").unwrap(), "amd64");
        assert_eq!(arch_z_maszyny("AMD64").unwrap(), "amd64");
        assert_eq!(arch_z_maszyny("aarch64").unwrap(), "arm64");
        assert_eq!(arch_z_maszyny("arm64").unwrap(), "arm64");
        let blad = arch_z_maszyny("riscv64").unwrap_err();
        assert!(blad.to_string().contains("nieobsługiwana architektura riscv64"));
    }

    #[test]
    fn cli_pomoc_i_brak_polecenia() {
        let szerokosc = 78;
        let pomoc = pomoc_glowna("graf_kodu.py", szerokosc);
        assert!(pomoc.starts_with(
            "usage: graf_kodu.py [-h]\n                    {indeks,kto-wola,co-wola,szukaj,architektura,wplyw,surowo} ...\n\n"
        ));
        assert!(pomoc.contains("Mapa kodu (graf wywołań)"));
        assert!(pomoc.contains("  -h, --help            show this help message and exit\n"));
        let brak = parsuj_argumenty("graf_kodu.py", &[], szerokosc);
        let WynikParsowania::Blad(tekst) = brak else {
            panic!("oczekiwano błędu argumentów");
        };
        assert_eq!(
            tekst,
            "usage: graf_kodu.py [-h]\n                    {indeks,kto-wola,co-wola,szukaj,architektura,wplyw,surowo} ...\n\
             graf_kodu.py: error: the following arguments are required: cmd\n"
        );
        let krotki = uzycie_glowne("-", szerokosc);
        assert_eq!(
            krotki,
            "usage: - [-h] {indeks,kto-wola,co-wola,szukaj,architektura,wplyw,surowo} ..."
        );
    }

    #[test]
    fn cli_wartosci_graniczne_i_bledy() {
        let szerokosc = 78;
        let args = vec!["kto-wola".to_owned(), "repo".to_owned(), "f".to_owned()];
        assert_eq!(
            parsuj_argumenty("gk", &args, szerokosc),
            WynikParsowania::Polecenie(Polecenie::KtoWola {
                repo: "repo".to_owned(),
                funkcja: "f".to_owned(),
                glebokosc: 2,
            })
        );
        let args = vec![
            "co-wola".to_owned(),
            "repo".to_owned(),
            "f".to_owned(),
            "--glebokosc=5".to_owned(),
        ];
        assert_eq!(
            parsuj_argumenty("gk", &args, szerokosc),
            WynikParsowania::Polecenie(Polecenie::CoWola {
                repo: "repo".to_owned(),
                funkcja: "f".to_owned(),
                glebokosc: 5,
            })
        );
        let args = vec![
            "kto-wola".to_owned(),
            "repo".to_owned(),
            "f".to_owned(),
            "--glebokosc".to_owned(),
            "6".to_owned(),
        ];
        let WynikParsowania::Blad(tekst) = parsuj_argumenty("gk", &args, szerokosc) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("invalid choice: '6' (choose from 1, 2, 3, 4, 5)"));
        let args = vec!["indeks".to_owned()];
        let WynikParsowania::Blad(tekst) = parsuj_argumenty("gk", &args, szerokosc) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.ends_with("gk indeks: error: the following arguments are required: repo\n"));
        let args = vec![
            "surowo".to_owned(),
            "query_graph".to_owned(),
            "--limit".to_owned(),
            "3".to_owned(),
        ];
        assert_eq!(
            parsuj_argumenty("gk", &args, szerokosc),
            WynikParsowania::Polecenie(Polecenie::Surowo {
                narzedzie: "query_graph".to_owned(),
                reszta: vec!["--limit".to_owned(), "3".to_owned()],
            })
        );
        let args = vec![
            "kto-wola".to_owned(),
            "repo".to_owned(),
            "f".to_owned(),
            "--zle".to_owned(),
        ];
        let WynikParsowania::Blad(tekst) = parsuj_argumenty("gk", &args, szerokosc) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.ends_with("gk: error: unrecognized arguments: --zle\n"));
    }

    #[test]
    fn trace_odpowiedzi_i_bledy_json() {
        let repo = Path::new("/tmp/repo");
        let ok = odpowiedz_trace(repo, "f", "{\"a\": 1}", 0).unwrap();
        assert_eq!(ok, "{\"a\": 1}");
        let brak = odpowiedz_trace(repo, "f", "{\"error\": \"function not found\"}", 0).unwrap();
        assert!(brak.contains("Nie ma funkcji „f”") && brak.contains("/tmp/repo") && brak.contains("szukaj"));
        let niejednoznaczne = odpowiedz_trace(
            repo,
            "f",
            "{\"status\": \"ambiguous\", \"suggestions\": [{\"qualified_name\": \"a.f\"}, {}]}",
            0,
        )
        .unwrap();
        assert_eq!(
            niejednoznaczne,
            "Kilka funkcji o tej nazwie, podaj pełną nazwę:\n  a.f\n  None"
        );
        let brak = odpowiedz_trace(repo, "nieMa", r#"{"error":"function not found"}"#, 1).unwrap();
        assert!(brak.contains("szukaj") && brak.contains("nieMa") && !brak.contains('{'));
        let mozliwosci = r#"{"status":"ambiguous","suggestions":[
            {"qualified_name":"proj.a.normalize"},{"qualified_name":"proj.b.normalize"}]}"#;
        let tekst = odpowiedz_trace(repo, "normalize", mozliwosci, 0).unwrap();
        assert!(tekst.contains("proj.a.normalize") && tekst.contains("proj.b.normalize"));
        assert!(tekst.contains("pełną nazwę"));
        let surowy = odpowiedz_trace(repo, "f", "nie json", 0).unwrap();
        assert_eq!(surowy, "nie json");
        let blad = odpowiedz_trace(repo, "f", "nie json", 1).unwrap_err();
        assert_eq!(blad.to_string(), "graf kodu: nie json");
        let zly_typ = odpowiedz_trace(repo, "f", "[]", 0).unwrap_err();
        assert!(zly_typ.to_string().contains("has no attribute 'get'"));
    }

    #[test]
    fn projekt_porownuje_znormalizowane_sciezki() {
        let out = "p1   /a/./b\np2\t/c/d\nniepelne\np3 /a/b extra\n";
        assert_eq!(znajdz_projekt(out, Path::new("/a/b")), Some("p1".to_owned()));
        assert_eq!(znajdz_projekt(out, Path::new("/c/d")), Some("p2".to_owned()));
        assert_eq!(znajdz_projekt(out, Path::new("/x/y")), None);
    }

    fn archiwum_z_plikami(pliki: &[(&str, &[u8])]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut builder = tar::Builder::new(&mut gz);
            for (nazwa, dane) in pliki {
                let mut naglowek = tar::Header::new_gnu();
                naglowek.set_size(dane.len() as u64);
                naglowek.set_mode(0o644);
                naglowek.set_cksum();
                builder.append_data(&mut naglowek, nazwa, *dane).unwrap();
            }
            builder.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    #[test]
    fn nie_instaluje_poprawnego_archiwum_o_innej_sumie() {
        let t = Katalog::nowy();
        let program = t.sciezka().join(VERSION).join("codebase-memory-mcp");
        let dane = archiwum_z_plikami(&[("codebase-memory-mcp", b"#!/bin/sh\necho podmieniony\n")]);
        let blad = instaluj_archiwum::<Blad>(&[], program.clone(), "amd64", &dane, &mut || Ok(())).unwrap_err();
        assert!(blad.to_string().contains("SHA-256"));
        assert!(!program.exists());
    }

    #[test]
    fn tar_bierze_pliki_po_nazwie_i_ignoruje_inne() {
        let dane = archiwum_z_plikami(&[
            ("pkg/LICENSE", b"licencja"),
            ("pkg/bin/codebase-memory-mcp", b"program"),
            ("pkg/THIRD_PARTY_NOTICES.md", b"powiadomienia"),
            ("pkg/inne.txt", b"inne"),
        ]);
        let wypakowane = wypakuj_z_tar::<Blad>(&dane, &mut || Ok(())).unwrap();
        assert_eq!(wypakowane.binarka.as_deref(), Some(&b"program"[..]));
        assert_eq!(wypakowane.licencja.as_deref(), Some(&b"licencja"[..]));
        assert_eq!(wypakowane.powiadomienia.as_deref(), Some(&b"powiadomienia"[..]));
        let bez_binarki = archiwum_z_plikami(&[("pkg/inne.txt", b"inne")]);
        let brak = wypakuj_z_tar::<Blad>(&bez_binarki, &mut || Ok(())).unwrap();
        assert!(brak.binarka.is_none());
    }

    #[test]
    fn tar_przerywa_czytanie() {
        let dane = archiwum_z_plikami(&[("codebase-memory-mcp", b"program")]);
        let mut wywolania = 0;
        let mut przerwanie = || -> Result<(), Blad> {
            wywolania += 1;
            if wywolania > 1 {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano"))
            } else {
                Ok(())
            }
        };
        let blad = wypakuj_z_tar(&dane, &mut przerwanie).unwrap_err();
        assert_eq!(blad.to_string(), "przerwano");
    }

    #[test]
    fn env_nadpisuje_home_i_tworzy_katalog() {
        let t = Katalog::nowy();
        let h = t.sciezka().join("graf");
        let zmienne = vec![
            ("A".to_owned(), "1".to_owned()),
            ("HOME".to_owned(), "/stare".to_owned()),
            ("JARVO_GRAF_KODU".to_owned(), h.to_string_lossy().into_owned()),
        ];
        let wartosc = env(&zmienne).unwrap();
        let mapa = wartosc.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["A", "HOME", "JARVO_GRAF_KODU", "CBM_CACHE_DIR"]);
        assert_eq!(
            mapa["HOME"].as_str().unwrap(),
            tekst_sciezki(&zlacz(&h, "home")).as_str()
        );
        assert!(zlacz(&h, "home").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn run_kody_wyjscia_przycina_wyjscie_i_przerywa_czekanie() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let h = t.sciezka().join("graf");
        let katalog = zlacz_wiele(&h, &[VERSION]);
        fs::create_dir_all(&katalog).unwrap();
        let program = zlacz(&katalog, "codebase-memory-mcp");
        fs::write(
            &program,
            "#!/bin/sh\nif [ \"$1\" = \"sen\" ]; then sleep 10; fi\nprintf '  %s  ' \"$1\"\nprintf '%0900d' 0 >&2\nexit 3\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let env = vec![("JARVO_GRAF_KODU".to_owned(), h.to_string_lossy().into_owned())];
        let args = vec!["x".to_owned()];
        let wynik = run(&env, &args, true).unwrap();
        assert_eq!(wynik.returncode, 3);
        assert_eq!(wynik.stdout, "  x  ");
        let blad = run(&env, &args, false).unwrap_err();
        let tekst = blad.to_string();
        assert!(tekst.starts_with("graf kodu: "));
        assert_eq!(tekst.chars().count(), "graf kodu: ".len() + 800);
        assert!(tekst.ends_with('0'));
        let mut przerwanie = || -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::ZlaWartosc, "stop")) };
        let blad = run_z_przerwaniem(&env, &["sen".to_owned()], true, &mut przerwanie).unwrap_err();
        assert_eq!(blad.to_string(), "stop");
    }
}
