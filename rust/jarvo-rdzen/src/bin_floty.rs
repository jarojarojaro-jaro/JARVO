//! Programy floty w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V11, E05; kontrakt z scripts/build.py).
//!
//! bin-floty jest tylko w PATH procesów Jarva (jarvo/srodowisko.py: pierwszy katalog), nigdy w PATH właściciela. Build
//! wpisuje programy z tego katalogu do poleceń bramy pełną ścieżką (`--bin-dir`: HERMES_LOCAL_STT_COMMAND z jarvo-stt,
//! tts.providers.matcha.command z jarvo-tts; na Windows z .exe). Zawartość:
//!
//!   python3                 Python venvu narzędzi (@@PY@@ skilli to ten sam interpreter): agent i skille wołają python3
//!   jarvo-tts, jarvo-stt,   skrypty `<app>/infra/bin` aktywnej wersji, uruchamiane Pythonem venvu narzędzi
//!   jarvo-klucz, jarvo-model, jarvo-ekran
//!   tesseract               Tesseract z pixi (bez całego katalogu Library/bin conda w PATH: openssl, kinit, zstd…)
//!
//! Windows: CreateProcess nie uruchomi skryptu z shebangiem, a .cmd idzie przez cmd.exe (cytowanie argumentów), więc
//! programy to trampoliny uv: koło `jarvo_programy_floty` (jarvo/programy_floty.py z punktami wejścia) instalujemy
//! w venvie narzędzi bez sieci (`uv pip install --offline --no-index --no-deps`), a uv robi z punktów wejścia pliki
//! `Scripts\\<nazwa>.exe` ze ścieżką Pythona venvu; kopie tych plików trafiają do bin-floty (sprawdzone 2026-10-25 na
//! Windows 11 z uv 0.12.13: kopia trampoliny poza venvem uruchamia Python venvu). Git Bash znajduje `python3.exe` także
//! pod nazwą `python3`. Koło jest odtwarzalne (stałe daty w zipie), więc drugi przebieg niczego nie instaluje.
//! POSIX: kopia jarvo/programy_floty.py jako bin-floty/jarvo_programy_floty.py i skrypty sh z `exec` (bez procesu
//! pośredniego): python3 → Python venvu, jarvo-* → ten plik Pythonem venvu, tesseract → program z pixi.
//! Pliki zapisujemy tylko przy innej treści; programy, których już nie ma w instalacji (np. tesseract), znikają.
//!
//! Moduły sąsiadów, których ten plik jeszcze nie ma w Ruście (jarvo.programy_floty, jarvo.hermes._strumien,
//! jarvo.venvy.env_uv), wiązanie PyO3 podaje przez interfejs zwrotny `Sasiedzi`; logika zostaje tutaj.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne;
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;

/// Nazwa modułu w kole programów floty.
pub const MODUL: &str = "jarvo_programy_floty";
/// Wersja koła programów floty.
pub const WERSJA_KOLA: &str = "1.0";
/// Znacznik w venvie narzędzi: suma zainstalowanego koła.
pub const ZNACZNIK: &str = ".jarvo-programy-floty.json";
/// Nagłówek skryptu sh w bin-floty.
pub const ZNACZNIK_SH: &str = "# Jarvo: program floty (jarvo/bin_floty.py). Instalator nadpisuje ten plik.";
/// Skrypty z infra/bin aktywnej wersji.
pub const SKRYPTY: [&str; 5] = ["jarvo-tts", "jarvo-stt", "jarvo-klucz", "jarvo-model", "jarvo-ekran"];
/// Programy zawsze obecne w bin-floty (tesseract tylko z instalacją pixi).
pub const NA_ZYWO: [&str; 6] = [
    "python3",
    "jarvo-tts",
    "jarvo-stt",
    "jarvo-klucz",
    "jarvo-model",
    "jarvo-ekran",
];
/// Wszystkie programy floty, które sprząta przygotuj.
pub const WSZYSTKIE: [&str; 7] = [
    "python3",
    "jarvo-tts",
    "jarvo-stt",
    "jarvo-klucz",
    "jarvo-model",
    "jarvo-ekran",
    "tesseract",
];
/// Stała data wpisów zip: (1980, 1, 1, 0, 0, 0).
pub const DATA_ZIP: [u16; 6] = [1980, 1, 1, 0, 0, 0];

/// Stałe modułu, które w Pythonie można podmienić (monkeypatch). Wiązanie czyta je z modułu przy każdym
/// wywołaniu, a rdzeń dostaje je jawnie; wartości domyślne to stałe tego modułu.
#[derive(Debug, Clone)]
pub struct Stale {
    pub windows: bool,
    pub modul: String,
    pub wersja_kola: String,
    pub znacznik: String,
    pub znacznik_sh: String,
    pub na_zywo: Vec<String>,
    pub wszystkie: Vec<String>,
    pub data_zip: [u16; 6],
}

impl Default for Stale {
    fn default() -> Self {
        Self {
            windows: WINDOWS,
            modul: MODUL.to_owned(),
            wersja_kola: WERSJA_KOLA.to_owned(),
            znacznik: ZNACZNIK.to_owned(),
            znacznik_sh: ZNACZNIK_SH.to_owned(),
            na_zywo: NA_ZYWO.iter().map(|nazwa| (*nazwa).to_owned()).collect(),
            wszystkie: WSZYSTKIE.iter().map(|nazwa| (*nazwa).to_owned()).collect(),
            data_zip: DATA_ZIP,
        }
    }
}

/// Zależności spoza rdzenia: dane i wywołania sąsiadów z Pythona (albo atrapy w testach).
pub trait Sasiedzi<E> {
    /// `jarvo.programy_floty.PUNKTY_WEJSCIA.items()` w kolejności słownika.
    fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, E>;
    /// `jarvo.programy_floty.WEJSCIE_PROGRAMU[nazwa]` (`KeyError`, gdy nie ma).
    fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, E>;
    /// Treść `jarvo/programy_floty.py` z LF (`_zrodlo`).
    fn zrodlo(&mut self) -> Result<Vec<u8>, E>;
    /// `jarvo.hermes._strumien(argv, cwd=cwd, env=env, log=log)`.
    fn strumien(&mut self, argv: &[String], cwd: &Path, env: &[(String, String)]) -> Result<(i32, Vec<String>), E>;
    /// `jarvo.venvy.env_uv(u, venv_python)`.
    fn env_uv(&mut self, venv_python: &Path) -> Result<Vec<(String, String)>, E>;
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

/// `str(p)` po normalizacji pathlib: ścieżki z pathlib są już normalne, a napis ma zostać taki, jak w Pythonie.
fn tekst(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// Ścieżka `programy_floty.py` w katalogu pakietu jarvo.
pub fn zrodlo_w(katalog: &Path) -> PathBuf {
    zlacz(&system::pathlib(katalog.as_os_str()), "programy_floty.py")
}

fn nazwa_pliku_z(nazwa: &str, windows: bool) -> String {
    if windows {
        format!("{nazwa}.exe")
    } else {
        nazwa.to_owned()
    }
}

/// `f"{nazwa}.exe" if WINDOWS else nazwa`.
pub fn nazwa_pliku(nazwa: &str) -> String {
    nazwa_pliku_z(nazwa, WINDOWS)
}

/// `f"{nazwa}.exe" if stale.windows else nazwa` (stałe z Pythona, monkeypatch).
pub fn nazwa_pliku_ze_stalymi(nazwa: &str, stale: &Stale) -> String {
    nazwa_pliku_z(nazwa, stale.windows)
}

/// `bytes.replace(b"\r\n", b"\n")`.
fn zamien_crlf(dane: &[u8]) -> Vec<u8> {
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
    wynik
}

/// `jarvo/programy_floty.py` z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę koła).
pub fn zrodlo(sciezka: &Path) -> Result<Vec<u8>, Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok(zamien_crlf(&dane))
}

/// `hashlib.sha256(dane).hexdigest()`.
fn sha256_bajty(dane: &[u8]) -> Vec<u8> {
    let mut skrot = Sha256::new();
    skrot.update(dane);
    skrot.finalize().to_vec()
}

/// `hashlib.sha256(dane).hexdigest()` jako 64 znaki hex.
fn sha256_hex(dane: &[u8]) -> String {
    let wynik = sha256_bajty(dane);
    let mut hex = String::with_capacity(wynik.len() * 2);
    for bajt in wynik {
        let _ = write!(&mut hex, "{bajt:02x}");
    }
    hex
}

/// `base64.urlsafe_b64encode(dane).rstrip(b"=").decode()`.
fn base64url(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for kawalek in dane.chunks(3) {
        let b0 = u32::from(kawalek[0]);
        let b1 = u32::from(kawalek.get(1).copied().unwrap_or(0));
        let b2 = u32::from(kawalek.get(2).copied().unwrap_or(0));
        let liczba = (b0 << 16) | (b1 << 8) | b2;
        wynik.push(char::from(ALFABET[((liczba >> 18) & 63) as usize]));
        wynik.push(char::from(ALFABET[((liczba >> 12) & 63) as usize]));
        if kawalek.len() > 1 {
            wynik.push(char::from(ALFABET[((liczba >> 6) & 63) as usize]));
        }
        if kawalek.len() > 2 {
            wynik.push(char::from(ALFABET[(liczba & 63) as usize]));
        }
    }
    wynik
}

/// `shlex.quote(s)` z Pythona 3.13 (`re.ASCII`).
fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let bezpieczny =
        |z: char| z.is_ascii_alphanumeric() || matches!(z, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-');
    if s.chars().all(bezpieczny) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn skrypt_sh_z(argv: &[String], znacznik_sh: &str) -> Vec<u8> {
    let cytowane: Vec<String> = argv.iter().map(|a| shlex_quote(a)).collect();
    format!(
        "#!/bin/sh\n{znacznik_sh}\nunset PYTHONPATH PYTHONHOME\nexec {} \"$@\"\n",
        cytowane.join(" ")
    )
    .into_bytes()
}

/// Skrypt sh: `exec <argv> "$@"` (sygnały i kod wyjścia idą wprost). Bez PYTHONPATH i PYTHONHOME wołającego.
pub fn skrypt_sh(argv: &[String]) -> Vec<u8> {
    skrypt_sh_z(argv, ZNACZNIK_SH)
}

/// Skrypt sh z nagłówkiem `stale.znacznik_sh` (stałe z Pythona, monkeypatch).
pub fn skrypt_sh_ze_stalymi(argv: &[String], stale: &Stale) -> Vec<u8> {
    skrypt_sh_z(argv, &stale.znacznik_sh)
}

#[cfg(unix)]
fn ma_wykonanie(p: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(sciezka) = CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: wskaźnik do napisu ścieżki zakończonego zerem.
    unsafe { libc::access(sciezka.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(not(unix))]
fn ma_wykonanie(_p: &Path) -> bool {
    false
}

#[cfg(unix)]
fn ustaw_tryb(p: &Path, tryb: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(tryb))
}

#[cfg(not(unix))]
fn ustaw_tryb(_p: &Path, _tryb: u32) -> io::Result<()> {
    Ok(())
}

fn zapisz_jesli_inne_z(cel: &Path, tresc: &[u8], wykonywalny: bool, windows: bool) -> Result<bool, Blad> {
    let cel = system::pathlib(cel.as_os_str());
    let ten_sam = cel.is_file() && matches!(fs::read(&cel), Ok(dane) if dane.as_slice() == tresc);
    if ten_sam {
        let trzeba_tryb = wykonywalny && !windows && !ma_wykonanie(&cel);
        if !trzeba_tryb {
            return Ok(false);
        }
        if ustaw_tryb(&cel, 0o755).is_ok() {
            return Ok(true);
        }
    }
    let tryb = if wykonywalny { Some(0o755) } else { None };
    przenosne::zapisz_atomowo(&cel, tresc, tryb, 20)?;
    Ok(true)
}

/// Zapisuje plik, gdy treść się różni (albo gdy plik wykonywalny nie ma prawa wykonywania). True = zmieniono.
pub fn zapisz_jesli_inne(cel: &Path, tresc: &[u8], wykonywalny: bool) -> Result<bool, Blad> {
    zapisz_jesli_inne_z(cel, tresc, wykonywalny, WINDOWS)
}

/// Zapisuje plik ze stałą `stale.windows` (monkeypatch z Pythona).
pub fn zapisz_jesli_inne_ze_stalymi(cel: &Path, tresc: &[u8], wykonywalny: bool, stale: &Stale) -> Result<bool, Blad> {
    zapisz_jesli_inne_z(cel, tresc, wykonywalny, stale.windows)
}

fn crc32(dane: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &bajt in dane {
        crc ^= u32::from(bajt);
        for _ in 0..8 {
            let bit = crc & 1;
            crc >>= 1;
            if bit != 0 {
                crc ^= 0xedb8_8320;
            }
        }
    }
    !crc
}

/// Strumień raw deflate z zlib (poziom domyślny, okno 15 bitów): te same bajty co `zipfile` z Pythona.
fn deflate_zlib(dane: &[u8]) -> Result<Vec<u8>, Blad> {
    let mut koder = DeflateEncoder::new(Vec::new(), Compression::default());
    koder.write_all(dane).map_err(Blad::bez_sciezki)?;
    koder.finish().map_err(Blad::bez_sciezki)
}

fn zbuduj_zip(pliki: &[(String, Vec<u8>)], data_zip: [u16; 6]) -> Result<Vec<u8>, Blad> {
    if data_zip[0] < 1980 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "ZIP does not support timestamps before 1980",
        ));
    }
    let dosdate = ((data_zip[0] - 1980) << 9) | (data_zip[1] << 5) | data_zip[2];
    let dostime = (data_zip[3] << 11) | (data_zip[4] << 5) | (data_zip[5] / 2);
    let system = if WINDOWS { 0u16 } else { 3u16 };
    let mut wynik = Vec::new();
    let mut centralne = Vec::new();
    for (nazwa, dane) in pliki {
        let offset = wynik.len() as u32;
        let nazwa_b = nazwa.as_bytes();
        let crc = crc32(dane);
        let skompresowane = deflate_zlib(dane)?;
        wynik.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        wynik.extend_from_slice(&20u16.to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(&8u16.to_le_bytes());
        wynik.extend_from_slice(&dostime.to_le_bytes());
        wynik.extend_from_slice(&dosdate.to_le_bytes());
        wynik.extend_from_slice(&crc.to_le_bytes());
        wynik.extend_from_slice(&(skompresowane.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(dane.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(nazwa_b.len() as u16).to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(nazwa_b);
        wynik.extend_from_slice(&skompresowane);
        centralne.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        centralne.extend_from_slice(&((system << 8) | 20).to_le_bytes());
        centralne.extend_from_slice(&20u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&8u16.to_le_bytes());
        centralne.extend_from_slice(&dostime.to_le_bytes());
        centralne.extend_from_slice(&dosdate.to_le_bytes());
        centralne.extend_from_slice(&crc.to_le_bytes());
        centralne.extend_from_slice(&(skompresowane.len() as u32).to_le_bytes());
        centralne.extend_from_slice(&(dane.len() as u32).to_le_bytes());
        centralne.extend_from_slice(&(nazwa_b.len() as u16).to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&(0o644u32 << 16).to_le_bytes());
        centralne.extend_from_slice(&offset.to_le_bytes());
        centralne.extend_from_slice(nazwa_b);
    }
    let cd_offset = wynik.len() as u32;
    let cd_size = centralne.len() as u32;
    wynik.extend_from_slice(&centralne);
    wynik.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    wynik.extend_from_slice(&(pliki.len() as u16).to_le_bytes());
    wynik.extend_from_slice(&(pliki.len() as u16).to_le_bytes());
    wynik.extend_from_slice(&cd_size.to_le_bytes());
    wynik.extend_from_slice(&cd_offset.to_le_bytes());
    wynik.extend_from_slice(&0u16.to_le_bytes());
    Ok(wynik)
}

/// Koło `jarvo_programy_floty`: moduł z jarvo/programy_floty.py i punkty wejścia console_scripts; stałe daty i
/// kolejność, więc ta sama treść źródła = te same bajty.
pub fn zbuduj_kolo<E, S>(sasiedzi: &mut S) -> Result<(String, Vec<u8>), E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    zbuduj_kolo_ze_stalymi(sasiedzi, &Stale::default())
}

/// Koło z jawnymi stałymi modułu (monkeypatch z Pythona).
pub fn zbuduj_kolo_ze_stalymi<E, S>(sasiedzi: &mut S, stale: &Stale) -> Result<(String, Vec<u8>), E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    let pary = sasiedzi.punkty_wejscia()?;
    let zrodlo = sasiedzi.zrodlo()?;
    let dist = format!("{}-{}.dist-info", stale.modul, stale.wersja_kola);
    let mut punkty = String::new();
    for (n, f) in &pary {
        punkty.push_str(&format!("{n} = {}:{f}\n", stale.modul));
    }
    let metadane = format!(
        "Metadata-Version: 2.1\nName: {}\nVersion: {}\nSummary: Programy floty Jarva (python3, \
         jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model, jarvo-ekran, tesseract)\n",
        stale.modul, stale.wersja_kola
    )
    .into_bytes();
    let wheel = b"Wheel-Version: 1.0\nGenerator: jarvo\nRoot-Is-Purelib: true\nTag: py3-none-any\n".to_vec();
    let wejscia = format!("[console_scripts]\n{punkty}").into_bytes();
    let mut pliki: Vec<(String, Vec<u8>)> = vec![
        (format!("{}.py", stale.modul), zrodlo),
        (format!("{dist}/METADATA"), metadane),
        (format!("{dist}/WHEEL"), wheel),
        (format!("{dist}/entry_points.txt"), wejscia),
    ];
    let mut rekordy = Vec::with_capacity(pliki.len() + 1);
    for (n, b) in &pliki {
        let skrot = base64url(&sha256_bajty(b));
        rekordy.push(format!("{n},sha256={skrot},{}", b.len()));
    }
    rekordy.push(format!("{dist}/RECORD,,"));
    pliki.push((format!("{dist}/RECORD"), (rekordy.join("\n") + "\n").into_bytes()));
    let bufor = zbuduj_zip(&pliki, stale.data_zip).map_err(E::from)?;
    Ok((format!("{}-{}-py3-none-any.whl", stale.modul, stale.wersja_kola), bufor))
}

fn trampolina_z<E, S>(venv_python: &Path, nazwa: &str, sasiedzi: &mut S, windows: bool) -> Result<PathBuf, E>
where
    S: Sasiedzi<E> + ?Sized,
{
    let venv = system::pathlib(venv_python.as_os_str());
    let rodzic = rodzic_pathlib(&venv);
    let wejscie = sasiedzi.wejscie_programu(nazwa)?;
    Ok(zlacz(&rodzic, &nazwa_pliku_z(&wejscie, windows)))
}

/// Program `nazwa` z bin-floty w Scripts venvu narzędzi: trampolina uv punktu wejścia.
pub fn trampolina<E, S>(venv_python: &Path, nazwa: &str, sasiedzi: &mut S) -> Result<PathBuf, E>
where
    S: Sasiedzi<E> + ?Sized,
{
    trampolina_z(venv_python, nazwa, sasiedzi, WINDOWS)
}

/// Trampolina ze stałą `stale.windows` (monkeypatch z Pythona).
pub fn trampolina_ze_stalymi<E, S>(
    venv_python: &Path,
    nazwa: &str,
    sasiedzi: &mut S,
    stale: &Stale,
) -> Result<PathBuf, E>
where
    S: Sasiedzi<E> + ?Sized,
{
    trampolina_z(venv_python, nazwa, sasiedzi, stale.windows)
}

/// Koło programów w venvie narzędzi (Windows). True = zainstalowano (inna treść niż w znaczniku venvu).
pub fn zainstaluj_kolo<E, S>(
    u: &Uklad,
    venv_python: &Path,
    uv: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    sasiedzi: &mut S,
) -> Result<bool, E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    zainstaluj_kolo_ze_stalymi(u, venv_python, uv, log, sasiedzi, &Stale::default())
}

/// Koło programów ze stałymi modułu (monkeypatch z Pythona).
pub fn zainstaluj_kolo_ze_stalymi<E, S>(
    u: &Uklad,
    venv_python: &Path,
    uv: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    sasiedzi: &mut S,
    stale: &Stale,
) -> Result<bool, E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    let venv_python = system::pathlib(venv_python.as_os_str());
    let uv = system::pathlib(uv.as_os_str());
    let (nazwa, tresc) = zbuduj_kolo_ze_stalymi(sasiedzi, stale)?;
    let suma = sha256_hex(&tresc);
    let venv = rodzic_pathlib(&rodzic_pathlib(&venv_python));
    let znacznik = zlacz(&venv, &stale.znacznik);
    let wpis = srodowisko::wczytaj_json(&znacznik);
    let zgadza = wpis.get("sha256").and_then(|v| v.as_str()) == Some(suma.as_str());
    if zgadza {
        let mut wszystkie = true;
        for n in &stale.wszystkie {
            if !trampolina_ze_stalymi(&venv_python, n, sasiedzi, stale)?.is_file() {
                wszystkie = false;
                break;
            }
        }
        if wszystkie {
            return Ok(false);
        }
    }
    let plik = zlacz_wiele(&system::pathlib(u.cache.as_os_str()), &["bin-floty", &nazwa]);
    zapisz_jesli_inne_z(&plik, &tresc, false, stale.windows).map_err(E::from)?;
    log(&format!("programy floty: koło {nazwa} w venvie narzędzi (bez sieci)"))?;
    let env = sasiedzi.env_uv(&venv_python)?;
    let argv = vec![
        tekst(&uv),
        "pip".to_owned(),
        "install".to_owned(),
        "--no-config".to_owned(),
        "--python".to_owned(),
        tekst(&venv_python),
        "--offline".to_owned(),
        "--no-index".to_owned(),
        "--no-deps".to_owned(),
        "--no-cache".to_owned(),
        "--reinstall".to_owned(),
        tekst(&plik),
    ];
    let cwd = system::pathlib(u.stan.as_os_str());
    let (kod, ogon) = sasiedzi.strumien(&argv, &cwd, &env)?;
    if kod != 0 {
        let koncowka: Vec<String> = ogon.iter().rev().take(6).rev().map(|x| format!("    {x}")).collect();
        return Err(E::from(Blad::komunikat(
            Rodzaj::Programy,
            format!(
                "uv pip install {nazwa} nie przeszedł (kod {kod}):\n{}",
                koncowka.join("\n")
            ),
        )));
    }
    let json = format!("{{\n  \"kolo\": \"{nazwa}\",\n  \"sha256\": \"{suma}\"\n}}\n");
    przenosne::zapisz_atomowo(&znacznik, json.as_bytes(), None, 20).map_err(E::from)?;
    Ok(true)
}

/// Programy floty w `u.bin_floty` dla venvu narzędzi `venv_python` (i Tesseracta, gdy jest). Zwraca nazwy zmienionych
/// plików (pusta lista = bez zmian). `BladProgramow`, gdy venvu albo uv nie ma.
pub fn przygotuj<E, S>(
    u: &Uklad,
    venv_python: &Path,
    uv: Option<&Path>,
    tesseract: Option<&Path>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    sasiedzi: &mut S,
) -> Result<Vec<String>, E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    przygotuj_ze_stalymi(u, venv_python, uv, tesseract, log, sasiedzi, &Stale::default())
}

/// Programy floty ze stałymi modułu (monkeypatch z Pythona).
pub fn przygotuj_ze_stalymi<E, S>(
    u: &Uklad,
    venv_python: &Path,
    uv: Option<&Path>,
    tesseract: Option<&Path>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    sasiedzi: &mut S,
    stale: &Stale,
) -> Result<Vec<String>, E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    let venv_python = system::pathlib(venv_python.as_os_str());
    if !venv_python.is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Programy,
            format!(
                "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
                tekst(&venv_python)
            ),
        )));
    }
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    fs::create_dir_all(&bin_dir).map_err(|e| E::from(Blad::systemu(e, &bin_dir)))?;
    let tesseract = tesseract.map(|p| system::pathlib(p.as_os_str()));
    let ma_tesseract = tesseract.as_ref().is_some_and(|p| p.is_file());
    let chce: Vec<&str> = stale
        .na_zywo
        .iter()
        .map(String::as_str)
        .chain(ma_tesseract.then_some("tesseract"))
        .collect();
    let mut zmiany: Vec<String> = Vec::new();
    if stale.windows {
        let uv_ok = uv.map(|p| system::pathlib(p.as_os_str())).filter(|p| p.is_file());
        let Some(uv) = uv_ok else {
            return Err(E::from(Blad::komunikat(
                Rodzaj::Programy,
                "brak uv (krok narzędzi się nie wykonał): programy floty na Windows robi uv",
            )));
        };
        if zainstaluj_kolo_ze_stalymi(u, &venv_python, &uv, log, sasiedzi, stale)? {
            zmiany.push(format!("koło {}", stale.modul));
        }
        for nazwa in chce.iter().copied() {
            let zrodlo = trampolina_ze_stalymi(&venv_python, nazwa, sasiedzi, stale)?;
            if !zrodlo.is_file() {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::Programy,
                    format!("uv nie zrobił programu {}", tekst(&zrodlo)),
                )));
            }
            let dane = fs::read(&zrodlo).map_err(|e| E::from(Blad::systemu(e, &zrodlo)))?;
            let plik_nazwa = nazwa_pliku_z(nazwa, stale.windows);
            if zapisz_jesli_inne_z(&zlacz(&bin_dir, &plik_nazwa), &dane, false, stale.windows).map_err(E::from)? {
                zmiany.push(plik_nazwa);
            }
        }
    } else {
        let dyspozytor = zlacz(&bin_dir, &format!("{}.py", stale.modul));
        let zrodlo = sasiedzi.zrodlo()?;
        if zapisz_jesli_inne_z(&dyspozytor, &zrodlo, false, stale.windows).map_err(E::from)? {
            zmiany.push(format!("{}.py", stale.modul));
        }
        for nazwa in chce.iter().copied() {
            let tresc = match nazwa {
                "python3" => skrypt_sh_z(&[tekst(&venv_python)], &stale.znacznik_sh),
                "tesseract" => match &tesseract {
                    Some(t) => skrypt_sh_z(&[tekst(t)], &stale.znacznik_sh),
                    None => continue,
                },
                _ => skrypt_sh_z(
                    &[tekst(&venv_python), tekst(&dyspozytor), nazwa.to_owned()],
                    &stale.znacznik_sh,
                ),
            };
            if zapisz_jesli_inne_z(&zlacz(&bin_dir, nazwa), &tresc, true, stale.windows).map_err(E::from)? {
                zmiany.push(nazwa.to_owned());
            }
        }
    }
    for nazwa in &stale.wszystkie {
        let plik_nazwa = nazwa_pliku_z(nazwa, stale.windows);
        let p = zlacz(&bin_dir, &plik_nazwa);
        if !chce.contains(&nazwa.as_str()) && p.is_file() {
            fs::remove_file(&p).map_err(|e| E::from(Blad::systemu(e, &p)))?;
            zmiany.push(format!("-{plik_nazwa}"));
        }
    }
    for z in &zmiany {
        log(&format!("programy floty: {z}"))?;
    }
    Ok(zmiany)
}

fn jest_program(p: &Path, windows: bool) -> Result<bool, Blad> {
    if !p.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        if windows {
            return Ok(true);
        }
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?;
        Ok(meta.permissions().mode() & 0o100 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = (p, windows);
        Ok(true)
    }
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor), w kolejności `WSZYSTKIE`.
pub fn sprawdz(u: &Uklad) -> Result<Vec<(String, bool)>, Blad> {
    sprawdz_ze_stalymi(u, &Stale::default())
}

/// Programy floty ze stałymi modułu (monkeypatch z Pythona).
pub fn sprawdz_ze_stalymi(u: &Uklad, stale: &Stale) -> Result<Vec<(String, bool)>, Blad> {
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    let mut wynik = Vec::with_capacity(stale.wszystkie.len());
    for nazwa in &stale.wszystkie {
        let p = zlacz(&bin_dir, &nazwa_pliku_z(nazwa, stale.windows));
        wynik.push((nazwa.clone(), jest_program(&p, stale.windows)?));
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io::Read as _;

    use super::*;
    use crate::testowe::Katalog;

    struct WywolanieStrumienia {
        argv: Vec<String>,
        cwd: PathBuf,
        env: Vec<(String, String)>,
    }

    struct Atrapa {
        punkty: Vec<(String, String)>,
        wejscia: HashMap<String, String>,
        zrodlo: Vec<u8>,
        strumien: (i32, Vec<String>),
        env: Vec<(String, String)>,
        wywolania_strumien: Vec<WywolanieStrumienia>,
        wywolania_env: Vec<PathBuf>,
    }

    impl Atrapa {
        fn nowa() -> Self {
            let punkty = vec![
                ("jarvo-tts".to_owned(), "jarvo_tts".to_owned()),
                ("jarvo-stt".to_owned(), "jarvo_stt".to_owned()),
                ("jarvo-klucz".to_owned(), "jarvo_klucz".to_owned()),
                ("jarvo-model".to_owned(), "jarvo_model".to_owned()),
                ("jarvo-ekran".to_owned(), "jarvo_ekran".to_owned()),
                ("jarvo-python3".to_owned(), "python3".to_owned()),
                ("jarvo-tesseract".to_owned(), "tesseract".to_owned()),
            ];
            let wejscia = HashMap::from([
                ("python3".to_owned(), "jarvo-python3".to_owned()),
                ("tesseract".to_owned(), "jarvo-tesseract".to_owned()),
                ("jarvo-tts".to_owned(), "jarvo-tts".to_owned()),
                ("jarvo-stt".to_owned(), "jarvo-stt".to_owned()),
                ("jarvo-klucz".to_owned(), "jarvo-klucz".to_owned()),
                ("jarvo-model".to_owned(), "jarvo-model".to_owned()),
                ("jarvo-ekran".to_owned(), "jarvo-ekran".to_owned()),
            ]);
            Atrapa {
                punkty,
                wejscia,
                zrodlo: b"print('flota')\n".to_vec(),
                strumien: (0, vec!["ok".to_owned()]),
                env: vec![("UV_CACHE_DIR".to_owned(), "/cache/uv".to_owned())],
                wywolania_strumien: Vec::new(),
                wywolania_env: Vec::new(),
            }
        }
    }

    impl Sasiedzi<Blad> for Atrapa {
        fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, Blad> {
            Ok(self.punkty.clone())
        }

        fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, Blad> {
            self.wejscia
                .get(nazwa)
                .cloned()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa))
        }

        fn zrodlo(&mut self) -> Result<Vec<u8>, Blad> {
            Ok(self.zrodlo.clone())
        }

        fn strumien(
            &mut self,
            argv: &[String],
            cwd: &Path,
            env: &[(String, String)],
        ) -> Result<(i32, Vec<String>), Blad> {
            self.wywolania_strumien.push(WywolanieStrumienia {
                argv: argv.to_vec(),
                cwd: cwd.to_path_buf(),
                env: env.to_vec(),
            });
            Ok(self.strumien.clone())
        }

        fn env_uv(&mut self, venv_python: &Path) -> Result<Vec<(String, String)>, Blad> {
            self.wywolania_env.push(venv_python.to_path_buf());
            Ok(self.env.clone())
        }
    }

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("j");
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

    fn przygotuj_venv(u: &Uklad) -> PathBuf {
        let venv = u.program.join("venvs").join("narzedzia-abc");
        let python =
            venv.join(if WINDOWS { "Scripts" } else { "bin" })
                .join(if WINDOWS { "python.exe" } else { "python" });
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        python
    }

    fn u32_le(dane: &[u8], i: usize) -> usize {
        usize::try_from(u32::from_le_bytes([dane[i], dane[i + 1], dane[i + 2], dane[i + 3]])).unwrap()
    }

    fn hex_bajty(tekst: &str) -> Vec<u8> {
        let cyfra = |c: u8| match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("zły znak hex"),
        };
        tekst
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|para| (cyfra(para[0]) << 4) | cyfra(para[1]))
            .collect()
    }

    /// Koło wygenerowane przez Pythona (`zipfile.ZipFile(..., ZIP_DEFLATED)` z zlib) dla danych z `Atrapa::nowa`.
    const KOLO_PYTHON: &str = concat!(
        "504b030414000000080000002100e78e03d3110000000f000000170000006a6172766f5f70726f6772616d795f666c6f",
        "74792e70792b28cacc2bd1504fcbc92f4954d7e40200504b030414000000080000002100cb1255547d000000ae000000",
        "2b0000006a6172766f5f70726f6772616d795f666c6f74792d312e302e646973742d696e666f2f4d455441444154413d",
        "8ccb0ac2400c45f7f315592ab4c5ea6e3e415004c16d096d7c753229995418bf5e51c7dd3970eedd91e18086f58934dd",
        "247a5837addb2393873bea43ba49e5a2c8b93b07b1ecfe5ddbacdc716646cd1e0ebf083e116cdf4b84c594ed2a71537d",
        "9f6ab3543099151cc3dc3f8bb00c148ad0a8182b304a89147b5bba17504b030414000000080000002100b2b831184e00",
        "00004c000000280000006a6172766f5f70726f6772616d795f666c6f74792d312e302e646973742d696e666f2f574845",
        "454c0bcf484dcdd10d4b2d2acecccfb35230d433e0724fcd4b2d4a2cc92fb252c84a2c2acbe70acacf2fd1f52cd60d28",
        "2d4acdc94cb25228292a4de50a494cb75228a834d6cdcbcf4bd54dccabe40200504b03041400000008000000210096de",
        "72707800000053010000330000006a6172766f5f70726f6772616d795f666c6f74792d312e302e646973742d696e666f",
        "2f656e7472795f706f696e74732e7478747dd03d0e83300c05e09d5370814e6c483d495545516a7e4a8823db450aa727",
        "0a2e1bd92cbfcfc3f3cb6160f460d8d11c85dfcdd7d2860f116e9f6d994d241cc9aec90c1e25f5e73203a52c52a71928",
        "5dfccfed755c88f2153fe0ebbc10e5b0900d755e88f29864c2d0dd1d68fcff07300359775bf502cd01504b0304140000",
        "0008000000210045723b2803010000a7010000290000006a6172766f5f70726f6772616d795f666c6f74792d312e302e",
        "646973742d696e666f2f5245434f52448dcdbb7682300000d0dd6f099400913a7488125f8787200abae4a015e4950448",
        "45faf59ddc3af803f79669f7e054743cefd266a459cde5a88a11f4f75447d3af30fdb4baf238a31e94ae7f34ed1da289",
        "132515c37de2e8d8ab7ec9da3bef722700104dca7f3405aa9afa5df4522958c63f5c12611b47f8355c42a1633f674eb0",
        "9eef6f8d5db16899b9712d5637b4d0379e965cbc6b7536eedb0d8096f94e11af09715efe322f60dc36e7bba1e70c0d54",
        "0c0dba56e1617f50da945eb6cf95e22f09acb398036bfa0e7f63b21ba9e00593bd2a9ff235514a0e3f9e29e43370ac2a",
        "81fc34a00df4497b7aa4c46afad69c0fd7635e47a5060c63f64e1592851fda004cfe00504b0102140314000000080000",
        "002100e78e03d3110000000f000000170000000000000000000000a401000000006a6172766f5f70726f6772616d795f",
        "666c6f74792e7079504b0102140314000000080000002100cb1255547d000000ae0000002b0000000000000000000000",
        "a401460000006a6172766f5f70726f6772616d795f666c6f74792d312e302e646973742d696e666f2f4d455441444154",
        "41504b0102140314000000080000002100b2b831184e0000004c000000280000000000000000000000a4010c0100006a",
        "6172766f5f70726f6772616d795f666c6f74792d312e302e646973742d696e666f2f574845454c504b01021403140000",
        "0008000000210096de72707800000053010000330000000000000000000000a401a00100006a6172766f5f70726f6772",
        "616d795f666c6f74792d312e302e646973742d696e666f2f656e7472795f706f696e74732e747874504b010214031400",
        "000008000000210045723b2803010000a7010000290000000000000000000000a401690200006a6172766f5f70726f67",
        "72616d795f666c6f74792d312e302e646973742d696e666f2f5245434f5244504b05060000000005000500ac010000b3",
        "0300000000",
    );

    /// Parsuje wpisy lokalne zipa zbudowanego przez `zbuduj_zip` i zwraca (nazwa, treść, metoda).
    fn czytaj_zip(dane: &[u8]) -> Vec<(String, Vec<u8>, u16)> {
        let mut wynik = Vec::new();
        let mut i = 0usize;
        while i + 30 <= dane.len()
            && dane[i] == 0x50
            && dane[i + 1] == 0x4b
            && dane[i + 2] == 0x03
            && dane[i + 3] == 0x04
        {
            let metoda = u16::from_le_bytes([dane[i + 8], dane[i + 9]]);
            let dlugosc_nazwy = usize::from(u16::from_le_bytes([dane[i + 26], dane[i + 27]]));
            let dlugosc_extra = usize::from(u16::from_le_bytes([dane[i + 28], dane[i + 29]]));
            let start_nazwy = i + 30;
            let nazwa = String::from_utf8(dane[start_nazwy..start_nazwy + dlugosc_nazwy].to_vec()).unwrap();
            let start_danych = start_nazwy + dlugosc_nazwy + dlugosc_extra;
            let skompresowane = u32_le(dane, i + 18);
            let koniec = start_danych + skompresowane;
            let strumien = &dane[start_danych..koniec];
            let mut tresc = Vec::new();
            flate2::read::DeflateDecoder::new(strumien)
                .read_to_end(&mut tresc)
                .unwrap();
            wynik.push((nazwa, tresc, metoda));
            i = koniec;
        }
        wynik
    }

    #[test]
    fn nazwa_pliku_i_stale() {
        assert_eq!(nazwa_pliku("python3"), if WINDOWS { "python3.exe" } else { "python3" });
        assert_eq!(SKRYPTY.len(), 5);
        assert_eq!(NA_ZYWO[0], "python3");
        assert_eq!(WSZYSTKIE[WSZYSTKIE.len() - 1], "tesseract");
        assert_eq!(DATA_ZIP, [1980, 1, 1, 0, 0, 0]);
    }

    #[test]
    fn zrodlo_bez_crlf_i_z_repo() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("programy_floty.py");
        fs::write(&p, b"a\r\nb\rc\r\n\r\n").unwrap();
        assert_eq!(zrodlo(&p).unwrap(), b"a\nb\rc\n\n");
        let blad = zrodlo(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let dane = zrodlo(&zrodlo_w(&repo.join("jarvo"))).unwrap();
        assert!(!dane.windows(2).any(|w| w == b"\r\n"));
        assert!(dane.windows(18).any(|w| w == b"def uruchom_skrypt"));
    }

    #[test]
    fn zbuduj_kolo_odtwarzalne_i_z_punktami_wejscia() {
        let mut atrapa = Atrapa::nowa();
        let (nazwa, kolo) = zbuduj_kolo(&mut atrapa).unwrap();
        assert_eq!(nazwa, "jarvo_programy_floty-1.0-py3-none-any.whl");
        let (nazwa2, kolo2) = zbuduj_kolo(&mut atrapa).unwrap();
        assert_eq!(nazwa, nazwa2);
        assert_eq!(kolo, kolo2);
        let mut oczekiwane = hex_bajty(KOLO_PYTHON);
        if WINDOWS {
            let mut i = 0;
            while i + 46 <= oczekiwane.len() {
                if oczekiwane[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] {
                    oczekiwane[i + 5] = 0;
                }
                i += 1;
            }
        }
        assert_eq!(kolo, oczekiwane);
        let wpisy = czytaj_zip(&kolo);
        let nazwy: Vec<&str> = wpisy.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(
            nazwy,
            vec![
                "jarvo_programy_floty.py",
                "jarvo_programy_floty-1.0.dist-info/METADATA",
                "jarvo_programy_floty-1.0.dist-info/WHEEL",
                "jarvo_programy_floty-1.0.dist-info/entry_points.txt",
                "jarvo_programy_floty-1.0.dist-info/RECORD",
            ]
        );
        assert!(wpisy.iter().all(|(_, _, metoda)| *metoda == 8));
        assert_eq!(wpisy[0].1, b"print('flota')\n");
        let punkty = String::from_utf8(wpisy[3].1.clone()).unwrap();
        for program in [
            "jarvo-python3",
            "jarvo-tts",
            "jarvo-stt",
            "jarvo-klucz",
            "jarvo-model",
            "jarvo-ekran",
            "jarvo-tesseract",
        ] {
            assert!(punkty.contains(format!("{program} = jarvo_programy_floty:").as_str()));
        }
        assert!(!punkty.contains("\npython3 = ") && !punkty.contains("\ntesseract = "));
        let rekord = String::from_utf8(wpisy[4].1.clone()).unwrap();
        assert_eq!(
            rekord,
            "jarvo_programy_floty.py,sha256=Ra87rjV9_N1tMOV4DP5_XLTXknAsXL2ANkzEHNZPgLQ,15\n\
             jarvo_programy_floty-1.0.dist-info/METADATA,sha256=bRp2AOgnLQHBSemDknTFfMWlpGe5C2IN0XbNckZ3hJI,174\n\
             jarvo_programy_floty-1.0.dist-info/WHEEL,sha256=Fgi1WqmZh32gn5w_pwm5ckRUSU-qa_bJxG-OFE1lfWo,76\n\
             jarvo_programy_floty-1.0.dist-info/entry_points.txt,sha256=__EUuN4ptxQL7kX1oYw5I1OEqYvaE7msq4BwcVglTj0,339\n\
             jarvo_programy_floty-1.0.dist-info/RECORD,,\n"
        );
        let metadane = String::from_utf8(wpisy[1].1.clone()).unwrap();
        assert!(metadane.starts_with("Metadata-Version: 2.1\nName: jarvo_programy_floty\nVersion: 1.0\n"));
        let wheel = String::from_utf8(wpisy[2].1.clone()).unwrap();
        assert_eq!(
            wheel,
            "Wheel-Version: 1.0\nGenerator: jarvo\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
        );
    }

    #[test]
    fn deflate_zlib_jak_python() {
        assert_eq!(
            deflate_zlib(b"print('flota')\n").unwrap(),
            hex_bajty("2b28cacc2bd1504fcbc92f4954d7e40200")
        );
        assert_eq!(deflate_zlib(b"").unwrap(), hex_bajty("0300"));
    }

    #[test]
    fn zbuduj_kolo_ze_stalymi_zmienia_nazwy_i_date() {
        let mut atrapa = Atrapa::nowa();
        let stale = Stale {
            modul: "inny_modul".to_owned(),
            wersja_kola: "2.0".to_owned(),
            data_zip: [2024, 5, 6, 7, 8, 10],
            ..Stale::default()
        };
        let (nazwa, kolo) = zbuduj_kolo_ze_stalymi(&mut atrapa, &stale).unwrap();
        assert_eq!(nazwa, "inny_modul-2.0-py3-none-any.whl");
        assert_eq!(u16::from_le_bytes([kolo[10], kolo[11]]), 0x3905);
        assert_eq!(u16::from_le_bytes([kolo[12], kolo[13]]), 0x58a6);
        let wpisy = czytaj_zip(&kolo);
        let nazwy: Vec<&str> = wpisy.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(
            nazwy,
            vec![
                "inny_modul.py",
                "inny_modul-2.0.dist-info/METADATA",
                "inny_modul-2.0.dist-info/WHEEL",
                "inny_modul-2.0.dist-info/entry_points.txt",
                "inny_modul-2.0.dist-info/RECORD",
            ]
        );
        let punkty = String::from_utf8(wpisy[3].1.clone()).unwrap();
        assert!(punkty.contains("jarvo-tts = inny_modul:jarvo_tts"));
        let rekord = String::from_utf8(wpisy[4].1.clone()).unwrap();
        assert!(rekord.contains("inny_modul.py,sha256="));
        assert!(rekord.ends_with("inny_modul-2.0.dist-info/RECORD,,\n"));
    }

    #[test]
    fn zbuduj_kolo_ze_stalymi_odrzuca_rok_przed_1980() {
        let mut atrapa = Atrapa::nowa();
        let stale = Stale {
            data_zip: [1979, 1, 1, 0, 0, 0],
            ..Stale::default()
        };
        match zbuduj_kolo_ze_stalymi(&mut atrapa, &stale).unwrap_err() {
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            } => assert_eq!(tekst, "ZIP does not support timestamps before 1980"),
            inny => panic!("zły błąd: {inny}"),
        }
    }

    #[test]
    fn nazwa_pliku_skrypt_i_zapis_ze_stalymi() {
        let stale = Stale {
            windows: true,
            znacznik_sh: "# inny".to_owned(),
            ..Stale::default()
        };
        assert_eq!(nazwa_pliku_ze_stalymi("python3", &stale), "python3.exe");
        let bez = Stale {
            windows: false,
            ..stale.clone()
        };
        assert_eq!(nazwa_pliku_ze_stalymi("python3", &bez), "python3");
        let sh = skrypt_sh_ze_stalymi(&["/x/python".to_owned()], &stale);
        let tekst = String::from_utf8(sh).unwrap();
        assert_eq!(
            tekst,
            "#!/bin/sh\n# inny\nunset PYTHONPATH PYTHONHOME\nexec /x/python \"$@\"\n"
        );
        let t = Katalog::nowy();
        let cel = t.sciezka().join("bin-floty").join("program");
        assert!(zapisz_jesli_inne_ze_stalymi(&cel, b"abc", false, &stale).unwrap());
        assert_eq!(fs::read(&cel).unwrap(), b"abc");
        assert!(!zapisz_jesli_inne_ze_stalymi(&cel, b"abc", false, &stale).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn sprawdz_ze_stalymi_zmienia_windows() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let bin_dir = u.program.join("bin-floty");
        fs::create_dir_all(&bin_dir).unwrap();
        let p = bin_dir.join("python3");
        fs::write(&p, b"").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        let stale = Stale {
            windows: false,
            wszystkie: vec!["python3".to_owned()],
            ..Stale::default()
        };
        assert_eq!(
            sprawdz_ze_stalymi(&u, &stale).unwrap(),
            vec![("python3".to_owned(), false)]
        );
        fs::write(bin_dir.join("python3.exe"), b"").unwrap();
        let stale_windows = Stale { windows: true, ..stale };
        assert_eq!(
            sprawdz_ze_stalymi(&u, &stale_windows).unwrap(),
            vec![("python3".to_owned(), true)]
        );
    }

    #[test]
    fn zapisz_jesli_inne_i_tryb_wykonywalny() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("bin-floty").join("program");
        assert!(zapisz_jesli_inne(&cel, b"abc", false).unwrap());
        assert_eq!(fs::read(&cel).unwrap(), b"abc");
        assert!(!zapisz_jesli_inne(&cel, b"abc", false).unwrap());
        assert!(zapisz_jesli_inne(&cel, b"abcd", false).unwrap());
        assert_eq!(fs::read(&cel).unwrap(), b"abcd");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(zapisz_jesli_inne(&cel, b"abcd", true).unwrap());
            assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o755);
            assert!(!zapisz_jesli_inne(&cel, b"abcd", true).unwrap());
            let drugi = t.sciezka().join("bin-floty").join("python3");
            assert!(zapisz_jesli_inne(&drugi, b"x", true).unwrap());
            assert_eq!(fs::metadata(&drugi).unwrap().permissions().mode() & 0o777, 0o755);
            assert!(!zapisz_jesli_inne(&drugi, b"x", true).unwrap());
        }
    }

    #[test]
    fn skrypt_sh_cytuje_argumenty() {
        let sh = skrypt_sh(&[
            "/x/venv/bin/python".to_owned(),
            "/x/jarvo_programy_floty.py".to_owned(),
            "jarvo-tts".to_owned(),
        ]);
        let tekst = String::from_utf8(sh).unwrap();
        let linie: Vec<&str> = tekst.lines().collect();
        assert_eq!(linie[0], "#!/bin/sh");
        assert_eq!(linie[1], ZNACZNIK_SH);
        assert_eq!(linie[2], "unset PYTHONPATH PYTHONHOME");
        assert_eq!(
            linie[3],
            "exec /x/venv/bin/python /x/jarvo_programy_floty.py jarvo-tts \"$@\""
        );
        let dziwne = skrypt_sh(&[
            String::new(),
            "a b".to_owned(),
            "it's".to_owned(),
            "bezpieczne-1:@%+=:,./_".to_owned(),
        ]);
        assert_eq!(
            String::from_utf8(dziwne).unwrap(),
            format!(
                "#!/bin/sh\n{ZNACZNIK_SH}\nunset PYTHONPATH PYTHONHOME\nexec '' 'a b' 'it'\"'\"'s' \
                 bezpieczne-1:@%+=:,./_ \"$@\"\n"
            )
        );
    }

    #[test]
    fn trampolina_z_punktu_wejscia() {
        let mut atrapa = Atrapa::nowa();
        let venv_python = Path::new("venvs")
            .join("narzedzia-abc")
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "python.exe" } else { "python" });
        let rodzic = venv_python.parent().unwrap();
        assert_eq!(
            trampolina(&venv_python, "python3", &mut atrapa).unwrap(),
            rodzic.join(nazwa_pliku("jarvo-python3"))
        );
        assert_eq!(
            trampolina(&venv_python, "jarvo-tts", &mut atrapa).unwrap(),
            rodzic.join(nazwa_pliku("jarvo-tts"))
        );
        let blad = trampolina(&venv_python, "nie-ma", &mut atrapa).unwrap_err();
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                tekst,
            } => assert_eq!(tekst, "nie-ma"),
            inny => panic!("zły błąd: {inny}"),
        }
    }

    #[test]
    fn zainstaluj_kolo_pierwszy_i_drugi_przebieg() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let uv = t.sciezka().join("uv");
        let mut atrapa = Atrapa::nowa();
        let logi = RefCell::new(Vec::new());
        let mut log = |tekst: &str| -> Result<(), Blad> {
            logi.borrow_mut().push(tekst.to_owned());
            Ok(())
        };
        assert!(zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa).unwrap());
        let nazwa_kola = "jarvo_programy_floty-1.0-py3-none-any.whl";
        let plik = u.cache.join("bin-floty").join(nazwa_kola);
        assert!(plik.is_file());
        let komunikat = format!("programy floty: koło {nazwa_kola} w venvie narzędzi (bez sieci)");
        assert_eq!(*logi.borrow(), vec![komunikat]);
        assert_eq!(atrapa.wywolania_env, vec![venv_python.clone()]);
        let wywolanie = &atrapa.wywolania_strumien[0];
        assert_eq!(wywolanie.argv[0], tekst(&uv));
        assert_eq!(wywolanie.argv[1].as_str(), "pip");
        assert_eq!(wywolanie.argv[2].as_str(), "install");
        assert_eq!(wywolanie.argv[3].as_str(), "--no-config");
        assert_eq!(wywolanie.argv[4].as_str(), "--python");
        assert_eq!(wywolanie.argv[5], tekst(&venv_python));
        assert_eq!(wywolanie.argv[6].as_str(), "--offline");
        assert_eq!(wywolanie.argv[7].as_str(), "--no-index");
        assert_eq!(wywolanie.argv[8].as_str(), "--no-deps");
        assert_eq!(wywolanie.argv[9].as_str(), "--no-cache");
        assert_eq!(wywolanie.argv[10].as_str(), "--reinstall");
        assert_eq!(wywolanie.argv[11], tekst(&plik));
        assert_eq!(wywolanie.cwd, u.stan);
        assert_eq!(wywolanie.env, atrapa.env);
        let znacznik = venv_python.parent().unwrap().parent().unwrap().join(ZNACZNIK);
        let wpis: serde_json::Value = serde_json::from_str(&fs::read_to_string(&znacznik).unwrap()).unwrap();
        assert_eq!(wpis["kolo"], nazwa_kola);
        assert_eq!(wpis["sha256"], sha256_hex(&fs::read(&plik).unwrap()));
        for n in WSZYSTKIE {
            let p = trampolina(&venv_python, n, &mut atrapa).unwrap();
            fs::write(&p, b"trampolina").unwrap();
        }
        assert!(!zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa).unwrap());
        assert_eq!(atrapa.wywolania_strumien.len(), 1);
        assert_eq!(logi.borrow().len(), 1);
    }

    #[test]
    fn zainstaluj_kolo_blad_uv_z_ogonem() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let uv = t.sciezka().join("uv");
        let mut atrapa = Atrapa::nowa();
        atrapa.strumien = (
            7,
            vec![
                "a".to_owned(),
                "b".to_owned(),
                "c".to_owned(),
                "d".to_owned(),
                "e".to_owned(),
                "f".to_owned(),
                "g".to_owned(),
            ],
        );
        let mut log = |_tekst: &str| -> Result<(), Blad> { Ok(()) };
        let blad = zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa).unwrap_err();
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Programy,
                tekst,
            } => assert_eq!(
                tekst,
                "uv pip install jarvo_programy_floty-1.0-py3-none-any.whl nie przeszedł (kod 7):\n    b\n    \
                 c\n    d\n    e\n    f\n    g"
            ),
            inny => panic!("zły błąd: {inny}"),
        }
        let znacznik = venv_python.parent().unwrap().parent().unwrap().join(ZNACZNIK);
        assert!(!znacznik.exists());
    }

    #[cfg(not(windows))]
    #[test]
    fn przygotuj_posix_i_sprzatanie() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let tess = t.sciezka().join("tess").join("tesseract");
        fs::create_dir_all(tess.parent().unwrap()).unwrap();
        fs::write(&tess, b"").unwrap();
        let mut atrapa = Atrapa::nowa();
        let logi = RefCell::new(Vec::new());
        let mut log = |tekst: &str| -> Result<(), Blad> {
            logi.borrow_mut().push(tekst.to_owned());
            Ok(())
        };
        let zmiany = przygotuj(&u, &venv_python, None, Some(&tess), &mut log, &mut atrapa).unwrap();
        assert_eq!(
            zmiany,
            vec![
                "jarvo_programy_floty.py".to_owned(),
                "python3".to_owned(),
                "jarvo-tts".to_owned(),
                "jarvo-stt".to_owned(),
                "jarvo-klucz".to_owned(),
                "jarvo-model".to_owned(),
                "jarvo-ekran".to_owned(),
                "tesseract".to_owned(),
            ]
        );
        let bin_dir = u.program.join("bin-floty");
        assert_eq!(
            fs::read(bin_dir.join("jarvo_programy_floty.py")).unwrap(),
            atrapa.zrodlo
        );
        assert_eq!(
            fs::read_to_string(bin_dir.join("python3")).unwrap(),
            String::from_utf8(skrypt_sh(&[tekst(&venv_python)])).unwrap()
        );
        assert_eq!(
            fs::read_to_string(bin_dir.join("jarvo-tts")).unwrap(),
            String::from_utf8(skrypt_sh(&[
                tekst(&venv_python),
                tekst(&bin_dir.join("jarvo_programy_floty.py")),
                "jarvo-tts".to_owned(),
            ]))
            .unwrap()
        );
        assert_eq!(
            fs::read_to_string(bin_dir.join("tesseract")).unwrap(),
            String::from_utf8(skrypt_sh(&[tekst(&tess)])).unwrap()
        );
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            fs::metadata(bin_dir.join("python3")).unwrap().permissions().mode() & 0o100,
            0
        );
        assert_eq!(logi.borrow().len(), 8);
        assert_eq!(
            przygotuj(&u, &venv_python, None, Some(&tess), &mut log, &mut atrapa).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(logi.borrow().len(), 8);
        assert_eq!(
            przygotuj(&u, &venv_python, None, None, &mut log, &mut atrapa).unwrap(),
            vec![format!("-{}", nazwa_pliku("tesseract"))]
        );
        assert!(!bin_dir.join(nazwa_pliku("tesseract")).exists());
        let programy = sprawdz(&u).unwrap();
        let mapa: HashMap<&str, bool> = programy.iter().map(|(n, j)| (n.as_str(), *j)).collect();
        assert!(mapa["python3"] && !mapa["tesseract"]);
    }

    #[test]
    fn przygotuj_brak_pythona_venvu() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut atrapa = Atrapa::nowa();
        let mut log = |_tekst: &str| -> Result<(), Blad> { Ok(()) };
        let brak = u.program.join("venvs").join("nie-ma").join("bin").join("python");
        let blad = przygotuj(&u, &brak, None, None, &mut log, &mut atrapa).unwrap_err();
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Programy,
                tekst: komunikat,
            } => assert_eq!(
                komunikat,
                format!(
                    "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
                    tekst(&brak)
                )
            ),
            inny => panic!("zły błąd: {inny}"),
        }
        assert!(!u.program.join("bin-floty").exists());
    }

    #[test]
    fn sprawdz_programy_i_prawo_wykonywania() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let bin_dir = u.program.join("bin-floty");
        fs::create_dir_all(&bin_dir).unwrap();
        for nazwa in [
            "python3",
            "jarvo-tts",
            "jarvo-stt",
            "jarvo-klucz",
            "jarvo-model",
            "jarvo-ekran",
            "tesseract",
        ] {
            if nazwa == "jarvo-klucz" {
                continue;
            }
            let p = bin_dir.join(nazwa_pliku(nazwa));
            fs::write(&p, b"").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let tryb = if nazwa == "jarvo-tts" { 0o644 } else { 0o755 };
                fs::set_permissions(&p, fs::Permissions::from_mode(tryb)).unwrap();
            }
        }
        let programy = sprawdz(&u).unwrap();
        let nazwy: Vec<&str> = programy.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nazwy, WSZYSTKIE.to_vec());
        let mapa: HashMap<&str, bool> = programy.iter().map(|(n, j)| (n.as_str(), *j)).collect();
        assert!(mapa["python3"]);
        assert_eq!(mapa["jarvo-tts"], WINDOWS);
        assert!(mapa["jarvo-stt"]);
        assert!(!mapa["jarvo-klucz"]);
        assert!(mapa["jarvo-model"] && mapa["jarvo-ekran"] && mapa["tesseract"]);
    }
}
