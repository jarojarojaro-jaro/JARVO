//! Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 "jarvo uninstall", krok 4).
//!
//! Wszystko, co Jarvo zmienia poza swoim katalogiem, trafia do `<stan>/zmiany-hosta.jsonl`: jeden wiersz JSON na
//! zmianę. Wpis powstaje przed zmianą, ten sam wpis drugi raz nie powstaje. `cofnij()` idzie od końca i cofa tylko
//! to, co dalej jest nasze; `zapomnij()` usuwa wpis bez cofania zmiany. Polecenia systemu idą przez `wykonaj`,
//! rejestr Windows przez `Rejestr`. Logika bez Pythona; wiązanie PyO3 w `rust/jarvo-py/src/zmiany_hosta.rs`.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::prawdziwa;
use crate::przenosne::{self, Zamek};
use crate::sciezki::{Uklad, WINDOWS};
use crate::system;

/// Polecenie systemu używane przez funkcje dziennika zmian hosta.
pub type Wykonaj<'a, E> = dyn FnMut(&[String]) -> Result<(i32, String), E> + 'a;
/// Filtr rodzaju przy cofaniu zmian.
pub type FiltrRodzaju<'a, E> = dyn FnMut(&str) -> Result<bool, E> + 'a;
/// Log komunikatów cofania.
pub type Log<'a, E> = dyn FnMut(&str) -> Result<(), E> + 'a;

/// Nazwa pliku dziennika w `<stan>`.
pub const PLIK: &str = "zmiany-hosta.jsonl";
/// Rodzaje zmian hosta znane tej wersji.
pub const RODZAJE: [&str; 7] = [
    "autostart-windows",
    "autostart-macos",
    "autostart-linux",
    "path-uzytkownika",
    "blok-rc",
    "plik",
    "katalog",
];
/// Rodzaje autostartu cofane przez `autostart.cofnij_wpis`.
pub const AUTOSTART: [&str; 3] = ["autostart-windows", "autostart-macos", "autostart-linux"];
/// Wyniki cofania i ich polskie opisy w logu.
pub const WYNIKI: [(&str, &str); 5] = [
    ("cofniete", "cofnięte"),
    ("brak", "już nie ma"),
    ("nie-nasze", "nie nasze"),
    ("pominiete", "pominięte"),
    ("blad", "błąd, wpis zostaje"),
];
/// Klucz HKCU z zmiennymi użytkownika Windows.
pub const ENV: &str = "Environment";
/// Typ wartości tekstowej w rejestrze Windows.
pub const REG_SZ: i64 = 1;
/// Typ wartości tekstowej z rozwijaniem zmiennych w rejestrze Windows.
pub const REG_EXPAND_SZ: i64 = 2;

const SEKRET_CZESCI: [&str; 8] = ["TOKEN", "KEY", "SECRET", "PASS", "HASLO", "KLUCZ", "AUTH", "COOKIE"];
const ZNACZNIK_SURROGATU: char = '\u{fffe}';

/// Znak w nazwie pola wygląda na sekret (bez wielkości liter).
pub fn klucz_sekretem(klucz: &str) -> bool {
    let duza = klucz.to_uppercase();
    SEKRET_CZESCI.iter().any(|czesci| duza.contains(*czesci))
}

/// Zakodowanie napisu z kodekami Pythona (także samotne surrogaty) do poprawnego UTF-8:
/// U+FFFE to znak ucieczki, U+FFFE -> U+FFFE + 'f', samotny surrogat D800..DFFF -> U+FFFE + E000..E7FF.
pub fn napis_z_kodow(kody: &[u32]) -> String {
    let mut wynik = String::new();
    for &kod in kody {
        if kod == 0xfffe {
            wynik.push(ZNACZNIK_SURROGATU);
            wynik.push('f');
        } else if (0xd800..=0xdfff).contains(&kod) {
            wynik.push(ZNACZNIK_SURROGATU);
            if let Some(z) = char::from_u32(0xe000 + (kod - 0xd800)) {
                wynik.push(z);
            }
        } else if let Some(z) = char::from_u32(kod) {
            wynik.push(z);
        }
    }
    wynik
}

/// Odwrotność `napis_z_kodow`.
pub fn kody_z_napisu(s: &str) -> Vec<u32> {
    let mut wynik = Vec::with_capacity(s.len());
    let mut znaki = s.chars();
    while let Some(z) = znaki.next() {
        if z == ZNACZNIK_SURROGATU {
            match znaki.next() {
                Some('f') => wynik.push(0xfffe),
                Some(d) if ('\u{e000}'..='\u{e7ff}').contains(&d) => {
                    wynik.push(0xd800 + (d as u32 - 0xe000));
                }
                Some(inny) => {
                    wynik.push(0xfffe);
                    wynik.push(inny as u32);
                }
                None => wynik.push(0xfffe),
            }
        } else {
            wynik.push(z as u32);
        }
    }
    wynik
}

fn dodaj_utf8(kod: u32, out: &mut Vec<u8>) {
    if kod <= 0x7f {
        out.push(kod as u8);
    } else if kod <= 0x7ff {
        out.push(0xc0 | (kod >> 6) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0xffff {
        out.push(0xe0 | (kod >> 12) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0x10ffff {
        out.push(0xf0 | (kod >> 18) as u8);
        out.push(0x80 | ((kod >> 12) & 0x3f) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    }
}

/// Napis kodowany jak w `napis_z_kodow` do ścisłego UTF-8 (błąd przy samotnym surrogacie, jak `str.encode`).
pub fn napis_do_utf8(s: &str) -> Result<Vec<u8>, Blad> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        if (0xd800..=0xdfff).contains(&kod) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("'utf-8' codec can't encode character '\\u{:04x}'", kod),
            ));
        }
        dodaj_utf8(kod, &mut out);
    }
    Ok(out)
}

fn kody_z_wtf8(bajty: &[u8]) -> Vec<u32> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let b = bajty[i];
        if b < 0x80 {
            wynik.push(b as u32);
            i += 1;
            continue;
        }
        let (dlugosc, min, start) = match b {
            0xc2..=0xdf => (2, 0x80, (b & 0x1f) as u32),
            0xe0..=0xef => (3, 0x800, (b & 0x0f) as u32),
            0xf0..=0xf4 => (4, 0x10000, (b & 0x07) as u32),
            _ => {
                wynik.push(0xfffd);
                i += 1;
                continue;
            }
        };
        if i + dlugosc > bajty.len() {
            wynik.push(0xfffd);
            i += 1;
            continue;
        }
        let mut kod = start;
        let mut ok = true;
        for j in 1..dlugosc {
            let c = bajty[i + j];
            if c & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            kod = (kod << 6) | (c & 0x3f) as u32;
        }
        if ok && kod >= min && kod <= 0x10ffff {
            wynik.push(kod);
            i += dlugosc;
        } else {
            wynik.push(0xfffd);
            i += 1;
        }
    }
    wynik
}

/// Napis z WTF-8 (surrogaty dozwolone, jak `str.encode("utf-8", "surrogatepass")`) do postaci rdzenia.
pub fn napis_z_wtf8(bajty: &[u8]) -> String {
    napis_z_kodow(&kody_z_wtf8(bajty))
}

/// Napis rdzenia z samotnymi surrogatami do WTF-8 (do Pythona `decode("utf-8", "surrogatepass")`).
pub fn wtf8_z_napisu(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        dodaj_utf8(kod, &mut out);
    }
    out
}

fn kody_z_surrogateescape(bajty: &[u8]) -> Vec<u32> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let b = bajty[i];
        if b < 0x80 {
            wynik.push(b as u32);
            i += 1;
            continue;
        }
        let (dlugosc, min, start) = match b {
            0xc2..=0xdf => (2, 0x80, (b & 0x1f) as u32),
            0xe0..=0xef => (3, 0x800, (b & 0x0f) as u32),
            0xf0..=0xf4 => (4, 0x10000, (b & 0x07) as u32),
            _ => {
                wynik.push(0xdc00 + b as u32);
                i += 1;
                continue;
            }
        };
        if i + dlugosc > bajty.len() {
            wynik.push(0xdc00 + b as u32);
            i += 1;
            continue;
        }
        let mut kod = start;
        let mut ok = true;
        for j in 1..dlugosc {
            let c = bajty[i + j];
            if c & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            kod = (kod << 6) | (c & 0x3f) as u32;
        }
        if ok && kod >= min && kod <= 0x10ffff && !(0xd800..=0xdfff).contains(&kod) {
            wynik.push(kod);
            i += dlugosc;
        } else {
            wynik.push(0xdc00 + b as u32);
            i += 1;
        }
    }
    wynik
}

/// `bajty.decode("utf-8", "surrogateescape")` w postaci rdzenia.
pub fn napis_z_surrogateescape(bajty: &[u8]) -> String {
    napis_z_kodow(&kody_z_surrogateescape(bajty))
}

/// `napis.encode("utf-8", "surrogateescape")`.
pub fn bajty_z_surrogateescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        if (0xdc80..=0xdcff).contains(&kod) {
            out.push((kod - 0xdc00) as u8);
        } else if (0xd800..=0xdfff).contains(&kod) {
            dodaj_utf8(0xfffd, &mut out);
        } else {
            dodaj_utf8(kod, &mut out);
        }
    }
    out
}

/// `str(Path)` z `pathlib` (na POSIX z surrogateescape, na Windows z par surrogatów).
pub fn sciezka_tekst(p: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        napis_z_surrogateescape(p.as_os_str().as_bytes())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let jednostki: Vec<u16> = p.as_os_str().encode_wide().collect();
        let mut kody = Vec::new();
        let mut i = 0;
        while i < jednostki.len() {
            let u = jednostki[i];
            if (0xd800..=0xdbff).contains(&u) && i + 1 < jednostki.len() {
                let n = jednostki[i + 1];
                if (0xdc00..=0xdfff).contains(&n) {
                    let kod = 0x10000 + (((u - 0xd800) as u32) << 10) + (n - 0xdc00) as u32;
                    kody.push(kod);
                    i += 2;
                    continue;
                }
            }
            kody.push(u as u32);
            i += 1;
        }
        napis_z_kodow(&kody)
    }
    #[cfg(not(any(unix, windows)))]
    {
        p.to_string_lossy().into_owned()
    }
}

/// `Path(napis)` dla napisu w postaci rdzenia.
pub fn sciezka_z_tekstu(s: &str) -> PathBuf {
    let kody = kody_z_napisu(s);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut bajty = Vec::new();
        for kod in kody {
            if (0xdc80..=0xdcff).contains(&kod) {
                bajty.push((kod - 0xdc00) as u8);
            } else if (0xd800..=0xdfff).contains(&kod) {
                dodaj_utf8(0xfffd, &mut bajty);
            } else {
                dodaj_utf8(kod, &mut bajty);
            }
        }
        PathBuf::from(OsString::from_vec(bajty))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut jednostki = Vec::new();
        for kod in kody {
            if kod <= 0xffff {
                jednostki.push(kod as u16);
            } else if kod <= 0x10ffff {
                let k = kod - 0x10000;
                jednostki.push((0xd800 + (k >> 10)) as u16);
                jednostki.push((0xdc00 + (k & 0x3ff)) as u16);
            } else {
                jednostki.push(0xfffd);
            }
        }
        PathBuf::from(OsString::from_wide(&jednostki))
    }
    #[cfg(not(any(unix, windows)))]
    {
        PathBuf::from(s)
    }
}

/// `os.fsencode(napis)` do `OsString` (argumenty procesu).
pub fn os_z_tekstu(s: &str) -> OsString {
    sciezka_z_tekstu(s).into_os_string()
}

/// `str(sciezka)` dla `OsStr`.
pub fn tekst_z_os(os: &OsStr) -> String {
    sciezka_tekst(Path::new(os))
}

fn sciezka_py(s: &str) -> PathBuf {
    system::pathlib(sciezka_z_tekstu(s).as_os_str())
}

fn tekst(p: &Path) -> String {
    sciezka_tekst(&system::pathlib(p.as_os_str()))
}

/// `Path(p).parent` z pathlib (`.`, korzeń zostaje korzeniem).
fn rodzic_path(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => p,
    }
}

/// `p.parents` z pathlib od najbliższego rodzica do korzenia.
fn przodkowie(p: &Path) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let mut biezacy = system::pathlib(p.as_os_str());
    loop {
        let rodzic = rodzic_path(&biezacy);
        if rodzic == biezacy {
            break;
        }
        wynik.push(rodzic.clone());
        biezacy = rodzic;
    }
    wynik
}

/// `hashlib.sha256(dane).hexdigest()`.
pub fn sha_bajtow(dane: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(dane);
    let wynik = h.finalize();
    let mut out = String::with_capacity(64);
    for b in wynik {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// `_sha(napis)` z Pythona (UTF-8 ścisłe).
pub fn sha_napisu(s: &str) -> Result<String, Blad> {
    Ok(sha_bajtow(&napis_do_utf8(s)?))
}

/// `sciezka(u)` dziennika: `<stan>/zmiany-hosta.jsonl`.
pub fn sciezka(u: &Uklad) -> PathBuf {
    system::pathlib(u.stan.join(PLIK).as_os_str())
}

/// Plik zamka dziennika: `<stan>/zmiany-hosta.jsonl.zamek`.
pub fn zamek(u: &Uklad) -> PathBuf {
    system::pathlib(u.stan.join(format!("{PLIK}.zamek")).as_os_str())
}

/// Rejestr HKCU: w Pythonie `winreg`, w testach atrapa z tymi samymi metodami.
pub trait Rejestr<E> {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, E>;
    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), E>;
    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), E>;
    fn oglos(&self) -> Result<(), E>;
}

fn kod_wyjscia(status: std::process::ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

/// `_dekoduj`: najpierw ścisłe UTF-8, na Windows strony OEM i ANSI, na końcu UTF-8 z zamiennikami.
pub fn dekoduj(dane: &[u8]) -> String {
    if let Ok(tekst) = std::str::from_utf8(dane) {
        return tekst.to_owned();
    }
    #[cfg(windows)]
    {
        // SAFETY: funkcje bez argumentów zwracają numer strony kodowej systemu.
        let strony = unsafe { [win_kernel::GetOEMCP(), win_kernel::GetACP()] };
        for strona in strony {
            if strona != 0
                && strona != 65001
                && let Some(tekst) = dekoduj_strone(dane, strona)
            {
                return tekst;
            }
        }
    }
    String::from_utf8_lossy(dane).into_owned()
}

#[cfg(windows)]
fn dekoduj_strone(dane: &[u8], strona: u32) -> Option<String> {
    if dane.is_empty() {
        return Some(String::new());
    }
    // SAFETY: pytanie o rozmiar bufora z pustym wskaźnikiem jest dozwolone.
    let dlugosc = unsafe {
        win_kernel::MultiByteToWideChar(
            strona,
            0x0000_0008,
            dane.as_ptr().cast(),
            dane.len() as i32,
            std::ptr::null_mut(),
            0,
        )
    };
    if dlugosc <= 0 {
        return None;
    }
    let mut bufor = vec![0u16; dlugosc as usize];
    // SAFETY: bufor ma dlugosc miejsc podaną funkcji.
    let n = unsafe {
        win_kernel::MultiByteToWideChar(
            strona,
            0x0000_0008,
            dane.as_ptr().cast(),
            dane.len() as i32,
            bufor.as_mut_ptr(),
            dlugosc,
        )
    };
    if n <= 0 {
        return None;
    }
    bufor.truncate(n as usize);
    String::from_utf16(&bufor).ok()
}

fn pisarz_strumienia(pisarz: std::io::PipeWriter) -> io::Result<std::process::Stdio> {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let owned = pisarz.as_fd().try_clone_to_owned()?;
        Ok(std::process::Stdio::from(std::fs::File::from(owned)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        let owned = pisarz.as_handle().try_clone_to_owned()?;
        Ok(std::process::Stdio::from(std::fs::File::from(owned)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pisarz;
        Err(io::Error::new(io::ErrorKind::Unsupported, "brak strumieni"))
    }
}

fn czytnik_strumienia(czytnik: std::io::PipeReader) -> io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        Ok(std::fs::File::from(czytnik.as_fd().try_clone_to_owned()?))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        Ok(std::fs::File::from(czytnik.as_handle().try_clone_to_owned()?))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = czytnik;
        Err(io::Error::new(io::ErrorKind::Unsupported, "brak strumieni"))
    }
}

/// `uruchom_domyslnie(argv, czas)`: program bez okna konsoli, (kod, stdout razem ze stderr).
/// Stderr idzie do tego samego potoku co stdout, więc bajty przeplatają się jak w `subprocess.run(stderr=STDOUT)`.
/// Czekanie jest przerywalne przez `przerwanie` (Ctrl+C w Pythonie).
pub fn uruchom_domyslnie(
    argv: &[String],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), Blad> {
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    if argv.is_empty() {
        return Ok((126, "nie ma programu ".to_owned()));
    }
    let (czytnik, pisarz) = std::io::pipe().map_err(Blad::bez_sciezki)?;
    let pisarz2 = pisarz.try_clone().map_err(Blad::bez_sciezki)?;
    let stdout = pisarz_strumienia(pisarz).map_err(Blad::bez_sciezki)?;
    let stderr = pisarz_strumienia(pisarz2).map_err(Blad::bez_sciezki)?;
    let mut proces = {
        let mut polecenie = Command::new(&argv[0]);
        polecenie.args(&argv[1..]);
        polecenie.stdin(Stdio::null());
        polecenie.stdout(stdout);
        polecenie.stderr(stderr);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            polecenie.creation_flags(0x0800_0000);
        }
        match polecenie.spawn() {
            Ok(p) => p,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((127, format!("nie ma programu {}", argv[0])));
            }
            Err(e) => {
                let opis = Blad::systemu(e, Path::new(&argv[0])).to_string();
                return Ok((126, format!("{}: {opis}", argv[0])));
            }
        }
    };
    let mut czytnik = czytnik_strumienia(czytnik).map_err(Blad::bez_sciezki)?;
    let (nadawca, odbiorca) = mpsc::channel();
    let _watek = thread::spawn(move || {
        let mut dane = Vec::new();
        let wynik = io::Read::read_to_end(&mut czytnik, &mut dane).map(|_| dane);
        let _ = nadawca.send(wynik);
    });
    let start = Instant::now();
    let limit = if czas.is_finite() {
        Some(Duration::from_secs_f64(czas.max(0.0)))
    } else {
        None
    };
    let mut status: Option<std::process::ExitStatus> = None;
    let mut dane: Option<Vec<u8>> = None;
    let mut blad_odczytu: Option<io::Error> = None;
    loop {
        if status.is_none() {
            match proces.try_wait() {
                Ok(Some(st)) => status = Some(st),
                Ok(None) => {}
                Err(e) => {
                    let _ = proces.kill();
                    let _ = proces.wait();
                    return Err(Blad::bez_sciezki(e));
                }
            }
        }
        if dane.is_none() && blad_odczytu.is_none() {
            match odbiorca.try_recv() {
                Ok(Ok(d)) => dane = Some(d),
                Ok(Err(e)) => blad_odczytu = Some(e),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    if dane.is_none() {
                        dane = Some(Vec::new());
                    }
                }
            }
        }
        if status.is_some() && (dane.is_some() || blad_odczytu.is_some()) {
            break;
        }
        if let Some(limit) = limit
            && start.elapsed() >= limit
        {
            if status.is_none() {
                let _ = proces.kill();
                let _ = proces.wait();
            }
            return Ok((124, format!("{}: brak odpowiedzi po {:.0} s", argv[0], czas)));
        }
        if let Err(e) = przerwanie() {
            if status.is_none() {
                let _ = proces.kill();
                let _ = proces.wait();
            }
            return Err(Blad::bez_sciezki(e));
        }
        thread::sleep(Duration::from_millis(5));
    }
    if let Some(e) = blad_odczytu {
        return Err(Blad::bez_sciezki(e));
    }
    let kod = status.map_or(-1, kod_wyjscia);
    Ok((kod, dekoduj(&dane.unwrap_or_default())))
}

/// Wartość do zapisu jak `json.dumps` z Pythona: zachowuje typ liczby i kolejność kluczy.
#[derive(Debug, Clone, PartialEq)]
pub enum WartoscJson {
    /// `None`.
    Null,
    /// `True` / `False`.
    Bool(bool),
    /// Liczba całkowita jako zapis dziesiętny (dowolna wielkość, jak `int` w Pythonie).
    Int(String),
    /// Liczba zmiennoprzecinkowa.
    Float(f64),
    /// Napis w postaci rdzenia (z samotnymi surrogatami).
    Str(String),
    /// Lista albo krotka.
    Array(Vec<WartoscJson>),
    /// Słownik z zachowaną kolejnością par (klucze już jako napisy).
    Object(Vec<(String, WartoscJson)>),
}

fn ma_surrogaty_wartosc(w: &WartoscJson) -> bool {
    match w {
        WartoscJson::Str(s) => kody_z_napisu(s).iter().any(|&k| (0xd800..=0xdfff).contains(&k)),
        WartoscJson::Array(lista) => lista.iter().any(ma_surrogaty_wartosc),
        WartoscJson::Object(mapa) => mapa.iter().any(|(k, v)| {
            kody_z_napisu(k).iter().any(|&kod| (0xd800..=0xdfff).contains(&kod)) || ma_surrogaty_wartosc(v)
        }),
        _ => false,
    }
}

fn wartosc_json_z_value(v: &Value) -> WartoscJson {
    match v {
        Value::Null => WartoscJson::Null,
        Value::Bool(b) => WartoscJson::Bool(*b),
        Value::Number(n) if n.is_f64() => WartoscJson::Float(n.as_f64().unwrap_or(0.0)),
        Value::Number(n) => WartoscJson::Int(n.to_string()),
        Value::String(s) => WartoscJson::Str(s.clone()),
        Value::Array(lista) => WartoscJson::Array(lista.iter().map(wartosc_json_z_value).collect()),
        Value::Object(mapa) => {
            WartoscJson::Object(mapa.iter().map(|(k, x)| (k.clone(), wartosc_json_z_value(x))).collect())
        }
    }
}

/// Zapis liczby zmiennoprzecinkowej jak `json.dumps` (`repr`, `NaN`, `Infinity`, `-Infinity`).
pub fn liczba_json(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_owned();
    }
    if f == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if f == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    match serde_json::Number::from_f64(f) {
        Some(n) => crate::manifest::tekst_pythona(&Value::Number(n)),
        None => "null".to_owned(),
    }
}

fn napis_json(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    for kod in kody_z_napisu(s) {
        match kod {
            0x22 => out.push_str("\\\""),
            0x5c => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            0x0a => out.push_str("\\n"),
            0x0d => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            k if k < 0x20 => out.push_str(&format!("\\u{k:04x}")),
            k if !ascii => {
                if let Some(z) = char::from_u32(k) {
                    out.push(z);
                } else {
                    out.push_str(&format!("\\u{k:04x}"));
                }
            }
            k if k <= 0x7f => {
                if let Some(z) = char::from_u32(k) {
                    out.push(z);
                }
            }
            k if k <= 0xffff => out.push_str(&format!("\\u{k:04x}")),
            k => {
                let k = k - 0x10000;
                let wysoki = 0xd800 + (k >> 10);
                let niski = 0xdc00 + (k & 0x3ff);
                out.push_str(&format!("\\u{wysoki:04x}\\u{niski:04x}"));
            }
        }
    }
    out.push('"');
}

fn dumps_wartosc(w: &WartoscJson, ascii: bool, out: &mut String) {
    match w {
        WartoscJson::Null => out.push_str("null"),
        WartoscJson::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        WartoscJson::Int(s) => out.push_str(s),
        WartoscJson::Float(f) => out.push_str(&liczba_json(*f)),
        WartoscJson::Str(s) => napis_json(s, ascii, out),
        WartoscJson::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_wartosc(x, ascii, out);
            }
            out.push(']');
        }
        WartoscJson::Object(mapa) => {
            out.push('{');
            for (i, (k, x)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                napis_json(k, ascii, out);
                out.push_str(": ");
                dumps_wartosc(x, ascii, out);
            }
            out.push('}');
        }
    }
}

/// `json.dumps(w, ensure_ascii=False) + "\n"` z fallbackiem `ensure_ascii=True` przy samotnym surrogacie.
pub fn wiersz_json_wartosc(w: &WartoscJson) -> String {
    let ascii = ma_surrogaty_wartosc(w);
    let mut out = String::new();
    dumps_wartosc(w, ascii, &mut out);
    out.push('\n');
    out
}

/// `_wiersz(w)`: `json.dumps(w, ensure_ascii=False) + "\n"`, z ucieczkami przy samotnym surrogacie.
pub fn wiersz_json(w: &Value) -> String {
    wiersz_json_wartosc(&wartosc_json_z_value(w))
}

fn hex4(znaki: &[char], i: usize) -> Option<u32> {
    if i + 4 > znaki.len() {
        return None;
    }
    let mut wartosc = 0u32;
    for &z in &znaki[i..i + 4] {
        let c = z.to_digit(16)?;
        wartosc = wartosc * 16 + c;
    }
    Some(wartosc)
}

/// Zamiana samotnych surrogatów z JSON na postać rdzenia (serde_json ich nie przyjmuje).
fn przygotuj_json(linia: &str) -> String {
    let znaki: Vec<char> = linia.chars().collect();
    let mut out = String::with_capacity(linia.len());
    let mut w_napisie = false;
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        if !w_napisie {
            if z == '"' {
                w_napisie = true;
            }
            out.push(z);
            i += 1;
            continue;
        }
        if z == '\\' && i + 1 < znaki.len() {
            if znaki[i + 1] == 'u'
                && let Some(kod) = hex4(&znaki, i + 2)
            {
                if kod == 0xfffe {
                    out.push(ZNACZNIK_SURROGATU);
                    out.push('f');
                    i += 6;
                    continue;
                }
                if (0xd800..=0xdbff).contains(&kod) {
                    if i + 11 < znaki.len()
                        && znaki[i + 6] == '\\'
                        && znaki[i + 7] == 'u'
                        && let Some(dolny) = hex4(&znaki, i + 8)
                        && (0xdc00..=0xdfff).contains(&dolny)
                    {
                        for &c in &znaki[i..i + 12] {
                            out.push(c);
                        }
                        i += 12;
                        continue;
                    }
                    out.push(ZNACZNIK_SURROGATU);
                    if let Some(c) = char::from_u32(0xe000 + (kod - 0xd800)) {
                        out.push(c);
                    }
                    i += 6;
                    continue;
                }
                if (0xdc00..=0xdfff).contains(&kod) {
                    out.push(ZNACZNIK_SURROGATU);
                    if let Some(c) = char::from_u32(0xe000 + (kod - 0xd800)) {
                        out.push(c);
                    }
                    i += 6;
                    continue;
                }
                for &c in &znaki[i..i + 6] {
                    out.push(c);
                }
                i += 6;
                continue;
            }
            out.push(znaki[i]);
            out.push(znaki[i + 1]);
            i += 2;
            continue;
        }
        if z == ZNACZNIK_SURROGATU {
            out.push(ZNACZNIK_SURROGATU);
            out.push('f');
            i += 1;
            continue;
        }
        if z == '"' {
            w_napisie = false;
        }
        out.push(z);
        i += 1;
    }
    out
}

/// Wpisy dziennika w kolejności zapisu; urwany lub uszkodzony wiersz pomijamy.
pub fn wpisy(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let p = sciezka(u);
    let dane = match fs::read(&p) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Blad::systemu(e, &p)),
    };
    let dane = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&dane);
    let tekst = String::from_utf8_lossy(dane).into_owned();
    let tekst = przenosne::nowe_linie(&tekst);
    let mut wynik = Vec::new();
    for linia in tekst.split('\n') {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        let przygotowana = przygotuj_json(linia);
        let Ok(w) = serde_json::from_str::<Value>(&przygotowana) else {
            continue;
        };
        if let Value::Object(mapa) = &w {
            let rodzaj_ok = matches!(mapa.get("rodzaj"), Some(Value::String(_)));
            let szczegoly_ok = matches!(mapa.get("szczegoly"), Some(Value::Object(_)));
            if rodzaj_ok && szczegoly_ok {
                wynik.push(w);
            }
        }
    }
    Ok(wynik)
}

pub fn zapisz_liste(u: &Uklad, lista: &[Value]) -> Result<(), Blad> {
    let mut tekst = String::new();
    for w in lista {
        tekst.push_str(&wiersz_json(w));
    }
    przenosne::zapisz_atomowo(&sciezka(u), tekst.as_bytes(), None, 20)
}

/// Zapisuje gotowy tekst dziennika atomowo (`zapisz_atomowo(sciezka(u), tekst)`).
pub fn zapisz_tekst(u: &Uklad, tekst: &str) -> Result<(), Blad> {
    przenosne::zapisz_atomowo(&sciezka(u), tekst.as_bytes(), None, 20)
}

fn sprawdz_sekrety_wartosci(v: &Value, klucz: &str) -> Result<(), Blad> {
    if !klucz.is_empty() && klucz_sekretem(klucz) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "dziennik zmian hosta nie przyjmuje sekretów (pole {})",
                system::repr_napisu(klucz)
            ),
        ));
    }
    match v {
        Value::Object(mapa) => {
            for (k, x) in mapa {
                sprawdz_sekrety_wartosci(x, k)?;
            }
            Ok(())
        }
        Value::Array(lista) => {
            for x in lista {
                sprawdz_sekrety_wartosci(x, "")?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            if ma.len() != mb.len() {
                return false;
            }
            ma.iter()
                .all(|(k, va)| mb.get(k).is_some_and(|vb| wartosci_rowne(va, vb)))
        }
        (Value::Array(la), Value::Array(lb)) => {
            la.len() == lb.len() && la.iter().zip(lb).all(|(x, y)| wartosci_rowne(x, y))
        }
        _ => a == b,
    }
}

/// Zapisuje zmianę hosta przed jej wykonaniem (ten sam rodzaj i szczegóły drugi raz nie powstaje).
pub fn dopisz<E: From<Blad>>(
    u: &Uklad,
    rodzaj: &str,
    szczegoly: Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let rodzaje: Vec<String> = RODZAJE.iter().map(|s| (*s).to_owned()).collect();
    dopisz_z_rodzajami(u, rodzaj, &rodzaje, szczegoly, przerwanie)
}

/// `dopisz` z listą znanych rodzajów (monkeypatch `RODZAJE` w wiązaniu).
pub fn dopisz_z_rodzajami<E: From<Blad>>(
    u: &Uklad,
    rodzaj: &str,
    rodzaje: &[String],
    szczegoly: Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    if !rodzaje.iter().any(|r| r == rodzaj) {
        let znane = rodzaje.join(", ");
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "nieznany rodzaj zmiany hosta {} (znane: {znane})",
                system::repr_napisu(rodzaj)
            ),
        )));
    }
    sprawdz_sekrety_wartosci(&szczegoly, "").map_err(E::from)?;
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    for w in &lista {
        if w.get("rodzaj").and_then(Value::as_str) == Some(rodzaj)
            && w.get("szczegoly").is_some_and(|s| wartosci_rowne(s, &szczegoly))
        {
            blokada.zwolnij().map_err(E::from)?;
            return Ok(w.clone());
        }
    }
    let mut wpis = Map::new();
    wpis.insert("czas".to_owned(), Value::String(czas_iso()));
    wpis.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
    wpis.insert("szczegoly".to_owned(), szczegoly);
    let wpis = Value::Object(wpis);
    let mut nowa = lista;
    nowa.push(wpis.clone());
    zapisz_liste(u, &nowa).map_err(E::from)?;
    blokada.zwolnij().map_err(E::from)?;
    Ok(wpis)
}

/// Usuwa z dziennika wpisy tego rodzaju o tych szczegółach, bez cofania zmiany.
pub fn zapomnij<E: From<Blad>>(
    u: &Uklad,
    rodzaj: &str,
    szczegoly: Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<usize, E> {
    sprawdz_sekrety_wartosci(&szczegoly, "").map_err(E::from)?;
    if !sciezka(u).exists() {
        return Ok(0);
    }
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    let zostaja: Vec<Value> = lista
        .iter()
        .filter(|w| {
            !(w.get("rodzaj").and_then(Value::as_str) == Some(rodzaj)
                && w.get("szczegoly").is_some_and(|s| wartosci_rowne(s, &szczegoly)))
        })
        .cloned()
        .collect();
    if zostaja.len() != lista.len() {
        zapisz_liste(u, &zostaja).map_err(E::from)?;
    }
    let roznica = lista.len() - zostaja.len();
    blokada.zwolnij().map_err(E::from)?;
    Ok(roznica)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", crate::manifest::typ_pythona(inne)),
        )),
    }
}

fn pole_napis<'a>(v: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    match pole(v, klucz)? {
        Value::String(s) => Ok(s),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, got {}", crate::manifest::typ_pythona(inne)),
        )),
    }
}

fn dozwolone_z_value(v: Option<&Value>) -> Result<Vec<String>, Blad> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(lista) => lista
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                inne => Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, got {}", crate::manifest::typ_pythona(inne)),
                )),
            })
            .collect(),
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", crate::manifest::typ_pythona(inne)),
        )),
    }
}

/// Cofa zmiany z dziennika od końca, tylko tam, gdzie dalej jest nasza wartość.
#[allow(clippy::too_many_arguments)]
pub fn cofnij<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    filtr: Option<&mut FiltrRodzaju<'_, E>>,
    rejestr: Option<&dyn Rejestr<E>>,
    log: Option<&mut Log<'_, E>>,
    na_opis: &mut dyn FnMut(&E) -> String,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, E> {
    let mut lapaj = |_: &E| true;
    cofnij_z_opcjami(u, wykonaj, filtr, rejestr, log, na_opis, &mut lapaj, przerwanie, None)
}

/// `cofnij` z filtrem wyjątków (Python łapie tylko `Exception`, nie `BaseException`), własnym uid dla
/// autostartu macOS (monkeypatch `_uid` w module autostart) i przerwaniem czekania.
#[allow(clippy::too_many_arguments)]
pub fn cofnij_z_opcjami<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    mut filtr: Option<&mut FiltrRodzaju<'_, E>>,
    rejestr: Option<&dyn Rejestr<E>>,
    mut log: Option<&mut Log<'_, E>>,
    na_opis: &mut dyn FnMut(&E) -> String,
    lapaj: &mut dyn FnMut(&E) -> bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    uid: Option<i64>,
) -> Result<Vec<Value>, E> {
    let mut raport = Vec::new();
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    let mut zostaja: Vec<Value> = Vec::new();
    for w in lista.iter().rev() {
        let rodzaj = w.get("rodzaj").and_then(Value::as_str).unwrap_or("");
        if let Some(filtr) = filtr.as_mut() {
            let f = &mut **filtr;
            if !f(rodzaj)? {
                zostaja.push(w.clone());
                continue;
            }
        }
        let wynik_opis = match cofnij_jeden_z_uid(u, w, wykonaj, rejestr, uid) {
            Ok(wynik) => wynik,
            Err(e) => {
                if !lapaj(&e) {
                    return Err(e);
                }
                ("blad".to_owned(), format!("{rodzaj}: {}", na_opis(&e)))
            }
        };
        let (wynik, opis) = wynik_opis;
        if wynik == "blad" || wynik == "pominiete" {
            zostaja.push(w.clone());
        }
        let czas = w.get("czas").cloned().unwrap_or(Value::Null);
        let mut wpis = Map::new();
        wpis.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
        wpis.insert("wynik".to_owned(), Value::String(wynik.clone()));
        wpis.insert("opis".to_owned(), Value::String(opis.clone()));
        wpis.insert("czas".to_owned(), czas);
        raport.push(Value::Object(wpis));
        if let Some(log) = log.as_mut() {
            let opis_wyniku = WYNIKI
                .iter()
                .find(|(k, _)| *k == wynik)
                .map_or(wynik.as_str(), |(_, v)| *v);
            let linia = format!("  {opis_wyniku}: {opis}");
            let f = &mut **log;
            f(&linia)?;
        }
    }
    if zostaja.len() != lista.len() {
        zostaja.reverse();
        zapisz_liste(u, &zostaja).map_err(E::from)?;
    }
    blokada.zwolnij().map_err(E::from)?;
    Ok(raport)
}

/// Cofa jeden wpis dziennika.
pub fn cofnij_jeden<E: From<Blad>>(
    u: &Uklad,
    w: &Value,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
) -> Result<(String, String), E> {
    cofnij_jeden_z_uid(u, w, wykonaj, rejestr, None)
}

/// `cofnij_jeden` z uid dla autostartu macOS (`None`: bieżący uid z `autostart::uid`).
pub fn cofnij_jeden_z_uid<E: From<Blad>>(
    u: &Uklad,
    w: &Value,
    wykonaj: &mut Wykonaj<'_, E>,
    rejestr: Option<&dyn Rejestr<E>>,
    uid: Option<i64>,
) -> Result<(String, String), E> {
    let rodzaj = pole_napis(w, "rodzaj").map_err(E::from)?;
    let s = pole(w, "szczegoly").map_err(E::from)?;
    if rodzaj == "plik" {
        let p = sciezka_py(pole_napis(s, "sciezka").map_err(E::from)?);
        let sha = pole_napis(s, "sha256").map_err(E::from)?;
        return cofnij_plik(&p, sha).map_err(E::from);
    }
    if rodzaj == "blok-rc" {
        let p = sciezka_py(pole_napis(s, "sciezka").map_err(E::from)?);
        let znacznik = pole_napis(s, "znacznik").map_err(E::from)?;
        let sha = pole_napis(s, "sha256").map_err(E::from)?;
        return cofnij_blok(&p, znacznik, sha).map_err(E::from);
    }
    if rodzaj == "katalog" {
        let p = sciezka_py(pole_napis(s, "sciezka").map_err(E::from)?);
        let dozwolone = dozwolone_z_value(s.get("dozwolone")).map_err(E::from)?;
        return cofnij_katalog(&p, &dozwolone).map_err(E::from);
    }
    if rodzaj == "path-uzytkownika" {
        let wartosc = pole_napis(s, "wartosc").map_err(E::from)?;
        let srednik = s.get("srednik").is_some_and(prawdziwa);
        return cofnij_path(wartosc, rejestr, srednik);
    }
    if AUTOSTART.contains(&rodzaj) {
        let uid = uid.unwrap_or_else(crate::autostart::uid);
        return crate::autostart::cofnij_wpis_z_uid::<E>(u, w, wykonaj, rejestr, uid);
    }
    Ok((
        "blad".to_owned(),
        format!(
            "nieznany rodzaj {} (wpis z nowszej wersji Jarva?)",
            system::repr_napisu(rodzaj)
        ),
    ))
}

fn wzgledna_posix(p: &Path) -> Result<String, Blad> {
    let czesci: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(tekst_z_os(os)),
            std::path::Component::CurDir => None,
            _ => None,
        })
        .collect();
    if czesci.is_empty() {
        Ok(".".to_owned())
    } else {
        Ok(czesci.join("/"))
    }
}

/// `cel.relative_to(gora)` w zapisie POSIX, z doklejeniem ścieżek `dozwolone`.
pub fn wzgledne(gora: &Path, cel: &Path, dozwolone: &[String]) -> Result<Vec<String>, Blad> {
    let gora = system::pathlib(gora.as_os_str());
    let cel = system::pathlib(cel.as_os_str());
    let przedrostek = if cel == gora {
        ".".to_owned()
    } else {
        match cel.strip_prefix(&gora) {
            Ok(rel) => wzgledna_posix(rel)?,
            Err(_) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "{} is not in the subpath of {}",
                        system::repr_napisu(&tekst(&cel)),
                        system::repr_napisu(&tekst(&gora))
                    ),
                ));
            }
        }
    };
    Ok(dozwolone
        .iter()
        .map(|d| {
            if przedrostek != "." {
                format!("{przedrostek}/{d}").trim_matches('/').to_owned()
            } else {
                d.trim_matches('/').to_owned()
            }
        })
        .collect())
}

/// Przed startem programu, który założy `cel` poza katalogiem Jarva: wpis "katalog" dla najwyższego brakującego.
pub fn katalog_przed_zmiana<E: From<Blad>>(
    u: &Uklad,
    cel: &Path,
    dozwolone: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<PathBuf>, E> {
    let cel = system::pathlib(cel.as_os_str());
    if cel.exists() {
        if sciezka(u).exists() {
            let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
            let mut lista = wpisy(u).map_err(E::from)?;
            let mut zmiana = false;
            for w in &mut lista {
                let rodzaj = w.get("rodzaj").and_then(Value::as_str);
                if rodzaj != Some("katalog") {
                    continue;
                }
                let gora = match w
                    .get("szczegoly")
                    .and_then(|s| s.get("sciezka"))
                    .and_then(Value::as_str)
                {
                    Some(s) => sciezka_py(s),
                    None => sciezka_py(""),
                };
                if !(cel == gora || przodkowie(&cel).iter().any(|p| p == &gora)) {
                    continue;
                }
                let wartosc = w
                    .get("szczegoly")
                    .and_then(|s| s.get("dozwolone"))
                    .filter(|v| prawdziwa(v));
                let stare = dozwolone_z_value(wartosc).map_err(E::from)?;
                let nowe_zestaw: BTreeSet<String> = stare
                    .iter()
                    .cloned()
                    .chain(wzgledne(&gora, &cel, dozwolone).map_err(E::from)?)
                    .collect();
                let nowe: Vec<String> = nowe_zestaw.into_iter().collect();
                let mut stare_sort: Vec<String> = stare.clone();
                stare_sort.sort();
                if nowe != stare_sort {
                    if let Value::Object(wmapa) = w
                        && let Some(Value::Object(mapa)) = wmapa.get_mut("szczegoly")
                    {
                        mapa.insert(
                            "dozwolone".to_owned(),
                            Value::Array(nowe.into_iter().map(Value::String).collect()),
                        );
                    }
                    zmiana = true;
                }
            }
            if zmiana {
                zapisz_liste(u, &lista).map_err(E::from)?;
            }
            blokada.zwolnij().map_err(E::from)?;
        }
        return Ok(None);
    }
    let mut gora = cel.clone();
    loop {
        let rodzic = rodzic_path(&gora);
        if rodzic == gora || rodzic.exists() {
            break;
        }
        gora = rodzic;
    }
    let mut dozwolone_w = wzgledne(&gora, &cel, dozwolone).map_err(E::from)?;
    dozwolone_w.sort();
    let mut szczegoly = Map::new();
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&gora)));
    szczegoly.insert(
        "dozwolone".to_owned(),
        Value::Array(dozwolone_w.into_iter().map(Value::String).collect()),
    );
    dopisz::<E>(u, "katalog", Value::Object(szczegoly), przerwanie)?;
    Ok(Some(gora))
}

/// Usuwa katalog założony przez program Jarva, gdy są w nim tylko dozwolone ścieżki i ich przodkowie.
pub fn cofnij_katalog(p: &Path, dozwolone: &[String]) -> Result<(String, String), Blad> {
    let p = system::pathlib(p.as_os_str());
    if !p.exists() {
        return Ok(("brak".to_owned(), format!("{}: już nie ma", tekst(&p))));
    }
    let prefiksy: Vec<String> = dozwolone
        .iter()
        .map(|d| d.trim_matches('/').to_owned())
        .filter(|d| !d.is_empty())
        .collect();
    fn sprawdz(korzen: &Path, prefiks: Option<&str>, prefiksy: &[String]) -> Result<Option<String>, Blad> {
        let wpisy = fs::read_dir(korzen).map_err(|e| Blad::systemu(e, korzen))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| Blad::systemu(e, korzen))?;
            let nazwa = tekst_z_os(&wpis.file_name());
            let rel = match prefiks {
                Some(p) => format!("{p}/{nazwa}"),
                None => nazwa,
            };
            let wolno = prefiksy.iter().any(|d| {
                rel.as_str() == d.as_str() || rel.starts_with(&format!("{d}/")) || d.starts_with(&format!("{rel}/"))
            });
            if !wolno {
                return Ok(Some(rel));
            }
            let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &wpis.path()))?;
            if typ.is_dir()
                && let Some(zly) = sprawdz(&wpis.path(), Some(&rel), prefiksy)?
            {
                return Ok(Some(zly));
            }
        }
        Ok(None)
    }
    if let Some(zly) = sprawdz(&p, None, &prefiksy)? {
        return Ok((
            "nie-nasze".to_owned(),
            format!("{}: jest w nim {zly} (nie zakładał go Jarvo), zostaje", tekst(&p)),
        ));
    }
    fs::remove_dir_all(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok((
        "cofniete".to_owned(),
        format!("{}: usunięty (zakładał go program Jarva)", tekst(&p)),
    ))
}

/// Zapisuje plik poza katalogiem Jarva (wpis w dzienniku, potem zapis atomowy).
pub fn zapisz_plik<E: From<Blad>>(
    u: &Uklad,
    sciezka: &Path,
    dane: &[u8],
    tryb: Option<u32>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, E> {
    let p = system::pathlib(sciezka.as_os_str());
    let mut szczegoly = Map::new();
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&p)));
    szczegoly.insert("sha256".to_owned(), Value::String(sha_bajtow(dane)));
    dopisz::<E>(u, "plik", Value::Object(szczegoly), przerwanie)?;
    if p.is_file() {
        let stare = fs::read(&p).map_err(|e| E::from(Blad::systemu(e, &p)))?;
        if stare == dane {
            return Ok(false);
        }
    }
    przenosne::zapisz_atomowo(&p, dane, tryb, 20).map_err(E::from)?;
    Ok(true)
}

/// Cofa plik zapisany przez Jarva, gdy ma naszą sumę.
pub fn cofnij_plik(p: &Path, sha: &str) -> Result<(String, String), Blad> {
    let p = system::pathlib(p.as_os_str());
    if !p.exists() {
        return Ok(("brak".to_owned(), format!("{}: pliku już nie ma", tekst(&p))));
    }
    if !p.is_file() {
        return Ok((
            "nie-nasze".to_owned(),
            format!("{}: zmieniony po instalacji, zostaje", tekst(&p)),
        ));
    }
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    if sha_bajtow(&dane) != sha {
        return Ok((
            "nie-nasze".to_owned(),
            format!("{}: zmieniony po instalacji, zostaje", tekst(&p)),
        ));
    }
    fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok(("cofniete".to_owned(), format!("{}: usunięty", tekst(&p))))
}

/// Blok w pliku startowym powłoki: wiersz `# >>> jarvo >>>`, treść, wiersz `# <<< jarvo <<<`.
pub fn blok_rc(tresc: &str, znacznik: &str) -> String {
    format!(
        "# >>> {znacznik} >>>\n{}\n# <<< {znacznik} <<<\n",
        tresc.trim_matches('\n')
    )
}

/// Wzór regexp bloku (do wiązania, np. dla `_wzor_bloku`).
pub fn wzor_bloku(znacznik: &str) -> String {
    let z = regex_escape(znacznik);
    format!("^# >>> {z} >>>\\r?\\n.*?^# <<< {z} <<<[^\\n]*(?:\\n|\\Z)")
}

fn regex_escape(s: &str) -> String {
    let mut_znaki = "\\^$.|?*+()[]{}";
    let mut out = String::with_capacity(s.len());
    for z in s.chars() {
        if mut_znaki.contains(z) {
            out.push('\\');
        }
        out.push(z);
    }
    out
}

fn znajdz_blok(tekst: &str, znacznik: &str) -> Option<(usize, usize)> {
    let b = tekst.as_bytes();
    let otwarcie = format!("# >>> {znacznik} >>>");
    let zamkniecie = format!("# <<< {znacznik} <<<");
    let otwarcie = otwarcie.as_bytes();
    let zamkniecie = zamkniecie.as_bytes();
    let mut i = 0;
    while i <= b.len() {
        if (i == 0 || b.get(i.wrapping_sub(1)) == Some(&b'\n')) && b[i..].starts_with(otwarcie) {
            let po = i + otwarcie.len();
            let start_tresci = if b[po..].starts_with(b"\r\n") {
                po + 2
            } else if b[po..].starts_with(b"\n") {
                po + 1
            } else {
                i += 1;
                continue;
            };
            let mut j = start_tresci;
            while j <= b.len() {
                if (j == 0 || b.get(j.wrapping_sub(1)) == Some(&b'\n')) && b[j..].starts_with(zamkniecie) {
                    let mut k = j + zamkniecie.len();
                    while k < b.len() && b[k] != b'\n' {
                        k += 1;
                    }
                    if k < b.len() && b[k] == b'\n' {
                        k += 1;
                    }
                    return Some((i, k));
                }
                if j == b.len() {
                    break;
                }
                j += 1;
            }
            return None;
        }
        if i == b.len() {
            break;
        }
        i += 1;
    }
    None
}

/// `_czytaj_rc`: cały plik jako tekst z surrogateescape (końce wierszy bez zmian).
pub fn czytaj_rc(p: &Path) -> Result<String, Blad> {
    let p = system::pathlib(p.as_os_str());
    if !p.exists() {
        return Ok(String::new());
    }
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok(napis_z_surrogateescape(&dane))
}

/// Oznaczony blok w pliku startowym powłoki; zwraca true, gdy plik się zmienił.
pub fn dodaj_blok_rc<E: From<Blad>>(
    u: &Uklad,
    sciezka: &Path,
    tresc: &str,
    znacznik: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, E> {
    let mut p = system::pathlib(sciezka.as_os_str());
    if p.is_symlink() {
        p = system::pathlib(
            system::realpath(p.as_os_str())
                .map_err(|e| E::from(Blad::systemu(e, &p)))?
                .as_os_str(),
        );
    }
    let blok = blok_rc(tresc, znacznik);
    let stary = czytaj_rc(&p).map_err(E::from)?;
    let nowy = if let Some((start, end)) = znajdz_blok(&stary, znacznik) {
        format!("{}{blok}{}", &stary[..start], &stary[end..])
    } else {
        let dodatek = if !stary.is_empty() && !stary.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        format!("{stary}{dodatek}{blok}")
    };
    let mut szczegoly = Map::new();
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&p)));
    szczegoly.insert("znacznik".to_owned(), Value::String(znacznik.to_owned()));
    szczegoly.insert("sha256".to_owned(), Value::String(sha_napisu(&blok).map_err(E::from)?));
    dopisz::<E>(u, "blok-rc", Value::Object(szczegoly), przerwanie)?;
    if nowy == stary {
        return Ok(false);
    }
    let tryb = if p.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata()
                .map_err(|e| E::from(Blad::systemu(e, &p)))?
                .permissions()
                .mode()
                & 0o777
        }
        #[cfg(not(unix))]
        {
            0o644
        }
    } else {
        0o644
    };
    przenosne::zapisz_atomowo(&p, &bajty_z_surrogateescape(&nowy), Some(tryb), 20).map_err(E::from)?;
    Ok(true)
}

/// Cofa blok w pliku startowym powłoki, gdy ma naszą sumę.
pub fn cofnij_blok(p: &Path, znacznik: &str, sha: &str) -> Result<(String, String), Blad> {
    let p = system::pathlib(p.as_os_str());
    if !p.is_file() {
        return Ok(("brak".to_owned(), format!("{}: pliku już nie ma", tekst(&p))));
    }
    let stary = czytaj_rc(&p)?;
    let Some((start, end)) = znajdz_blok(&stary, znacznik) else {
        return Ok(("brak".to_owned(), format!("{}: nie ma już bloku {znacznik}", tekst(&p))));
    };
    let blok = &stary[start..end];
    if sha_bajtow(&bajty_z_surrogateescape(blok)) != sha {
        return Ok((
            "nie-nasze".to_owned(),
            format!("{}: blok {znacznik} zmieniony po instalacji, zostaje", tekst(&p)),
        ));
    }
    let nowy = format!("{}{}", &stary[..start], &stary[end..]);
    if system::py_strip(&nowy).is_empty() {
        fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
        return Ok((
            "cofniete".to_owned(),
            format!("{}: usunięty (był w nim tylko blok {znacznik})", tekst(&p)),
        ));
    }
    let tryb = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata().map_err(|e| Blad::systemu(e, &p))?.permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            0o644
        }
    };
    przenosne::zapisz_atomowo(&p, &bajty_z_surrogateescape(&nowy), Some(tryb), 20)?;
    Ok((
        "cofniete".to_owned(),
        format!("{}: usunięty blok {znacznik}", tekst(&p)),
    ))
}

// Znaki, dla których `str.casefold()` w Pythonie różni się od małych liter (pełne składanie Unicode).
// Pozostałe znaki mają jednoznakowe małe litery, więc wystarcza `char::to_lowercase()`.
const CASEFOLD_WYJATKI: &[(u32, &str)] = &[
    (0x00B5, "μ"),
    (0x00DF, "ss"),
    (0x0130, "i\u{307}"),
    (0x0149, "ʼn"),
    (0x017F, "s"),
    (0x01F0, "ǰ"),
    (0x0345, "ι"),
    (0x0390, "ΐ"),
    (0x03B0, "ΰ"),
    (0x03C2, "σ"),
    (0x03D0, "β"),
    (0x03D1, "θ"),
    (0x03D5, "φ"),
    (0x03D6, "π"),
    (0x03F0, "κ"),
    (0x03F1, "ρ"),
    (0x03F5, "ε"),
    (0x0587, "եւ"),
    (0x13A0, "Ꭰ"),
    (0x13A1, "Ꭱ"),
    (0x13A2, "Ꭲ"),
    (0x13A3, "Ꭳ"),
    (0x13A4, "Ꭴ"),
    (0x13A5, "Ꭵ"),
    (0x13A6, "Ꭶ"),
    (0x13A7, "Ꭷ"),
    (0x13A8, "Ꭸ"),
    (0x13A9, "Ꭹ"),
    (0x13AA, "Ꭺ"),
    (0x13AB, "Ꭻ"),
    (0x13AC, "Ꭼ"),
    (0x13AD, "Ꭽ"),
    (0x13AE, "Ꭾ"),
    (0x13AF, "Ꭿ"),
    (0x13B0, "Ꮀ"),
    (0x13B1, "Ꮁ"),
    (0x13B2, "Ꮂ"),
    (0x13B3, "Ꮃ"),
    (0x13B4, "Ꮄ"),
    (0x13B5, "Ꮅ"),
    (0x13B6, "Ꮆ"),
    (0x13B7, "Ꮇ"),
    (0x13B8, "Ꮈ"),
    (0x13B9, "Ꮉ"),
    (0x13BA, "Ꮊ"),
    (0x13BB, "Ꮋ"),
    (0x13BC, "Ꮌ"),
    (0x13BD, "Ꮍ"),
    (0x13BE, "Ꮎ"),
    (0x13BF, "Ꮏ"),
    (0x13C0, "Ꮐ"),
    (0x13C1, "Ꮑ"),
    (0x13C2, "Ꮒ"),
    (0x13C3, "Ꮓ"),
    (0x13C4, "Ꮔ"),
    (0x13C5, "Ꮕ"),
    (0x13C6, "Ꮖ"),
    (0x13C7, "Ꮗ"),
    (0x13C8, "Ꮘ"),
    (0x13C9, "Ꮙ"),
    (0x13CA, "Ꮚ"),
    (0x13CB, "Ꮛ"),
    (0x13CC, "Ꮜ"),
    (0x13CD, "Ꮝ"),
    (0x13CE, "Ꮞ"),
    (0x13CF, "Ꮟ"),
    (0x13D0, "Ꮠ"),
    (0x13D1, "Ꮡ"),
    (0x13D2, "Ꮢ"),
    (0x13D3, "Ꮣ"),
    (0x13D4, "Ꮤ"),
    (0x13D5, "Ꮥ"),
    (0x13D6, "Ꮦ"),
    (0x13D7, "Ꮧ"),
    (0x13D8, "Ꮨ"),
    (0x13D9, "Ꮩ"),
    (0x13DA, "Ꮪ"),
    (0x13DB, "Ꮫ"),
    (0x13DC, "Ꮬ"),
    (0x13DD, "Ꮭ"),
    (0x13DE, "Ꮮ"),
    (0x13DF, "Ꮯ"),
    (0x13E0, "Ꮰ"),
    (0x13E1, "Ꮱ"),
    (0x13E2, "Ꮲ"),
    (0x13E3, "Ꮳ"),
    (0x13E4, "Ꮴ"),
    (0x13E5, "Ꮵ"),
    (0x13E6, "Ꮶ"),
    (0x13E7, "Ꮷ"),
    (0x13E8, "Ꮸ"),
    (0x13E9, "Ꮹ"),
    (0x13EA, "Ꮺ"),
    (0x13EB, "Ꮻ"),
    (0x13EC, "Ꮼ"),
    (0x13ED, "Ꮽ"),
    (0x13EE, "Ꮾ"),
    (0x13EF, "Ꮿ"),
    (0x13F0, "Ᏸ"),
    (0x13F1, "Ᏹ"),
    (0x13F2, "Ᏺ"),
    (0x13F3, "Ᏻ"),
    (0x13F4, "Ᏼ"),
    (0x13F5, "Ᏽ"),
    (0x13F8, "Ᏸ"),
    (0x13F9, "Ᏹ"),
    (0x13FA, "Ᏺ"),
    (0x13FB, "Ᏻ"),
    (0x13FC, "Ᏼ"),
    (0x13FD, "Ᏽ"),
    (0x1C80, "в"),
    (0x1C81, "д"),
    (0x1C82, "о"),
    (0x1C83, "с"),
    (0x1C84, "т"),
    (0x1C85, "т"),
    (0x1C86, "ъ"),
    (0x1C87, "ѣ"),
    (0x1C88, "ꙋ"),
    (0x1E96, "ẖ"),
    (0x1E97, "ẗ"),
    (0x1E98, "ẘ"),
    (0x1E99, "ẙ"),
    (0x1E9A, "aʾ"),
    (0x1E9B, "ṡ"),
    (0x1E9E, "ss"),
    (0x1F50, "ὐ"),
    (0x1F52, "ὒ"),
    (0x1F54, "ὔ"),
    (0x1F56, "ὖ"),
    (0x1F80, "ἀι"),
    (0x1F81, "ἁι"),
    (0x1F82, "ἂι"),
    (0x1F83, "ἃι"),
    (0x1F84, "ἄι"),
    (0x1F85, "ἅι"),
    (0x1F86, "ἆι"),
    (0x1F87, "ἇι"),
    (0x1F88, "ἀι"),
    (0x1F89, "ἁι"),
    (0x1F8A, "ἂι"),
    (0x1F8B, "ἃι"),
    (0x1F8C, "ἄι"),
    (0x1F8D, "ἅι"),
    (0x1F8E, "ἆι"),
    (0x1F8F, "ἇι"),
    (0x1F90, "ἠι"),
    (0x1F91, "ἡι"),
    (0x1F92, "ἢι"),
    (0x1F93, "ἣι"),
    (0x1F94, "ἤι"),
    (0x1F95, "ἥι"),
    (0x1F96, "ἦι"),
    (0x1F97, "ἧι"),
    (0x1F98, "ἠι"),
    (0x1F99, "ἡι"),
    (0x1F9A, "ἢι"),
    (0x1F9B, "ἣι"),
    (0x1F9C, "ἤι"),
    (0x1F9D, "ἥι"),
    (0x1F9E, "ἦι"),
    (0x1F9F, "ἧι"),
    (0x1FA0, "ὠι"),
    (0x1FA1, "ὡι"),
    (0x1FA2, "ὢι"),
    (0x1FA3, "ὣι"),
    (0x1FA4, "ὤι"),
    (0x1FA5, "ὥι"),
    (0x1FA6, "ὦι"),
    (0x1FA7, "ὧι"),
    (0x1FA8, "ὠι"),
    (0x1FA9, "ὡι"),
    (0x1FAA, "ὢι"),
    (0x1FAB, "ὣι"),
    (0x1FAC, "ὤι"),
    (0x1FAD, "ὥι"),
    (0x1FAE, "ὦι"),
    (0x1FAF, "ὧι"),
    (0x1FB2, "ὰι"),
    (0x1FB3, "αι"),
    (0x1FB4, "άι"),
    (0x1FB6, "ᾶ"),
    (0x1FB7, "ᾶι"),
    (0x1FBC, "αι"),
    (0x1FBE, "ι"),
    (0x1FC2, "ὴι"),
    (0x1FC3, "ηι"),
    (0x1FC4, "ήι"),
    (0x1FC6, "ῆ"),
    (0x1FC7, "ῆι"),
    (0x1FCC, "ηι"),
    (0x1FD2, "ῒ"),
    (0x1FD3, "ΐ"),
    (0x1FD6, "ῖ"),
    (0x1FD7, "ῗ"),
    (0x1FE2, "ῢ"),
    (0x1FE3, "ΰ"),
    (0x1FE4, "ῤ"),
    (0x1FE6, "ῦ"),
    (0x1FE7, "ῧ"),
    (0x1FF2, "ὼι"),
    (0x1FF3, "ωι"),
    (0x1FF4, "ώι"),
    (0x1FF6, "ῶ"),
    (0x1FF7, "ῶι"),
    (0x1FFC, "ωι"),
    (0xAB70, "Ꭰ"),
    (0xAB71, "Ꭱ"),
    (0xAB72, "Ꭲ"),
    (0xAB73, "Ꭳ"),
    (0xAB74, "Ꭴ"),
    (0xAB75, "Ꭵ"),
    (0xAB76, "Ꭶ"),
    (0xAB77, "Ꭷ"),
    (0xAB78, "Ꭸ"),
    (0xAB79, "Ꭹ"),
    (0xAB7A, "Ꭺ"),
    (0xAB7B, "Ꭻ"),
    (0xAB7C, "Ꭼ"),
    (0xAB7D, "Ꭽ"),
    (0xAB7E, "Ꭾ"),
    (0xAB7F, "Ꭿ"),
    (0xAB80, "Ꮀ"),
    (0xAB81, "Ꮁ"),
    (0xAB82, "Ꮂ"),
    (0xAB83, "Ꮃ"),
    (0xAB84, "Ꮄ"),
    (0xAB85, "Ꮅ"),
    (0xAB86, "Ꮆ"),
    (0xAB87, "Ꮇ"),
    (0xAB88, "Ꮈ"),
    (0xAB89, "Ꮉ"),
    (0xAB8A, "Ꮊ"),
    (0xAB8B, "Ꮋ"),
    (0xAB8C, "Ꮌ"),
    (0xAB8D, "Ꮍ"),
    (0xAB8E, "Ꮎ"),
    (0xAB8F, "Ꮏ"),
    (0xAB90, "Ꮐ"),
    (0xAB91, "Ꮑ"),
    (0xAB92, "Ꮒ"),
    (0xAB93, "Ꮓ"),
    (0xAB94, "Ꮔ"),
    (0xAB95, "Ꮕ"),
    (0xAB96, "Ꮖ"),
    (0xAB97, "Ꮗ"),
    (0xAB98, "Ꮘ"),
    (0xAB99, "Ꮙ"),
    (0xAB9A, "Ꮚ"),
    (0xAB9B, "Ꮛ"),
    (0xAB9C, "Ꮜ"),
    (0xAB9D, "Ꮝ"),
    (0xAB9E, "Ꮞ"),
    (0xAB9F, "Ꮟ"),
    (0xABA0, "Ꮠ"),
    (0xABA1, "Ꮡ"),
    (0xABA2, "Ꮢ"),
    (0xABA3, "Ꮣ"),
    (0xABA4, "Ꮤ"),
    (0xABA5, "Ꮥ"),
    (0xABA6, "Ꮦ"),
    (0xABA7, "Ꮧ"),
    (0xABA8, "Ꮨ"),
    (0xABA9, "Ꮩ"),
    (0xABAA, "Ꮪ"),
    (0xABAB, "Ꮫ"),
    (0xABAC, "Ꮬ"),
    (0xABAD, "Ꮭ"),
    (0xABAE, "Ꮮ"),
    (0xABAF, "Ꮯ"),
    (0xABB0, "Ꮰ"),
    (0xABB1, "Ꮱ"),
    (0xABB2, "Ꮲ"),
    (0xABB3, "Ꮳ"),
    (0xABB4, "Ꮴ"),
    (0xABB5, "Ꮵ"),
    (0xABB6, "Ꮶ"),
    (0xABB7, "Ꮷ"),
    (0xABB8, "Ꮸ"),
    (0xABB9, "Ꮹ"),
    (0xABBA, "Ꮺ"),
    (0xABBB, "Ꮻ"),
    (0xABBC, "Ꮼ"),
    (0xABBD, "Ꮽ"),
    (0xABBE, "Ꮾ"),
    (0xABBF, "Ꮿ"),
    (0xFB00, "ff"),
    (0xFB01, "fi"),
    (0xFB02, "fl"),
    (0xFB03, "ffi"),
    (0xFB04, "ffl"),
    (0xFB05, "st"),
    (0xFB06, "st"),
    (0xFB13, "մն"),
    (0xFB14, "մե"),
    (0xFB15, "մի"),
    (0xFB16, "վն"),
    (0xFB17, "մխ"),
];

/// `str.casefold()` z Pythona: pełne składanie małych liter (także rozszerzenia na wiele znaków).
pub fn casefold(s: &str) -> String {
    let mut kody = Vec::with_capacity(s.len());
    for kod in kody_z_napisu(s) {
        if let Ok(i) = CASEFOLD_WYJATKI.binary_search_by_key(&kod, |(k, _)| *k) {
            for z in CASEFOLD_WYJATKI[i].1.chars() {
                kody.push(z as u32);
            }
        } else if let Some(z) = char::from_u32(kod) {
            for l in z.to_lowercase() {
                kody.push(l as u32);
            }
        } else {
            kody.push(kod);
        }
    }
    napis_z_kodow(&kody)
}

/// Klucz porównania wpisu PATH (wielkość liter, ukośniki, cudzysłowy, końcowe backslashe).
pub fn klucz_path(wpis: &str) -> String {
    let s = system::py_strip(wpis);
    let s = s.trim_matches('"');
    let s = s.replace('/', "\\");
    let s = s.trim_end_matches('\\');
    casefold(s)
}

/// Dodaje katalog na końcu PATH użytkownika (HKCU\Environment\Path; typ wartości zostaje).
pub fn dodaj_do_path<E: From<Blad>>(
    u: &Uklad,
    wartosc: &str,
    rejestr: &dyn Rejestr<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, E> {
    if system::py_strip(wartosc).is_empty() || wartosc.contains(';') {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("katalog do PATH: {}", system::repr_napisu(wartosc)),
        )));
    }
    let (tekst_path, typ) = rejestr
        .czytaj(ENV, "Path")?
        .unwrap_or_else(|| (String::new(), REG_EXPAND_SZ));
    let jest = tekst_path.split(';').any(|c| klucz_path(c) == klucz_path(wartosc));
    let lista = wpisy(u).map_err(E::from)?;
    let ma_wpis = lista.iter().any(|w| {
        w.get("rodzaj").and_then(Value::as_str) == Some("path-uzytkownika")
            && w.get("szczegoly")
                .and_then(|s| s.get("wartosc"))
                .and_then(Value::as_str)
                == Some(wartosc)
    });
    if !ma_wpis {
        let mut szczegoly = Map::new();
        szczegoly.insert("wartosc".to_owned(), Value::String(wartosc.to_owned()));
        if tekst_path.ends_with(';') && !jest {
            szczegoly.insert("srednik".to_owned(), Value::Bool(true));
        }
        dopisz::<E>(u, "path-uzytkownika", Value::Object(szczegoly), przerwanie)?;
    }
    if jest {
        return Ok(false);
    }
    let nowa = if tekst_path.trim_matches(';').is_empty() || tekst_path.ends_with(';') {
        format!("{tekst_path}{wartosc}")
    } else {
        format!("{tekst_path};{wartosc}")
    };
    rejestr.zapisz(ENV, "Path", &nowa, typ)?;
    rejestr.oglos()?;
    Ok(true)
}

/// Cofa wpis PATH użytkownika tylko wtedy, gdy jest to nasz wpis.
pub fn cofnij_path<E: From<Blad>>(
    wartosc: &str,
    rejestr: Option<&dyn Rejestr<E>>,
    srednik: bool,
) -> Result<(String, String), E> {
    if rejestr.is_none() && !WINDOWS {
        return Ok((
            "pominiete".to_owned(),
            format!("PATH użytkownika ({wartosc}): zmieniamy go tylko na Windows"),
        ));
    }
    let Some(r) = rejestr else {
        return Err(E::from(Blad::komunikat(
            Rodzaj::System,
            format!("PATH użytkownika ({wartosc}): brak rejestru"),
        )));
    };
    let obecna = r.czytaj(ENV, "Path")?;
    let czesci: Vec<String> = obecna
        .as_ref()
        .map(|(t, _)| t.split(';').map(str::to_owned).collect())
        .unwrap_or_default();
    let zostaja: Vec<String> = czesci
        .iter()
        .filter(|c| klucz_path(c) != klucz_path(wartosc))
        .cloned()
        .collect();
    if obecna.is_none() || zostaja.len() == czesci.len() {
        return Ok(("brak".to_owned(), format!("PATH użytkownika: nie ma już {wartosc}")));
    }
    let mut nowa = zostaja.join(";");
    if srednik && !nowa.trim_matches(';').is_empty() && !nowa.ends_with(';') {
        nowa.push(';');
    }
    if !nowa.trim_matches(';').is_empty() {
        r.zapisz(ENV, "Path", &nowa, obecna.unwrap().1)?;
    } else {
        r.usun(ENV, "Path")?;
    }
    r.oglos()?;
    Ok(("cofniete".to_owned(), format!("PATH użytkownika: usunięty {wartosc}")))
}

fn czas_iso() -> String {
    #[cfg(unix)]
    {
        // SAFETY: time nie przyjmuje wskaźników i zwraca bieżący czas.
        let teraz = unsafe { libc::time(std::ptr::null_mut()) };
        // SAFETY: zera to poprawna wartość struktury tm przed wypełnieniem.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r wypełnia strukturę tm dla podanego czasu.
        let ok = unsafe { !libc::localtime_r(&teraz, &mut tm).is_null() };
        if ok {
            let offset = tm.tm_gmtoff;
            return format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec,
                format_offset(offset)
            );
        }
    }
    #[cfg(windows)]
    {
        let (st, offset) = lokalny_czas_windows();
        return format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
            st.0,
            st.1,
            st.2,
            st.3,
            st.4,
            st.5,
            format_offset(offset)
        );
    }
    czas_iso_utc()
}

fn format_offset(offset: i64) -> String {
    let znak = if offset >= 0 { '+' } else { '-' };
    let abs = offset.abs();
    format!("{znak}{:02}:{:02}", abs / 3600, (abs % 3600) / 60)
}

fn czas_iso_utc() -> String {
    let teraz = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (rok, mon, dzien, godz, min, sek) = cywilny_z_epoki(teraz);
    format!("{rok:04}-{mon:02}-{dzien:02}T{godz:02}:{min:02}:{sek:02}+00:00")
}

fn cywilny_z_epoki(sekundy: i64) -> (i64, i64, i64, i64, i64, i64) {
    let dni = sekundy.div_euclid(86400);
    let reszta = sekundy.rem_euclid(86400);
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = y + if m <= 2 { 1 } else { 0 };
    (rok, m, d, reszta / 3600, (reszta % 3600) / 60, reszta % 60)
}

#[cfg(windows)]
fn lokalny_czas_windows() -> ((i64, i64, i64, i64, i64, i64), i64) {
    let mut st = SystemTimeW::default();
    let mut info = TimeZoneInformationW::default();
    let offset_min;
    // SAFETY: lokalne struktury mają poprawne typy i rozmiary wymagane przez funkcje systemowe.
    unsafe {
        win_kernel::GetLocalTime(&mut st);
        let typ = win_kernel::GetTimeZoneInformation(&mut info);
        let mut bias = i64::from(info.bias);
        if typ == 1 {
            bias += i64::from(info.daylight_bias);
        }
        offset_min = -bias;
    }
    (
        (
            i64::from(st.w_year),
            i64::from(st.w_month),
            i64::from(st.w_day),
            i64::from(st.w_hour),
            i64::from(st.w_minute),
            i64::from(st.w_second),
        ),
        offset_min * 60,
    )
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct SystemTimeW {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct TimeZoneInformationW {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SystemTimeW,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SystemTimeW,
    daylight_bias: i32,
}

#[cfg(windows)]
mod win_kernel {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    // SAFETY: deklaracje funkcji systemowych z poprawnymi sygnaturami typów C.
    unsafe extern "system" {
        pub fn GetOEMCP() -> u32;
        pub fn GetACP() -> u32;
        pub fn MultiByteToWideChar(
            strona: u32,
            flagi: u32,
            zrodlo: *const c_void,
            dlugosc_zrodla: i32,
            cel: *mut u16,
            dlugosc_celu: i32,
        ) -> i32;
        pub fn GetLocalTime(st: *mut super::SystemTimeW);
        pub fn GetTimeZoneInformation(info: *mut super::TimeZoneInformationW) -> u32;
    }
}

#[cfg(test)]
#[allow(clippy::type_complexity)]
mod testy {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    use crate::testowe::Katalog;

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

    fn brak_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn obiekt(pary: &[(&str, Value)]) -> Value {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        Value::Object(m)
    }

    fn napis(s: &str) -> Value {
        Value::String(s.to_owned())
    }

    #[derive(Default)]
    struct RejestrTest {
        wartosci: RefCell<HashMap<(String, String), (String, i64)>>,
        ogloszenia: Cell<usize>,
    }

    impl Rejestr<Blad> for RejestrTest {
        fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, Blad> {
            Ok(self
                .wartosci
                .borrow()
                .get(&(klucz.to_owned(), nazwa.to_owned()))
                .cloned())
        }

        fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), Blad> {
            self.wartosci
                .borrow_mut()
                .insert((klucz.to_owned(), nazwa.to_owned()), (wartosc.to_owned(), typ));
            Ok(())
        }

        fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), Blad> {
            self.wartosci.borrow_mut().remove(&(klucz.to_owned(), nazwa.to_owned()));
            Ok(())
        }

        fn oglos(&self) -> Result<(), Blad> {
            self.ogloszenia.set(self.ogloszenia.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn sciezka_i_zamek_w_stanie() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        assert_eq!(sciezka(&u), system::pathlib(u.stan.join(PLIK).as_os_str()));
        assert_eq!(
            zamek(&u),
            system::pathlib(u.stan.join(format!("{PLIK}.zamek")).as_os_str())
        );
    }

    #[test]
    fn dekoduj_utf8_i_zamienniki() {
        assert_eq!(dekoduj("zażółć".as_bytes()), "zażółć");
        assert_eq!(dekoduj(&[0xff, b'a']), "\u{fffd}a");
    }

    #[test]
    fn uruchom_domyslnie_kod_wyjscia_i_brak_programu() {
        let t = Katalog::nowy();
        let brak = vec![
            t.sciezka()
                .join("nie-ma-takiego-programu")
                .to_string_lossy()
                .into_owned(),
        ];
        let mut p = brak_przerwania();
        let (kod, wyj) = uruchom_domyslnie(&brak, 5.0, &mut p).unwrap();
        assert_eq!(kod, 127);
        assert!(wyj.starts_with("nie ma programu "));
        #[cfg(unix)]
        {
            let argv = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "printf 'zażółć'; printf 'E' >&2; exit 3".to_owned(),
            ];
            let (kod, wyj) = uruchom_domyslnie(&argv, 5.0, &mut p).unwrap();
            assert_eq!(kod, 3);
            assert!(wyj.contains("zażółć") && wyj.contains('E'));
        }
    }

    #[test]
    fn wpisy_dopisz_bez_powtorzen_sekretow_i_urwany_wiersz() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut p = brak_przerwania();
        let w = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis("/dom/a")), ("sha256", napis("ab"))]),
            &mut p,
        )
        .unwrap();
        assert_eq!(w["rodzaj"], "plik");
        assert_eq!(w["szczegoly"]["sciezka"], "/dom/a");
        assert!(w["czas"].as_str().is_some_and(|s| !s.is_empty()));
        let w2 = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis("/dom/a")), ("sha256", napis("ab"))]),
            &mut p,
        )
        .unwrap();
        assert_eq!(w, w2);
        dopisz::<Blad>(
            &u,
            "blok-rc",
            obiekt(&[
                ("sciezka", napis("/dom/.zprofile")),
                ("znacznik", napis("jarvo")),
                ("sha256", napis("cd")),
            ]),
            &mut p,
        )
        .unwrap();
        let linie = fs::read_to_string(sciezka(&u)).unwrap();
        assert_eq!(linie.lines().count(), 2);
        let blad = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis("/dom/b")), ("api_key", napis("sk-tajne"))]),
            &mut p,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("sekretów"));
        let blad = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[
                ("sciezka", napis("/dom/b")),
                ("dane", obiekt(&[("token", napis("tajne"))])),
            ]),
            &mut p,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("sekretów"));
        let blad = dopisz::<Blad>(&u, "rejestr", obiekt(&[("a", Value::Number(1.into()))]), &mut p).unwrap_err();
        assert!(blad.to_string().contains("nieznany rodzaj"));
        let tekst = fs::read_to_string(sciezka(&u)).unwrap();
        assert!(!tekst.contains("tajne"));
        let mut plik = fs::OpenOptions::new().append(true).open(sciezka(&u)).unwrap();
        use std::io::Write;
        write!(plik, "{{\"czas\": \"2026-10-24T").unwrap();
        let wpisy = wpisy(&u).unwrap();
        assert_eq!(wpisy.len(), 2);
        assert_eq!(wpisy[0]["rodzaj"], "plik");
        assert_eq!(wpisy[1]["rodzaj"], "blok-rc");
    }

    #[test]
    fn wpisy_znaki_konca_wiersza_bom_i_surrogat() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut p = brak_przerwania();
        let dziwne = ["/dom/a\u{2028}b", "/dom/c\u{2029}d", "/dom/e\u{85}f"];
        for (i, s) in dziwne.iter().enumerate() {
            dopisz::<Blad>(
                &u,
                "plik",
                obiekt(&[("sciezka", napis(s)), ("sha256", napis(&i.to_string()))]),
                &mut p,
            )
            .unwrap();
        }
        let obca_kody = [
            '/' as u32, 'd' as u32, 'o' as u32, 'm' as u32, '/' as u32, 0xdcff, '-' as u32, 'p' as u32, 'l' as u32,
            0x105, 'k' as u32,
        ];
        let obca = napis_z_kodow(&obca_kody);
        let w = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis(&obca)), ("sha256", napis("s"))]),
            &mut p,
        )
        .unwrap();
        let w2 = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis(&obca)), ("sha256", napis("s"))]),
            &mut p,
        )
        .unwrap();
        assert_eq!(w, w2);
        let lista = wpisy(&u).unwrap();
        assert_eq!(lista.len(), 4);
        let sciezki: Vec<String> = lista
            .iter()
            .map(|w| w["szczegoly"]["sciezka"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(sciezki[0], dziwne[0]);
        assert_eq!(sciezki[1], dziwne[1]);
        assert_eq!(sciezki[2], dziwne[2]);
        assert_eq!(kody_z_napisu(&sciezki[3]), obca_kody);
        let plik = sciezka(&u);
        let dane = fs::read(&plik).unwrap();
        let mut dane_crlf = Vec::with_capacity(dane.len() + 8);
        for bajt in &dane {
            if *bajt == b'\n' {
                dane_crlf.extend_from_slice(b"\r\n");
            } else {
                dane_crlf.push(*bajt);
            }
        }
        let z_bom = [b"\xef\xbb\xbf".as_slice(), dane_crlf.as_slice()].concat();
        fs::write(&plik, &z_bom).unwrap();
        assert_eq!(wpisy(&u).unwrap().len(), 4);
        assert_eq!(
            zapomnij::<Blad>(
                &u,
                "plik",
                obiekt(&[("sciezka", napis(dziwne[1])), ("sha256", napis("1"))]),
                &mut p
            )
            .unwrap(),
            1
        );
        let tekst = fs::read_to_string(&plik).unwrap();
        assert!(tekst.contains("\\udcff"));
        assert!(tekst.contains("a\u{2028}b"));
        let blad = zapomnij::<Blad>(&u, "plik", obiekt(&[("token", napis("x"))]), &mut p).unwrap_err();
        assert!(blad.to_string().contains("sekretów"));
    }

    #[test]
    fn wiersz_json_wierny_pythonowi() {
        let v = obiekt(&[
            (
                "a",
                Value::Array(vec![Value::Number(1.into()), Value::String("x".into())]),
            ),
            ("b", Value::String("a\u{2028}b".into())),
        ]);
        assert_eq!(wiersz_json(&v), "{\"a\": [1, \"x\"], \"b\": \"a\u{2028}b\"}\n");
        let sur = napis_z_kodow(&[0xdcff]);
        let v = obiekt(&[("s", napis(&sur))]);
        assert_eq!(wiersz_json(&v), "{\"s\": \"\\udcff\"}\n");
    }

    #[test]
    fn plik_cofany_od_konca_i_tylko_z_nasza_trescia() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let a = dom.join("a.txt");
        let b = dom.join("b.txt");
        let c = dom.join("c.txt");
        let mut p = brak_przerwania();
        let mut pusty = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut bez_logu = |_s: &str| -> Result<(), Blad> { Ok(()) };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p).unwrap();
        assert!(r.is_empty());
        assert!(!sciezka(&u).exists());
        assert!(zapisz_plik::<Blad>(&u, &a, b"nasz\n", Some(0o644), &mut p).unwrap());
        assert!(!zapisz_plik::<Blad>(&u, &a, b"nasz\n", Some(0o644), &mut p).unwrap());
        assert!(zapisz_plik::<Blad>(&u, &b, b"nasz b\n", Some(0o644), &mut p).unwrap());
        fs::write(&b, b"zmienione przez wlasciciela\n").unwrap();
        assert!(zapisz_plik::<Blad>(&u, &c, b"c", Some(0o644), &mut p).unwrap());
        fs::remove_file(&c).unwrap();
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, Some(&mut bez_logu), &mut na_opis, &mut p).unwrap();
        let wyniki: Vec<&str> = r.iter().map(|x| x["wynik"].as_str().unwrap()).collect();
        assert_eq!(wyniki, ["brak", "nie-nasze", "cofniete"]);
        assert!(!a.exists());
        assert_eq!(fs::read(&b).unwrap(), b"zmienione przez wlasciciela\n");
        assert!(wpisy(&u).unwrap().is_empty());
    }

    #[test]
    fn katalog_zakladany_przez_program_jarva() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let baza = t.sciezka().join("Application Support");
        fs::create_dir_all(&baza).unwrap();
        let cel = baza.join("Google").join("Chrome for Testing");
        let mut p = brak_przerwania();
        let gora = katalog_przed_zmiana::<Blad>(&u, &cel, &["Crashpad".to_owned()], &mut p)
            .unwrap()
            .unwrap();
        assert_eq!(gora, baza.join("Google"));
        let wpis = wpisy(&u).unwrap().pop().unwrap();
        assert_eq!(wpis["rodzaj"], "katalog");
        assert_eq!(wpis["szczegoly"]["sciezka"], tekst(&baza.join("Google")));
        assert_eq!(
            wpis["szczegoly"]["dozwolone"],
            Value::Array(vec![napis("Chrome for Testing/Crashpad")])
        );
        fs::create_dir_all(cel.join("Crashpad").join("reports")).unwrap();
        fs::write(cel.join("Crashpad").join("settings.dat"), b"x").unwrap();
        assert!(
            katalog_przed_zmiana::<Blad>(&u, &cel, &["Crashpad".to_owned()], &mut p)
                .unwrap()
                .is_none()
        );
        let mut pusty = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["wynik"], "cofniete");
        assert!(!baza.join("Google").exists());
        assert!(baza.is_dir());
        katalog_przed_zmiana::<Blad>(&u, &cel, &["Crashpad".to_owned()], &mut p).unwrap();
        fs::create_dir_all(cel.join("Crashpad")).unwrap();
        fs::create_dir_all(cel.join("Default")).unwrap();
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p).unwrap();
        assert_eq!(r[0]["wynik"], "nie-nasze");
        assert!(cel.join("Default").is_dir());
        assert!(
            cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p)
                .unwrap()
                .is_empty()
        );
        assert!(
            katalog_przed_zmiana::<Blad>(&u, &cel, &["Crashpad".to_owned()], &mut p)
                .unwrap()
                .is_none()
        );
        assert!(wpisy(&u).unwrap().is_empty());
    }

    #[test]
    fn katalog_jarva_nowa_wersja_poszerza_dozwolone() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        fs::create_dir_all(&dom).unwrap();
        let cel = dom.join(".hyperframes");
        let mut p = brak_przerwania();
        assert_eq!(
            katalog_przed_zmiana::<Blad>(&u, &cel, &["config.json".into(), "cache".into()], &mut p)
                .unwrap()
                .unwrap(),
            cel
        );
        fs::create_dir_all(&cel).unwrap();
        fs::write(cel.join("config.json"), "{}").unwrap();
        fs::create_dir_all(cel.join("running")).unwrap();
        assert!(
            katalog_przed_zmiana::<Blad>(
                &u,
                &cel,
                &["config.json".into(), "cache".into(), "running".into()],
                &mut p
            )
            .unwrap()
            .is_none()
        );
        assert!(
            katalog_przed_zmiana::<Blad>(&u, &cel, &["running".into()], &mut p)
                .unwrap()
                .is_none()
        );
        let wpis = wpisy(&u).unwrap().pop().unwrap();
        assert_eq!(
            wpis["szczegoly"]["dozwolone"],
            Value::Array(vec![napis("cache"), napis("config.json"), napis("running")])
        );
        let gora = katalog_przed_zmiana::<Blad>(&u, &dom.join(".cache").join("hyperframes"), &["fonts".into()], &mut p)
            .unwrap()
            .unwrap();
        fs::create_dir_all(dom.join(".cache").join("hyperframes").join("locks")).unwrap();
        katalog_przed_zmiana::<Blad>(
            &u,
            &dom.join(".cache").join("hyperframes"),
            &["fonts".into(), "locks".into()],
            &mut p,
        )
        .unwrap();
        let wpis = wpisy(&u).unwrap().pop().unwrap();
        assert_eq!(
            wpis["szczegoly"]["dozwolone"],
            Value::Array(vec![napis("hyperframes/fonts"), napis("hyperframes/locks")])
        );
        let mut pusty = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p).unwrap();
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|x| x["wynik"] == "cofniete"));
        assert!(!cel.exists() && !gora.exists());
    }

    #[test]
    fn blok_rc_w_miejscu_bez_ruszania_reszty_pliku() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let rc = t.sciezka().join(".zprofile");
        fs::write(&rc, b"export A=1\r\nalias ll='ls -l'").unwrap();
        let mut p = brak_przerwania();
        assert!(dodaj_blok_rc::<Blad>(&u, &rc, "export PATH=\"$HOME/.local/bin:$PATH\"", "jarvo", &mut p).unwrap());
        let tekst = String::from_utf8(fs::read(&rc).unwrap()).unwrap();
        assert_eq!(
            tekst,
            "export A=1\r\nalias ll='ls -l'\n# >>> jarvo >>>\nexport PATH=\"$HOME/.local/bin:$PATH\"\n# <<< jarvo <<<\n"
        );
        assert!(!dodaj_blok_rc::<Blad>(&u, &rc, "export PATH=\"$HOME/.local/bin:$PATH\"", "jarvo", &mut p).unwrap());
        assert!(dodaj_blok_rc::<Blad>(&u, &rc, "export PATH=/nowa:$PATH", "jarvo", &mut p).unwrap());
        assert_eq!(fs::read_to_string(&rc).unwrap().matches(">>> jarvo >>>").count(), 1);
        let tylko_blok = t.sciezka().join(".bash_profile");
        dodaj_blok_rc::<Blad>(&u, &tylko_blok, "export X=1", "jarvo", &mut p).unwrap();
        let zmieniony = t.sciezka().join(".zshrc");
        fs::write(&zmieniony, "x\n").unwrap();
        dodaj_blok_rc::<Blad>(&u, &zmieniony, "export Y=1", "jarvo", &mut p).unwrap();
        let nowa = fs::read_to_string(&zmieniony).unwrap().replace("Y=1", "Y=2");
        fs::write(&zmieniony, nowa).unwrap();
        let mut pusty = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let r = cofnij::<Blad>(&u, &mut pusty, None, None, None, &mut na_opis, &mut p).unwrap();
        let wyniki: Vec<&str> = r.iter().map(|x| x["wynik"].as_str().unwrap()).collect();
        assert_eq!(wyniki, ["nie-nasze", "cofniete", "cofniete", "brak"]);
        assert_eq!(fs::read(&rc).unwrap(), b"export A=1\r\nalias ll='ls -l'\n");
        assert!(!tylko_blok.exists());
        assert!(fs::read_to_string(&zmieniony).unwrap().contains("Y=2"));
    }

    #[test]
    fn path_uzytkownika_tylko_nasz_wpis() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let r = RejestrTest::default();
        let przed = r"C:\Users\Michał\bin;%USERPROFILE%\.cargo\bin";
        r.zapisz(ENV, "Path", przed, REG_EXPAND_SZ).unwrap();
        let kat = r"C:\Users\Michał\AppData\Local\Jarvo\bin";
        let mut p = brak_przerwania();
        assert!(dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        assert_eq!(
            r.czytaj(ENV, "Path").unwrap(),
            Some((format!("{przed};{kat}"), REG_EXPAND_SZ))
        );
        assert!(!dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        assert_eq!(wpisy(&u).unwrap().len(), 1);
        assert_eq!(r.ogloszenia.get(), 1);
        r.zapisz(
            ENV,
            "Path",
            &format!(
                r"C:\Users\Michał\bin;%USERPROFILE%\.cargo\bin;{};D:\narzędzia",
                kat.to_uppercase()
            ),
            REG_EXPAND_SZ,
        )
        .unwrap();
        assert_eq!(cofnij_path::<Blad>(kat, Some(&r), false).unwrap().0, "cofniete");
        assert_eq!(
            r.czytaj(ENV, "Path").unwrap().unwrap().0,
            r"C:\Users\Michał\bin;%USERPROFILE%\.cargo\bin;D:\narzędzia"
        );
        let pusty = RejestrTest::default();
        dodaj_do_path::<Blad>(&u, kat, &pusty, &mut p).unwrap();
        assert_eq!(
            pusty.czytaj(ENV, "Path").unwrap(),
            Some((kat.to_owned(), REG_EXPAND_SZ))
        );
        cofnij_path::<Blad>(kat, Some(&pusty), false).unwrap();
        assert!(pusty.czytaj(ENV, "Path").unwrap().is_none());
        let blad = dodaj_do_path::<Blad>(&u, "C:\\a;C:\\b", &pusty, &mut p).unwrap_err();
        assert!(blad.to_string().contains("katalog do PATH"));
        #[cfg(not(windows))]
        {
            assert_eq!(cofnij_path::<Blad>(kat, None, false).unwrap().0, "pominiete");
        }
    }

    #[test]
    fn path_ze_srednikiem_na_koncu_wraca_bajt_w_bajt() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let przed = r"%USERPROFILE%\.dotnet\tools;%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;";
        let r = RejestrTest::default();
        r.zapisz(ENV, "Path", przed, REG_EXPAND_SZ).unwrap();
        let kat = r"C:\Users\runneradmin\AppData\Local\Jarvo\bin";
        let mut p = brak_przerwania();
        assert!(dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        assert_eq!(r.czytaj(ENV, "Path").unwrap().unwrap().0, format!("{przed}{kat}"));
        assert!(!dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        let wpis = wpisy(&u).unwrap().pop().unwrap();
        assert_eq!(
            wpis["szczegoly"],
            obiekt(&[("wartosc", napis(kat)), ("srednik", Value::Bool(true))])
        );
        assert_eq!(cofnij_path::<Blad>(kat, Some(&r), true).unwrap().0, "cofniete");
        assert_eq!(r.czytaj(ENV, "Path").unwrap().unwrap().0, przed);
    }

    #[test]
    fn cofnij_filtr_bledy_i_nowy_rodzaj() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        let mut p = brak_przerwania();
        zapisz_plik::<Blad>(&u, &dom.join("a.txt"), b"a", Some(0o644), &mut p).unwrap();
        dopisz::<Blad>(
            &u,
            "autostart-linux",
            obiekt(&[
                ("jednostka", napis("jarvo.service")),
                ("sciezka", napis("/nie-ma/jarvo.service")),
                ("sha256", napis("x")),
            ]),
            &mut p,
        )
        .unwrap();
        let mut plik = fs::OpenOptions::new().append(true).open(sciezka(&u)).unwrap();
        use std::io::Write;
        writeln!(
            plik,
            "{{\"czas\": \"2027-01-01T00:00:00+01:00\", \"rodzaj\": \"nowy-rodzaj\", \"szczegoly\": {{}}}}"
        )
        .unwrap();
        let mut wykonaj = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let mut filtr = |rodzaj: &str| -> Result<bool, Blad> { Ok(rodzaj == "plik") };
        let r = cofnij::<Blad>(&u, &mut wykonaj, Some(&mut filtr), None, None, &mut na_opis, &mut p).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["rodzaj"], "plik");
        assert!(!dom.join("a.txt").exists());
        let r = cofnij::<Blad>(&u, &mut wykonaj, None, None, None, &mut na_opis, &mut p).unwrap();
        let pary: Vec<(String, String)> = r
            .iter()
            .map(|x| {
                (
                    x["rodzaj"].as_str().unwrap().to_owned(),
                    x["wynik"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            pary,
            [
                ("nowy-rodzaj".to_owned(), "blad".to_owned()),
                ("autostart-linux".to_owned(), "brak".to_owned())
            ]
        );
        assert_eq!(wpisy(&u).unwrap().len(), 1);
    }

    #[test]
    fn wzgledne_i_sciezki_pomocnicze() {
        let gora = Path::new("/a");
        let cel = Path::new("/a/b/c");
        let w = wzgledne(gora, cel, &["d".into(), "/e/".into()]).unwrap();
        assert_eq!(w, ["b/c/d", "b/c//e"]);
        assert!(wzgledne(cel, gora, &[]).is_err());
        assert_eq!(klucz_path(" \"C:/A/B/\" "), "c:\\a\\b");
        assert_eq!(
            blok_rc("\nexport X=1\n", "jarvo"),
            "# >>> jarvo >>>\nexport X=1\n# <<< jarvo <<<\n"
        );
        assert_eq!(
            sha_bajtow(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(napis_z_surrogateescape(b"a\xff"), napis_z_kodow(&[b'a' as u32, 0xdcff]));
    }

    #[test]
    fn pomocnicze_kodowanie_sha_sciezki_i_lista() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        assert!(klucz_sekretem("api_key"));
        assert!(!klucz_sekretem("sciezka"));
        let z = napis_z_kodow(&[0xdcff, 0x105]);
        assert_eq!(kody_z_napisu(&z), vec![0xdcff, 0x105]);
        assert_eq!(napis_do_utf8("zażółć").unwrap(), "zażółć".as_bytes());
        assert!(napis_do_utf8(&z).is_err());
        let wtf = wtf8_z_napisu(&z);
        assert_eq!(napis_z_wtf8(&wtf), z);
        let sur = napis_z_surrogateescape(b"a\xff");
        assert_eq!(bajty_z_surrogateescape(&sur), b"a\xff");
        let p = t.sciezka().join("żółć.txt");
        assert_eq!(sciezka_tekst(&p), tekst(&p));
        assert_eq!(sciezka_z_tekstu(&sciezka_tekst(&p)), p);
        assert_eq!(tekst_z_os(&os_z_tekstu("żółć")), "żółć");
        assert_eq!(sha_napisu("abc").unwrap(), sha_bajtow(b"abc"));
        let w = obiekt(&[
            ("czas", napis("2026-01-01T00:00:00+00:00")),
            ("rodzaj", napis("plik")),
            (
                "szczegoly",
                obiekt(&[("sciezka", napis("żółć")), ("sha256", napis("abc"))]),
            ),
        ]);
        zapisz_liste(&u, std::slice::from_ref(&w)).unwrap();
        assert_eq!(wpisy(&u).unwrap(), vec![w]);
    }

    #[test]
    fn pomocnicze_dopisz_z_rodzajami_wzor_czytaj_i_cofnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut p = brak_przerwania();
        let w = dopisz_z_rodzajami::<Blad>(
            &u,
            "plik",
            &["plik".to_owned()],
            obiekt(&[("sciezka", napis("/dom/a")), ("sha256", napis("ab"))]),
            &mut p,
        )
        .unwrap();
        assert_eq!(w["rodzaj"], "plik");
        assert!(dopisz_z_rodzajami::<Blad>(&u, "plik", &[], Value::Object(Map::new()), &mut p).is_err());
        let mut wykonaj = |_a: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        assert_eq!(cofnij_jeden::<Blad>(&u, &w, &mut wykonaj, None).unwrap().0, "brak");
        let rc = t.sciezka().join(".zprofile");
        assert!(dodaj_blok_rc::<Blad>(&u, &rc, "export A=1", "jv", &mut p).unwrap());
        assert!(wzor_bloku("jv").contains("jv"));
        assert!(czytaj_rc(&rc).unwrap().contains("export A=1"));
        let blok = blok_rc("export A=1", "jv");
        let (wynik, _) = cofnij_blok(&rc, "jv", &sha_napisu(&blok).unwrap()).unwrap();
        assert_eq!(wynik, "cofniete");
        assert_eq!(czytaj_rc(&rc).unwrap(), "");
        let plik = t.sciezka().join("plik.txt");
        assert!(zapisz_plik::<Blad>(&u, &plik, b"x", Some(0o644), &mut p).unwrap());
        let (wynik, _) = cofnij_plik(&plik, &sha_bajtow(b"x")).unwrap();
        assert_eq!(wynik, "cofniete");
        assert!(!plik.exists());
        let katalog = t.sciezka().join("katalog");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("plik"), b"x").unwrap();
        let (wynik, _) = cofnij_katalog(&katalog, &["plik".to_owned()]).unwrap();
        assert_eq!(wynik, "cofniete");
        assert!(!katalog.exists());
        let r = RejestrTest::default();
        r.zapisz(ENV, "Path", r"C:\a;C:\b", REG_EXPAND_SZ).unwrap();
        let (wynik, _) = cofnij_path::<Blad>("C:\\b", Some(&r), false).unwrap();
        assert_eq!(wynik, "cofniete");
        assert_eq!(r.czytaj(ENV, "Path").unwrap().unwrap().0, r"C:\a");
        #[cfg(not(windows))]
        assert_eq!(cofnij_path::<Blad>("C:\\a", None, false).unwrap().0, "pominiete");
    }

    #[test]
    fn pelny_casefold_i_klucz_path() {
        assert_eq!(casefold("ẞßﬁςİ"), "ssssfiσi\u{307}");
        assert_eq!(casefold("zażółć"), "zażółć");
        assert_eq!(klucz_path(" \"C:/ẞ/ﬁ/\" "), "c:\\ss\\fi");
        assert_eq!(
            dozwolone_z_value(Some(&Value::Bool(false))).unwrap(),
            Vec::<String>::new()
        );
        let mapa = obiekt(&[("a", Value::Number(1.into())), ("b", Value::Number(2.into()))]);
        assert_eq!(
            dozwolone_z_value(Some(&mapa)).unwrap(),
            vec!["a".to_owned(), "b".to_owned()]
        );
    }

    #[test]
    fn wiersz_json_wartosci_python() {
        let w = WartoscJson::Object(vec![
            (
                "a".to_owned(),
                WartoscJson::Array(vec![
                    WartoscJson::Int("1".to_owned()),
                    WartoscJson::Str("x".to_owned()),
                    WartoscJson::Null,
                    WartoscJson::Bool(true),
                    WartoscJson::Bool(false),
                    WartoscJson::Float(1.5),
                    WartoscJson::Float(1e16),
                ]),
            ),
            ("b".to_owned(), WartoscJson::Str("zażółć\u{2028}\u{7f}\u{1}".to_owned())),
            ("c".to_owned(), WartoscJson::Object(Vec::new())),
        ]);
        assert_eq!(
            wiersz_json_wartosc(&w),
            "{\"a\": [1, \"x\", null, true, false, 1.5, 1e+16], \"b\": \"zażółć\u{2028}\u{7f}\\u0001\", \"c\": {}}\n"
        );
        assert_eq!(wiersz_json_wartosc(&WartoscJson::Float(f64::NAN)), "NaN\n");
        assert_eq!(wiersz_json_wartosc(&WartoscJson::Float(f64::INFINITY)), "Infinity\n");
        assert_eq!(
            wiersz_json_wartosc(&WartoscJson::Float(f64::NEG_INFINITY)),
            "-Infinity\n"
        );
        assert_eq!(wiersz_json_wartosc(&WartoscJson::Float(-0.0)), "-0.0\n");
        assert_eq!(
            wiersz_json_wartosc(&WartoscJson::Int("123456789012345678901234567890".to_owned())),
            "123456789012345678901234567890\n"
        );
        let sur = napis_z_kodow(&[0xdcff]);
        assert_eq!(
            wiersz_json_wartosc(&WartoscJson::Object(vec![("s".to_owned(), WartoscJson::Str(sur))])),
            "{\"s\": \"\\udcff\"}\n"
        );
    }

    #[test]
    fn uruchom_domyslnie_przeplatanie_czas_i_przerwanie() {
        #[cfg(unix)]
        {
            let mut p = brak_przerwania();
            let argv = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "printf A; printf B >&2; printf C".to_owned(),
            ];
            let (kod, wyj) = uruchom_domyslnie(&argv, 5.0, &mut p).unwrap();
            assert_eq!(kod, 0);
            assert_eq!(wyj, "ABC");
            let argv = vec!["sh".to_owned(), "-c".to_owned(), "sleep 2".to_owned()];
            let (kod, wyj) = uruchom_domyslnie(&argv, 0.05, &mut p).unwrap();
            assert_eq!(kod, 124);
            assert!(wyj.starts_with("sh: brak odpowiedzi po 0 s"), "{wyj}");
            let mut liczba = 0;
            let mut przerwij = || {
                liczba += 1;
                if liczba >= 2 {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "stop"))
                } else {
                    Ok(())
                }
            };
            let argv = vec!["sh".to_owned(), "-c".to_owned(), "sleep 2".to_owned()];
            assert!(uruchom_domyslnie(&argv, 5.0, &mut przerwij).is_err());
        }
    }

    #[test]
    fn cofnij_z_opcjami_uid_i_lapaj() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let dom = t.sciezka().join("dom");
        fs::create_dir_all(&dom).unwrap();
        let plik = dom.join("a.plist");
        fs::write(&plik, b"tresc").unwrap();
        let sha = sha_bajtow(b"tresc");
        let wpis = obiekt(&[
            ("czas", napis("2026-01-01T00:00:00+00:00")),
            ("rodzaj", napis("autostart-macos")),
            (
                "szczegoly",
                obiekt(&[
                    ("etykieta", napis("et")),
                    ("sciezka", napis(&tekst(&plik))),
                    ("sha256", napis(&sha)),
                ]),
            ),
        ]);
        zapisz_liste(&u, std::slice::from_ref(&wpis)).unwrap();
        let mut p = brak_przerwania();
        let mut wywolania = Vec::new();
        let mut wykonaj = |a: &[String]| -> Result<(i32, String), Blad> {
            wywolania.push(a.to_vec());
            Ok((0, String::new()))
        };
        let mut na_opis = |e: &Blad| format!("Blad: {e}");
        let mut lapaj = |_: &Blad| true;
        let r = cofnij_z_opcjami::<Blad>(
            &u,
            &mut wykonaj,
            None,
            None,
            None,
            &mut na_opis,
            &mut lapaj,
            &mut p,
            Some(777),
        )
        .unwrap();
        drop(wykonaj);
        assert_eq!(r[0]["wynik"], "cofniete");
        assert!(wywolania.iter().any(|a| a.iter().any(|x| x == "gui/777/et")));
        assert!(!plik.exists());
        fs::write(&plik, b"tresc").unwrap();
        zapisz_liste(&u, std::slice::from_ref(&wpis)).unwrap();
        let mut blad_wykonaj =
            |_: &[String]| -> Result<(i32, String), Blad> { Err(Blad::komunikat(Rodzaj::ZlaWartosc, "bum")) };
        let mut lapaj_nie = |_: &Blad| false;
        assert!(
            cofnij_z_opcjami::<Blad>(
                &u,
                &mut blad_wykonaj,
                None,
                None,
                None,
                &mut na_opis,
                &mut lapaj_nie,
                &mut p,
                Some(777),
            )
            .is_err()
        );
        assert!(plik.exists());
        assert_eq!(wpisy(&u).unwrap().len(), 1);
    }

    #[test]
    fn zapisz_tekst_i_liczba_json() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        zapisz_tekst(&u, "{\"a\": 1}\n").unwrap();
        assert_eq!(fs::read_to_string(sciezka(&u)).unwrap(), "{\"a\": 1}\n");
        assert_eq!(liczba_json(1e16), "1e+16");
        assert_eq!(liczba_json(-0.0), "-0.0");
    }

    #[cfg(unix)]
    #[test]
    fn dodaj_blok_rc_rozwiazuje_zlamane_dowiazanie() {
        use std::os::unix::fs::symlink;
        let t = Katalog::nowy();
        let u = uklad(&t);
        let cel = t.sciezka().join("cel-rc");
        let link = t.sciezka().join("link-rc");
        symlink(&cel, &link).unwrap();
        let mut p = brak_przerwania();
        assert!(dodaj_blok_rc::<Blad>(&u, &link, "export X=1", "jarvo", &mut p).unwrap());
        assert!(cel.is_file());
        assert!(czytaj_rc(&cel).unwrap().contains("export X=1"));
        assert!(link.is_symlink());
    }
}
