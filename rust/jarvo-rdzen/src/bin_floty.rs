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
use std::io;
use std::path::{Path, PathBuf};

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

/// `f"{nazwa}.exe" if WINDOWS else nazwa`.
pub fn nazwa_pliku(nazwa: &str) -> String {
    if WINDOWS {
        format!("{nazwa}.exe")
    } else {
        nazwa.to_owned()
    }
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
    let bezpieczny = |z: char| {
        z.is_ascii_alphanumeric() || matches!(z, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    };
    if s.chars().all(bezpieczny) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Skrypt sh: `exec <argv> "$@"` (sygnały i kod wyjścia idą wprost). Bez PYTHONPATH i PYTHONHOME wołającego.
pub fn skrypt_sh(argv: &[String]) -> Vec<u8> {
    let cytowane: Vec<String> = argv.iter().map(|a| shlex_quote(a)).collect();
    format!(
        "#!/bin/sh\n{ZNACZNIK_SH}\nunset PYTHONPATH PYTHONHOME\nexec {} \"$@\"\n",
        cytowane.join(" ")
    )
    .into_bytes()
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

/// Zapisuje plik, gdy treść się różni (albo gdy plik wykonywalny nie ma prawa wykonywania). True = zmieniono.
pub fn zapisz_jesli_inne(cel: &Path, tresc: &[u8], wykonywalny: bool) -> Result<bool, Blad> {
    let cel = system::pathlib(cel.as_os_str());
    let ten_sam = cel.is_file() && matches!(fs::read(&cel), Ok(dane) if dane.as_slice() == tresc);
    if ten_sam {
        let trzeba_tryb = wykonywalny && !WINDOWS && !ma_wykonanie(&cel);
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

/// Poprawny strumień raw deflate ze wpisami bez kompresji (BTYPE 00): wpisy zip mają metodę 8 jak w Pythonie,
/// a kod nie potrzebuje zewnętrznej biblioteki do kompresji.
fn deflate_stored(dane: &[u8]) -> Vec<u8> {
    if dane.is_empty() {
        return vec![0x01, 0x00, 0x00, 0xff, 0xff];
    }
    let mut wynik = Vec::with_capacity(dane.len() + 5 * dane.len().div_ceil(65535));
    let mut reszta = dane;
    while !reszta.is_empty() {
        let ile = reszta.len().min(65535);
        let ostatni = ile == reszta.len();
        wynik.push(if ostatni { 0x01 } else { 0x00 });
        let dlugosc = ile as u16;
        wynik.extend_from_slice(&dlugosc.to_le_bytes());
        wynik.extend_from_slice(&(!dlugosc).to_le_bytes());
        wynik.extend_from_slice(&reszta[..ile]);
        reszta = &reszta[ile..];
    }
    wynik
}

fn zbuduj_zip(pliki: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut wynik = Vec::new();
    let mut centralne = Vec::new();
    for (nazwa, dane) in pliki {
        let offset = wynik.len() as u32;
        let nazwa_b = nazwa.as_bytes();
        let crc = crc32(dane);
        let skompresowane = deflate_stored(dane);
        wynik.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        wynik.extend_from_slice(&20u16.to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(&8u16.to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(&0x21u16.to_le_bytes());
        wynik.extend_from_slice(&crc.to_le_bytes());
        wynik.extend_from_slice(&(skompresowane.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(dane.len() as u32).to_le_bytes());
        wynik.extend_from_slice(&(nazwa_b.len() as u16).to_le_bytes());
        wynik.extend_from_slice(&0u16.to_le_bytes());
        wynik.extend_from_slice(nazwa_b);
        wynik.extend_from_slice(&skompresowane);
        centralne.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        centralne.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
        centralne.extend_from_slice(&20u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&8u16.to_le_bytes());
        centralne.extend_from_slice(&0u16.to_le_bytes());
        centralne.extend_from_slice(&0x21u16.to_le_bytes());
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
    wynik
}

/// Koło `jarvo_programy_floty`: moduł z jarvo/programy_floty.py i punkty wejścia console_scripts; stałe daty i
/// kolejność, więc ta sama treść źródła = te same bajty.
pub fn zbuduj_kolo<E, S>(sasiedzi: &mut S) -> Result<(String, Vec<u8>), E>
where
    E: From<Blad>,
    S: Sasiedzi<E> + ?Sized,
{
    let pary = sasiedzi.punkty_wejscia()?;
    let zrodlo = sasiedzi.zrodlo()?;
    let dist = format!("{MODUL}-{WERSJA_KOLA}.dist-info");
    let mut punkty = String::new();
    for (n, f) in &pary {
        punkty.push_str(&format!("{n} = {MODUL}:{f}\n"));
    }
    let metadane = format!(
        "Metadata-Version: 2.1\nName: {MODUL}\nVersion: {WERSJA_KOLA}\nSummary: Programy floty Jarva (python3, \
         jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model, jarvo-ekran, tesseract)\n"
    )
    .into_bytes();
    let wheel = b"Wheel-Version: 1.0\nGenerator: jarvo\nRoot-Is-Purelib: true\nTag: py3-none-any\n".to_vec();
    let wejscia = format!("[console_scripts]\n{punkty}").into_bytes();
    let mut pliki: Vec<(String, Vec<u8>)> = vec![
        (format!("{MODUL}.py"), zrodlo),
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
    let bufor = zbuduj_zip(&pliki);
    Ok((format!("{MODUL}-{WERSJA_KOLA}-py3-none-any.whl"), bufor))
}

/// Program `nazwa` z bin-floty w Scripts venvu narzędzi: trampolina uv punktu wejścia.
pub fn trampolina<E, S>(venv_python: &Path, nazwa: &str, sasiedzi: &mut S) -> Result<PathBuf, E>
where
    S: Sasiedzi<E> + ?Sized,
{
    let venv = system::pathlib(venv_python.as_os_str());
    let rodzic = rodzic_pathlib(&venv);
    let wejscie = sasiedzi.wejscie_programu(nazwa)?;
    Ok(zlacz(&rodzic, &nazwa_pliku(&wejscie)))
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
    let venv_python = system::pathlib(venv_python.as_os_str());
    let uv = system::pathlib(uv.as_os_str());
    let (nazwa, tresc) = zbuduj_kolo(sasiedzi)?;
    let suma = sha256_hex(&tresc);
    let venv = rodzic_pathlib(&rodzic_pathlib(&venv_python));
    let znacznik = zlacz(&venv, ZNACZNIK);
    let wpis = srodowisko::wczytaj_json(&znacznik);
    let zgadza = wpis.get("sha256").and_then(|v| v.as_str()) == Some(suma.as_str());
    if zgadza {
        let mut wszystkie = true;
        for n in WSZYSTKIE {
            if !trampolina(&venv_python, n, sasiedzi)?.is_file() {
                wszystkie = false;
                break;
            }
        }
        if wszystkie {
            return Ok(false);
        }
    }
    let plik = zlacz_wiele(&system::pathlib(u.cache.as_os_str()), &["bin-floty", &nazwa]);
    zapisz_jesli_inne(&plik, &tresc, false).map_err(E::from)?;
    log(&format!(
        "programy floty: koło {nazwa} w venvie narzędzi (bez sieci)"
    ))?;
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
        let koncowka: Vec<String> = ogon
            .iter()
            .rev()
            .take(6)
            .rev()
            .map(|x| format!("    {x}"))
            .collect();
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
    let chce: Vec<&str> = NA_ZYWO
        .iter()
        .copied()
        .chain(ma_tesseract.then_some("tesseract"))
        .collect();
    let mut zmiany: Vec<String> = Vec::new();
    if WINDOWS {
        let uv_ok = uv
            .map(|p| system::pathlib(p.as_os_str()))
            .filter(|p| p.is_file());
        let Some(uv) = uv_ok else {
            return Err(E::from(Blad::komunikat(
                Rodzaj::Programy,
                "brak uv (krok narzędzi się nie wykonał): programy floty na Windows robi uv",
            )));
        };
        if zainstaluj_kolo(u, &venv_python, &uv, log, sasiedzi)? {
            zmiany.push(format!("koło {MODUL}"));
        }
        for nazwa in &chce {
            let zrodlo = trampolina(&venv_python, nazwa, sasiedzi)?;
            if !zrodlo.is_file() {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::Programy,
                    format!("uv nie zrobił programu {}", tekst(&zrodlo)),
                )));
            }
            let dane = fs::read(&zrodlo).map_err(|e| E::from(Blad::systemu(e, &zrodlo)))?;
            let plik_nazwa = nazwa_pliku(nazwa);
            if zapisz_jesli_inne(&zlacz(&bin_dir, &plik_nazwa), &dane, false).map_err(E::from)? {
                zmiany.push(plik_nazwa);
            }
        }
    } else {
        let dyspozytor = zlacz(&bin_dir, &format!("{MODUL}.py"));
        let zrodlo = sasiedzi.zrodlo()?;
        if zapisz_jesli_inne(&dyspozytor, &zrodlo, false).map_err(E::from)? {
            zmiany.push(format!("{MODUL}.py"));
        }
        for nazwa in &chce {
            let tresc = match *nazwa {
                "python3" => skrypt_sh(&[tekst(&venv_python)]),
                "tesseract" => match &tesseract {
                    Some(t) => skrypt_sh(&[tekst(t)]),
                    None => continue,
                },
                _ => skrypt_sh(&[tekst(&venv_python), tekst(&dyspozytor), (*nazwa).to_owned()]),
            };
            if zapisz_jesli_inne(&zlacz(&bin_dir, nazwa), &tresc, true).map_err(E::from)? {
                zmiany.push((*nazwa).to_owned());
            }
        }
    }
    for nazwa in WSZYSTKIE {
        let plik_nazwa = nazwa_pliku(nazwa);
        let p = zlacz(&bin_dir, &plik_nazwa);
        if !chce.contains(&nazwa) && p.is_file() {
            fs::remove_file(&p).map_err(|e| E::from(Blad::systemu(e, &p)))?;
            zmiany.push(format!("-{plik_nazwa}"));
        }
    }
    for z in &zmiany {
        log(&format!("programy floty: {z}"))?;
    }
    Ok(zmiany)
}

fn jest_program(p: &Path) -> Result<bool, Blad> {
    if !p.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        if WINDOWS {
            return Ok(true);
        }
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?;
        Ok(meta.permissions().mode() & 0o100 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        Ok(true)
    }
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor), w kolejności `WSZYSTKIE`.
pub fn sprawdz(u: &Uklad) -> Result<Vec<(String, bool)>, Blad> {
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    let mut wynik = Vec::with_capacity(WSZYSTKIE.len());
    for nazwa in WSZYSTKIE {
        let p = zlacz(&bin_dir, &nazwa_pliku(nazwa));
        wynik.push((nazwa.to_owned(), jest_program(&p)?));
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::HashMap;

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
        let python = venv
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "python.exe" } else { "python" });
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        python
    }

    fn u32_le(dane: &[u8], i: usize) -> usize {
        usize::try_from(u32::from_le_bytes([dane[i], dane[i + 1], dane[i + 2], dane[i + 3]])).unwrap()
    }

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
            let mut j = 0usize;
            loop {
                let naglowek = strumien[j];
                let dlugosc = usize::from(u16::from_le_bytes([strumien[j + 1], strumien[j + 2]]));
                tresc.extend_from_slice(&strumien[j + 5..j + 5 + dlugosc]);
                j += 5 + dlugosc;
                if naglowek & 1 == 1 {
                    break;
                }
            }
            wynik.push((nazwa, tresc, metoda));
            i = koniec;
        }
        wynik
    }

    #[test]
    fn nazwa_pliku_i_stale() {
        assert_eq!(
            nazwa_pliku("python3"),
            if WINDOWS { "python3.exe" } else { "python3" }
        );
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
        assert!(rekord.contains("jarvo_programy_floty.py,sha256="));
        assert!(rekord.ends_with("jarvo_programy_floty-1.0.dist-info/RECORD,,\n"));
        let metadane = String::from_utf8(wpisy[1].1.clone()).unwrap();
        assert!(metadane.starts_with("Metadata-Version: 2.1\nName: jarvo_programy_floty\nVersion: 1.0\n"));
        let wheel = String::from_utf8(wpisy[2].1.clone()).unwrap();
        assert_eq!(
            wheel,
            "Wheel-Version: 1.0\nGenerator: jarvo\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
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
        assert_eq!(
            *logi.borrow(),
            vec![format!(
                "programy floty: koło {nazwa_kola} w venvie narzędzi (bez sieci)"
            )]
        );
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
        let wpis: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&znacznik).unwrap()).unwrap();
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
        let zmiany = przygotuj(
            &u,
            &venv_python,
            None,
            Some(&tess),
            &mut log,
            &mut atrapa,
        )
        .unwrap();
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
        assert_ne!(fs::metadata(bin_dir.join("python3")).unwrap().permissions().mode() & 0o100, 0);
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
