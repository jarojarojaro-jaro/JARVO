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
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::przenosne::{self, Zamek};
use crate::sciezki::{Uklad, WINDOWS};
use crate::system;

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
        let strony = unsafe { [win_kernel::GetOEMCP(), win_kernel::GetACP()] };
        for strona in strony {
            if strona != 0 && strona != 65001 {
                if let Some(tekst) = dekoduj_strone(dane, strona) {
                    return tekst;
                }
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

/// `uruchom_domyslnie(argv, czas)`: program bez okna konsoli, (kod, stdout razem ze stderr).
/// Czekanie jest przerywalne przez `przerwanie` (Ctrl+C w Pythonie).
pub fn uruchom_domyslnie(
    argv: &[String],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), Blad> {
    use std::process::{Command, Stdio};
    if argv.is_empty() {
        return Ok((126, "nie ma programu ".to_owned()));
    }
    let mut polecenie = Command::new(&argv[0]);
    polecenie.args(&argv[1..]);
    polecenie.stdin(Stdio::null());
    polecenie.stdout(Stdio::piped());
    polecenie.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    let mut proces = match polecenie.spawn() {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((127, format!("nie ma programu {}", argv[0])));
        }
        Err(e) => {
            let opis = Blad::systemu(e, Path::new(&argv[0])).to_string();
            return Ok((126, format!("{}: {opis}", argv[0])));
        }
    };
    let stdout = proces.stdout.take();
    let stderr = proces.stderr.take();
    let watek_out = thread::spawn(move || {
        let mut dane = Vec::new();
        if let Some(mut s) = stdout {
            let _ = io::Read::read_to_end(&mut s, &mut dane);
        }
        dane
    });
    let watek_err = thread::spawn(move || {
        let mut dane = Vec::new();
        if let Some(mut s) = stderr {
            let _ = io::Read::read_to_end(&mut s, &mut dane);
        }
        dane
    });
    let start = Instant::now();
    let limit = if czas.is_finite() && czas >= 0.0 {
        Some(Duration::from_secs_f64(czas))
    } else {
        None
    };
    let status = loop {
        match proces.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if let Some(limit) = limit {
                    if start.elapsed() >= limit {
                        let _ = proces.kill();
                        let _ = proces.wait();
                        let _ = watek_out.join();
                        let _ = watek_err.join();
                        return Ok((124, format!("{}: brak odpowiedzi po {:.0} s", argv[0], czas)));
                    }
                }
                if let Err(e) = przerwanie() {
                    let _ = proces.kill();
                    let _ = proces.wait();
                    let _ = watek_out.join();
                    let _ = watek_err.join();
                    return Err(Blad::bez_sciezki(e));
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = proces.kill();
                let _ = proces.wait();
                let _ = watek_out.join();
                let _ = watek_err.join();
                return Err(Blad::bez_sciezki(e));
            }
        }
    };
    let out = watek_out.join().unwrap_or_default();
    let err = watek_err.join().unwrap_or_default();
    let mut dane = out;
    dane.extend(err);
    let kod = status.map_or(-1, kod_wyjscia);
    Ok((kod, dekoduj(&dane)))
}

/// Polecenie czasu jako `json.dumps(w, ensure_ascii=False)` (albo z ensure_ascii=True przy samotnym surrogacie).
fn czy_ma_surrogaty(v: &Value) -> bool {
    match v {
        Value::String(s) => kody_z_napisu(s).iter().any(|&k| (0xd800..=0xdfff).contains(&k)),
        Value::Array(a) => a.iter().any(czy_ma_surrogaty),
        Value::Object(m) => m.values().any(czy_ma_surrogaty),
        _ => false,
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

fn dumps_json(v: &Value, ascii: bool, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => out.push_str(&tekst_pythona(v)),
        Value::String(s) => napis_json(s, ascii, out),
        Value::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_json(x, ascii, out);
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            out.push('{');
            for (i, (k, x)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                napis_json(k, ascii, out);
                out.push_str(": ");
                dumps_json(x, ascii, out);
            }
            out.push('}');
        }
    }
}

/// `_wiersz(w)`: `json.dumps(w, ensure_ascii=False) + "\n"`, z ucieczkami przy samotnym surrogacie.
pub fn wiersz_json(w: &Value) -> String {
    let ascii = czy_ma_surrogaty(w);
    let mut out = String::new();
    dumps_json(w, ascii, &mut out);
    out.push('\n');
    out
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
            if znaki[i + 1] == 'u' {
                if let Some(kod) = hex4(&znaki, i + 2) {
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
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(lista)) => lista
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                inne => Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, got {}", crate::manifest::typ_pythona(inne)),
                )),
            })
            .collect(),
        Some(Value::String(s)) => Ok(s.chars().map(|z| z.to_string()).collect()),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", crate::manifest::typ_pythona(inne)),
        )),
    }
}

/// Cofa zmiany z dziennika od końca, tylko tam, gdzie dalej jest nasza wartość.
#[allow(clippy::too_many_arguments)]
pub fn cofnij<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), E>,
    filtr: Option<&mut dyn FnMut(&str) -> Result<bool, E>>,
    rejestr: Option<&dyn Rejestr<E>>,
    mut log: Option<&mut dyn FnMut(&str) -> Result<(), E>>,
    na_opis: &mut dyn FnMut(&E) -> String,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, E> {
    let mut raport = Vec::new();
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    let mut zostaja: Vec<Value> = Vec::new();
    for w in lista.iter().rev() {
        let rodzaj = w.get("rodzaj").and_then(Value::as_str).unwrap_or("");
        if let Some(filtr) = filtr.as_mut() {
            if !(**filtr)(rodzaj)? {
                zostaja.push(w.clone());
                continue;
            }
        }
        let wynik_opis = match cofnij_jeden(u, w, wykonaj, rejestr) {
            Ok(wynik) => wynik,
            Err(e) => ("blad".to_owned(), format!("{rodzaj}: {}", na_opis(&e))),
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
            (**log)(&linia)?;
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
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), E>,
    rejestr: Option<&dyn Rejestr<E>>,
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
        return crate::autostart::cofnij_wpis::<E>(u, w, wykonaj, rejestr);
    }
    Ok((
        "blad".to_owned(),
        format!("nieznany rodzaj {} (wpis z nowszej wersji Jarva?)", system::repr_napisu(rodzaj)),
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
                let gora = match w.get("szczegoly").and_then(|s| s.get("sciezka")).and_then(Value::as_str) {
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
    fn sprawdz(
        korzen: &Path,
        prefiks: Option<&str>,
        prefiksy: &[String],
    ) -> Result<Option<String>, Blad> {
        let wpisy = fs::read_dir(korzen).map_err(|e| Blad::systemu(e, korzen))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| Blad::systemu(e, korzen))?;
            let nazwa = tekst_z_os(&wpis.file_name());
            let rel = match prefiks {
                Some(p) => format!("{p}/{nazwa}"),
                None => nazwa,
            };
            let wolno = prefiksy.iter().any(|d| {
                rel.as_str() == d.as_str()
                    || rel.starts_with(&format!("{d}/"))
                    || d.starts_with(&format!("{rel}/"))
            });
            if !wolno {
                return Ok(Some(rel));
            }
            let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &wpis.path()))?;
            if typ.is_dir() {
                if let Some(zly) = sprawdz(&wpis.path(), Some(&rel), prefiksy)? {
                    return Ok(Some(zly));
                }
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
        if i == 0 || b.get(i.wrapping_sub(1)) == Some(&b'\n') {
            if b[i..].starts_with(otwarcie) {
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
                    if j == 0 || b.get(j.wrapping_sub(1)) == Some(&b'\n') {
                        if b[j..].starts_with(zamkniecie) {
                            let mut k = j + zamkniecie.len();
                            while k < b.len() && b[k] != b'\n' {
                                k += 1;
                            }
                            if k < b.len() && b[k] == b'\n' {
                                k += 1;
                            }
                            return Some((i, k));
                        }
                    }
                    if j == b.len() {
                        break;
                    }
                    j += 1;
                }
                return None;
            }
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
            fs::canonicalize(&p)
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
        return Ok((
            "brak".to_owned(),
            format!("{}: nie ma już bloku {znacznik}", tekst(&p)),
        ));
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
            p.metadata()
                .map_err(|e| Blad::systemu(e, &p))?
                .permissions()
                .mode()
                & 0o777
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

/// Klucz porównania wpisu PATH (wielkość liter, ukośniki, cudzysłowy, końcowe backslashe).
pub fn klucz_path(wpis: &str) -> String {
    let s = system::py_strip(wpis);
    let s = s.trim_matches('"');
    let s = s.replace('/', "\\");
    let s = s.trim_end_matches('\\');
    s.to_lowercase()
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
    let jest = tekst_path
        .split(';')
        .any(|c| klucz_path(c) == klucz_path(wartosc));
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
        return Ok((
            "brak".to_owned(),
            format!("PATH użytkownika: nie ma już {wartosc}"),
        ));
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
    Ok((
        "cofniete".to_owned(),
        format!("PATH użytkownika: usunięty {wartosc}"),
    ))
}

fn czas_iso() -> String {
    #[cfg(unix)]
    {
        // SAFETY: time i localtime_r z poprawnymi wskaźnikami lokalnymi.
        let teraz = unsafe { libc::time(std::ptr::null_mut()) };
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r wypełnia strukturę tm dla podanego czasu.
        let ok = unsafe { !libc::localtime_r(&teraz, &mut tm).is_null() };
        if ok {
            let offset = tm.tm_gmtoff as i64;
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
            st.0, st.1, st.2, st.3, st.4, st.5,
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
    unsafe {
        win_kernel::GetLocalTime(&mut st);
        let typ = win_kernel::GetTimeZoneInformation(&mut info);
        let mut bias = info.bias as i64;
        if typ == 1 {
            bias += info.daylight_bias as i64;
        }
        offset_min = -bias;
    }
    (
        (
            st.w_year as i64,
            st.w_month as i64,
            st.w_day as i64,
            st.w_hour as i64,
            st.w_minute as i64,
            st.w_second as i64,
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
