//! Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 "jarvo uninstall", krok 4).
//!
//! Zmiany poza katalogiem Jarva trafiają do `<stan>/zmiany-hosta.jsonl`: jeden wiersz JSON na zmianę.
//! Wpis powstaje przed zmianą, ten sam wpis drugi raz nie powstaje. `cofnij()` cofa od końca tylko to,
//! co dalej jest nasze; `zapomnij()` usuwa wpis bez cofania. Logika bez Pythona; wiązanie PyO3 w
//! `rust/jarvo-py/src/zmiany_hosta.rs`.

use std::collections::BTreeSet;
use std::ffi::OsStr;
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
/// Klucz HKCU ze zmiennymi użytkownika Windows.
pub const ENV: &str = "Environment";
/// Typ wartości tekstowej w rejestrze Windows.
pub const REG_SZ: i64 = 1;
/// Typ wartości tekstowej z rozwijaniem zmiennych w rejestrze Windows.
pub const REG_EXPAND_SZ: i64 = 2;

const SEKRET_CZESCI: [&str; 8] = ["TOKEN", "KEY", "SECRET", "PASS", "HASLO", "KLUCZ", "AUTH", "COOKIE"];
/// Znacznik samotnego surrogatu w napisie rdzenia (para z U+E000..U+E7FF).
const ZNACZNIK_SURROGATU: char = '\u{fffe}';

/// Pole o nazwie wyglądającej na sekret (bez wielkości liter).
pub fn klucz_sekretem(klucz: &str) -> bool {
    let duza = klucz.to_uppercase();
    SEKRET_CZESCI.iter().any(|czesci| duza.contains(*czesci))
}

/// Kody znaków Pythona (także samotne surrogaty) do napisu rdzenia.
pub fn napis_z_kodow(kody: &[u32]) -> String {
    let mut wynik = String::new();
    for &kod in kody {
        if (0xd800..=0xdfff).contains(&kod) {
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
    let mut znaki = s.chars().peekable();
    while let Some(z) = znaki.next() {
        if z == ZNACZNIK_SURROGATU
            && let Some(&d) = znaki.peek()
            && ('\u{e000}'..='\u{e7ff}').contains(&d)
        {
            znaki.next();
            wynik.push(0xd800 + (d as u32 - 0xe000));
        } else {
            wynik.push(z as u32);
        }
    }
    wynik
}

/// WTF-8 (`encode("utf-8", "surrogatepass")`) do napisu rdzenia.
pub fn napis_z_wtf8(bajty: &[u8]) -> String {
    let mut kody = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == 0xed
            && i + 2 < bajty.len()
            && (0xa0..=0xbf).contains(&bajty[i + 1])
            && (0x80..=0xbf).contains(&bajty[i + 2])
        {
            kody.push(0xd800 + (((bajty[i + 1] as u32 - 0xa0) << 6) | (bajty[i + 2] as u32 - 0x80)));
            i += 3;
            continue;
        }
        let ok = match std::str::from_utf8(&bajty[i..]) {
            Ok(s) => {
                kody.extend(s.chars().map(|c| c as u32));
                break;
            }
            Err(e) => e.valid_up_to(),
        };
        if ok == 0 {
            kody.push(0xfffd);
            i += 1;
        } else {
            let s = std::str::from_utf8(&bajty[i..i + ok]).unwrap_or("");
            kody.extend(s.chars().map(|c| c as u32));
            i += ok;
        }
    }
    napis_z_kodow(&kody)
}

/// Napis rdzenia do WTF-8 (`decode("utf-8", "surrogatepass")` w wiązaniu).
pub fn wtf8_z_napisu(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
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
    out
}

fn napis_z_bajtow(bajty: &[u8]) -> String {
    let mut kody = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let ok = match std::str::from_utf8(&bajty[i..]) {
            Ok(s) => {
                kody.extend(s.chars().map(|c| c as u32));
                break;
            }
            Err(e) => e.valid_up_to(),
        };
        if ok == 0 {
            kody.push(0xdc00 + bajty[i] as u32);
            i += 1;
        } else {
            let s = std::str::from_utf8(&bajty[i..i + ok]).unwrap_or("");
            kody.extend(s.chars().map(|c| c as u32));
            i += ok;
        }
    }
    napis_z_kodow(&kody)
}

fn bajty_z_napisu(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        if (0xdc80..=0xdcff).contains(&kod) {
            out.push((kod - 0xdc00) as u8);
        } else if let Some(z) = char::from_u32(kod) {
            let mut buf = [0u8; 4];
            out.extend_from_slice(z.encode_utf8(&mut buf).as_bytes());
        } else {
            out.extend_from_slice("\u{fffd}".as_bytes());
        }
    }
    out
}

/// `str(Path)` z pathlib.
pub fn sciezka_tekst(p: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        napis_z_bajtow(p.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        p.to_string_lossy().into_owned()
    }
}

/// `Path(napis)` z pathlib.
pub fn sciezka_z_tekstu(s: &str) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bajty_z_napisu(s)))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(s)
    }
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

/// `Path(p).parent` z pathlib (`.` dla samej nazwy, korzeń zostaje korzeniem).
fn rodzic_path(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => p,
    }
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

/// `_sha(napis)`: SHA-256 tekstu w UTF-8.
pub fn sha_napisu(s: &str) -> String {
    sha_bajtow(s.as_bytes())
}

/// `<stan>/zmiany-hosta.jsonl`.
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

/// `_dekoduj`: ścisłe UTF-8, na Windows strony OEM i ANSI, na końcu UTF-8 z zamiennikami.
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

#[cfg(unix)]
fn strumien_z_pipe<T: std::os::fd::AsFd>(p: &T) -> io::Result<fs::File> {
    Ok(fs::File::from(p.as_fd().try_clone_to_owned()?))
}

#[cfg(windows)]
fn strumien_z_pipe<T: std::os::windows::io::AsHandle>(p: &T) -> io::Result<fs::File> {
    Ok(fs::File::from(p.as_handle().try_clone_to_owned()?))
}

/// `uruchom_domyslnie(argv, czas)`: program bez okna konsoli, (kod, stdout razem ze stderr).
/// Stderr idzie do tego samego potoku co stdout. Czekanie jest przerywalne przez `przerwanie`.
pub fn uruchom_domyslnie(
    argv: &[String],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), Blad> {
    use std::process::{Command, Stdio};
    if argv.is_empty() {
        return Ok((126, "nie ma programu ".to_owned()));
    }
    let (czytnik, pisarz) = std::io::pipe().map_err(Blad::bez_sciezki)?;
    let pisarz2 = pisarz.try_clone().map_err(Blad::bez_sciezki)?;
    let mut polecenie = Command::new(&argv[0]);
    polecenie
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::from(strumien_z_pipe(&pisarz).map_err(Blad::bez_sciezki)?))
        .stderr(Stdio::from(strumien_z_pipe(&pisarz2).map_err(Blad::bez_sciezki)?));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    drop(pisarz);
    drop(pisarz2);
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
    drop(polecenie);
    let mut czytnik = strumien_z_pipe(&czytnik).map_err(Blad::bez_sciezki)?;
    let (nadawca, odbiorca) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut dane = Vec::new();
        let wynik = io::Read::read_to_end(&mut czytnik, &mut dane).map(|_| dane);
        let _ = nadawca.send(wynik);
    });
    let start = Instant::now();
    let limit = czas.is_finite().then(|| Duration::from_secs_f64(czas.max(0.0)));
    let mut status: Option<std::process::ExitStatus> = None;
    let mut dane: Option<Vec<u8>> = None;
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
        if dane.is_none() {
            match odbiorca.try_recv() {
                Ok(Ok(d)) => dane = Some(d),
                Ok(Err(e)) => return Err(Blad::bez_sciezki(e)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => dane = Some(Vec::new()),
            }
        }
        if status.is_some() && dane.is_some() {
            break;
        }
        if limit.is_some_and(|l| start.elapsed() >= l) {
            let _ = proces.kill();
            let _ = proces.wait();
            return Ok((124, format!("{}: brak odpowiedzi po {:.0} s", argv[0], czas)));
        }
        if let Err(e) = przerwanie() {
            let _ = proces.kill();
            let _ = proces.wait();
            return Err(Blad::bez_sciezki(e));
        }
        thread::sleep(Duration::from_millis(5));
    }
    let kod = status.map_or(-1, kod_wyjscia);
    Ok((kod, dekoduj(&dane.unwrap_or_default())))
}

fn ma_znacznik(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains(ZNACZNIK_SURROGATU),
        Value::Array(a) => a.iter().any(ma_znacznik),
        Value::Object(m) => m.keys().any(|k| k.contains(ZNACZNIK_SURROGATU)) || m.values().any(ma_znacznik),
        _ => false,
    }
}

fn napis_json(s: &str, ascii: bool, out: &mut String) {
    if !ascii && !s.contains(ZNACZNIK_SURROGATU) {
        out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned()));
        return;
    }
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
            k if (0xd800..=0xdfff).contains(&k) => out.push_str(&format!("\\u{k:04x}")),
            k if !ascii => out.push(char::from_u32(k).unwrap_or('\u{fffd}')),
            k if k <= 0x7f => out.push(char::from_u32(k).unwrap_or('\u{fffd}')),
            k if k <= 0xffff => out.push_str(&format!("\\u{k:04x}")),
            k => {
                let k = k - 0x10000;
                out.push_str(&format!("\\u{:04x}\\u{:04x}", 0xd800 + (k >> 10), 0xdc00 + (k & 0x3ff)));
            }
        }
    }
    out.push('"');
}

fn dumps_json(v: &Value, ascii: bool, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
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

/// `json.dumps(w, ensure_ascii=False) + "\n"`, z ucieczkami przy samotnym surrogacie.
pub fn wiersz_json(w: &Value) -> String {
    let ascii = ma_znacznik(w);
    let mut out = String::new();
    dumps_json(w, ascii, &mut out);
    out.push('\n');
    out
}

/// Samotne surrogaty z JSON (`\udcff`) do postaci rdzenia (serde_json ich nie przyjmuje).
fn przygotuj_surrogaty(linia: &str) -> String {
    if !linia.contains("\\u") {
        return linia.to_owned();
    }
    let znaki: Vec<char> = linia.chars().collect();
    let mut out = String::with_capacity(linia.len());
    let mut i = 0;
    while i < znaki.len() {
        if znaki[i] == '\\' && i + 1 < znaki.len() {
            if znaki[i + 1] == 'u' && i + 5 < znaki.len() {
                let hex: String = znaki[i + 2..i + 6].iter().copied().collect();
                if let Ok(kod) = u32::from_str_radix(&hex, 16) {
                    if (0xd800..=0xdbff).contains(&kod)
                        && i + 11 < znaki.len()
                        && znaki[i + 6] == '\\'
                        && znaki[i + 7] == 'u'
                    {
                        let hex2: String = znaki[i + 8..i + 12].iter().copied().collect();
                        if let Ok(dolny) = u32::from_str_radix(&hex2, 16)
                            && (0xdc00..=0xdfff).contains(&dolny)
                        {
                            let pelny = 0x10000 + ((kod - 0xd800) << 10) + (dolny - 0xdc00);
                            if let Some(z) = char::from_u32(pelny) {
                                out.push(z);
                            }
                            i += 12;
                            continue;
                        }
                    }
                    if (0xd800..=0xdfff).contains(&kod) {
                        out.push(ZNACZNIK_SURROGATU);
                        if let Some(z) = char::from_u32(0xe000 + (kod - 0xd800)) {
                            out.push(z);
                        }
                        i += 6;
                        continue;
                    }
                }
            }
            out.push(znaki[i]);
            if i + 1 < znaki.len() {
                out.push(znaki[i + 1]);
            }
            i += 2;
            continue;
        }
        out.push(znaki[i]);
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
        let Ok(w) = serde_json::from_str::<Value>(&przygotuj_surrogaty(linia)) else {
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
        }
        Value::Array(lista) => {
            for x in lista {
                sprawdz_sekrety_wartosci(x, "")?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Zapisuje zmianę hosta przed jej wykonaniem (ten sam rodzaj i szczegóły drugi raz nie powstaje).
pub fn dopisz<E: From<Blad>>(
    u: &Uklad,
    rodzaj: &str,
    szczegoly: Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    if !RODZAJE.contains(&rodzaj) {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "nieznany rodzaj zmiany hosta {} (znane: {})",
                system::repr_napisu(rodzaj),
                RODZAJE.join(", ")
            ),
        )));
    }
    sprawdz_sekrety_wartosci(&szczegoly, "").map_err(E::from)?;
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    for w in &lista {
        if w.get("rodzaj").and_then(Value::as_str) == Some(rodzaj)
            && w.get("szczegoly").is_some_and(|s| s == &szczegoly)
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
                && w.get("szczegoly").is_some_and(|s| s == &szczegoly))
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
/// `na_opis` zwraca opis wyjątku do raportu (wpis zostaje) albo `None`, gdy błąd ma przerwać cofanie.
pub fn cofnij<E: From<Blad>>(
    u: &Uklad,
    wykonaj: &mut Wykonaj<'_, E>,
    rodzaje: Option<&'_ [String]>,
    rejestr: Option<&dyn Rejestr<E>>,
    mut log: Option<&mut Log<'_, E>>,
    na_opis: &mut dyn FnMut(&E) -> Option<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, E> {
    let mut raport = Vec::new();
    let blokada = Zamek::new(&zamek(u), true).zajmij(przerwanie).map_err(E::from)?;
    let lista = wpisy(u).map_err(E::from)?;
    let mut zostaja: Vec<Value> = Vec::new();
    for w in lista.iter().rev() {
        let rodzaj = w.get("rodzaj").and_then(Value::as_str).unwrap_or("");
        if let Some(rodzaje) = rodzaje
            && !rodzaje.iter().any(|r| r.as_str() == rodzaj)
        {
            zostaja.push(w.clone());
            continue;
        }
        let wynik_opis = match cofnij_jeden(u, w, wykonaj, rejestr) {
            Ok(wynik) => wynik,
            Err(e) => match na_opis(&e) {
                Some(tekst) => ("blad".to_owned(), format!("{rodzaj}: {tekst}")),
                None => return Err(e),
            },
        };
        let (wynik, opis) = wynik_opis;
        if wynik == "blad" || wynik == "pominiete" {
            zostaja.push(w.clone());
        }
        let mut wpis = Map::new();
        wpis.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
        wpis.insert("wynik".to_owned(), Value::String(wynik.clone()));
        wpis.insert("opis".to_owned(), Value::String(opis.clone()));
        wpis.insert("czas".to_owned(), w.get("czas").cloned().unwrap_or(Value::Null));
        raport.push(Value::Object(wpis));
        if let Some(log) = log.as_mut() {
            let opis_wyniku = WYNIKI
                .iter()
                .find(|(k, _)| *k == wynik.as_str())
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
        format!(
            "nieznany rodzaj {} (wpis z nowszej wersji Jarva?)",
            system::repr_napisu(rodzaj)
        ),
    ))
}

fn wzgledna_posix(p: &Path) -> String {
    let czesci: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(tekst_z_os(os)),
            _ => None,
        })
        .collect();
    if czesci.is_empty() {
        ".".to_owned()
    } else {
        czesci.join("/")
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
            Ok(rel) => wzgledna_posix(rel),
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
                if w.get("rodzaj").and_then(Value::as_str) != Some("katalog") {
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
                if !cel.starts_with(&gora) {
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
                let mut stare_sort = stare;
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

fn znajdz_blok(tekst: &str, znacznik: &str) -> Option<(usize, usize)> {
    let z = regex::escape(znacznik);
    let wzor = format!(r"(?ms)^# >>> {z} >>>\r?\n.*?^# <<< {z} <<<[^\n]*(?:\n|\z)");
    let re = regex::Regex::new(&wzor).ok()?;
    let m = re.find(tekst)?;
    Some((m.start(), m.end()))
}

/// `_czytaj_rc`: cały plik jako tekst z surrogateescape (końce wierszy bez zmian).
pub fn czytaj_rc(p: &Path) -> Result<String, Blad> {
    let p = system::pathlib(p.as_os_str());
    if !p.exists() {
        return Ok(String::new());
    }
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok(napis_z_bajtow(&dane))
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
    szczegoly.insert("sha256".to_owned(), Value::String(sha_napisu(&blok)));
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
    przenosne::zapisz_atomowo(&p, &bajty_z_napisu(&nowy), Some(tryb), 20).map_err(E::from)?;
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
    if sha_bajtow(&bajty_z_napisu(blok)) != sha {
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
    przenosne::zapisz_atomowo(&p, &bajty_z_napisu(&nowy), Some(tryb), 20)?;
    Ok((
        "cofniete".to_owned(),
        format!("{}: usunięty blok {znacznik}", tekst(&p)),
    ))
}

/// `str.casefold()` w codziennym użyciu: polskie i łacińskie litery oraz kilka wyjątków pełnego składania.
pub fn casefold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'ſ' => out.push('s'),
            'İ' => out.push_str("i\u{307}"),
            z => out.extend(z.to_lowercase()),
        }
    }
    out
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
            return format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec,
                format_offset(tm.tm_gmtoff)
            );
        }
        czas_iso_utc()
    }
    #[cfg(windows)]
    {
        let (st, offset) = lokalny_czas_windows();
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
            st.0,
            st.1,
            st.2,
            st.3,
            st.4,
            st.5,
            format_offset(offset)
        )
    }
}

fn format_offset(offset: i64) -> String {
    let znak = if offset >= 0 { '+' } else { '-' };
    let abs = offset.abs();
    format!("{znak}{:02}:{:02}", abs / 3600, (abs % 3600) / 60)
}

#[cfg(unix)]
fn czas_iso_utc() -> String {
    let teraz = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (rok, mon, dzien, godz, min, sek) = cywilny_z_epoki(teraz);
    format!("{rok:04}-{mon:02}-{dzien:02}T{godz:02}:{min:02}:{sek:02}+00:00")
}

#[cfg(unix)]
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
        if typ == 2 {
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

/// Wartość tekstowa z HKCU przez rejestr Windows (tylko Windows).
pub fn rejestr_czytaj(klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, Blad> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegOpenKeyExW,
            RegQueryValueExW,
        };
        let k = szeroki(klucz);
        let n = szeroki(nazwa);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: wskaźniki pochodzą z lokalnych buforów zakończonych zerem.
        let kod = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) };
        if kod == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if kod != ERROR_SUCCESS {
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        let mut typ: u32 = 0;
        let mut dlugosc: u32 = 0;
        // SAFETY: zapytanie o rozmiar wartości z pustym buforem.
        let kod = unsafe {
            RegQueryValueExW(
                hkey,
                n.as_ptr(),
                std::ptr::null(),
                &mut typ,
                std::ptr::null_mut(),
                &mut dlugosc,
            )
        };
        if kod != ERROR_SUCCESS {
            // SAFETY: zamykamy uchwyt otwarty powyżej.
            unsafe { RegCloseKey(hkey) };
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        if typ != REG_SZ && typ != REG_EXPAND_SZ {
            // SAFETY: zamykamy uchwyt otwarty powyżej.
            unsafe { RegCloseKey(hkey) };
            return Err(Blad::komunikat(
                Rodzaj::System,
                format!("HKCU\\{klucz}\\{nazwa}: wartość typu {typ}, a miał być tekst"),
            ));
        }
        let mut bufor = vec![0u8; dlugosc as usize];
        // SAFETY: bufor ma rozmiar podany przez poprzednie wywołanie.
        let kod = unsafe {
            RegQueryValueExW(
                hkey,
                n.as_ptr(),
                std::ptr::null(),
                &mut typ,
                bufor.as_mut_ptr(),
                &mut dlugosc,
            )
        };
        // SAFETY: zamykamy uchwyt otwarty powyżej.
        unsafe { RegCloseKey(hkey) };
        if kod != ERROR_SUCCESS {
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        let jednostki: Vec<u16> = bufor
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let koniec = jednostki.iter().position(|&x| x == 0).unwrap_or(jednostki.len());
        Ok(Some((String::from_utf16_lossy(&jednostki[..koniec]), typ as i64)))
    }
    #[cfg(not(windows))]
    {
        let _ = (klucz, nazwa);
        Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "module 'winreg' has no attribute 'OpenKey'",
        ))
    }
}

/// Zapis wartości tekstowej w HKCU (tylko Windows).
pub fn rejestr_zapisz(klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), Blad> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegCreateKeyExW, RegSetValueExW,
        };
        let k = szeroki(klucz);
        let n = szeroki(nazwa);
        let mut hkey: HKEY = std::ptr::null_mut();
        let mut dyspozycja: u32 = 0;
        // SAFETY: wskaźniki pochodzą z lokalnych buforów i zmiennych.
        let kod = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                &mut dyspozycja,
            )
        };
        if kod != ERROR_SUCCESS {
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        let dane: Vec<u16> = wartosc.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: dane mają długość w bajtach podaną funkcji.
        let kod = unsafe {
            RegSetValueExW(
                hkey,
                n.as_ptr(),
                0,
                typ as u32,
                dane.as_ptr().cast(),
                (dane.len() * 2) as u32,
            )
        };
        // SAFETY: zamykamy uchwyt otwarty powyżej.
        unsafe { RegCloseKey(hkey) };
        if kod != ERROR_SUCCESS {
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (klucz, nazwa, wartosc, typ);
        Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "module 'winreg' has no attribute 'CreateKeyEx'",
        ))
    }
}

/// Usuwa wartość z HKCU (tylko Windows).
pub fn rejestr_usun(klucz: &str, nazwa: &str) -> Result<(), Blad> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        };
        let k = szeroki(klucz);
        let n = szeroki(nazwa);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: wskaźniki pochodzą z lokalnych buforów.
        let kod = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) };
        if kod == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if kod != ERROR_SUCCESS {
            return Err(blad_rejestru(kod, klucz, nazwa));
        }
        // SAFETY: uchwyt jest otwarty, a nazwa zakończona zerem.
        let kod = unsafe { RegDeleteValueW(hkey, n.as_ptr()) };
        // SAFETY: zamykamy uchwyt otwarty powyżej.
        unsafe { RegCloseKey(hkey) };
        if kod == ERROR_SUCCESS || kod == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(blad_rejestru(kod, klucz, nazwa))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (klucz, nazwa);
        Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "module 'winreg' has no attribute 'OpenKey'",
        ))
    }
}

/// WM_SETTINGCHANGE „Environment”: nowe okna i Eksplorator biorą PATH bez wylogowania.
pub fn oglos_srodowisko() -> Result<(), Blad> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        // SAFETY: deklaracja funkcji systemowej z poprawnymi sygnaturami typów C.
        unsafe extern "system" {
            fn SendMessageTimeoutW(
                hwnd: isize,
                msg: u32,
                wparam: usize,
                lparam: isize,
                flagi: u32,
                timeout: u32,
                wynik: *mut usize,
            ) -> isize;
        }
        let env: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
        let mut wynik: usize = 0;
        // SAFETY: napis Environment jest zakończony zerem, a wynik to lokalna zmienna.
        unsafe {
            SendMessageTimeoutW(0xffff, 0x001a, 0, env.as_ptr() as isize, 0x0002, 5000, &mut wynik);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "module 'ctypes' has no attribute 'WinDLL'",
        ))
    }
}

#[cfg(windows)]
fn szeroki(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn blad_rejestru(kod: u32, klucz: &str, nazwa: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::System,
        format!("HKCU\\{klucz}\\{nazwa}: {}", system::opis_bledu(kod as i32)),
    )
}

#[cfg(test)]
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

    fn napis(s: &str) -> Value {
        Value::String(s.to_owned())
    }

    fn obiekt(pary: &[(&str, Value)]) -> Value {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        Value::Object(m)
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
    fn jsonl_znaki_polskie_bom_crlf_i_surrogat() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut p = || Ok(());
        let obca_kody = [b'/' as u32, b'd' as u32, b'o' as u32, b'm' as u32, b'/' as u32, 0xdcff];
        let obca = napis_z_kodow(&obca_kody);
        let w = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis(&obca)), ("sha256", napis("s"))]),
            &mut p,
        )
        .unwrap();
        assert_eq!(w["rodzaj"], "plik");
        assert_eq!(
            dopisz::<Blad>(
                &u,
                "plik",
                obiekt(&[("sciezka", napis(&obca)), ("sha256", napis("s"))]),
                &mut p
            )
            .unwrap(),
            w
        );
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
        let plik = sciezka(&u);
        let dane = fs::read(&plik).unwrap();
        assert!(String::from_utf8_lossy(&dane).contains("\\udcff"));
        assert!(String::from_utf8_lossy(&dane).contains("a\u{2028}b"));
        let z_bom = [b"\xef\xbb\xbf".as_slice(), dane.as_slice()].concat();
        fs::write(&plik, z_bom).unwrap();
        assert_eq!(wpisy(&u).unwrap().len(), 4);
        let mut plik_urwany = fs::OpenOptions::new().append(true).open(&plik).unwrap();
        use std::io::Write;
        writeln!(plik_urwany, "{{\"czas\": \"2026-10-24T").unwrap();
        assert_eq!(wpisy(&u).unwrap().len(), 4);
        let lista = wpisy(&u).unwrap();
        assert_eq!(lista[0]["szczegoly"]["sciezka"], napis(&obca));
        assert_eq!(
            kody_z_napisu(lista[0]["szczegoly"]["sciezka"].as_str().unwrap()),
            obca_kody.to_vec()
        );
    }

    #[test]
    fn bledy_sekret_rodzaj_i_zapomnij() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut p = || Ok(());
        let blad = dopisz::<Blad>(
            &u,
            "plik",
            obiekt(&[("sciezka", napis("/dom/a")), ("api_key", napis("sk-tajne"))]),
            &mut p,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("sekretów"));
        let blad = dopisz::<Blad>(&u, "rejestr", obiekt(&[("a", Value::Number(1.into()))]), &mut p).unwrap_err();
        assert!(blad.to_string().contains("nieznany rodzaj"));
        assert_eq!(
            zapomnij::<Blad>(&u, "plik", obiekt(&[("sciezka", napis("/dom/a"))]), &mut p).unwrap(),
            0
        );
        assert!(!sciezka(&u).exists());
        dopisz::<Blad>(&u, "plik", obiekt(&[("sciezka", napis("/dom/a"))]), &mut p).unwrap();
        assert_eq!(
            zapomnij::<Blad>(&u, "plik", obiekt(&[("sciezka", napis("/dom/a"))]), &mut p).unwrap(),
            1
        );
        assert!(wpisy(&u).unwrap().is_empty());
    }

    #[test]
    fn path_srednik_i_katalog_dozwolone() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let r = RejestrTest::default();
        let przed = r"%USERPROFILE%\.dotnet\tools;";
        r.zapisz(ENV, "Path", przed, REG_EXPAND_SZ).unwrap();
        let kat = r"C:\Users\ola\bin";
        let mut p = || Ok(());
        assert!(dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        assert_eq!(r.czytaj(ENV, "Path").unwrap().unwrap().0, format!("{przed}{kat}"));
        assert_eq!(
            wpisy(&u).unwrap()[0]["szczegoly"],
            obiekt(&[("wartosc", napis(kat)), ("srednik", Value::Bool(true))])
        );
        assert!(!dodaj_do_path::<Blad>(&u, kat, &r, &mut p).unwrap());
        assert_eq!(cofnij_path::<Blad>(kat, Some(&r), true).unwrap().0, "cofniete");
        assert_eq!(r.czytaj(ENV, "Path").unwrap().unwrap().0, przed);
        let dom = t.sciezka().join("dom");
        fs::create_dir_all(&dom).unwrap();
        let cel = dom.join(".cache").join("hyperframes");
        let gora = katalog_przed_zmiana::<Blad>(&u, &cel, &["fonts".into()], &mut p)
            .unwrap()
            .unwrap();
        assert_eq!(gora, dom.join(".cache"));
        fs::create_dir_all(&cel).unwrap();
        katalog_przed_zmiana::<Blad>(&u, &cel, &["fonts".into(), "locks".into()], &mut p).unwrap();
        let wpis = wpisy(&u).unwrap().pop().unwrap();
        assert_eq!(
            wpis["szczegoly"]["dozwolone"],
            Value::Array(vec![napis("hyperframes/fonts"), napis("hyperframes/locks")])
        );
    }

    #[test]
    fn blok_rc_i_cofnij_od_konca() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let rc = t.sciezka().join(".zprofile");
        fs::write(&rc, b"export A=1\r\nalias ll='ls -l'").unwrap();
        let mut p = || Ok(());
        assert!(dodaj_blok_rc::<Blad>(&u, &rc, "export X=1", "jarvo", &mut p).unwrap());
        let tekst = String::from_utf8(fs::read(&rc).unwrap()).unwrap();
        assert!(tekst.ends_with("\n# >>> jarvo >>>\nexport X=1\n# <<< jarvo <<<\n"));
        assert!(!dodaj_blok_rc::<Blad>(&u, &rc, "export X=1", "jarvo", &mut p).unwrap());
        let mut wykonaj = |_: &[String]| -> Result<(i32, String), Blad> { Ok((0, String::new())) };
        let mut logi = Vec::new();
        let mut log = |s: &str| -> Result<(), Blad> {
            logi.push(s.to_owned());
            Ok(())
        };
        let mut na_opis = |e: &Blad| Some(format!("Blad: {e}"));
        let raport = cofnij::<Blad>(&u, &mut wykonaj, None, None, Some(&mut log), &mut na_opis, &mut p).unwrap();
        assert_eq!(raport.len(), 1);
        assert_eq!(raport[0]["wynik"], "cofniete");
        assert_eq!(fs::read(&rc).unwrap(), b"export A=1\r\nalias ll='ls -l'\n");
        assert!(logi[0].starts_with("  cofnięte: "));
    }

    #[test]
    fn uruchom_domyslnie_blad_czas_i_przerwanie() {
        let t = Katalog::nowy();
        let mut p = || Ok(());
        let brak = vec![t.sciezka().join("nie-ma").to_string_lossy().into_owned()];
        assert_eq!(uruchom_domyslnie(&brak, 5.0, &mut p).unwrap().0, 127);
        #[cfg(unix)]
        {
            let argv = vec![
                "sh".into(),
                "-c".into(),
                "printf 'zażółć'; printf 'E' >&2; exit 3".into(),
            ];
            let (kod, wyj) = uruchom_domyslnie(&argv, 5.0, &mut p).unwrap();
            assert_eq!(kod, 3);
            assert!(wyj.contains("zażółć") && wyj.contains('E'));
            let argv = vec!["sh".into(), "-c".into(), "sleep 2".into()];
            assert_eq!(uruchom_domyslnie(&argv, 0.05, &mut p).unwrap().0, 124);
            let mut przerwij = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
            assert!(uruchom_domyslnie(&argv, 5.0, &mut przerwij).is_err());
        }
    }
}
