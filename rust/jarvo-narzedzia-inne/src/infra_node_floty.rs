//! Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → `<program>/node-floty/<skrót locka>`.
//!
//! `zainstaluj` kopiuje `package.json` i `package-lock.json` tej wersji kodu do `<program>/node-floty/<12 znaków sumy
//! locka>` i woła `npm ci --ignore-scripts --omit=dev` npm-em z Node.js z manifestu, bez konfiguracji npm właściciela.
//! Paczki są z locka (każda z sumą integrity z registry.npmjs.org), bez skryptów instalacyjnych. Znacznik `.jarvo-lock`
//! z sumą locka mówi, że katalog jest gotowy: drugi przebieg z tym samym lockiem nic nie robi, a nowy lock trafia do
//! nowego katalogu obok (na Windows załadowanych plików .node nie da się nadpisać). `<program>/node-floty/node_modules`
//! to stała ścieżka (junction na Windows, dowiązanie względne na macOS i Linuksie) do node_modules bieżącego locka:
//! wskazuje ją build floty w poleceniach serwerów MCP z Node (inspo-mcp Weba).
//!
//! Wpis dla `<stan>/narzedzia.json` daje procesom Jarva: bin `node_modules/.bin` w PATH, NODE_PATH, HyperFrames bez
//! telemetrii i autoaktualizacji, HYPERFRAMES_RENDER_DETACHED poza Linuksem, HYPERFRAMES_FFMPEG_PATH i
//! HYPERFRAMES_FFPROBE_PATH z manifestu, katalogi cache i ustawień HyperFrames w katalogach Jarva (nie w profilu
//! właściciela), npm_config_prefix na `<katalog>/npm-prefix` (globalny bin npm z `hyperframes` dla `npx hyperframes`)
//! i PRODUCER_FORCE_SCREENSHOT=true. Cache npm: `<root>/cache/npm-floty`, osobno od cache frontu panelu; po udanej
//! instalacji instalator go usuwa, bo gotowy katalog wersji go nie potrzebuje.

use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, z_nazwa, zlacz, zlacz_wiele};
use jarvo_fundament::skrot;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as linie_pythona;

/// Pierwszy akapit opisu modułu: opis dla argparse (`--help`) i podmodułu `jarvo_rdzen.infra_node_floty`.
pub const OPIS: &str = "Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → \
                        `<program>/node-floty/<skrót locka>`.";

/// Pliki kopiowane z kodu Jarva do katalogu wersji npm.
pub const PLIKI: [&str; 2] = ["package.json", "package-lock.json"];
/// Znacznik gotowego katalogu wersji npm z sumą locka.
pub const ZNACZNIK: &str = ".jarvo-lock";
/// Katalog cache npm narzędzi floty w `<root>/cache`.
pub const CACHE_NPM: &str = "npm-floty";
/// Paczki, które muszą być po `npm ci` (three: podgląd warsztatu 3D, cad.py; playwright-core: skrypty .cjs floty).
pub const SPRAWDZ: [&str; 6] = [
    "hyperframes",
    "inspo-mcp",
    "lighthouse",
    "playwright-core",
    "sharp",
    "three",
];
/// Wzór błędów sieci przy `npm ci` (ten sam co `jarvo/hermes.py` SIEC_NPM).
pub const WZOR_SIEC_NPM: &str = concat!(
    r"\b(EIDLETIMEOUT|ETIMEDOUT|ESOCKETTIMEDOUT|ECONNRESET|ECONNREFUSED|EAI_AGAIN|ENOTFOUND|",
    r"ENETUNREACH|EPIPE)\b|npm error network|socket hang up"
);
/// Liczba prób `npm ci` przy przerwaniu sieci.
pub const PROBY_NPM: i32 = 3;
/// Przerwa przed próbą n (n-1) × tyle sekund.
pub const PRZERWA_NPM_S: f64 = 10.0;
/// Globalny prefix npm procesów Jarva (`npm_config_prefix`) w `<katalog>/npm-prefix`.
pub const PREFIX: &str = "npm-prefix";
/// Programy globalne dla `npx` ze skilli HyperFrames.
pub const GLOBALNE: [&str; 2] = ["hyperframes", "hyperframes-localize-fonts"];
/// Szablon `<prefix>\<program>.cmd` na Windows: `%~dp0` w podprogramie z CALL to katalog skryptu.
pub const CMD_GLOBALNY: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%..\\node_modules\\.bin\\{program}.cmd\" %*\r\n";
/// Stała ścieżka `<program>/node-floty/node_modules` do node_modules bieżącego locka.
pub const ALIAS: &str = "node_modules";
/// Ten kod działa na Windows (`os.name == "nt"`).
pub const WINDOWS: bool = cfg!(windows);
/// `subprocess.CREATE_NO_WINDOW` na Windows, gdzie indziej 0.
pub const BEZ_OKNA: u32 = if WINDOWS { 0x0800_0000 } else { 0 };

static SIEC_NPM: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SIEC_NPM).unwrap());

fn skrot12(suma: &str) -> String {
    suma.chars().take(12).collect()
}

fn bez_crlf(dane: &[u8]) -> Cow<'_, [u8]> {
    if !dane.windows(2).any(|w| w == b"\r\n") {
        return Cow::Borrowed(dane);
    }
    let mut wynik = Vec::with_capacity(dane.len());
    let mut i = 0;
    while i < dane.len() {
        if dane[i] == b'\r' && dane.get(i + 1) == Some(&b'\n') {
            wynik.push(b'\n');
            i += 2;
        } else {
            wynik.push(dane[i]);
            i += 1;
        }
    }
    Cow::Owned(wynik)
}

/// `Path.write_text`/`write_bytes` z zachowaniem praw istniejącego pliku.
fn zapisz_tekst_z_trybem(p: &Path, tekst: &str) -> Result<(), Blad> {
    #[cfg(unix)]
    let tryb = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).ok().map(|m| m.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let tryb = None;
    przenosne::zapisz_tekst(p, tekst, tryb)
}

/// `Path.write_bytes`: nadpisuje plik bez tłumaczenia końców linii.
fn zapisz_bajty(p: &Path, dane: &[u8]) -> Result<(), Blad> {
    fs::write(p, dane).map_err(|e| Blad::systemu(e, p))
}

/// `ignore_errors=True` dotyczy błędów plików, nie sygnału od użytkownika.
fn usun_ignorujac<E>(p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    let mut wynik = Ok(());
    let _ = jarvo_fundament::usun_drzewo(p, jarvo_fundament::Prawa::Zachowaj, &mut || {
        wynik = przerwanie();
        wynik
            .as_ref()
            .map(|_| ())
            .map_err(|_| Blad::bez_sciezki(io::ErrorKind::Interrupted.into()))
    });
    wynik
}

/// sha256 package-lock.json z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę).
pub fn suma_locka(katalog: &Path) -> Result<String, Blad> {
    let p = zlacz(&system::pathlib(katalog.as_os_str()), "package-lock.json");
    let dane = przenosne::czytaj(&p, 1)?;
    Ok(skrot::sha256_hex(&bez_crlf(&dane)))
}

/// `<program>/node-floty/<12 znaków sumy locka>`.
pub fn katalog_wersji(program: &Path, suma: &str) -> PathBuf {
    let program = system::pathlib(program.as_os_str());
    let skrot = skrot12(suma);
    zlacz_wiele(&program, &["node-floty", &skrot])
}

/// Zapisuje tekst tylko wtedy, gdy różni się od obecnego pliku; True = zapisano.
fn zapisz_jesli_inne(p: &Path, tresc: &str) -> Result<bool, Blad> {
    match przenosne::czytaj(p, 1) {
        Ok(stare) if stare == tresc.as_bytes() => return Ok(false),
        Ok(_) => {}
        Err(Blad::System { .. }) => {}
        Err(e) => return Err(e),
    }
    zapisz_tekst_z_trybem(p, tresc)?;
    Ok(true)
}

fn jest_symlinkiem(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

#[cfg(unix)]
fn utworz_symlink_pliku(cel: &str, link: &Path) -> Result<(), Blad> {
    std::os::unix::fs::symlink(cel, link).map_err(|e| Blad::systemu(e, link))
}

#[cfg(windows)]
fn utworz_symlink_pliku(cel: &str, link: &Path) -> Result<(), Blad> {
    std::os::windows::fs::symlink_file(cel, link).map_err(|e| Blad::systemu(e, link))
}

#[cfg(unix)]
fn utworz_symlink_katalogu(cel: &str, link: &Path) -> Result<(), Blad> {
    std::os::unix::fs::symlink(cel, link).map_err(|e| Blad::systemu(e, link))
}

#[cfg(windows)]
fn utworz_symlink_katalogu(cel: &str, link: &Path) -> Result<(), Blad> {
    std::os::windows::fs::symlink_dir(cel, link).map_err(|e| Blad::systemu(e, link))
}

/// `<katalog>/npm-prefix`: globalny bin npm z programami GLOBALNE tej kopii (Windows: `<prefix>\<program>.cmd`
/// z CMD_GLOBALNY i plik bez rozszerzenia, który sprawdza npx; macOS i Linux: `<prefix>/bin/<program>`, dowiązanie
/// względne do node_modules/.bin). True = coś zapisano.
pub fn prefix_npm(katalog: &Path, windows: bool) -> Result<bool, Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    let p = zlacz(&katalog, PREFIX);
    let mut zmiana = false;
    for program in GLOBALNE {
        let nazwa_bin = if windows {
            format!("{program}.cmd")
        } else {
            program.to_owned()
        };
        let bin = zlacz(&zlacz(&zlacz(&katalog, "node_modules"), ".bin"), &nazwa_bin);
        if !bin.exists() {
            continue;
        }
        if windows {
            fs::create_dir_all(&p).map_err(|e| Blad::systemu(e, &p))?;
            let cmd = CMD_GLOBALNY.replace("{program}", program);
            zmiana |= zapisz_jesli_inne(&zlacz(&p, &format!("{program}.cmd")), &cmd)?;
            let skrypt = format!("#!/bin/sh\nexec \"$(dirname \"$0\")/../node_modules/.bin/{program}\" \"$@\"\n");
            zmiana |= zapisz_jesli_inne(&zlacz(&p, program), &skrypt)?;
            continue;
        }
        let bin_dir = zlacz(&p, "bin");
        fs::create_dir_all(&bin_dir).map_err(|e| Blad::systemu(e, &bin_dir))?;
        let cel = zlacz(&bin_dir, program);
        let wskazanie = format!("../../node_modules/.bin/{program}");
        if jest_symlinkiem(&cel) {
            let obecne = fs::read_link(&cel).map_err(|e| Blad::systemu(e, &cel))?;
            if obecne.as_path() == Path::new(&wskazanie) {
                continue;
            }
        }
        if jest_symlinkiem(&cel) || cel.exists() {
            przenosne::usun_plik(&cel).map_err(|e| Blad::systemu(e, &cel))?;
        }
        utworz_symlink_pliku(&wskazanie, &cel)?;
        zmiana = true;
    }
    Ok(zmiana)
}

fn samefile(a: &Path, b: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ma = fs::metadata(a)?;
        let mb = fs::metadata(b)?;
        Ok(ma.dev() == mb.dev() && ma.ino() == mb.ino())
    }
    #[cfg(not(unix))]
    {
        Ok(fs::canonicalize(a)? == fs::canonicalize(b)?)
    }
}

/// `<program>/node-floty/node_modules` → `<katalog>/node_modules` (katalog wersji bieżącego locka): Windows
/// junction (bez uprawnień administratora), macOS i Linux dowiązanie względne. Stary alias (inny lock, wiszący)
/// zastępuje; zwykłego katalogu z plikami nie rusza (BladNodeFloty). True = coś zmieniono.
pub fn alias_biezacy(katalog: &Path) -> Result<bool, Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    let link = zlacz(&rodzic_pathlib(&katalog), ALIAS);
    let cel = zlacz(&katalog, "node_modules");
    if przenosne::jest_dowiazaniem(&link) {
        if samefile(&link, &cel).unwrap_or(false) {
            return Ok(false);
        }
        if WINDOWS {
            fs::remove_dir(&link).map_err(|e| Blad::systemu(e, &link))?;
        } else {
            przenosne::usun_plik(&link).map_err(|e| Blad::systemu(e, &link))?;
        }
    } else if fs::symlink_metadata(&link).is_ok() {
        return Err(Blad::komunikat(
            Rodzaj::NodeFloty,
            format!(
                "{} jest zwykłym katalogiem, a nie dowiązaniem do narzędzi npm floty: usuń go i uruchom instalację \
                 jeszcze raz",
                tekst_sciezki(&link)
            ),
        ));
    }
    if WINDOWS {
        #[cfg(windows)]
        jarvo_fundament::system::windows::utworz_junction(&cel, &link).map_err(|e| Blad::systemu(e, &link))?;
    } else {
        let wskazanie = format!("{}/node_modules", nazwa_path(&katalog));
        utworz_symlink_katalogu(&wskazanie, &link)?;
    }
    Ok(true)
}

fn ustaw_w_mapie(mapa: &mut Map<String, Value>, klucz: &str, wartosc: impl Into<String>) {
    mapa.insert(klucz.to_owned(), Value::String(wartosc.into()));
}

/// Wpis narzedzia.json dla gotowego katalogu (bez sprawdzania dysku); `cache` = `<root>/cache`, `stan` = katalog
/// stanu instalacji.
pub fn wpis(katalog: &Path, suma: &str, bin_ffmpeg: &[PathBuf], cache: Option<&Path>, stan: Option<&Path>) -> Value {
    let katalog = system::pathlib(katalog.as_os_str());
    let nm = zlacz(&katalog, "node_modules");
    let mut env = Map::new();
    ustaw_w_mapie(&mut env, "NODE_PATH", tekst_sciezki(&nm));
    ustaw_w_mapie(&mut env, "HYPERFRAMES_NO_TELEMETRY", "1");
    ustaw_w_mapie(&mut env, "HYPERFRAMES_NO_UPDATE_CHECK", "1");
    ustaw_w_mapie(&mut env, "HYPERFRAMES_NO_AUTO_INSTALL", "1");
    ustaw_w_mapie(&mut env, "PRODUCER_FORCE_SCREENSHOT", "true");
    ustaw_w_mapie(&mut env, "npm_config_prefix", tekst_sciezki(&zlacz(&katalog, PREFIX)));
    if WINDOWS || system::SYS_PLATFORM == "darwin" {
        ustaw_w_mapie(&mut env, "HYPERFRAMES_RENDER_DETACHED", "1");
    }
    let rozsz = if WINDOWS { ".exe" } else { "" };
    let katalogi: Vec<PathBuf> = bin_ffmpeg.iter().map(|k| system::pathlib(k.as_os_str())).collect();
    for (program, zmienna) in [
        ("ffmpeg", "HYPERFRAMES_FFMPEG_PATH"),
        ("ffprobe", "HYPERFRAMES_FFPROBE_PATH"),
    ] {
        let nazwa = format!("{program}{rozsz}");
        if let Some(p) = katalogi.iter().map(|k| zlacz(k, &nazwa)).find(|p| p.is_file()) {
            ustaw_w_mapie(&mut env, zmienna, tekst_sciezki(&p));
        }
    }
    if let Some(cache) = cache {
        let cache = system::pathlib(cache.as_os_str());
        ustaw_w_mapie(
            &mut env,
            "HYPERFRAMES_EXTRACT_CACHE_DIR",
            tekst_sciezki(&zlacz(&cache, "hyperframes")),
        );
        ustaw_w_mapie(
            &mut env,
            "HYPERFRAMES_CACHE_DIR",
            tekst_sciezki(&zlacz(&cache, "hyperframes-cache")),
        );
    }
    if let Some(stan) = stan {
        let stan = system::pathlib(stan.as_os_str());
        ustaw_w_mapie(
            &mut env,
            "HYPERFRAMES_CONFIG_DIR",
            tekst_sciezki(&zlacz(&stan, "hyperframes")),
        );
    }
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), Value::String(skrot12(suma)));
    mapa.insert("katalog".to_owned(), Value::String(tekst_sciezki(&katalog)));
    mapa.insert(
        "bin".to_owned(),
        Value::Array(vec![Value::String(tekst_sciezki(&zlacz(&nm, ".bin")))]),
    );
    mapa.insert("env".to_owned(), Value::Object(env));
    Value::Object(mapa)
}

/// Znacznik z tą samą sumą locka i paczki z SPRAWDZ na dysku.
pub fn gotowy(katalog: &Path, suma: &str) -> Result<bool, Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    let znacznik = zlacz(&katalog, ZNACZNIK);
    match przenosne::czytaj_tekst(&znacznik, Kodowanie::Utf8, 1) {
        Ok(tekst) => {
            if system::py_strip(&tekst) != suma {
                return Ok(false);
            }
        }
        Err(Blad::System { .. }) => return Ok(false),
        Err(e) => return Err(e),
    }
    let nm = zlacz(&katalog, "node_modules");
    Ok(SPRAWDZ.iter().all(|p| zlacz(&zlacz(&nm, p), "package.json").is_file()))
}

fn ustaw_env(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

fn env_npm_pary(
    npm: &Path,
    cache: &Path,
    katalog: &Path,
    baza: &[(String, String)],
) -> Result<Vec<(String, String)>, Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    let mut puste = Vec::with_capacity(2);
    for nazwa in [".npmrc-uzytkownika", ".npmrc-globalny"] {
        let p = zlacz(&katalog, nazwa);
        zapisz_tekst_z_trybem(&p, "")?;
        puste.push(tekst_sciezki(&p));
    }
    let mut env: Vec<(String, String)> = baza
        .iter()
        .filter(|(k, _)| !k.to_lowercase().starts_with("npm_config_") && k.to_uppercase() != "NODE_ENV")
        .cloned()
        .collect();
    let cache = system::pathlib(cache.as_os_str());
    ustaw_env(&mut env, "npm_config_cache", &tekst_sciezki(&cache));
    ustaw_env(&mut env, "npm_config_userconfig", &puste[0]);
    ustaw_env(&mut env, "npm_config_globalconfig", &puste[1]);
    ustaw_env(&mut env, "npm_config_update_notifier", "false");
    ustaw_env(&mut env, "npm_config_fund", "false");
    ustaw_env(&mut env, "npm_config_audit", "false");
    ustaw_env(&mut env, "PUPPETEER_SKIP_DOWNLOAD", "1");
    ustaw_env(&mut env, "PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD", "1");
    let klucz = env
        .iter()
        .map(|(k, _)| k)
        .find(|k| k.to_uppercase() == "PATH")
        .cloned()
        .unwrap_or_else(|| "PATH".to_owned());
    let stare = env.iter().find(|(k, _)| k == &klucz).map_or("", |(_, v)| v.as_str());
    let rodzic = rodzic_pathlib(&system::pathlib(npm.as_os_str()));
    let rodzic = tekst_sciezki(&rodzic);
    let sep = if WINDOWS { ';' } else { ':' };
    let polaczone = format!("{rodzic}{sep}{stare}");
    let nowa = polaczone.trim_end_matches(sep).to_owned();
    ustaw_env(&mut env, &klucz, &nowa);
    Ok(env)
}

/// npm bez konfiguracji właściciela (~/.npmrc i globalny npmrc zastępują puste pliki w `katalog`), bez pytania
/// o nowszego npm, z cache Jarva; node obok npm na początku PATH (na POSIX npm to skrypt `#!/usr/bin/env node`).
pub fn env_npm(npm: &Path, cache: &Path, katalog: &Path, baza: &[(String, String)]) -> Result<Value, Blad> {
    let pary = env_npm_pary(npm, cache, katalog, baza)?;
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k, Value::String(v));
    }
    Ok(Value::Object(mapa))
}

/// Sen przerywalny: błąd `przerwanie` wraca bez tłumaczenia, reszta jak `fundament::sen_z_przerwaniem`.
fn sen_z_przerwaniem<E: From<Blad>>(sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    if sekundy < 0.0 {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "sleep length must be non-negative",
        )));
    }
    if sekundy.is_nan() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Invalid value NaN (not a number)",
        )));
    }
    let mut blad: Option<E> = None;
    let wynik = jarvo_fundament::sen_z_przerwaniem(sekundy, &mut || match przerwanie() {
        Ok(()) => Ok(()),
        Err(e) => {
            blad = Some(e);
            Err(io::ErrorKind::Interrupted.into())
        }
    });
    if let Some(e) = blad {
        return Err(e);
    }
    wynik.map_err(E::from)
}

/// Dane jednej instalacji npm narzędzi floty.
#[derive(Debug)]
pub struct Instalacja<'a> {
    /// Katalog `infra/node` tej wersji kodu (sąsiad package.json i package-lock.json).
    pub tu: &'a Path,
    /// Katalog `<program>` instalacji Jarva.
    pub program: &'a Path,
    /// Ścieżka npm z Node z manifestu.
    pub npm: &'a Path,
    /// `str(npm)` z Pythona, wstawiane w polecenie i komunikaty.
    pub npm_tekst: &'a str,
    /// Katalog `<root>/cache`.
    pub cache: &'a Path,
    /// Katalog stanu instalacji (opcjonalnie).
    pub stan: Option<&'a Path>,
    /// Katalogi bin z ffmpeg/ffprobe z manifestu.
    pub bin_ffmpeg: &'a [PathBuf],
    /// Przerwa przed kolejną próbą `npm ci` w sekundach (`PRZERWA_NPM_S`).
    pub przerwa_npm_s: f64,
}

/// npm ci z locka tej wersji do `<program>/node-floty/<skrót>`; (wpis narzedzia.json, czy coś zainstalowano).
/// `log` i `przerwanie` mogą przerwać pracę; przy błędzie niepełny katalog `.new` znika.
pub fn zainstaluj_z_przerwaniem<E: From<Blad>>(
    dane: &Instalacja<'_>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    srodowisko: &mut dyn FnMut() -> Result<Vec<(String, String)>, E>,
) -> Result<(Value, bool), E> {
    let tu = system::pathlib(dane.tu.as_os_str());
    for plik in PLIKI {
        let p = zlacz(&tu, plik);
        if !p.is_file() {
            return Err(E::from(Blad::komunikat(
                Rodzaj::NodeFloty,
                format!("brak {} w kodzie Jarva", tekst_sciezki(&p)),
            )));
        }
    }
    let suma = suma_locka(&tu)?;
    let program = system::pathlib(dane.program.as_os_str());
    let cache = system::pathlib(dane.cache.as_os_str());
    let stan = dane.stan.map(|s| system::pathlib(s.as_os_str()));
    let npm = system::pathlib(dane.npm.as_os_str());
    let katalog = katalog_wersji(&program, &suma);
    if gotowy(&katalog, &suma)? {
        let zmiana = prefix_npm(&katalog, WINDOWS)?;
        let spis = wpis(&katalog, &suma, dane.bin_ffmpeg, Some(&cache), stan.as_deref());
        let alias = alias_biezacy(&katalog)?;
        return Ok((spis, alias || zmiana));
    }
    let nowy = z_nazwa(&katalog, &format!("{}.new", nazwa_path(&katalog)))?;
    if nowy.exists() {
        usun_ignorujac(&nowy, przerwanie)?;
    }
    fs::create_dir_all(&nowy).map_err(|e| Blad::systemu(e, &nowy))?;
    let wynik_wewnatrz: Result<(), E> = (|| {
        for plik in PLIKI {
            let zrodlo = zlacz(&tu, plik);
            let dane_pliku = przenosne::czytaj(&zrodlo, 1)?;
            let znormalizowane = bez_crlf(&dane_pliku);
            let cel = zlacz(&nowy, plik);
            zapisz_bajty(&cel, znormalizowane.as_ref())?;
        }
        let npm_cache = zlacz(&cache, CACHE_NPM);
        fs::create_dir_all(&npm_cache).map_err(|e| Blad::systemu(e, &npm_cache))?;
        log(&format!(
            "narzędzia npm floty: npm ci z package-lock.json ({}, bez skryptów instalacyjnych)…",
            skrot12(&suma)
        ))?;
        let mut ostatni_kod = 0;
        let mut ostatnie_stdout = String::new();
        let mut ostatnie_stderr = String::new();
        for proba in 1..=PROBY_NPM {
            let baza = srodowisko()?;
            let env_pary = env_npm_pary(&npm, &npm_cache, &nowy, &baza)?;
            let mut cmd = Command::new(dane.npm_tekst);
            cmd.args([
                "ci",
                "--ignore-scripts",
                "--omit=dev",
                "--no-audit",
                "--no-fund",
                "--loglevel=error",
            ]);
            cmd.current_dir(&nowy).env_clear();
            cmd.envs(env_pary.iter().map(|(k, v)| (k, v)));
            let wynik_procesu: io::Result<Option<std::process::Output>> = proces::wynik(
                &mut cmd,
                Duration::from_secs(1800),
                false,
                None,
                &mut *przerwanie,
                &mut proces::spij,
            )?;
            let wyjscie = match wynik_procesu {
                Ok(Some(w)) => w,
                Ok(None) => {
                    return Err(E::from(Blad::komunikat(
                        Rodzaj::NodeFloty,
                        format!(
                            "npm ci w {} trwał ponad 30 min (wolna albo przerwana sieć)",
                            tekst_sciezki(&nowy)
                        ),
                    )));
                }
                Err(e) => {
                    let opis = e
                        .raw_os_error()
                        .map(system::opis_bledu)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| e.to_string());
                    return Err(E::from(Blad::komunikat(
                        Rodzaj::NodeFloty,
                        format!("nie uruchomię {} ({opis})", dane.npm_tekst),
                    )));
                }
            };
            ostatni_kod = proces::kod(wyjscie.status);
            ostatnie_stdout = proces::tekst(&wyjscie.stdout);
            ostatnie_stderr = proces::tekst(&wyjscie.stderr);
            let wyjscie_tekst = format!("{ostatnie_stderr}{ostatnie_stdout}");
            if ostatni_kod == 0 || proba == PROBY_NPM || !SIEC_NPM.is_match(&wyjscie_tekst) {
                break;
            }
            log(&format!(
                "narzędzia npm floty: npm ci przerwany przez sieć, próba {} z {PROBY_NPM} za {:.0} s…",
                proba + 1,
                dane.przerwa_npm_s * proba as f64
            ))?;
            sen_z_przerwaniem(dane.przerwa_npm_s * proba as f64, &mut *przerwanie)?;
        }
        if ostatni_kod != 0 {
            let zrodlo_ogon = if !ostatnie_stderr.is_empty() {
                ostatnie_stderr.as_str()
            } else if !ostatnie_stdout.is_empty() {
                ostatnie_stdout.as_str()
            } else {
                ""
            };
            let linie = linie_pythona(system::py_strip(zrodlo_ogon));
            let start = linie.len().saturating_sub(8);
            let ogon = linie[start..]
                .iter()
                .map(|x| format!("    {x}"))
                .collect::<Vec<_>>()
                .join("\n");
            return Err(E::from(Blad::komunikat(
                Rodzaj::NodeFloty,
                format!(
                    "npm ci w {} nie przeszedł (kod {ostatni_kod}):\n{ogon}",
                    tekst_sciezki(&nowy)
                ),
            )));
        }
        let nm = zlacz(&nowy, "node_modules");
        let brak: Vec<&str> = SPRAWDZ
            .iter()
            .copied()
            .filter(|p| !zlacz(&zlacz(&nm, p), "package.json").is_file())
            .collect();
        if !brak.is_empty() {
            return Err(E::from(Blad::komunikat(
                Rodzaj::NodeFloty,
                format!("po npm ci brak paczek: {}", brak.join(", ")),
            )));
        }
        for plik in [".npmrc-uzytkownika", ".npmrc-globalny"] {
            let p = zlacz(&nowy, plik);
            match przenosne::usun_plik(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(E::from(Blad::systemu(e, &p))),
            }
        }
        prefix_npm(&nowy, WINDOWS)?;
        zapisz_tekst_z_trybem(&zlacz(&nowy, ZNACZNIK), &format!("{suma}\n"))?;
        Ok(())
    })();
    if let Err(e) = wynik_wewnatrz {
        // Po przerwaniu dokończ sprzątanie bez ponownego zgłaszania tego samego sygnału.
        let _ = jarvo_fundament::usun_drzewo::<Blad>(&nowy, jarvo_fundament::Prawa::Zachowaj, &mut || Ok(()));
        return Err(e);
    }
    if katalog.exists() {
        usun_ignorujac(&katalog, przerwanie)?;
    }
    przenosne::zamien(&nowy, &katalog).map_err(|e| Blad::systemu2(e, &nowy, &katalog))?;
    alias_biezacy(&katalog)?;
    let spis = wpis(&katalog, &suma, dane.bin_ffmpeg, Some(&cache), stan.as_deref());
    Ok((spis, true))
}

/// Wynik `main`: kod zwracany albo `SystemExit` z argparse (pomoc i błąd argumentów).
#[derive(Debug, PartialEq, Eq)]
pub enum WynikMain {
    /// Zwykły kod wyjścia z `main`.
    Kod(i32),
    /// `argparse` skończył przez `SystemExit(kod)` po wypisaniu pomocy albo błędu.
    SystemExit(i32),
}

/// Błąd `main`, który łapie `except (BladNodeFloty, OSError, subprocess.SubprocessError)`.
pub trait BladMain: From<Blad> {
    /// Tekst błędu do wypisania jako `node_floty: {tekst}` i kod 1; `None` znaczy, że wyjątek idzie dalej.
    fn blad_do_wypisania(&self) -> Option<String>;
}

impl BladMain for Blad {
    fn blad_do_wypisania(&self) -> Option<String> {
        match self {
            Blad::System { .. } => Some(self.to_string()),
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::NodeFloty | Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => {
                    Some(self.to_string())
                }
                _ => None,
            },
            Blad::Utf8 { .. } | Blad::Json { .. } => None,
        }
    }
}

/// Dane wywołania `main` (argumenty, nazwa programu, katalog infra/node, otoczenie i przerwa npm).
#[derive(Debug)]
pub struct MainDane<'a> {
    /// Argumenty polecenia bez nazwy programu.
    pub argv: &'a [String],
    /// Nazwa programu w komunikatach argparse (`os.path.basename(sys.argv[0])`).
    pub prog: &'a str,
    /// Katalog `infra/node` tej wersji kodu.
    pub tu: &'a Path,
    /// Przerwa przed kolejną próbą `npm ci` w sekundach.
    pub przerwa_npm_s: f64,
}

#[derive(Debug, Default)]
struct Argumenty {
    program: Option<String>,
    npm: Option<String>,
    cache: Option<String>,
    stan: Option<String>,
    ffmpeg: Vec<String>,
}

#[derive(Debug)]
enum WynikParsowania {
    Argumenty(Argumenty),
    Pomoc,
    Blad(String),
}

const OPCJE: [&str; 5] = ["--help", "--npm", "--cache", "--stan", "--ffmpeg"];

enum Dopasowanie {
    Brak,
    Jedno(&'static str),
    Niejednoznaczne(Vec<&'static str>),
}

fn dopasuj_dluga(nazwa: &str) -> Dopasowanie {
    if let Some(dokladna) = OPCJE.iter().copied().find(|o| *o == nazwa) {
        return Dopasowanie::Jedno(dokladna);
    }
    let pasujace: Vec<&'static str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
    match pasujace.len() {
        0 => Dopasowanie::Brak,
        1 => Dopasowanie::Jedno(pasujace[0]),
        _ => Dopasowanie::Niejednoznaczne(pasujace),
    }
}

fn jest_liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((przed, po)) = reszta.split_once('.') {
        return przed.bytes().all(|b| b.is_ascii_digit()) && !po.is_empty() && po.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1 && !jest_liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String]) -> WynikParsowania {
    let mut a = Argumenty::default();
    let mut ekstra: Vec<String> = Vec::new();
    let mut tylko_pozycyjne = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !tylko_pozycyjne && token == "--" {
            tylko_pozycyjne = true;
            i += 1;
            continue;
        }
        if !tylko_pozycyjne && token.starts_with("--") && token.len() > 2 {
            let (nazwa, jawna) = match token.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (token.as_str(), None),
            };
            let kanoniczna = match dopasuj_dluga(nazwa) {
                Dopasowanie::Brak => {
                    ekstra.push(token.clone());
                    i += 1;
                    continue;
                }
                Dopasowanie::Niejednoznaczne(pasujace) => {
                    return WynikParsowania::Blad(format!(
                        "ambiguous option: {token} could match {}",
                        pasujace.join(", ")
                    ));
                }
                Dopasowanie::Jedno(kanoniczna) => kanoniczna,
            };
            if kanoniczna == "--help" {
                if let Some(w) = jawna {
                    return WynikParsowania::Blad(format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(w)
                    ));
                }
                return WynikParsowania::Pomoc;
            }
            let wartosc = if let Some(w) = jawna {
                w.to_owned()
            } else {
                let Some(nastepny) = argv.get(i + 1) else {
                    return WynikParsowania::Blad(format!("argument {kanoniczna}: expected one argument"));
                };
                if wyglada_na_opcje(nastepny) {
                    return WynikParsowania::Blad(format!("argument {kanoniczna}: expected one argument"));
                }
                i += 1;
                nastepny.clone()
            };
            match kanoniczna {
                "--npm" => a.npm = Some(wartosc),
                "--cache" => a.cache = Some(wartosc),
                "--stan" => a.stan = Some(wartosc),
                "--ffmpeg" => a.ffmpeg.push(wartosc),
                _ => {}
            }
            i += 1;
            continue;
        }
        if !tylko_pozycyjne
            && token.starts_with('-')
            && !token.starts_with("--")
            && token.len() > 1
            && !jest_liczba_ujemna(token)
        {
            if token == "-h" {
                return WynikParsowania::Pomoc;
            }
            if let Some(mut rest) = token.strip_prefix("-h") {
                if let Some(w) = rest.strip_prefix('=') {
                    return WynikParsowania::Blad(format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(w)
                    ));
                }
                while let Some(r) = rest.strip_prefix('h') {
                    rest = r;
                }
                if let Some(w) = rest.strip_prefix('=') {
                    return WynikParsowania::Blad(format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(w)
                    ));
                }
                if rest.starts_with('-') {
                    return WynikParsowania::Blad(format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(rest)
                    ));
                }
                return WynikParsowania::Pomoc;
            }
            ekstra.push(token.clone());
            i += 1;
            continue;
        }
        if a.program.is_none() {
            a.program = Some(token.clone());
        } else {
            ekstra.push(token.clone());
        }
        i += 1;
    }
    let mut brak = Vec::new();
    if a.program.is_none() {
        brak.push("program");
    }
    if a.npm.is_none() {
        brak.push("--npm");
    }
    if a.cache.is_none() {
        brak.push("--cache");
    }
    if !brak.is_empty() {
        return WynikParsowania::Blad(format!("the following arguments are required: {}", brak.join(", ")));
    }
    if !ekstra.is_empty() {
        return WynikParsowania::Blad(format!("unrecognized arguments: {}", ekstra.join(" ")));
    }
    WynikParsowania::Argumenty(a)
}

const AKCJE_POZYCYJNE: [(&str, &str); 1] = [("program", "katalog <program> instalacji Jarva")];
const AKCJE_OPCYJNE: [(&str, &str); 5] = [
    ("-h, --help", "show this help message and exit"),
    ("--npm NPM", "npm z Node z manifestu (Windows: npm.cmd)"),
    (
        "--cache CACHE",
        "cache Jarva (<root>/cache: paczki npm w npm-floty/, HyperFrames w hyperframes/ i hyperframes-cache/)",
    ),
    (
        "--stan STAN",
        "katalog stanu instalacji (ustawienia HyperFrames w hyperframes/)",
    ),
    (
        "--ffmpeg FFMPEG",
        "katalog bin z ffmpeg albo ffprobe z manifestu (HYPERFRAMES_FFMPEG_PATH, _FFPROBE_PATH)",
    ),
];

fn szerokosc_pomocy() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|k| *k > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2)
}

fn zawin(tekst: &str, width: usize, pierwsze: &str, kolejne: &str) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = String::new();
    let mut indent = pierwsze;
    for slowo in tekst.split_ascii_whitespace() {
        let dlugosc = linia.chars().count();
        let slowo_len = slowo.chars().count();
        if linia.is_empty() {
            linia.push_str(indent);
            linia.push_str(slowo);
        } else if dlugosc + 1 + slowo_len <= width {
            linia.push(' ');
            linia.push_str(slowo);
        } else {
            linie.push(std::mem::take(&mut linia));
            indent = kolejne;
            linia.push_str(indent);
            linia.push_str(slowo);
        }
    }
    if !linia.is_empty() {
        linie.push(linia);
    }
    linie
}

fn linie_uzycia(parts: &[&str], indent: &str, prefix: Option<&str>, width: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia: Vec<&str> = Vec::new();
    let indent_len = indent.chars().count();
    let mut line_len = match prefix {
        Some(p) => p.chars().count().saturating_sub(1),
        None => indent_len.saturating_sub(1),
    };
    for &part in parts {
        let part_len = part.chars().count();
        if line_len + 1 + part_len > width && !linia.is_empty() {
            linie.push(format!("{indent}{}", linia.join(" ")));
            linia.clear();
            line_len = indent_len.saturating_sub(1);
        }
        linia.push(part);
        line_len += part_len + 1;
    }
    if !linia.is_empty() {
        linie.push(format!("{indent}{}", linia.join(" ")));
    }
    if prefix.is_some()
        && let Some(pierwsza) = linie.first_mut()
    {
        *pierwsza = pierwsza.chars().skip(indent_len).collect();
    }
    linie
}

fn formatuj_uzycie(prog: &str, width: usize) -> String {
    let prefix = "usage: ";
    let opt_parts = [
        "[-h]",
        "--npm NPM",
        "--cache CACHE",
        "[--stan STAN]",
        "[--ffmpeg FFMPEG]",
    ];
    let pos_parts = ["program"];
    let mut parts: Vec<&str> = opt_parts.to_vec();
    parts.extend(pos_parts);
    let pelne = format!("{prog} {}", parts.join(" "));
    let prefix_len = prefix.chars().count();
    if prefix_len + pelne.chars().count() <= width {
        return format!("{prefix}{pelne}");
    }
    let prog_len = prog.chars().count();
    let linie = if (prefix_len + prog_len) as f64 <= 0.75 * (width as f64) {
        let indent = " ".repeat(prefix_len + prog_len + 1);
        let mut pierwsze_parts: Vec<&str> = vec![prog];
        pierwsze_parts.extend_from_slice(&opt_parts);
        let mut linie = linie_uzycia(&pierwsze_parts, &indent, Some(prefix), width);
        linie.extend(linie_uzycia(&pos_parts, &indent, None, width));
        linie
    } else {
        let indent = " ".repeat(prefix_len);
        let mut linie = linie_uzycia(&parts, &indent, None, width);
        if linie.len() > 1 {
            linie = linie_uzycia(&opt_parts, &indent, None, width);
            linie.extend(linie_uzycia(&pos_parts, &indent, None, width));
        }
        linie.insert(0, prog.to_owned());
        linie
    };
    let usage = linie.join("\n");
    let usage = usage.strip_prefix(prog).unwrap_or(&usage);
    format!("{prefix}{prog}{usage}")
}

fn linie_akcji(akcje: &[(&str, &str)], width: usize, action_max_length: usize) -> Vec<String> {
    let max_help_position = std::cmp::min(24, width.saturating_sub(20).max(4));
    let help_position = std::cmp::min(action_max_length + 2, max_help_position);
    let help_width = width.saturating_sub(help_position).max(11);
    let action_width = help_position.saturating_sub(4);
    let mut wynik = Vec::new();
    for (naglowek, pomoc) in akcje {
        let dlugosc = naglowek.chars().count();
        let linie = zawin(pomoc, help_width, "", "");
        if dlugosc <= action_width {
            let odstep = action_width - dlugosc + 2;
            let pierwsza = linie.first().map_or("", String::as_str);
            wynik.push(format!("  {naglowek}{}{pierwsza}", " ".repeat(odstep)));
            for linia in linie.iter().skip(1) {
                wynik.push(format!("{}{linia}", " ".repeat(help_position)));
            }
        } else {
            wynik.push(format!("  {naglowek}"));
            for linia in &linie {
                wynik.push(format!("{}{linia}", " ".repeat(help_position)));
            }
        }
    }
    wynik
}

fn tekst_pomocy(prog: &str, width: usize) -> String {
    let action_max_length = AKCJE_POZYCYJNE
        .iter()
        .chain(AKCJE_OPCYJNE.iter())
        .map(|(h, _)| h.chars().count() + 2)
        .max()
        .unwrap_or(0);
    let mut czesci = Vec::new();
    czesci.push(formatuj_uzycie(prog, width));
    czesci.push(String::new());
    czesci.extend(zawin(OPIS, width, "", ""));
    czesci.push(String::new());
    czesci.push("positional arguments:".to_owned());
    czesci.extend(linie_akcji(&AKCJE_POZYCYJNE, width, action_max_length));
    czesci.push(String::new());
    czesci.push("options:".to_owned());
    czesci.extend(linie_akcji(&AKCJE_OPCYJNE, width, action_max_length));
    czesci.join("\n")
}

/// `main`: `python -I node_floty.py <program> --npm <npm> --cache <root>/cache [--stan <stan>] [--ffmpeg <katalog>]`.
pub fn main<E: BladMain>(
    dane: &MainDane<'_>,
    wypisz: &mut dyn FnMut(&str, bool) -> Result<(), E>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
    srodowisko: &mut dyn FnMut() -> Result<Vec<(String, String)>, E>,
) -> Result<WynikMain, E> {
    let szerokosc = szerokosc_pomocy();
    let argumenty = match parsuj_argumenty(dane.argv) {
        WynikParsowania::Pomoc => {
            wypisz(&tekst_pomocy(dane.prog, szerokosc), false)?;
            return Ok(WynikMain::SystemExit(0));
        }
        WynikParsowania::Blad(wiadomosc) => {
            wypisz(&formatuj_uzycie(dane.prog, szerokosc), true)?;
            wypisz(&format!("{}: error: {wiadomosc}", dane.prog), true)?;
            return Ok(WynikMain::SystemExit(2));
        }
        WynikParsowania::Argumenty(a) => a,
    };
    let program = PathBuf::from(argumenty.program.unwrap_or_default());
    let npm_tekst = argumenty.npm.unwrap_or_default();
    let npm = PathBuf::from(&npm_tekst);
    let cache = PathBuf::from(argumenty.cache.unwrap_or_default());
    let stan = argumenty.stan.filter(|s| !s.is_empty()).map(PathBuf::from);
    let bin_ffmpeg: Vec<PathBuf> = argumenty.ffmpeg.iter().map(PathBuf::from).collect();
    let instalacja = Instalacja {
        tu: dane.tu,
        program: &program,
        npm: &npm,
        npm_tekst: &npm_tekst,
        cache: &cache,
        stan: stan.as_deref(),
        bin_ffmpeg: &bin_ffmpeg,
        przerwa_npm_s: dane.przerwa_npm_s,
    };
    match zainstaluj_z_przerwaniem(&instalacja, log, przerwanie, srodowisko) {
        Ok((spis, zmiana)) => {
            let mut mapa = Map::new();
            mapa.insert("zmiana".to_owned(), Value::Bool(zmiana));
            mapa.insert("wpis".to_owned(), spis);
            wypisz(&dumps(&Value::Object(mapa), false, false, Some(2)), false)?;
            Ok(WynikMain::Kod(0))
        }
        Err(e) => {
            if let Some(tekst) = e.blad_do_wypisania() {
                wypisz(&format!("node_floty: {tekst}"), true)?;
                Ok(WynikMain::Kod(1))
            } else {
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::skrot::sha256_hex;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn suma_locka_liczy_z_lf_i_zwraca_blad_systemu() {
        let t = Katalog::nowy();
        let k = t.sciezka();
        fs::write(k.join("package-lock.json"), b"{\r\n  \"a\": 1\r\n}\r\n").unwrap();
        assert_eq!(suma_locka(k).unwrap(), sha256_hex(b"{\n  \"a\": 1\n}\n"));
        let blad = suma_locka(&k.join("brak")).unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn katalog_wersji_skraca_sumy_do_dwunastu_znakow() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("program");
        assert_eq!(
            katalog_wersji(&p, "0123456789abcdef"),
            p.join("node-floty").join("0123456789ab")
        );
        assert_eq!(katalog_wersji(&p, "krótka"), p.join("node-floty").join("krótka"));
    }

    #[test]
    fn wpis_ma_kolejnosc_kluczy_i_wybiera_ffmpeg_ffprobe() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("wersja");
        let brak = t.sciezka().join("brak");
        let ff = t.sciezka().join("ffmpeg");
        fs::create_dir_all(&ff).unwrap();
        let rozsz = if WINDOWS { ".exe" } else { "" };
        fs::write(ff.join(format!("ffmpeg{rozsz}")), b"").unwrap();
        fs::write(ff.join(format!("ffprobe{rozsz}")), b"").unwrap();
        let cache = t.sciezka().join("cache");
        let stan = t.sciezka().join("stan");
        let w = wpis(&k, "0123456789abcdef", &[brak, ff.clone()], Some(&cache), Some(&stan));
        let obiekt = w.as_object().unwrap();
        let klucze: Vec<&str> = obiekt.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["wersja", "katalog", "bin", "env"]);
        assert_eq!(obiekt["wersja"], Value::String("0123456789ab".to_owned()));
        let env = obiekt["env"].as_object().unwrap();
        let klucze_env: Vec<&str> = env.keys().map(String::as_str).collect();
        let mut oczekiwane = vec![
            "NODE_PATH",
            "HYPERFRAMES_NO_TELEMETRY",
            "HYPERFRAMES_NO_UPDATE_CHECK",
            "HYPERFRAMES_NO_AUTO_INSTALL",
            "PRODUCER_FORCE_SCREENSHOT",
            "npm_config_prefix",
        ];
        if WINDOWS || system::SYS_PLATFORM == "darwin" {
            oczekiwane.push("HYPERFRAMES_RENDER_DETACHED");
        }
        oczekiwane.extend([
            "HYPERFRAMES_FFMPEG_PATH",
            "HYPERFRAMES_FFPROBE_PATH",
            "HYPERFRAMES_EXTRACT_CACHE_DIR",
            "HYPERFRAMES_CACHE_DIR",
            "HYPERFRAMES_CONFIG_DIR",
        ]);
        assert_eq!(klucze_env, oczekiwane);
        let ff_p = system::pathlib(ff.as_os_str());
        assert_eq!(
            env["HYPERFRAMES_FFMPEG_PATH"],
            Value::String(tekst_sciezki(&zlacz(&ff_p, &format!("ffmpeg{rozsz}"))))
        );
        assert_eq!(
            env["HYPERFRAMES_FFPROBE_PATH"],
            Value::String(tekst_sciezki(&zlacz(&ff_p, &format!("ffprobe{rozsz}"))))
        );
        let cache_p = system::pathlib(cache.as_os_str());
        assert_eq!(
            env["HYPERFRAMES_EXTRACT_CACHE_DIR"],
            Value::String(tekst_sciezki(&zlacz(&cache_p, "hyperframes")))
        );
        assert_eq!(
            env["HYPERFRAMES_CACHE_DIR"],
            Value::String(tekst_sciezki(&zlacz(&cache_p, "hyperframes-cache")))
        );
        let stan_p = system::pathlib(stan.as_os_str());
        assert_eq!(
            env["HYPERFRAMES_CONFIG_DIR"],
            Value::String(tekst_sciezki(&zlacz(&stan_p, "hyperframes")))
        );
        let bez = wpis(&k, "0123456789abcdef", &[], None, None);
        let env_bez = bez["env"].as_object().unwrap();
        assert!(!env_bez.contains_key("HYPERFRAMES_FFMPEG_PATH"));
        assert!(!env_bez.contains_key("HYPERFRAMES_CACHE_DIR"));
        assert!(!env_bez.contains_key("HYPERFRAMES_CONFIG_DIR"));
    }

    #[test]
    fn gotowy_wymaga_znacznika_i_paczek() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("kat");
        fs::create_dir_all(k.join("node_modules")).unwrap();
        fs::write(k.join(ZNACZNIK), "  suma\n").unwrap();
        assert!(!gotowy(&k, "suma").unwrap());
        for p in SPRAWDZ {
            let d = k.join("node_modules").join(p);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("package.json"), b"{}").unwrap();
        }
        assert!(gotowy(&k, "suma").unwrap());
        assert!(!gotowy(&k, "inna").unwrap());
        fs::write(k.join(ZNACZNIK), b"\xff\xfe").unwrap();
        assert!(matches!(gotowy(&k, "suma").unwrap_err(), Blad::Utf8 { .. }));
        fs::remove_file(k.join(ZNACZNIK)).unwrap();
        assert!(!gotowy(&k, "suma").unwrap());
    }

    #[test]
    fn env_npm_filtruje_otoczenie_i_ustawia_path() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("kat");
        fs::create_dir_all(&k).unwrap();
        let npm = t.sciezka().join("node").join("npm");
        let cache = t.sciezka().join("cache");
        let baza = vec![
            ("npm_config_registry".to_owned(), "https://obcy.example".to_owned()),
            ("NODE_ENV".to_owned(), "production".to_owned()),
            ("Path".to_owned(), "/stare".to_owned()),
            ("ZMIENNA".to_owned(), "1".to_owned()),
        ];
        let env = env_npm(&npm, &cache, &k, &baza).unwrap();
        let mapa = env.as_object().unwrap();
        assert!(!mapa.contains_key("npm_config_registry"));
        assert!(!mapa.contains_key("NODE_ENV"));
        assert_eq!(mapa["ZMIENNA"], Value::String("1".to_owned()));
        assert_eq!(
            mapa["npm_config_cache"],
            Value::String(tekst_sciezki(&system::pathlib(cache.as_os_str())))
        );
        assert_eq!(mapa["npm_config_update_notifier"], Value::String("false".to_owned()));
        assert_eq!(mapa["PUPPETEER_SKIP_DOWNLOAD"], Value::String("1".to_owned()));
        assert_eq!(mapa["PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD"], Value::String("1".to_owned()));
        let sep = if WINDOWS { ';' } else { ':' };
        let rodzic = tekst_sciezki(&rodzic_pathlib(&system::pathlib(npm.as_os_str())));
        assert_eq!(mapa["Path"], Value::String(format!("{rodzic}{sep}/stare")));
        assert_eq!(fs::read(k.join(".npmrc-uzytkownika")).unwrap(), b"");
        assert_eq!(fs::read(k.join(".npmrc-globalny")).unwrap(), b"");
        let env2 = env_npm(&npm, &cache, &k, &[("A".to_owned(), "b".to_owned())]).unwrap();
        let mapa2 = env2.as_object().unwrap();
        assert_eq!(mapa2["PATH"], Value::String(rodzic));
    }

    #[test]
    fn prefix_npm_windows_zapisuje_i_zmienia_tylko_przy_roznicy() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("wersja");
        let bin = k.join("node_modules").join(".bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("hyperframes.cmd"), b"atrapa").unwrap();
        fs::write(bin.join("hyperframes"), b"atrapa").unwrap();
        assert!(prefix_npm(&k, true).unwrap());
        let p = k.join(PREFIX);
        let cmd = CMD_GLOBALNY.replace("{program}", "hyperframes");
        assert_eq!(fs::read_to_string(p.join("hyperframes.cmd")).unwrap(), cmd);
        assert_eq!(
            fs::read_to_string(p.join("hyperframes")).unwrap(),
            "#!/bin/sh\nexec \"$(dirname \"$0\")/../node_modules/.bin/hyperframes\" \"$@\"\n"
        );
        assert!(!prefix_npm(&k, true).unwrap());
        assert!(!p.join("hyperframes-localize-fonts.cmd").exists());
        fs::write(p.join("hyperframes.cmd"), b"obcy").unwrap();
        assert!(prefix_npm(&k, true).unwrap());
        assert_eq!(fs::read_to_string(p.join("hyperframes.cmd")).unwrap(), cmd);
    }

    #[cfg(unix)]
    #[test]
    fn prefix_npm_posix_dowiazania_wzgledne() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("x.new");
        let bin = k.join("node_modules").join(".bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("hyperframes"), b"#!/bin/sh\necho 0.9.52\n").unwrap();
        assert!(prefix_npm(&k, false).unwrap());
        assert!(!prefix_npm(&k, false).unwrap());
        let cel = k.join(PREFIX).join("bin").join("hyperframes");
        assert_eq!(
            fs::read_link(&cel).unwrap(),
            PathBuf::from("../../node_modules/.bin/hyperframes")
        );
        fs::remove_file(&cel).unwrap();
        fs::write(&cel, b"obcy").unwrap();
        assert!(prefix_npm(&k, false).unwrap());
        assert!(jest_symlinkiem(&cel));
    }

    #[test]
    fn alias_biezacy_wskazuje_biezacy_lock_i_nie_rusza_cudzego_katalogu() {
        let t = Katalog::nowy();
        let floty = t.sciezka().join("program").join("node-floty");
        let a = floty.join("aaaaaaaaaaaa");
        let b = floty.join("bbbbbbbbbbbb");
        for (k, v) in [(&a, b"a"), (&b, b"b")] {
            let d = k.join("node_modules").join("three");
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("package.json"), v).unwrap();
        }
        let alias = floty.join("node_modules");
        assert!(alias_biezacy(&a).unwrap());
        assert!(!alias_biezacy(&a).unwrap());
        assert_eq!(fs::read(alias.join("three").join("package.json")).unwrap(), b"a");
        assert!(alias_biezacy(&b).unwrap());
        assert_eq!(fs::read(alias.join("three").join("package.json")).unwrap(), b"b");
        assert!(a.join("node_modules").join("three").join("package.json").is_file());
        fs::remove_dir_all(&b).unwrap();
        assert!(alias_biezacy(&a).unwrap());
        assert!(alias.join("three").is_dir());
        przenosne::usun_dowiazanie(&alias).unwrap();
        fs::create_dir_all(&alias).unwrap();
        fs::write(alias.join("cudzy.txt"), b"x").unwrap();
        let blad = alias_biezacy(&a).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::NodeFloty,
                ..
            }
        ));
        assert!(blad.to_string().contains("zwykłym katalogiem"));
        assert!(alias.join("cudzy.txt").is_file());
    }

    #[test]
    fn zainstaluj_sprzata_nowy_gdy_log_zawiedzie() {
        let t = Katalog::nowy();
        let tu = t.sciezka().join("tu");
        let program = t.sciezka().join("program");
        let cache = t.sciezka().join("cache");
        fs::create_dir_all(&tu).unwrap();
        fs::write(tu.join("package.json"), b"{}\r\n").unwrap();
        fs::write(tu.join("package-lock.json"), b"{}\r\n").unwrap();
        let suma = suma_locka(&tu).unwrap();
        let katalog = katalog_wersji(&program, &suma);
        let nowy = z_nazwa(&katalog, &format!("{}.new", nazwa_path(&katalog))).unwrap();
        let npm = t.sciezka().join("npm");
        let dane = Instalacja {
            tu: &tu,
            program: &program,
            npm: &npm,
            npm_tekst: "npm",
            cache: &cache,
            stan: None,
            bin_ffmpeg: &[],
            przerwa_npm_s: 0.0,
        };
        let mut log = |_tekst: &str| -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::NodeFloty, "przerwano log")) };
        let mut przerwanie = || Ok(());
        let mut srodowisko = || -> Result<Vec<(String, String)>, Blad> { Ok(Vec::new()) };
        let blad = zainstaluj_z_przerwaniem::<Blad>(&dane, &mut log, &mut przerwanie, &mut srodowisko).unwrap_err();
        assert_eq!(blad.to_string(), "przerwano log");
        assert!(!nowy.exists());
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_przerywa_czekanie_i_sprzata_nowy() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let tu = t.sciezka().join("tu");
        let program = t.sciezka().join("program");
        let cache = t.sciezka().join("cache");
        fs::create_dir_all(&tu).unwrap();
        fs::write(tu.join("package.json"), b"{}").unwrap();
        fs::write(tu.join("package-lock.json"), b"{}").unwrap();
        let suma = suma_locka(&tu).unwrap();
        let katalog = katalog_wersji(&program, &suma);
        let nowy = z_nazwa(&katalog, &format!("{}.new", nazwa_path(&katalog))).unwrap();
        let npm = t.sciezka().join("npm-sieciowy");
        fs::write(&npm, "#!/bin/sh\necho 'npm error network' >&2\nexit 1\n").unwrap();
        fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).unwrap();
        let npm_tekst = tekst_sciezki(&npm);
        let dane = Instalacja {
            tu: &tu,
            program: &program,
            npm: &npm,
            npm_tekst: &npm_tekst,
            cache: &cache,
            stan: None,
            bin_ffmpeg: &[],
            przerwa_npm_s: 100.0,
        };
        let mut log = |_tekst: &str| -> Result<(), Blad> { Ok(()) };
        let mut wywolania = 0;
        let mut przerwanie = || {
            wywolania += 1;
            if wywolania >= 2 {
                Err(Blad::komunikat(Rodzaj::NodeFloty, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let mut srodowisko = || -> Result<Vec<(String, String)>, Blad> { Ok(Vec::new()) };
        let blad = zainstaluj_z_przerwaniem::<Blad>(&dane, &mut log, &mut przerwanie, &mut srodowisko).unwrap_err();
        assert_eq!(blad.to_string(), "ctrl-c");
        assert!(wywolania >= 2);
        assert!(!nowy.exists());
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_czyta_srodowisko_przy_kolejnej_probie() {
        use std::cell::RefCell;
        use std::os::unix::fs::PermissionsExt;
        use std::rc::Rc;
        let t = Katalog::nowy();
        let tu = t.sciezka().join("tu");
        let program = t.sciezka().join("program");
        let cache = t.sciezka().join("cache");
        fs::create_dir_all(&tu).unwrap();
        fs::write(tu.join("package.json"), b"{}").unwrap();
        fs::write(tu.join("package-lock.json"), b"{}").unwrap();
        let suma = suma_locka(&tu).unwrap();
        let katalog = katalog_wersji(&program, &suma);
        let nowy = z_nazwa(&katalog, &format!("{}.new", nazwa_path(&katalog))).unwrap();
        let zapis = t.sciezka().join("proby.txt");
        let npm = t.sciezka().join("npm-sieciowy");
        fs::write(
            &npm,
            "#!/bin/sh\nprintf '%s\\n' \"$ZMIENNA_PROBY\" >> \"$ZMIENNA_LOG\"\necho 'npm error network' >&2\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).unwrap();
        let npm_tekst = tekst_sciezki(&npm);
        let zmienna = Rc::new(RefCell::new("poczatkowa".to_owned()));
        let zmienna_log = zmienna.clone();
        let zapis_tekst = tekst_sciezki(&zapis);
        let dane = Instalacja {
            tu: &tu,
            program: &program,
            npm: &npm,
            npm_tekst: &npm_tekst,
            cache: &cache,
            stan: None,
            bin_ffmpeg: &[],
            przerwa_npm_s: 0.0,
        };
        let mut log = move |tekst: &str| -> Result<(), Blad> {
            if tekst.contains("przerwany przez sieć") {
                *zmienna_log.borrow_mut() = "po-logu".to_owned();
            }
            Ok(())
        };
        let mut przerwanie = || Ok(());
        let zmienna_env = zmienna.clone();
        let zapis_env = zapis_tekst.clone();
        let mut srodowisko = move || -> Result<Vec<(String, String)>, Blad> {
            Ok(vec![
                ("ZMIENNA_PROBY".to_owned(), zmienna_env.borrow().clone()),
                ("ZMIENNA_LOG".to_owned(), zapis_env.clone()),
            ])
        };
        let blad = zainstaluj_z_przerwaniem::<Blad>(&dane, &mut log, &mut przerwanie, &mut srodowisko).unwrap_err();
        assert!(blad.to_string().contains("npm ci w"));
        let proby: Vec<String> = fs::read_to_string(&zapis).unwrap().lines().map(str::to_owned).collect();
        assert_eq!(
            proby,
            vec!["poczatkowa".to_owned(), "po-logu".to_owned(), "po-logu".to_owned()]
        );
        assert!(!nowy.exists());
    }

    fn uruchom_main(
        argv: &[String],
        tu: &Path,
        wypisane: &mut Vec<(bool, String)>,
        logi: &mut Vec<String>,
    ) -> Result<WynikMain, Blad> {
        let dane = MainDane {
            argv,
            prog: "node_floty.py",
            tu,
            przerwa_npm_s: 0.0,
        };
        let mut wypisz = |tekst: &str, blad: bool| -> Result<(), Blad> {
            wypisane.push((blad, tekst.to_owned()));
            Ok(())
        };
        let mut log = |tekst: &str| -> Result<(), Blad> {
            logi.push(tekst.to_owned());
            Ok(())
        };
        let mut przerwanie = || Ok(());
        let mut srodowisko = || -> Result<Vec<(String, String)>, Blad> { Ok(Vec::new()) };
        main(&dane, &mut wypisz, &mut log, &mut przerwanie, &mut srodowisko)
    }

    #[test]
    fn pomoc_i_uzycie_jak_argparse() {
        let oczekiwane_uzycie = "usage: node_floty.py [-h] --npm NPM --cache CACHE [--stan STAN]\n                     [--ffmpeg FFMPEG]\n                     program";
        assert_eq!(formatuj_uzycie("node_floty.py", 78), oczekiwane_uzycie);
        let pomoc = tekst_pomocy("node_floty.py", 78);
        let linie: Vec<&str> = pomoc.lines().collect();
        assert_eq!(
            linie,
            [
                "usage: node_floty.py [-h] --npm NPM --cache CACHE [--stan STAN]",
                "                     [--ffmpeg FFMPEG]",
                "                     program",
                "",
                "Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node →",
                "`<program>/node-floty/<skrót locka>`.",
                "",
                "positional arguments:",
                "  program          katalog <program> instalacji Jarva",
                "",
                "options:",
                "  -h, --help       show this help message and exit",
                "  --npm NPM        npm z Node z manifestu (Windows: npm.cmd)",
                "  --cache CACHE    cache Jarva (<root>/cache: paczki npm w npm-floty/,",
                "                   HyperFrames w hyperframes/ i hyperframes-cache/)",
                "  --stan STAN      katalog stanu instalacji (ustawienia HyperFrames w",
                "                   hyperframes/)",
                "  --ffmpeg FFMPEG  katalog bin z ffmpeg albo ffprobe z manifestu",
                "                   (HYPERFRAMES_FFMPEG_PATH, _FFPROBE_PATH)",
            ]
        );
    }

    #[test]
    fn main_parsuje_argumenty_i_zwraca_kody() {
        let t = Katalog::nowy();
        let tu = t.sciezka().join("brak-tu");
        let mut wypisane = Vec::new();
        let mut logi = Vec::new();
        let wynik = uruchom_main(&["--help".to_owned()], &tu, &mut wypisane, &mut logi).unwrap();
        assert_eq!(wynik, WynikMain::SystemExit(0));
        let pomoc = &wypisane.last().unwrap().1;
        assert!(pomoc.starts_with("usage: node_floty.py"));
        assert!(pomoc.contains("Narzędzia npm floty natywnie"));
        assert!(pomoc.contains("--ffmpeg FFMPEG"));
        assert!(!wypisane.last().unwrap().0);
        wypisane.clear();
        let wynik = uruchom_main(&["x".to_owned()], &tu, &mut wypisane, &mut logi).unwrap();
        assert_eq!(wynik, WynikMain::SystemExit(2));
        assert!(wypisane.last().unwrap().1.contains("required: --npm, --cache"));
        wypisane.clear();
        let argv = [
            "x".to_owned(),
            "--npm".to_owned(),
            "n".to_owned(),
            "--cache".to_owned(),
            "c".to_owned(),
        ];
        let wynik = uruchom_main(&argv, &tu, &mut wypisane, &mut logi).unwrap();
        assert_eq!(wynik, WynikMain::Kod(1));
        let ostatni = &wypisane.last().unwrap();
        assert!(ostatni.0 && ostatni.1.starts_with("node_floty: brak "));
        let parsowane = parsuj_argumenty(&[
            "x".to_owned(),
            "--npm".to_owned(),
            "n".to_owned(),
            "--cache=c".to_owned(),
            "--stan".to_owned(),
            "s".to_owned(),
            "--ffmpeg".to_owned(),
            "a".to_owned(),
            "--ffmpeg=b".to_owned(),
        ]);
        let WynikParsowania::Argumenty(a) = parsowane else {
            panic!("nie sparsowano argumentów");
        };
        assert_eq!(a.program.as_deref(), Some("x"));
        assert_eq!(a.npm.as_deref(), Some("n"));
        assert_eq!(a.cache.as_deref(), Some("c"));
        assert_eq!(a.stan.as_deref(), Some("s"));
        assert_eq!(a.ffmpeg, ["a".to_owned(), "b".to_owned()]);
    }

    #[test]
    fn argumenty_bledy_jak_argparse() {
        let parsuj = |argv: &[&str]| {
            let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
            parsuj_argumenty(&argv)
        };
        assert!(matches!(parsuj(&["-hfoo"]), WynikParsowania::Pomoc));
        let WynikParsowania::Blad(wiadomosc) = parsuj(&["--help=x"]) else {
            panic!("brak błędu dla --help=x");
        };
        assert_eq!(wiadomosc, "argument -h/--help: ignored explicit argument 'x'");
        let WynikParsowania::Blad(wiadomosc) = parsuj(&["-h=x"]) else {
            panic!("brak błędu dla -h=x");
        };
        assert_eq!(wiadomosc, "argument -h/--help: ignored explicit argument 'x'");
        let WynikParsowania::Blad(wiadomosc) = parsuj(&["-hh=x"]) else {
            panic!("brak błędu dla -hh=x");
        };
        assert_eq!(wiadomosc, "argument -h/--help: ignored explicit argument 'x'");
        let WynikParsowania::Blad(wiadomosc) = parsuj(&["--=x"]) else {
            panic!("brak błędu dla --=x");
        };
        assert_eq!(
            wiadomosc,
            "ambiguous option: --=x could match --help, --npm, --cache, --stan, --ffmpeg"
        );
    }
}
