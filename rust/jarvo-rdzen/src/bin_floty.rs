//! Programy floty w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V11, E05; kontrakt z scripts/build.py).
//!
//! Zawartość: python3 (Python venvu narzędzi), skrypty `<app>/infra/bin` aktywnej wersji (jarvo-tts, jarvo-stt,
//! jarvo-klucz, jarvo-model, jarvo-ekran) i tesseract z pixi. Windows: trampoliny uv z odtwarzalnego koła
//! `jarvo_programy_floty` instalowanego bez sieci w venvie narzędzi. POSIX: kopia jarvo/programy_floty.py i skrypty
//! sh z `exec`. Pliki zapisujemy tylko przy innej treści; nieużywane programy znikają. Dane sąsiada z Pythona
//! (jarvo.programy_floty) wiązanie podaje przez `Sasiedzi`, a proces uv i środowisko biorą wspólne hermes i venvy.
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use flate2_zlib::Compression;
use flate2_zlib::write::DeflateEncoder;
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::hermes::{self, BladOperacji};
use crate::przenosne;
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;
use crate::venvy;

pub const MODUL: &str = "jarvo_programy_floty";
pub const WERSJA_KOLA: &str = "1.0";
pub const ZNACZNIK: &str = ".jarvo-programy-floty.json";
pub const ZNACZNIK_SH: &str = "# Jarvo: program floty (jarvo/bin_floty.py). Instalator nadpisuje ten plik.";
pub const SKRYPTY: [&str; 5] = ["jarvo-tts", "jarvo-stt", "jarvo-klucz", "jarvo-model", "jarvo-ekran"];
pub const NA_ZYWO: [&str; 6] = [
    "python3",
    "jarvo-tts",
    "jarvo-stt",
    "jarvo-klucz",
    "jarvo-model",
    "jarvo-ekran",
];
pub const WSZYSTKIE: [&str; 7] = [
    "python3",
    "jarvo-tts",
    "jarvo-stt",
    "jarvo-klucz",
    "jarvo-model",
    "jarvo-ekran",
    "tesseract",
];
pub const DATA_ZIP: [u16; 6] = [1980, 1, 1, 0, 0, 0];

/// Dane sąsiada z Pythona (albo atrapy w testach): punkty wejścia, nazwy wejść i źródło modułu.
pub trait Sasiedzi<E> {
    fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, E>;
    fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, E>;
    fn zrodlo(&mut self) -> Result<Vec<u8>, E>;
}

pub type Log<'a, E> = &'a mut dyn FnMut(&str) -> Result<(), E>;

fn blad_programow<E: From<Blad>>(tekst: impl Into<String>) -> E {
    E::from(Blad::komunikat(Rodzaj::Programy, tekst))
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn tekst(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

fn rodzic(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => system::pathlib(r.as_os_str()),
        Some(_) => PathBuf::from("."),
        None => p,
    }
}

pub fn zrodlo_w(katalog: &Path) -> PathBuf {
    zlacz(katalog, "programy_floty.py")
}

pub fn nazwa_pliku(nazwa: &str) -> String {
    format!("{nazwa}{}", if WINDOWS { ".exe" } else { "" })
}

pub fn zrodlo(sciezka: &Path) -> Result<Vec<u8>, Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    let mut wynik = Vec::with_capacity(dane.len());
    let mut i = 0;
    while i < dane.len() {
        let crlf = dane[i] == b'\r' && dane.get(i + 1) == Some(&b'\n');
        wynik.push(if crlf { b'\n' } else { dane[i] });
        i += if crlf { 2 } else { 1 };
    }
    Ok(wynik)
}

fn sha256_hex(dane: &[u8]) -> String {
    Sha256::digest(dane).iter().fold(String::new(), |mut hex, bajt| {
        let _ = write!(&mut hex, "{bajt:02x}");
        hex
    })
}

fn base64url(dane: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for k in dane.chunks(3) {
        let liczba = (u32::from(k[0]) << 16)
            | (u32::from(k.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(k.get(2).copied().unwrap_or(0));
        wynik.push(char::from(A[(liczba >> 18) as usize & 63]));
        wynik.push(char::from(A[(liczba >> 12) as usize & 63]));
        if k.len() > 1 {
            wynik.push(char::from(A[(liczba >> 6) as usize & 63]));
        }
        if k.len() > 2 {
            wynik.push(char::from(A[liczba as usize & 63]));
        }
    }
    wynik
}

/// `shlex.quote(s)` z Pythona 3.13 (`re.ASCII`).
fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let bezpieczny = |z: char| z.is_ascii_alphanumeric() || "_@%+=:,./-".contains(z);
    if s.chars().all(bezpieczny) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Skrypt sh: `exec <argv> "$@"` (sygnały i kod wyjścia idą wprost). Bez PYTHONPATH i PYTHONHOME wołającego.
fn skrypt_sh(argv: &[String]) -> Vec<u8> {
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
fn zapisz_jesli_inne(cel: &Path, tresc: &[u8], wykonywalny: bool) -> Result<bool, Blad> {
    let cel = system::pathlib(cel.as_os_str());
    if cel.is_file() && matches!(fs::read(&cel), Ok(dane) if dane.as_slice() == tresc) {
        if !wykonywalny || WINDOWS || ma_wykonanie(&cel) {
            return Ok(false);
        }
        if ustaw_tryb(&cel, 0o755).is_ok() {
            return Ok(true);
        }
    }
    przenosne::zapisz_atomowo(&cel, tresc, wykonywalny.then_some(0o755), 20)?;
    Ok(true)
}

fn crc32(dane: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &bajt in dane {
        crc ^= u32::from(bajt);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn deflate_zlib(dane: &[u8]) -> Result<Vec<u8>, Blad> {
    let mut koder = DeflateEncoder::new(Vec::new(), Compression::default());
    koder.write_all(dane).map_err(Blad::bez_sciezki)?;
    koder.finish().map_err(Blad::bez_sciezki)
}

fn le16(w: &mut Vec<u8>, wartosci: &[u16]) {
    for &x in wartosci {
        w.extend_from_slice(&x.to_le_bytes());
    }
}

fn le32(w: &mut Vec<u8>, wartosci: &[u32]) {
    for &x in wartosci {
        w.extend_from_slice(&x.to_le_bytes());
    }
}

fn zbuduj_zip(pliki: &[(String, Vec<u8>)]) -> Result<Vec<u8>, Blad> {
    let [rok, miesiac, dzien, godzina, minuta, sekunda] = DATA_ZIP;
    let dosdate = ((rok - 1980) << 9) | (miesiac << 5) | dzien;
    let dostime = (godzina << 11) | (minuta << 5) | (sekunda / 2);
    let system = if WINDOWS { 0u16 } else { 3u16 };
    let mut wynik = Vec::new();
    let mut centralne = Vec::new();
    for (nazwa, dane) in pliki {
        let offset = wynik.len() as u32;
        let nazwa_b = nazwa.as_bytes();
        let crc = crc32(dane);
        let skompresowane = deflate_zlib(dane)?;
        wynik.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        le16(&mut wynik, &[20, 0, 8, dostime, dosdate]);
        le32(&mut wynik, &[crc, skompresowane.len() as u32, dane.len() as u32]);
        le16(&mut wynik, &[nazwa_b.len() as u16, 0]);
        wynik.extend_from_slice(nazwa_b);
        wynik.extend_from_slice(&skompresowane);
        centralne.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        le16(&mut centralne, &[(system << 8) | 20, 20, 0, 8, dostime, dosdate]);
        le32(&mut centralne, &[crc, skompresowane.len() as u32, dane.len() as u32]);
        le16(&mut centralne, &[nazwa_b.len() as u16, 0, 0, 0, 0]);
        le32(&mut centralne, &[0o644u32 << 16, offset]);
        centralne.extend_from_slice(nazwa_b);
    }
    let cd_offset = wynik.len() as u32;
    let cd_size = centralne.len() as u32;
    wynik.extend_from_slice(&centralne);
    wynik.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    le16(&mut wynik, &[0, 0, pliki.len() as u16, pliki.len() as u16]);
    le32(&mut wynik, &[cd_size, cd_offset]);
    le16(&mut wynik, &[0]);
    Ok(wynik)
}

/// Koło `jarvo_programy_floty`: moduł z jarvo/programy_floty.py i punkty wejścia console_scripts; stałe daty i
/// kolejność, więc ta sama treść źródła = te same bajty.
pub fn zbuduj_kolo<E, S>(sasiedzi: &mut S) -> Result<(String, Vec<u8>), E>
where
    E: From<Blad>,
    S: Sasiedzi<E>,
{
    let punkty: String = sasiedzi
        .punkty_wejscia()?
        .into_iter()
        .map(|(n, f)| format!("{n} = {MODUL}:{f}\n"))
        .collect();
    let dist = format!("{MODUL}-{WERSJA_KOLA}.dist-info");
    let metadane = format!(
        "Metadata-Version: 2.1\nName: {MODUL}\nVersion: {WERSJA_KOLA}\nSummary: Programy floty Jarva (python3, \
         jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model, jarvo-ekran, tesseract)\n"
    );
    let mut pliki: Vec<(String, Vec<u8>)> = vec![
        (format!("{MODUL}.py"), sasiedzi.zrodlo()?),
        (format!("{dist}/METADATA"), metadane.into_bytes()),
        (
            format!("{dist}/WHEEL"),
            b"Wheel-Version: 1.0\nGenerator: jarvo\nRoot-Is-Purelib: true\nTag: py3-none-any\n".to_vec(),
        ),
        (
            format!("{dist}/entry_points.txt"),
            format!("[console_scripts]\n{punkty}").into_bytes(),
        ),
    ];
    let mut rekordy: Vec<String> = pliki
        .iter()
        .map(|(n, b)| format!("{n},sha256={},{}", base64url(&Sha256::digest(b)), b.len()))
        .collect();
    rekordy.push(format!("{dist}/RECORD,,"));
    pliki.push((format!("{dist}/RECORD"), (rekordy.join("\n") + "\n").into_bytes()));
    let kolo = zbuduj_zip(&pliki).map_err(E::from)?;
    Ok((format!("{MODUL}-{WERSJA_KOLA}-py3-none-any.whl"), kolo))
}

/// Program `nazwa` z bin-floty w Scripts venvu narzędzi: trampolina uv punktu wejścia.
pub fn trampolina<E, S>(venv_python: &Path, nazwa: &str, sasiedzi: &mut S) -> Result<PathBuf, E>
where
    E: From<Blad>,
    S: Sasiedzi<E>,
{
    let katalog = rodzic(venv_python);
    let wejscie = sasiedzi.wejscie_programu(nazwa)?;
    Ok(zlacz(&katalog, &nazwa_pliku(&wejscie)))
}

/// Koło programów w venvie narzędzi (Windows). True = zainstalowano (inna treść niż w znaczniku venvu).
pub fn zainstaluj_kolo<E, S>(
    u: &Uklad,
    venv_python: &Path,
    uv: &Path,
    log: Log<'_, E>,
    sasiedzi: &mut S,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<bool, E>
where
    E: BladOperacji,
    S: Sasiedzi<E>,
{
    let venv_python = system::pathlib(venv_python.as_os_str());
    let uv = system::pathlib(uv.as_os_str());
    let (nazwa, tresc) = zbuduj_kolo(sasiedzi)?;
    let suma = sha256_hex(&tresc);
    let venv = rodzic(&rodzic(&venv_python));
    let znacznik = zlacz(&venv, ZNACZNIK);
    let zgadza = srodowisko::wczytaj_json(&znacznik)["sha256"].as_str() == Some(suma.as_str());
    if zgadza
        && WSZYSTKIE.iter().try_fold(true, |ok, &n| {
            Ok::<bool, E>(ok && trampolina(&venv_python, n, sasiedzi)?.is_file())
        })?
    {
        return Ok(false);
    }
    let plik = zlacz(&zlacz(&u.cache, "bin-floty"), &nazwa);
    zapisz_jesli_inne(&plik, &tresc, false).map_err(E::from)?;
    log(&format!("programy floty: koło {nazwa} w venvie narzędzi (bez sieci)"))?;
    let env: hermes::EnvMap = venvy::env_uv(u, &venv_python)
        .map_err(E::from)?
        .into_iter()
        .map(|(k, v)| (k, v.into()))
        .collect();
    let mut argv = vec![tekst(&uv)];
    argv.extend(["pip", "install", "--no-config", "--python"].map(str::to_owned));
    argv.push(tekst(&venv_python));
    argv.extend(["--offline", "--no-index", "--no-deps", "--no-cache", "--reinstall"].map(str::to_owned));
    argv.push(tekst(&plik));
    let cwd = system::pathlib(u.stan.as_os_str());
    let (kod, ogon) = hermes::strumien_z_predykatem(&argv, &cwd, &env, log, None, hermes::ma_konsole(), przerwanie)?;
    if kod != 0 {
        let koncowka: Vec<String> = ogon.iter().rev().take(6).rev().map(|x| format!("    {x}")).collect();
        return Err(blad_programow(format!(
            "uv pip install {nazwa} nie przeszedł (kod {kod}):\n{}",
            koncowka.join("\n")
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
    log: Log<'_, E>,
    sasiedzi: &mut S,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Vec<String>, E>
where
    E: BladOperacji,
    S: Sasiedzi<E>,
{
    let venv_python = system::pathlib(venv_python.as_os_str());
    if !venv_python.is_file() {
        return Err(blad_programow(format!(
            "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
            tekst(&venv_python)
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
        let uv = uv.map(|p| system::pathlib(p.as_os_str())).filter(|p| p.is_file());
        let Some(uv) = uv else {
            return Err(blad_programow(
                "brak uv (krok narzędzi się nie wykonał): programy floty na Windows robi uv",
            ));
        };
        if zainstaluj_kolo(u, &venv_python, &uv, log, sasiedzi, przerwanie)? {
            zmiany.push(format!("koło {MODUL}"));
        }
        for &nazwa in &chce {
            let zrodlo = trampolina(&venv_python, nazwa, sasiedzi)?;
            if !zrodlo.is_file() {
                return Err(blad_programow(format!("uv nie zrobił programu {}", tekst(&zrodlo))));
            }
            let dane = fs::read(&zrodlo).map_err(|e| E::from(Blad::systemu(e, &zrodlo)))?;
            let plik_nazwa = nazwa_pliku(nazwa);
            if zapisz_jesli_inne(&zlacz(&bin_dir, &plik_nazwa), &dane, false).map_err(E::from)? {
                zmiany.push(plik_nazwa);
            }
        }
    } else {
        let dyspozytor = zlacz(&bin_dir, &format!("{MODUL}.py"));
        if zapisz_jesli_inne(&dyspozytor, &sasiedzi.zrodlo()?, false).map_err(E::from)? {
            zmiany.push(format!("{MODUL}.py"));
        }
        for &nazwa in &chce {
            let tresc = match nazwa {
                "python3" => skrypt_sh(&[tekst(&venv_python)]),
                "tesseract" => match &tesseract {
                    Some(t) => skrypt_sh(&[tekst(t)]),
                    None => continue,
                },
                _ => skrypt_sh(&[tekst(&venv_python), tekst(&dyspozytor), nazwa.to_owned()]),
            };
            if zapisz_jesli_inne(&zlacz(&bin_dir, nazwa), &tresc, true).map_err(E::from)? {
                zmiany.push(nazwa.to_owned());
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

#[cfg(unix)]
fn jest_program(p: &Path) -> Result<bool, Blad> {
    use std::os::unix::fs::PermissionsExt;
    if !p.is_file() {
        return Ok(false);
    }
    Ok(fs::metadata(p).map_err(|e| Blad::systemu(e, p))?.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
fn jest_program(p: &Path) -> Result<bool, Blad> {
    Ok(p.is_file())
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor), w kolejności `WSZYSTKIE`.
pub fn sprawdz(u: &Uklad) -> Result<Vec<(String, bool)>, Blad> {
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    WSZYSTKIE
        .iter()
        .map(|&nazwa| Ok((nazwa.to_owned(), jest_program(&zlacz(&bin_dir, &nazwa_pliku(nazwa)))?)))
        .collect()
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[derive(Debug)]
    enum BladTest {
        Rdzen(Blad),
        Przerwano,
    }

    impl From<Blad> for BladTest {
        fn from(blad: Blad) -> Self {
            BladTest::Rdzen(blad)
        }
    }

    impl BladOperacji for BladTest {
        fn oserror(&self) -> Option<String> {
            None
        }

        fn hermes(&self) -> Option<String> {
            None
        }
    }

    struct Atrapa {
        zrodlo: Vec<u8>,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Atrapa {
                zrodlo: b"print('flota')\n".to_vec(),
            }
        }
    }

    impl Sasiedzi<BladTest> for Atrapa {
        fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, BladTest> {
            Ok([
                ("jarvo-tts", "jarvo_tts"),
                ("jarvo-stt", "jarvo_stt"),
                ("jarvo-klucz", "jarvo_klucz"),
                ("jarvo-model", "jarvo_model"),
                ("jarvo-ekran", "jarvo_ekran"),
                ("jarvo-python3", "python3"),
                ("jarvo-tesseract", "tesseract"),
            ]
            .iter()
            .map(|(n, f)| ((*n).to_owned(), (*f).to_owned()))
            .collect())
        }

        fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, BladTest> {
            match nazwa {
                "python3" => Ok("jarvo-python3".to_owned()),
                "tesseract" => Ok("jarvo-tesseract".to_owned()),
                "jarvo-tts" | "jarvo-stt" | "jarvo-klucz" | "jarvo-model" | "jarvo-ekran" => Ok(nazwa.to_owned()),
                _ => Err(BladTest::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, nazwa))),
            }
        }

        fn zrodlo(&mut self) -> Result<Vec<u8>, BladTest> {
            Ok(self.zrodlo.clone())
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

    fn tekst_bledu(blad: BladTest) -> String {
        match blad {
            BladTest::Rdzen(Blad::Komunikat { tekst, .. }) => tekst,
            inny => panic!("zły błąd: {inny:?}"),
        }
    }

    #[cfg(unix)]
    fn skrypt(katalog: &Path, nazwa: &str, tresc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(katalog).unwrap();
        let p = katalog.join(nazwa);
        fs::write(&p, format!("#!/bin/sh\n{tresc}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    const KOLO_SHA_POSIX: &str = "390a0a00045c885071a4518b457042151213aaa993eb88dfc79ee69fd7cd788c";
    const KOLO_SHA_WINDOWS: &str = "2ac2c8347eb3ee36c12b20986e7c3f1c68298aa12bd433f3587f77740b1bf40c";
    const KOLO_LEN: usize = 1397;

    #[test]
    fn kolo_jak_python_i_odtwarzalne() {
        let mut atrapa = Atrapa::nowa();
        let (nazwa, kolo) = zbuduj_kolo::<BladTest, _>(&mut atrapa).unwrap();
        let (nazwa2, kolo2) = zbuduj_kolo::<BladTest, _>(&mut atrapa).unwrap();
        assert_eq!(nazwa, "jarvo_programy_floty-1.0-py3-none-any.whl");
        assert_eq!((nazwa.as_str(), kolo.as_slice()), (nazwa2.as_str(), kolo2.as_slice()));
        assert_eq!(kolo.len(), KOLO_LEN);
        let oczekiwany = if WINDOWS { KOLO_SHA_WINDOWS } else { KOLO_SHA_POSIX };
        assert_eq!(sha256_hex(&kolo), oczekiwany);
        assert_eq!(
            deflate_zlib(b"print('flota')\n").unwrap(),
            [
                0x2b, 0x28, 0xca, 0xcc, 0x2b, 0xd1, 0x50, 0x4f, 0xcb, 0xc9, 0x2f, 0x49, 0x54, 0xd7, 0xe4, 0x02, 0x00
            ]
        );
        assert_eq!(deflate_zlib(b"").unwrap(), [0x03, 0x00]);
    }

    #[test]
    fn zrodlo_normalizuje_crlf_i_blad() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("programy_floty.py");
        fs::write(&p, b"a\r\nb\rc\r\n\r\n").unwrap();
        assert_eq!(zrodlo(&p).unwrap(), b"a\nb\rc\n\n");
        let blad = zrodlo(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn zapisz_jesli_inne_granice() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("bin-floty").join("program");
        assert!(zapisz_jesli_inne(&cel, b"abc", false).unwrap());
        assert!(!zapisz_jesli_inne(&cel, b"abc", false).unwrap());
        assert!(zapisz_jesli_inne(&cel, b"abcd", false).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(zapisz_jesli_inne(&cel, b"abcd", true).unwrap());
            assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o755);
            assert!(!zapisz_jesli_inne(&cel, b"abcd", true).unwrap());
        }
    }

    #[test]
    fn skrypt_sh_cytuje_argumenty() {
        let sh = skrypt_sh(&[
            String::new(),
            "a b".to_owned(),
            "it's".to_owned(),
            "bezpieczne-1:@%+=:,./_".to_owned(),
        ]);
        assert_eq!(
            String::from_utf8(sh).unwrap(),
            format!(
                "#!/bin/sh\n{ZNACZNIK_SH}\nunset PYTHONPATH PYTHONHOME\nexec '' 'a b' 'it'\"'\"'s' \
                 bezpieczne-1:@%+=:,./_ \"$@\"\n"
            )
        );
    }

    #[test]
    fn trampolina_z_punktu_wejscia_i_blad() {
        let mut atrapa = Atrapa::nowa();
        let venv = Path::new("venvs").join("narzedzia-abc").join("bin").join("python");
        let katalog = venv.parent().unwrap();
        assert_eq!(
            trampolina::<BladTest, _>(&venv, "python3", &mut atrapa).unwrap(),
            katalog.join(nazwa_pliku("jarvo-python3"))
        );
        let blad = trampolina::<BladTest, _>(&venv, "nie-ma", &mut atrapa).unwrap_err();
        assert!(matches!(
            blad,
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst,
            }) if tekst == "nie-ma"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_kolo_pierwszy_i_drugi_przebieg() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let licznik = t.sciezka().join("uv-wywolania");
        let uv = skrypt(
            &t.sciezka().join("bin"),
            "uv",
            &format!("echo x >> '{}'", licznik.display()),
        );
        let mut atrapa = Atrapa::nowa();
        let mut log = |_t: &str| -> Result<(), BladTest> { Ok(()) };
        let mut przerwanie = || -> Result<(), BladTest> { Ok(()) };
        assert!(zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa, &mut przerwanie).unwrap());
        let znacznik = venv_python.parent().unwrap().parent().unwrap().join(ZNACZNIK);
        let wpis: serde_json::Value = serde_json::from_str(&fs::read_to_string(&znacznik).unwrap()).unwrap();
        let plik = u.cache.join("bin-floty").join(wpis["kolo"].as_str().unwrap());
        assert_eq!(wpis["sha256"], sha256_hex(&fs::read(&plik).unwrap()));
        for n in WSZYSTKIE {
            fs::write(trampolina::<BladTest, _>(&venv_python, n, &mut atrapa).unwrap(), b"x").unwrap();
        }
        assert!(!zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa, &mut przerwanie).unwrap());
        assert_eq!(fs::read_to_string(&licznik).unwrap().lines().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_kolo_blad_uv_z_ogonem() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let uv = skrypt(
            &t.sciezka().join("bin"),
            "uv",
            "printf 'a\\nb\\nc\\nd\\ne\\nf\\ng\\n'\nexit 7",
        );
        let mut atrapa = Atrapa::nowa();
        let mut log = |_t: &str| -> Result<(), BladTest> { Ok(()) };
        let mut przerwanie = || -> Result<(), BladTest> { Ok(()) };
        let blad = zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa, &mut przerwanie).unwrap_err();
        assert_eq!(
            tekst_bledu(blad),
            "uv pip install jarvo_programy_floty-1.0-py3-none-any.whl nie przeszedł (kod 7):\n    b\n    \
             c\n    d\n    e\n    f\n    g"
        );
        let znacznik = venv_python.parent().unwrap().parent().unwrap().join(ZNACZNIK);
        assert!(!znacznik.exists());
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_strumienia_nie_zapisuje_znacznika() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let venv_python = przygotuj_venv(&u);
        let uv = skrypt(&t.sciezka().join("bin"), "uv", "sleep 5");
        let mut atrapa = Atrapa::nowa();
        let mut log = |_t: &str| -> Result<(), BladTest> { Ok(()) };
        let poczatek = std::time::Instant::now();
        let mut przerwanie = || -> Result<(), BladTest> {
            if poczatek.elapsed() >= std::time::Duration::from_millis(100) {
                Err(BladTest::Przerwano)
            } else {
                Ok(())
            }
        };
        let blad = zainstaluj_kolo(&u, &venv_python, &uv, &mut log, &mut atrapa, &mut przerwanie).unwrap_err();
        assert!(matches!(blad, BladTest::Przerwano));
        assert!(poczatek.elapsed() < std::time::Duration::from_secs(2));
        let znacznik = venv_python.parent().unwrap().parent().unwrap().join(ZNACZNIK);
        assert!(!znacznik.exists());
    }

    #[test]
    fn przygotuj_brak_pythona_venvu() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let brak = u.program.join("venvs").join("nie-ma").join("bin").join("python");
        let mut atrapa = Atrapa::nowa();
        let mut log = |_t: &str| -> Result<(), BladTest> { Ok(()) };
        let mut przerwanie = || -> Result<(), BladTest> { Ok(()) };
        let blad = przygotuj(&u, &brak, None, None, &mut log, &mut atrapa, &mut przerwanie).unwrap_err();
        assert_eq!(
            tekst_bledu(blad),
            format!(
                "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
                tekst(&brak)
            )
        );
        assert!(!u.program.join("bin-floty").exists());
    }

    #[test]
    fn sprawdz_prawo_wykonywania() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let bin_dir = u.program.join("bin-floty");
        fs::create_dir_all(&bin_dir).unwrap();
        for nazwa in WSZYSTKIE {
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
        assert_eq!(
            programy.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            WSZYSTKIE.to_vec()
        );
        assert!(
            programy
                .iter()
                .all(|(n, j)| *j == (n.as_str() != "jarvo-tts" || WINDOWS))
        );
    }
}
