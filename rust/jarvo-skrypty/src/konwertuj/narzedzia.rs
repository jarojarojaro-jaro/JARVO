//! Wspólne narzędzia konwertera: procesy, programy, katalogi tymczasowe, ścieżki, soffice, Chromium.

pub use jarvo_fundament::wspolne::{WynikProcesu};
pub use crate::transkrybuj::{wypisz_stderr, wypisz_stdout};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;

use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles__sciezki::skarbiec;
use jarvo_skarbiec::jezyk;

use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz};
use jarvo_fundament::przenosne;
use jarvo_fundament::system;

/// Czy właściciel ma Jarva po angielsku (pole „Język” w jego profilu); bez profilu polski.
pub fn angielski() -> bool {
    static ANGIELSKI: LazyLock<bool> = LazyLock::new(|| {
        skarbiec(&Proces).is_ok_and(|k| fs::read_to_string(k.join(jezyk::PROFIL)).is_ok_and(|t| jezyk::po_angielsku(&t)))
    });
    *ANGIELSKI
}

pub const WINDOWS: bool = cfg!(windows);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blad(pub String);

impl std::fmt::Display for Blad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn sciezka_arg(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

pub fn as_posix(p: &Path) -> String {
    let tekst = p.to_string_lossy();
    if WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    }
}

pub fn rodzic(p: &Path) -> PathBuf {
    rodzic_pathlib(p)
}

pub fn dolacz(p: &Path, element: &str) -> PathBuf {
    zlacz(p, element)
}

pub fn abspath(p: &Path) -> PathBuf {
    system::abspath(p.as_os_str()).unwrap_or_else(|_| p.to_path_buf())
}

pub fn realpath(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str()).unwrap_or_else(|_| p.to_path_buf())
}

pub fn program(nazwa: &str) -> Option<String> {
    system::ktory(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned())
}

pub fn argv(cmd: Vec<String>) -> Vec<String> {
    let mut cmd = cmd;
    if let Some(pierwszy) = cmd.first_mut() {
        let dirname = system::dirname(OsStr::new(pierwszy.as_str()));
        if dirname.is_empty()
            && let Some(pelna) = program(pierwszy.as_str()) {
                *pierwszy = pelna;
            }
    }
    cmd
}

#[derive(Debug)]
pub enum BladProcesu {
    Timeout,
    Uruchomienie(io::Error),
}

pub fn proc(
    cmd: &[String],
    timeout: Option<f64>,
    cwd: Option<&Path>,
    wejscie: Option<&str>,
) -> Result<WynikProcesu, BladProcesu> {
    let cmd = argv(cmd.to_vec());
    let Some((program_tekst, reszta)) = cmd.split_first() else {
        return Err(BladProcesu::Uruchomienie(io::Error::new(
            io::ErrorKind::InvalidInput,
            dw!("puste polecenie", "empty command"),
        )));
    };
    let mut polecenie = Command::new(program_tekst.as_str());
    polecenie.args(reszta);
    if let Some(cwd) = cwd {
        polecenie.current_dir(cwd);
    }
    polecenie.stdin(if wejscie.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    polecenie.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    let mut dziecko = polecenie.spawn().map_err(BladProcesu::Uruchomienie)?;
    if let Some(wejscie) = wejscie
        && let Some(mut stdin) = dziecko.stdin.take() {
            let dane = wejscie.as_bytes().to_vec();
            thread::spawn(move || {
                let _ = stdin.write_all(&dane);
            });
        }
    let stdout = dziecko.stdout.take().map(|mut r| {
        thread::spawn(move || {
            let mut dane = Vec::new();
            let _ = r.read_to_end(&mut dane);
            dane
        })
    });
    let stderr = dziecko.stderr.take().map(|mut r| {
        thread::spawn(move || {
            let mut dane = Vec::new();
            let _ = r.read_to_end(&mut dane);
            dane
        })
    });
    let status = match timeout {
        None => match dziecko.wait() {
            Ok(s) => s,
            Err(e) => return Err(BladProcesu::Uruchomienie(e)),
        },
        Some(sekundy) => {
            let limit = if sekundy.is_finite() && sekundy > 0.0 {
                Duration::from_secs_f64(sekundy)
            } else {
                Duration::MAX
            };
            let start = Instant::now();
            loop {
                match dziecko.try_wait() {
                    Ok(Some(s)) => break s,
                    Ok(None) => {}
                    Err(e) => return Err(BladProcesu::Uruchomienie(e)),
                }
                if start.elapsed() >= limit {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    return Err(BladProcesu::Timeout);
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    };
    let stdout = stdout
        .and_then(|t| t.join().ok())
        .map(|b| tekst_procesu(&b))
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|t| t.join().ok())
        .map(|b| tekst_procesu(&b))
        .unwrap_or_default();
    Ok(WynikProcesu {
        returncode: jarvo_fundament::proces::kod(status),
        stdout,
        stderr,
    })
}

fn tekst_procesu(dane: &[u8]) -> String {
    let tekst = String::from_utf8_lossy(dane).into_owned();
    przenosne::nowe_linie(&tekst).into_owned()
}

pub fn run(
    cmd: &[String],
    silnik: &str,
    timeout: i64,
    cwd: Option<&Path>,
    ok: &[i32],
    wejscie: Option<&str>,
) -> Result<WynikProcesu, Blad> {
    let wynik = proc(cmd, Some(timeout as f64), cwd, wejscie).map_err(|e| match e {
        BladProcesu::Timeout => Blad(dw!(
            "{silnik}: przekroczony czas ({} min)", "{silnik}: timed out ({} min)",
            timeout / 60
        )),
        BladProcesu::Uruchomienie(e) => {
            let pierwszy = cmd.first().cloned().unwrap_or_default();
            let opis = jarvo_fundament::Blad::systemu(e, Path::new(pierwszy.as_str())).to_string();
            Blad(dw!("{silnik}: nie da się uruchomić ({opis})", "{silnik}: cannot be started ({opis})"))
        }
    })?;
    if !ok.contains(&wynik.returncode) {
        let tekst = if !wynik.stderr.is_empty() {
            wynik.stderr.as_str()
        } else if !wynik.stdout.is_empty() {
            wynik.stdout.as_str()
        } else {
            ""
        };
        let obciety = system::py_strip(tekst);
        let linie: Vec<&str> = jarvo_fundament::tekst::linie(obciety)
            .into_iter()
            .filter(|x| !system::py_strip(x).is_empty())
            .collect();
        let mut wybrane: Vec<&str> = Vec::new();
        for x in linie.iter().take(4) {
            if !wybrane.contains(x) {
                wybrane.push(x);
            }
        }
        let start = linie.len().saturating_sub(4);
        for x in &linie[start..] {
            if !wybrane.contains(x) {
                wybrane.push(x);
            }
        }
        let tail = wybrane.join("\n");
        return Err(Blad(dw!(
            "{silnik} zakończył się błędem ({}):\n{tail}", "{silnik} failed ({}):\n{tail}",
            wynik.returncode
        )));
    }
    Ok(wynik)
}

#[derive(Debug)]
pub struct TempDir {
    sciezka: PathBuf,
}

impl TempDir {
    pub fn nowy(prefix: &str) -> io::Result<Self> {
        let baza = std::env::temp_dir();
        let znaki: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
        for _ in 0..1000 {
            let mut losowe = [0u8; 8];
            let _ = getrandom::getrandom(&mut losowe);
            let nazwa: String = losowe
                .iter()
                .map(|b| char::from(znaki[usize::from(*b) % znaki.len()]))
                .collect();
            let sciezka = zlacz(&baza, &format!("{prefix}{nazwa}"));
            match fs::create_dir(&sciezka) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&sciezka, fs::Permissions::from_mode(0o700));
                    }
                    return Ok(Self { sciezka });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            dw!("nie utworzę katalogu tymczasowego", "cannot create a temporary folder"),
        ))
    }

    pub fn sciezka(&self) -> &Path {
        &self.sciezka
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

pub fn mkdir_p(p: &Path) -> Result<(), Blad> {
    fs::create_dir_all(p).map_err(|e| Blad(jarvo_fundament::Blad::systemu(e, p).to_string()))
}

pub fn usun_plik(p: &Path) {
    let _ = fs::remove_file(p);
}

pub fn przenies(src: &Path, dst: &Path) -> Result<(), Blad> {
    let cel = if dst.is_dir() {
        let nazwa = src.file_name().unwrap_or_default().to_string_lossy().into_owned();
        zlacz(dst, nazwa.as_str())
    } else {
        dst.to_path_buf()
    };
    if przenosne::zamien(src, &cel).is_ok() {
        return Ok(());
    }
    fs::copy(src, &cel).map_err(|e| Blad(jarvo_fundament::Blad::systemu(e, src).to_string()))?;
    fs::remove_file(src).map_err(|e| Blad(jarvo_fundament::Blad::systemu(e, src).to_string()))?;
    Ok(())
}

pub fn zamien_plik(src: &Path, dst: &Path) -> Result<(), Blad> {
    przenosne::zamien(src, dst).map_err(|e| Blad(e.to_string()))
}

pub fn zapisz_dane(p: &Path, dane: &[u8]) -> Result<(), Blad> {
    fs::write(p, dane).map_err(|e| Blad(jarvo_fundament::Blad::systemu(e, p).to_string()))
}

pub fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), Blad> {
    zapisz_dane(p, tekst.as_bytes())
}

pub fn czytaj_dane(p: &Path) -> Result<Vec<u8>, Blad> {
    fs::read(p).map_err(|e| Blad(jarvo_fundament::Blad::systemu(e, p).to_string()))
}

pub fn czytaj_tekst_lossy(p: &Path) -> Result<String, Blad> {
    let dane = czytaj_dane(p)?;
    let tekst = String::from_utf8_lossy(&dane).into_owned();
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

pub fn poczatek(p: &Path, n: usize) -> Vec<u8> {
    let Ok(mut f) = fs::File::open(p) else {
        return Vec::new();
    };
    let mut buf = vec![0u8; n];
    let mut ile = 0usize;
    while ile < n {
        match f.read(&mut buf[ile..]) {
            Ok(0) => break,
            Ok(k) => ile += k,
            Err(_) => return Vec::new(),
        }
    }
    buf.truncate(ile);
    buf
}

pub fn env_niepusta(nazwa: &str) -> Option<String> {
    std::env::var(nazwa).ok().filter(|v| !v.is_empty())
}

pub fn py_round2(sekundy: f64) -> f64 {
    format!("{sekundy:.2}").parse().unwrap_or(sekundy)
}

pub fn os_pathsep() -> char {
    if WINDOWS {
        ';'
    } else {
        ':'
    }
}

pub fn as_uri(p: &Path) -> String {
    let pelna = abspath(p);
    let tekst = pelna.to_string_lossy().replace('\\', "/");
    if WINDOWS {
        let bajty = tekst.as_bytes();
        if bajty.len() >= 2 && bajty[0].is_ascii_alphabetic() && bajty[1] == b':' {
            let mut out = String::from("file:///");
            out.push(char::from(bajty[0]));
            out.push(':');
            out.push_str(&quote_url(&tekst[2..]));
            return out;
        }
    }
    format!("file://{}", quote_url(&tekst))
}

pub fn quote_url(s: &str) -> String {
    const BEZPIECZNE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.-~/";
    let mut out = String::new();
    for &b in s.as_bytes() {
        if BEZPIECZNE.contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn unquote_url(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bajty.len());
    let mut i = 0usize;
    while i < bajty.len() {
        if bajty[i] == b'%' && i + 2 < bajty.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(a), Some(b)) = (hex(bajty[i + 1]), hex(bajty[i + 2])) {
                out.push((a << 4) | b);
                i += 3;
                continue;
            }
        }
        out.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// --------------------------------------------------------------------------- Chromium

pub fn w_kontenerze() -> bool {
    !WINDOWS && Path::new("/.dockerenv").exists()
}

pub fn linux() -> bool {
    cfg!(target_os = "linux")
}

pub fn chromium() -> Option<String> {
    let kandydaci = [
        env_niepusta("CHROME_PATH"),
        program("google-chrome-stable"),
        program("google-chrome"),
        program("chromium"),
        program("chromium-browser"),
    ];
    kandydaci
        .into_iter()
        .flatten()
        .find(|kandydat| Path::new(&kandydat).is_file())
}

pub fn brak_chrome() -> String {
    env_niepusta("JARVO_CHROME_BRAK").unwrap_or_else(|| {
        dw!("Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.", "Google Chrome is missing: install it from https://www.google.com/chrome.")
    })
}

const USERNS_APPARMOR: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const USERNS_LIMIT: &str = "/proc/sys/user/max_user_namespaces";
const USERNS_CLONE: &str = "/proc/sys/kernel/unprivileged_userns_clone";

pub static PIASKOWNICA_BLAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)sandbox|namespace|zygote").unwrap());

fn sysctl(p: &str) -> Option<String> {
    fs::read_to_string(p).ok().map(|t| system::py_strip(&t).to_owned())
}

#[cfg(unix)]
unsafe extern "C" {
    fn geteuid() -> u32;
}

fn czy_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid nie przyjmuje argumentów i nie może zawieść.
        unsafe { geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn bez_piaskownicy() -> bool {
    if !linux() {
        return false;
    }
    if czy_root() || w_kontenerze() {
        return true;
    }
    sysctl(USERNS_APPARMOR).as_deref() == Some("1")
        || sysctl(USERNS_LIMIT).as_deref() == Some("0")
        || sysctl(USERNS_CLONE).as_deref() == Some("0")
}

// --------------------------------------------------------------------------- LibreOffice

const WZGLEDNE_SOFFICE: &[&str] = &[
    "program/soffice.com",
    "program/soffice.exe",
    "LibreOffice.app/Contents/MacOS/soffice",
    "Contents/MacOS/soffice",
    "program/soffice",
];

fn soffice_w(katalog: &Path) -> Option<String> {
    for rel in WZGLEDNE_SOFFICE {
        let p = zlacz(katalog, *rel);
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    let opt = zlacz(katalog, "opt");
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&opt) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if !nazwa.starts_with("libreoffice") {
                continue;
            }
            let p = zlacz(&wpis.path(), "program/soffice");
            if p.is_file() {
                kandydaci.push(p);
            }
        }
    }
    kandydaci.sort_by(|a, b| b.cmp(a));
    kandydaci
        .into_iter()
        .next()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn ze_snapa(sciezka: &str) -> bool {
    if !linux() {
        return false;
    }
    let prawdziwa = system::realpath(OsStr::new(sciezka))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| sciezka.to_owned());
    sciezka.starts_with("/snap/")
        || prawdziwa.starts_with("/snap/")
        || system::basename(OsStr::new(&prawdziwa)).to_string_lossy() == "snap"
}

fn soffice_z_path() -> Option<String> {
    for nazwa in ["soffice", "libreoffice"] {
        if let Some(p) = program(nazwa)
            && !ze_snapa(&p)
        {
            return Some(p);
        }
    }
    None
}

fn soffice_dodatku() -> Option<String> {
    let root = sciezka_arg(&env_niepusta("JARVO_ROOT")?);
    let plik = zlacz(&zlacz(&root, "stan"), "narzedzia.json");
    let tekst = przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8Sig, 10).ok()?;
    let wartosc: serde_json::Value = serde_json::from_str(&tekst).ok()?;
    let mapa = wartosc.as_object()?;
    let wpis = mapa.get("libreoffice")?.as_object()?;
    if let Some(env) = wpis.get("env").and_then(|v| v.as_object())
        && let Some(sciezka) = env.get("JARVO_SOFFICE").and_then(|v| v.as_str())
        && Path::new(sciezka).is_file()
    {
        return Some(sciezka.to_owned());
    }
    let katalog = wpis.get("katalog").and_then(|v| v.as_str())?;
    if katalog.is_empty() {
        return None;
    }
    soffice_w(&sciezka_arg(katalog))
}

fn soffice_systemu() -> Option<String> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if WINDOWS {
        for zm in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(katalog) = env_niepusta(zm) {
                kandydaci.push(zlacz(&sciezka_arg(&katalog), "LibreOffice"));
            }
        }
        if let Some(katalog) = env_niepusta("LOCALAPPDATA") {
            kandydaci.push(zlacz(
                &zlacz(&sciezka_arg(&katalog), "Programs"),
                "LibreOffice",
            ));
        }
    } else if cfg!(target_os = "macos") {
        kandydaci.push(sciezka_arg("/Applications/LibreOffice.app"));
        if let Ok(dom) = system::dom() {
            kandydaci.push(zlacz(&zlacz(&dom, "Applications"), "LibreOffice.app"));
        }
    } else {
        let opt = sciezka_arg("/opt");
        let mut znalezione: Vec<PathBuf> = Vec::new();
        if let Ok(wpisy) = fs::read_dir(&opt) {
            for wpis in wpisy.flatten() {
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with("libreoffice") {
                    znalezione.push(wpis.path());
                }
            }
        }
        znalezione.sort_by(|a, b| b.cmp(a));
        kandydaci.extend(znalezione);
        kandydaci.push(sciezka_arg("/usr/lib/libreoffice"));
    }
    for k in kandydaci {
        if let Some(p) = soffice_w(&k) {
            return Some(p);
        }
    }
    None
}

pub fn soffice() -> Option<String> {
    if let Some(jawny) = env_niepusta("JARVO_SOFFICE")
        && Path::new(&jawny).is_file()
    {
        return Some(jawny);
    }
    soffice_dodatku()
        .or_else(soffice_z_path)
        .or_else(soffice_systemu)
}
