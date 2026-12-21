//! Venvy Jarva z locków z sumami (docs/NATYWNIE.md: c3 krok 6, P01, P03, I31, E10, V01).
//!
//! Sekcja `venvy` manifestu (vendor/natywne.lock.json) mówi, z którego locka (plik w infra/python/, każde wymaganie
//! z --hash) i na którym Pythonie z sekcji narzedzia zbudować venv. Instalator bierze venvy z `kiedy: instalacja`
//! (dziś narzedzia, ocr, claude-seo); dodatki i instalacje przy pierwszym użyciu przyjdą z `jarvo narzedzia dodaj`.
//!
//! ```text
//! uv venv --no-config --python <python312|python313> <program>/venvs/<nazwa>-<12 znaków sha256 locka>
//! uv pip install --no-config --python <venv> --no-deps --require-hashes --only-binary :all: --compile-bytecode
//!                [--torch-backend <torch_backend>] -r <lock>
//! ```
//!
//! Przed instalacją sprawdzamy sumę locka z manifestem (lock zmieniony bez `scripts/natywne.py generuj` zatrzymuje
//! instalację). Środowisko uv jak przy Hermesie (jarvo/hermes.py: bez zmiennych UV_* właściciela, UV_PYTHON_DOWNLOADS=
//! never, UV_CACHE_DIR w <cache>/uv, UV_LINK_MODE=copy, bo na Windows załadowanych .pyd nie da się nadpisać). Venvu nie
//! budujemy w katalogu tymczasowym i nie przenosimy (ścieżki w pyvenv.cfg i programach venvu są bezwzględne), więc
//! gotowość mówi znacznik `.jarvo-venv.json` zapisany na końcu: venv bez znacznika to resztka przerwanej instalacji
//! i budujemy go od nowa. Drugi przebieg ze znacznikiem nie woła uv i nie potrzebuje sieci. Gotowego venvu tego locka
//! na innym Pythonie albo z innym backendem torch (nowa wersja Jarva zmienia tylko Pythona) nie przebudowujemy
//! w miejscu, bo może z niego działać poprzednia wersja: nowy powstaje obok, w `<nazwa>-<12 znaków sumy locka>-<8 znaków
//! skrótu Pythona i backendu>` (katalog_dla; stary sprząta potem `jarvo update`).
//!
//! Wpis dla `<stan>/narzedzia.json`: `venv-<nazwa>` = {"wersja": skrót locka, "katalog", "python", "bin", "env"}.
//! `env` daje procesom floty interpreter venvu (JARVO_TOOLS_PYTHON, JARVO_OCR_PYTHON, CLAUDE_SEO_PYTHON…), a `bin`
//! (tylko venv narzędzi) dokłada jego programy (yt-dlp, trafilatura) do PATH procesów floty, jak /opt/jarvo/venv/bin
//! w obrazie. Python venvu narzędzi to też @@PY@@ skilli i shim python3 (jarvo/flota.py, jarvo/bin_floty.py, F12);
//! @@PY@@ idzie przez stałą ścieżkę `<program>/venvs/narzedzia` (dowiązanie albo junction na katalog z narzedzia.json,
//! srodowisko.uzgodnij_stale, M5), więc prompty i skille nie zmieniają się z każdym nowym lockiem.
//!
//! Miejsce (c3 pkt 11, Z31): `miejsce(wpis, platforma)` liczy venv i koła w cache uv z manifestu (pobranie_mb platformy,
//! venv_mb zmierzone na Windows 11 x64), a `sprzatnij_cache` po udanej instalacji robi `uv cache clean` w <cache>/uv:
//! venvy i .venv Hermesa mają własne kopie plików (UV_LINK_MODE=copy), a znaczniki sprawiają, że kolejny przebieg nie
//! woła uv, więc cache nie jest już potrzebny (nowy lock przy aktualizacji pobierze koła od nowa). Sprzątanie bierze
//! zamki instalatorów, które korzystają z tego cache (ZAMKI_CACHE: venvy, także przy pierwszym użyciu, i Hermes, którego
//! trzeci krok `uv sync --offline` bierze koła z cache), bez czekania: zajęty = drugi instalator właśnie z niego
//! korzysta, więc cache zostaje do następnej instalacji.
//!
//! Pomocnicze funkcje Hermesa (`_strumien`, `_wywolaj`, `_baza`, `_bez`, `_ustaw`, `skrot_srodowiska`) są tu
//! odwzorowane w Ruście, żeby logika venvy nie zależała od Pythona.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::przenosne;
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;

/// Znacznik gotowego venvu (zapisany na końcu budowy).
pub const ZNACZNIK: &str = ".jarvo-venv.json";
/// Katalog venvów w `<program>`.
pub const KATALOG: &str = "venvs";
/// Zamek budowy venvu w `<stan>` (instalator i pierwsze użycie).
pub const ZAMEK: &str = "venvy.lock";
/// Zamki instalatorów korzystających z cache uv, w kolejności brania.
pub const ZAMKI_CACHE: [&str; 2] = [ZAMEK, "hermes.lock"];
/// Zmienna procesów floty z interpreterem venvu.
pub const ZMIENNE: [(&str, &str); 10] = [
    ("narzedzia", "JARVO_TOOLS_PYTHON"),
    ("ocr", "JARVO_OCR_PYTHON"),
    ("claude-seo", "CLAUDE_SEO_PYTHON"),
    ("cad", "JARVO_CAD_PYTHON"),
    ("manimgx", "JARVO_MANIMGX_PYTHON"),
    ("rembg", "JARVO_REMBG_PYTHON"),
    ("mgaudio", "JARVO_MGAUDIO_PYTHON"),
    ("lemo-wake", "JARVO_LEMO_WAKE_PYTHON"),
    ("docling", "JARVO_DOCLING_PYTHON"),
    ("mlx-lm", "JARVO_MLX_PYTHON"),
];
/// Venvy, których programy wchodzą do PATH procesów floty.
pub const W_PATH: [&str; 1] = ["narzedzia"];
/// Limit czasu `uv cache clean` w sekundach.
pub const CZAS_SPRZATANIA: i64 = 120;
/// Platforma, na której zmierzono `venv_mb`.
pub const WZOR: &str = "windows-x64";
/// Venv bez `venv_mb`: pobrane koła razy tyle.
pub const WSP_VENVU: f64 = 4.5;
/// Cache uv w stosunku do venvu.
pub const WSP_CACHE: f64 = 0.8;

const UV_ZOSTAJE: [&str; 2] = ["UV_NATIVE_TLS", "UV_HTTP_TIMEOUT"];
const BEZ_CWD: &str = "NoDefaultCurrentDirectoryInExePath";
/// Domyślny kod próby interpretera (`sprawdz`).
pub const KOD_SPRAWDZENIA: &str = "import sys; print(sys.version.split()[0])";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Najdłuższy odstęp między sprawdzeniami przerwania w pętli czekania.
const KROK_PRZERWANIA: Duration = Duration::from_millis(100);

fn sprawdz_przerwanie(
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ostatnie: &mut Option<Instant>,
) -> io::Result<()> {
    if ostatnie.is_some_and(|t| t.elapsed() < KROK_PRZERWANIA) {
        return Ok(());
    }
    *ostatnie = Some(Instant::now());
    przerwanie()
}

/// Wynik czekania na wątki czytające potoki: gotowe, przerwane albo po terminie.
enum Czekanie {
    Gotowe,
    Przerwane(io::Error),
    PoCzasie,
}

/// Otoczenie procesu jako pary w kolejności słownika.
pub type Env = Vec<(String, String)>;

/// Wynik krótkiego wywołania programu (`subprocess.CompletedProcess`).
#[derive(Debug)]
struct WynikProcesu {
    returncode: i32,
    stdout: String,
    stderr: String,
}

fn sciezka_tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn z_lacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(rodzic) if rodzic.as_os_str().is_empty() => PathBuf::from("."),
        Some(rodzic) => system::pathlib(rodzic.as_os_str()),
        None => p,
    }
}

fn z_nazwa(p: &Path, nazwa: &str) -> PathBuf {
    system::pathlib(rodzic_pathlib(p).join(nazwa).as_os_str())
}

fn jako_slownik<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn element_klucz(dane: &Value, klucz: &str) -> Result<Value, Blad> {
    match dane {
        Value::Object(mapa) => mapa
            .get(klucz)
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Bool(_) | Value::Number(_), Value::Bool(_) | Value::Number(_)) => {
            let liczba = |v: &Value| match v {
                Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                Value::Number(n) => n.as_f64(),
                _ => None,
            };
            matches!((liczba(a), liczba(b)), (Some(x), Some(y)) if x == y)
        }
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| wartosci_rowne(x, y)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| wartosci_rowne(v, w)))
        }
        _ => false,
    }
}

fn opcje_rowne(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (None, Some(v)) | (Some(v), None) => matches!(v, Value::Null),
        (Some(a), Some(b)) => wartosci_rowne(a, b),
    }
}

fn liczba(v: &Value) -> bool {
    matches!(v, Value::Number(_) | Value::Bool(_))
}

fn jako_float(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "float() argument must be a string or a real number, not 'int'",
            )
        }),
        Value::String(s) => {
            let tekst = system::py_strip(s);
            if let Ok(x) = tekst.parse::<f64>() {
                return Ok(x);
            }
            let niski = tekst.to_lowercase();
            match niski.as_str() {
                "inf" | "+inf" | "infinity" | "+infinity" => Ok(f64::INFINITY),
                "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
                "nan" | "+nan" | "-nan" => Ok(f64::NAN),
                _ => Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("could not convert string to float: {}", system::repr_napisu(s)),
                )),
            }
        }
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn pierwsze_znaki(s: &str, ile: usize) -> String {
    s.chars().take(ile).collect()
}

fn tekst_wartosci(v: &Value) -> String {
    tekst_pythona(v)
}

struct Sha256 {
    stan: [u32; 8],
    bufor: [u8; 64],
    ile: usize,
    dlugosc: u64,
}

impl Sha256 {
    fn nowy() -> Self {
        Sha256 {
            stan: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            bufor: [0; 64],
            ile: 0,
            dlugosc: 0,
        }
    }

    fn przetworz(&mut self, blok: &[u8]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
            0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
            0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
            0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
            0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
            0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
            0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for (i, kawalek) in blok.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*kawalek);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.stan;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (stan, wartosc) in self.stan.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *stan = stan.wrapping_add(wartosc);
        }
    }

    fn aktualizuj(&mut self, mut dane: &[u8]) {
        self.dlugosc = self.dlugosc.wrapping_add(dane.len() as u64);
        if self.ile > 0 {
            let miejsce = 64 - self.ile;
            let bierz = dane.len().min(miejsce);
            self.bufor[self.ile..self.ile + bierz].copy_from_slice(&dane[..bierz]);
            self.ile += bierz;
            dane = &dane[bierz..];
            if self.ile == 64 {
                let blok = self.bufor;
                self.przetworz(&blok);
                self.ile = 0;
            }
        }
        while dane.len() >= 64 {
            let (blok, reszta) = dane.split_at(64);
            self.przetworz(blok);
            dane = reszta;
        }
        if !dane.is_empty() {
            self.bufor[..dane.len()].copy_from_slice(dane);
            self.ile = dane.len();
        }
    }

    fn zakoncz(mut self) -> [u8; 32] {
        let bity = self.dlugosc.wrapping_mul(8);
        self.aktualizuj(&[0x80]);
        while self.ile != 56 {
            self.aktualizuj(&[0]);
        }
        self.aktualizuj(&bity.to_be_bytes());
        let mut wynik = [0u8; 32];
        for (i, wartosc) in self.stan.iter().enumerate() {
            wynik[4 * i..4 * i + 4].copy_from_slice(&wartosc.to_be_bytes());
        }
        wynik
    }
}

fn hex_bajtow(bajty: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(bajty.len() * 2);
    for &bajt in bajty {
        wynik.push(HEX[(bajt >> 4) as usize] as char);
        wynik.push(HEX[(bajt & 0x0f) as usize] as char);
    }
    wynik
}

fn sha256_hex(dane: &[u8]) -> String {
    let mut h = Sha256::nowy();
    h.aktualizuj(dane);
    hex_bajtow(&h.zakoncz())
}

/// SHA-256 pliku czytanego kawałkami (jak `_sha256` w Pythonie).
pub fn sha256(p: &Path) -> Result<String, Blad> {
    sha256_z_przerwaniem(p, &mut || Ok(()))
}

/// SHA-256 pliku z przerwaniem sprawdzanym po każdej przeczytanej porcji.
pub fn sha256_z_przerwaniem(
    p: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    let mut h = Sha256::nowy();
    let mut bufor = vec![0u8; 1 << 16];
    loop {
        let n = plik.read(&mut bufor).map_err(|e| Blad::systemu(e, p))?;
        if n == 0 {
            break;
        }
        h.aktualizuj(&bufor[..n]);
        przerwanie().map_err(Blad::bez_sciezki)?;
    }
    Ok(hex_bajtow(&h.zakoncz()))
}

fn skrot_srodowiska(python: &str, reszta: &[&str]) -> Result<String, Blad> {
    let pelna = system::abspath(OsStr::new(python)).map_err(Blad::bez_sciezki)?;
    let norm = system::normcase(pelna.as_os_str());
    let mut tekst = norm.to_string_lossy().into_owned();
    for element in reszta {
        tekst.push('\0');
        tekst.push_str(element);
    }
    Ok(pierwsze_znaki(&sha256_hex(tekst.as_bytes()), 8))
}

/// Venvy z `kiedy: instalacja` (bez pola: instalacja), w kolejności manifestu.
pub fn do_instalacji(venvy: &Value) -> Result<Vec<String>, Blad> {
    let mapa = jako_slownik(venvy, "items")?;
    let mut wynik = Vec::new();
    for (nazwa, wpis) in mapa {
        let Value::Object(wpis) = wpis else {
            continue;
        };
        let kiedy = wpis.get("kiedy").cloned().unwrap_or(Value::Null);
        let wybor = if prawdziwa(&kiedy) {
            kiedy
        } else {
            Value::String("instalacja".to_owned())
        };
        if wybor == Value::String("instalacja".to_owned()) {
            wynik.push(nazwa.clone());
        }
    }
    Ok(wynik)
}

/// `<program>/venvs/<nazwa>-<12 znaków sha256 locka>`.
pub fn katalog(u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, Blad> {
    let sha = element_klucz(wpis, "sha256")?;
    let skrot = pierwsze_znaki(&tekst_wartosci(&sha), 12);
    let element = format!("{nazwa}-{skrot}");
    Ok(system::pathlib(
        u.program.join(KATALOG).join(element.as_str()).as_os_str(),
    ))
}

/// Python venvu: `<kat>/Scripts/python.exe` na Windows, `<kat>/bin/python` gdzie indziej.
pub fn python_venvu(kat: &Path) -> PathBuf {
    python_venvu_dla(kat, WINDOWS)
}

fn python_venvu_dla(kat: &Path, windows: bool) -> PathBuf {
    let mut wynik = system::pathlib(kat.as_os_str());
    if windows {
        wynik.push("Scripts");
        wynik.push("python.exe");
    } else {
        wynik.push("bin");
        wynik.push("python");
    }
    system::pathlib(wynik.as_os_str())
}

/// Katalog programów venvu: `<kat>/Scripts` na Windows, `<kat>/bin` gdzie indziej.
pub fn bin_venvu(kat: &Path) -> PathBuf {
    bin_venvu_dla(kat, WINDOWS)
}

fn bin_venvu_dla(kat: &Path, windows: bool) -> PathBuf {
    let mut wynik = system::pathlib(kat.as_os_str());
    wynik.push(if windows { "Scripts" } else { "bin" });
    system::pathlib(wynik.as_os_str())
}

/// Venv tego locka dla tego Pythona: katalog(), a gdy tam jest już gotowy venv tego locka na innym Pythonie albo
/// z innym backendem torch, obok `<katalog>-<8 znaków skrótu>`.
pub fn katalog_dla(u: &Uklad, nazwa: &str, wpis: &Value, python: &Path) -> Result<PathBuf, Blad> {
    let mapa = jako_slownik(wpis, "get")?;
    let baza = katalog(u, nazwa, wpis)?;
    let torch = mapa.get("torch_backend").cloned().unwrap_or(Value::Null);
    let reszta = if prawdziwa(&torch) {
        tekst_wartosci(&torch)
    } else {
        String::new()
    };
    let python_tekst = sciezka_tekst(python);
    let skrot = skrot_srodowiska(&python_tekst, &[reszta.as_str()])?;
    let baza_nazwa = system::nazwa(&baza).to_string_lossy().into_owned();
    let obok = z_nazwa(&baza, &format!("{baza_nazwa}-{skrot}"));
    if gotowy(&baza, wpis, python)? {
        return Ok(baza);
    }
    if gotowy(&obok, wpis, python)? {
        return Ok(obok);
    }
    if zainstalowany(&baza, wpis)? {
        Ok(obok)
    } else {
        Ok(baza)
    }
}

/// Wpis `venv-<nazwa>` dla narzedzia.json.
pub fn wpis_spisu(nazwa: &str, wpis: &Value, kat: &Path) -> Result<Value, Blad> {
    let sha = element_klucz(wpis, "sha256")?;
    let py = python_venvu(kat);
    let py_tekst = sciezka_tekst(&py);
    let zmienna = ZMIENNE.iter().find(|(n, _)| *n == nazwa).map(|(_, zmienna)| *zmienna);
    let mut mapa = Map::new();
    mapa.insert(
        "wersja".to_owned(),
        Value::String(pierwsze_znaki(&tekst_wartosci(&sha), 12)),
    );
    mapa.insert("katalog".to_owned(), Value::String(sciezka_tekst(kat)));
    mapa.insert("python".to_owned(), Value::String(py_tekst.clone()));
    let bin = if W_PATH.contains(&nazwa) {
        vec![Value::String(sciezka_tekst(&bin_venvu(kat)))]
    } else {
        Vec::new()
    };
    mapa.insert("bin".to_owned(), Value::Array(bin));
    let mut env = Map::new();
    if let Some(zmienna) = zmienna {
        env.insert(zmienna.to_owned(), Value::String(py_tekst));
    }
    mapa.insert("env".to_owned(), Value::Object(env));
    Ok(Value::Object(mapa))
}

fn odblokuj(p: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o600))
    }
    #[cfg(windows)]
    {
        let mut uprawnienia = fs::metadata(p)?.permissions();
        uprawnienia.set_readonly(false);
        fs::set_permissions(p, uprawnienia)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        Ok(())
    }
}

fn sprobuj_po_odblokowaniu(mut operacja: impl FnMut() -> io::Result<()>, sciezka: &Path) -> io::Result<()> {
    match operacja() {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied || system::odmowa_dostepu(&e) => {
            odblokuj(sciezka)?;
            operacja()
        }
        wynik => wynik,
    }
}

fn usun_katalog(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
    let wpisy: Vec<fs::DirEntry> = match fs::read_dir(p) {
        Ok(iter) => iter.collect::<io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied || system::odmowa_dostepu(&e) => {
            odblokuj(p)?;
            fs::read_dir(p)?.collect::<io::Result<Vec<_>>>()?
        }
        Err(e) => return Err(e),
    };
    for wpis in wpisy {
        przerwanie()?;
        let sciezka = wpis.path();
        let meta = match fs::symlink_metadata(&sciezka) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            sprobuj_po_odblokowaniu(|| fs::remove_file(&sciezka), &sciezka)?;
        } else {
            usun_katalog(&sciezka, przerwanie)?;
        }
    }
    sprobuj_po_odblokowaniu(|| fs::remove_dir(p), p)
}

/// `shutil.rmtree(p, onexc=odblokuj)`: usuwa drzewo, w tym pliki tylko do odczytu.
pub fn usun(p: &Path) -> Result<(), Blad> {
    usun_z_przerwaniem(p, &mut || Ok(()))
}

/// Jak `usun`, z przerwaniem sprawdzanym przy każdym wpisie usuwanego drzewa.
pub fn usun_z_przerwaniem(
    p: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let meta = fs::symlink_metadata(p).map_err(|e| Blad::systemu(e, p))?;
    if meta.file_type().is_symlink() {
        return Err(Blad::komunikat(Rodzaj::System, "Cannot call rmtree on a symbolic link"));
    }
    if !meta.is_dir() {
        return fs::read_dir(p).map(|_| ()).map_err(|e| Blad::systemu(e, p));
    }
    usun_katalog(p, przerwanie).map_err(|e| Blad::systemu(e, p))
}

fn pary_procesu() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect()
}

fn bezwzgledna_pathlib(k: &str, windows: bool) -> bool {
    if windows {
        let b = k.as_bytes();
        (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
            || k.starts_with("\\\\")
            || k.starts_with("//")
    } else {
        k.starts_with('/')
    }
}

fn jawne(katalogi: &str, sep: char, windows: bool) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    for k in katalogi.split(sep) {
        let k = system::py_strip(k).trim_matches('"');
        if !k.is_empty() && bezwzgledna_pathlib(k, windows) && !wynik.iter().any(|x| x == k) {
            wynik.push(k.to_owned());
        }
    }
    wynik
}

fn env_ustaw(env: &mut Env, klucz: &str, wartosc: &str, windows: bool) {
    if windows {
        let duzy = klucz.to_uppercase();
        env.retain(|(k, _)| k.to_uppercase() != duzy);
        env.push((klucz.to_owned(), wartosc.to_owned()));
    } else if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

fn env_bez(env: &Env, przedrostki: &[&str], zostaw: &[&str]) -> Env {
    let zostaw_duze: Vec<String> = zostaw.iter().map(|z| z.to_uppercase()).collect();
    env.iter()
        .filter(|(k, _)| {
            let duza = k.to_uppercase();
            !przedrostki.iter().any(|p| duza.starts_with(&p.to_uppercase())) || zostaw_duze.contains(&duza)
        })
        .cloned()
        .collect()
}

fn baza_z(pary: &[(String, String)], windows: bool) -> Env {
    let obce: Vec<String> = srodowisko::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let mut env: Env = pary
        .iter()
        .filter(|(k, _)| !obce.contains(&k.to_uppercase()))
        .cloned()
        .collect();
    let sep = if windows { ';' } else { ':' };
    let sep_tekst = sep.to_string();
    let klucze_path: Vec<String> = env
        .iter()
        .filter(|(k, _)| k.to_uppercase() == "PATH")
        .map(|(k, _)| k.clone())
        .collect();
    for klucz in klucze_path {
        if let Some((_, wartosc)) = env.iter_mut().find(|(k, _)| *k == klucz) {
            *wartosc = jawne(wartosc, sep, windows).join(&sep_tekst);
        }
    }
    if windows {
        env_ustaw(&mut env, BEZ_CWD, "1", true);
    }
    env
}

fn env_uv_z_bazy(u: &Uklad, python: &str, pary: &[(String, String)], windows: bool) -> Result<Env, Blad> {
    let mut env = env_bez(&baza_z(pary, windows), &["UV_"], &UV_ZOSTAJE);
    let pusty = system::pathlib(u.stan.join("bez-konfiguracji-uv").as_os_str());
    fs::create_dir_all(&pusty).map_err(|e| Blad::systemu(e, &pusty))?;
    let uv_cache = sciezka_tekst(&system::pathlib(u.cache.join("uv").as_os_str()));
    let ustawienia = [
        ("UV_PYTHON", python.to_owned()),
        ("UV_PYTHON_DOWNLOADS", "never".to_owned()),
        ("UV_CACHE_DIR", uv_cache),
        ("UV_LINK_MODE", "copy".to_owned()),
        ("UV_NO_SYSTEM_CONFIG", "1".to_owned()),
    ];
    for (klucz, wartosc) in &ustawienia {
        env_ustaw(&mut env, klucz, wartosc, windows);
    }
    let pusty_tekst = sciezka_tekst(&pusty);
    if windows {
        env_ustaw(&mut env, "APPDATA", &pusty_tekst, true);
    } else {
        env_ustaw(&mut env, "XDG_CONFIG_HOME", &pusty_tekst, false);
        env_ustaw(&mut env, "XDG_CONFIG_DIRS", &pusty_tekst, false);
    }
    Ok(env)
}

fn env_uv_dla(u: &Uklad, python: &str) -> Result<Env, Blad> {
    env_uv_z_bazy(u, python, &pary_procesu(), WINDOWS)
}

/// Środowisko uv bez konfiguracji właściciela: zmienne UV_* odcięte (poza sieciowymi), nasz Python bez pobierania
/// innego, cache w katalogu Jarva, kopie zamiast dowiązań, bez uv.toml systemu, a uv.toml użytkownika zasłania pusty
/// katalog (Windows: %APPDATA%\uv; POSIX: XDG_CONFIG_*).
pub fn env_uv(u: &Uklad, python: &Path) -> Result<Env, Blad> {
    env_uv_dla(u, &sciezka_tekst(python))
}

fn env_pop(env: &mut Env, klucz: &str) {
    env.retain(|(k, _)| k != klucz);
}

fn wczytaj_znacznik(kat: &Path) -> Result<Value, Blad> {
    Ok(srodowisko::wczytaj_json(&z_lacz(kat, ZNACZNIK)))
}

/// Venv gotowy dla tego locka i tego Pythona (znacznik i Python venvu).
pub fn gotowy(kat: &Path, wpis: &Value, python: &Path) -> Result<bool, Blad> {
    let wpis_map = jako_slownik(wpis, "get")?;
    let z = wczytaj_znacznik(kat)?;
    let z_map = jako_slownik(&z, "get")?;
    let sha_ok = opcje_rowne(z_map.get("lock_sha256"), wpis_map.get("sha256"));
    let torch_ok = opcje_rowne(z_map.get("torch_backend"), wpis_map.get("torch_backend"));
    let python_bazowy = z_map.get("python_bazowy").cloned().unwrap_or(Value::Null);
    let python_bazowy = if prawdziwa(&python_bazowy) {
        tekst_wartosci(&python_bazowy)
    } else {
        String::new()
    };
    let python_tekst = sciezka_tekst(python);
    let python_ok = system::normcase(OsStr::new(&python_bazowy)) == system::normcase(OsStr::new(&python_tekst));
    Ok(sha_ok && torch_ok && python_ok && python_venvu(kat).is_file())
}

/// Venv z tego locka już jest (znacznik i Python venvu), bez sprawdzania Pythona bazowego.
pub fn zainstalowany(kat: &Path, wpis: &Value) -> Result<bool, Blad> {
    let wpis_map = jako_slownik(wpis, "get")?;
    let z = wczytaj_znacznik(kat)?;
    let z_map = jako_slownik(&z, "get")?;
    let sha_ok = opcje_rowne(z_map.get("lock_sha256"), wpis_map.get("sha256"));
    Ok(sha_ok && python_venvu(kat).is_file())
}

/// `(venv, koła w cache uv)` w bajtach z manifestu dla platformy.
pub fn miejsce(wpis: &Value, platforma: &str) -> Result<(i64, i64), Blad> {
    let wpis_map = jako_slownik(wpis, "get")?;
    let pobranie_val = wpis_map.get("pobranie_mb").cloned().unwrap_or(Value::Null);
    let pusty = Map::new();
    let pobranie = match &pobranie_val {
        Value::Object(mapa) => mapa,
        _ => &pusty,
    };
    let liczby: Vec<f64> = pobranie
        .values()
        .filter(|v| liczba(v))
        .map(jako_float)
        .collect::<Result<Vec<_>, _>>()?;
    let wartosc = pobranie.get(platforma).cloned().unwrap_or(Value::Null);
    let mb = if prawdziwa(&wartosc) {
        jako_float(&wartosc)?
    } else if liczby.is_empty() {
        0.0
    } else {
        let mut max = liczby[0];
        for &x in &liczby[1..] {
            if x > max {
                max = x;
            }
        }
        max
    };
    let wzor = pobranie.get(WZOR).cloned().unwrap_or(Value::Null);
    let venv_val = wpis_map.get("venv_mb").cloned().unwrap_or(Value::Null);
    let venv = if liczba(&venv_val) {
        let przelicznik = if liczba(&wzor) && prawdziwa(&wzor) {
            mb / jako_float(&wzor)?
        } else {
            1.0
        };
        jako_float(&venv_val)? * przelicznik
    } else {
        mb * WSP_VENVU
    };
    Ok(((venv * 1_000_000.0) as i64, (venv * WSP_CACHE * 1_000_000.0) as i64))
}

fn nazwa_programu(argv0: &str) -> String {
    let p = system::pathlib(OsStr::new(argv0));
    system::nazwa(&p).to_string_lossy().into_owned()
}

fn blad_hermes(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Hermes, tekst)
}

#[cfg(windows)]
fn ma_konsole() -> bool {
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    // SAFETY: GetConsoleWindow nie przyjmuje argumentów i zwraca uchwyt okna albo NULL.
    unsafe { !GetConsoleWindow().is_null() }
}

#[cfg(unix)]
fn ustaw_nowa_sesje(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: pre_exec uruchamia tylko async-signal-safe setsid w procesie potomnym przed exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
}

#[cfg(not(unix))]
fn ustaw_nowa_sesje(_cmd: &mut Command) {}

fn polecenie_procesu(argv: &[String], cwd: &Path, env: &Env, stdin_null: bool, nowa_sesja: bool) -> Command {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.current_dir(cwd);
    cmd.env_clear();
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    if stdin_null {
        cmd.stdin(Stdio::null());
    }
    if nowa_sesja {
        ustaw_nowa_sesje(&mut cmd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let flagi = if ma_konsole() { 0 } else { CREATE_NO_WINDOW };
        if flagi != 0 {
            cmd.creation_flags(flagi);
        }
    }
    cmd
}

fn kod_status(status: ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(windows)]
    {
        -1
    }
}

fn czekaj_na_dziecko(
    child: &mut Child,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<ExitStatus, Blad> {
    let mut ostatnie_przerwanie = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                sprawdz_przerwanie(przerwanie, &mut ostatnie_przerwanie).map_err(Blad::bez_sciezki)?;
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(Blad::bez_sciezki(e)),
        }
    }
}

fn czekaj_na_strumienie(
    h_out: &thread::JoinHandle<io::Result<Vec<u8>>>,
    h_err: &thread::JoinHandle<io::Result<Vec<u8>>>,
    koniec: Option<Instant>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ostatnie_przerwanie: &mut Option<Instant>,
) -> Czekanie {
    loop {
        if h_out.is_finished() && h_err.is_finished() {
            return Czekanie::Gotowe;
        }
        if let Err(e) = sprawdz_przerwanie(przerwanie, ostatnie_przerwanie) {
            return Czekanie::Przerwane(e);
        }
        if koniec.is_some_and(|k| Instant::now() >= k) {
            return Czekanie::PoCzasie;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn dolacz_ograniczone<T>(handle: thread::JoinHandle<T>) -> Option<T> {
    let koniec = Instant::now() + Duration::from_millis(500);
    while !handle.is_finished() {
        if Instant::now() >= koniec {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
    handle.join().ok()
}

fn zakoncz_drzewo(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        // SAFETY: pid to identyfikator procesu potomnego w jego własnej grupie (setsid).
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        let koniec = Instant::now() + Duration::from_secs(5);
        while Instant::now() < koniec {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => thread::sleep(Duration::from_millis(50)),
            }
        }
        // Zabij całą grupę także wtedy, gdy dziecko już wyszło, bo potomek może trzymać potoki.
        // SAFETY: pid to identyfikator procesu potomnego w jego własnej grupie (setsid).
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = child.id().to_string();
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let taskkill = Path::new(&system_root).join("System32").join("taskkill.exe");
        let mut polecenie = Command::new(taskkill);
        polecenie
            .arg("/PID")
            .arg(&pid)
            .args(["/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        if let Ok(mut taskkill) = polecenie.spawn() {
            let koniec = Instant::now() + Duration::from_secs(60);
            loop {
                match taskkill.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < koniec => thread::sleep(Duration::from_millis(50)),
                    _ => {
                        let _ = taskkill.kill();
                        let _ = taskkill.wait();
                        break;
                    }
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn dekoduj(bajty: &[u8]) -> String {
    let tekst = String::from_utf8_lossy(bajty);
    przenosne::nowe_linie(&tekst).into_owned()
}

fn dolacz(handle: thread::JoinHandle<io::Result<Vec<u8>>>) -> Result<Vec<u8>, Blad> {
    match handle.join() {
        Ok(Ok(dane)) => Ok(dane),
        Ok(Err(e)) => Err(Blad::bez_sciezki(e)),
        Err(_) => Err(Blad::komunikat(Rodzaj::System, "wątek odczytu zakończył się błędem")),
    }
}

fn limit_czasu(sekundy: f64) -> Duration {
    if sekundy > 0.0 && sekundy.is_finite() {
        Duration::try_from_secs_f64(sekundy).unwrap_or(Duration::MAX)
    } else {
        Duration::ZERO
    }
}

fn wywolaj(
    argv: &[String],
    env: &Env,
    cwd: &Path,
    opis: &str,
    czas: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, Blad> {
    let mut cmd = polecenie_procesu(argv, cwd, env, true, true);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        let blad = Blad::systemu(e, Path::new(argv[0].as_str())).to_string();
        blad_hermes(format!("{opis}: nie uruchomię {}: {blad}", nazwa_programu(&argv[0])))
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| blad_hermes(format!("{opis}: brak strumienia wyjścia")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| blad_hermes(format!("{opis}: brak strumienia błędów")))?;
    let h_out = thread::spawn(move || {
        let mut r = stdout;
        let mut b = Vec::new();
        r.read_to_end(&mut b).map(|_| b)
    });
    let h_err = thread::spawn(move || {
        let mut r = stderr;
        let mut b = Vec::new();
        r.read_to_end(&mut b).map(|_| b)
    });
    let limit = if czas > 0 {
        Duration::from_secs(czas as u64)
    } else {
        Duration::ZERO
    };
    let koniec = Instant::now().checked_add(limit);
    let mut status = None;
    let mut przerwane = false;
    let mut blad_przerwania = None;
    let mut ostatnie_przerwanie = None;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => {
                if let Err(e) = sprawdz_przerwanie(przerwanie, &mut ostatnie_przerwanie) {
                    blad_przerwania = Some(Blad::bez_sciezki(e));
                    przerwane = true;
                    break;
                }
                if koniec.is_some_and(|k| Instant::now() >= k) {
                    przerwane = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                przerwane = true;
                break;
            }
        }
    }
    if przerwane {
        zakoncz_drzewo(&mut child);
        let _ = dolacz_ograniczone(h_out);
        let _ = dolacz_ograniczone(h_err);
        if let Some(blad) = blad_przerwania {
            return Err(blad);
        }
        return Err(blad_hermes(format!("{opis}: brak odpowiedzi po {czas} s.")));
    }
    match czekaj_na_strumienie(&h_out, &h_err, koniec, &mut *przerwanie, &mut ostatnie_przerwanie) {
        Czekanie::Gotowe => {}
        Czekanie::Przerwane(e) => {
            zakoncz_drzewo(&mut child);
            let _ = dolacz_ograniczone(h_out);
            let _ = dolacz_ograniczone(h_err);
            return Err(Blad::bez_sciezki(e));
        }
        Czekanie::PoCzasie => {
            zakoncz_drzewo(&mut child);
            let _ = dolacz_ograniczone(h_out);
            let _ = dolacz_ograniczone(h_err);
            return Err(blad_hermes(format!("{opis}: brak odpowiedzi po {czas} s.")));
        }
    }
    let wyjscie = dolacz(h_out)?;
    let bledy = dolacz(h_err)?;
    let status = status.ok_or_else(|| blad_hermes(format!("{opis}: brak kodu wyjścia")))?;
    Ok(WynikProcesu {
        returncode: kod_status(status),
        stdout: dekoduj(&wyjscie),
        stderr: dekoduj(&bledy),
    })
}

fn trim_end_py(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

fn usun_ansi(s: &str) -> String {
    let b = s.as_bytes();
    let mut wynik = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && b.get(i + 1) == Some(&b'[') {
            let mut j = i + 2;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b';' || b[j] == b'?') {
                j += 1;
            }
            if j < b.len() && b[j].is_ascii_alphabetic() {
                i = j + 1;
                continue;
            }
        }
        wynik.push(b[i]);
        i += 1;
    }
    match String::from_utf8(wynik) {
        Ok(tekst) => tekst,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn bez_sekretow(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        if z.is_alphanumeric() || z == '_' {
            let start = i;
            let mut j = i;
            while j < znaki.len() && (znaki[j].is_alphanumeric() || znaki[j] == '_') {
                j += 1;
            }
            if j + 2 < znaki.len() && znaki[j] == ':' && znaki[j + 1] == '/' && znaki[j + 2] == '/' {
                let poczatek = j + 3;
                let mut k = poczatek;
                while k < znaki.len() && znaki[k] != '@' && znaki[k] != '/' && !system::py_isspace(znaki[k]) {
                    k += 1;
                }
                if k > poczatek && k < znaki.len() && znaki[k] == '@' {
                    for &c in &znaki[start..j + 3] {
                        wynik.push(c);
                    }
                    wynik.push_str("***@");
                    i = k + 1;
                    continue;
                }
            }
        }
        wynik.push(z);
        i += 1;
    }
    wynik
}

fn ma_postep(s: &str) -> bool {
    let b = s.as_bytes();
    for i in 0..b.len() {
        if b[i].is_ascii_digit() {
            let mut n = 0;
            while n < 3 && i + n < b.len() && b[i + n].is_ascii_digit() {
                n += 1;
            }
            if b.get(i + n) == Some(&b'%') {
                return true;
            }
        }
    }
    false
}

fn czytaj_linie(mut reader: impl Read, tx: mpsc::Sender<io::Result<Vec<u8>>>) {
    let mut bufor = [0u8; 8192];
    let mut reszta: Vec<u8> = Vec::new();
    loop {
        let n = match reader.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        reszta.extend_from_slice(&bufor[..n]);
        let mut start = 0usize;
        let mut i = 0usize;
        while i < reszta.len() {
            match reszta[i] {
                b'\n' => {
                    let _ = tx.send(Ok(reszta[start..i].to_vec()));
                    i += 1;
                    start = i;
                }
                b'\r' => {
                    if i + 1 < reszta.len() {
                        let skok = if reszta[i + 1] == b'\n' { 2 } else { 1 };
                        let _ = tx.send(Ok(reszta[start..i].to_vec()));
                        i += skok;
                        start = i;
                    } else {
                        break;
                    }
                }
                _ => i += 1,
            }
        }
        if start > 0 {
            reszta.drain(..start);
        }
    }
    if reszta.ends_with(b"\r") {
        reszta.pop();
    }
    if !reszta.is_empty() {
        let _ = tx.send(Ok(reszta));
    }
}

fn strumien<E: From<Blad>>(
    argv: &[String],
    env: &Env,
    cwd: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przemilcz: &mut dyn FnMut(&str) -> bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, Vec<String>), E> {
    let mut cmd = polecenie_procesu(argv, cwd, env, true, true);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        let blad = Blad::systemu(e, Path::new(argv[0].as_str())).to_string();
        E::from(blad_hermes(format!(
            "Nie uruchomię {}: {blad}",
            nazwa_programu(&argv[0])
        )))
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| E::from(blad_hermes("brak strumienia wyjścia")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| E::from(blad_hermes("brak strumienia błędów")))?;
    let (tx, rx) = mpsc::channel::<io::Result<Vec<u8>>>();
    let tx_out = tx.clone();
    let h_out = thread::spawn(move || czytaj_linie(stdout, tx_out));
    let h_err = thread::spawn(move || czytaj_linie(stderr, tx));
    let mut ogon: VecDeque<String> = VecDeque::new();
    let mut ostatni_postep: Option<Instant> = None;
    let mut blad: Option<E> = None;
    let mut ostatnie_przerwanie = None;
    loop {
        let wiadomosc = match rx.recv_timeout(KROK_PRZERWANIA) {
            Ok(wiadomosc) => wiadomosc,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                ostatnie_przerwanie = Some(Instant::now());
                if let Err(e) = przerwanie() {
                    blad = Some(E::from(Blad::bez_sciezki(e)));
                    break;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if let Err(e) = sprawdz_przerwanie(przerwanie, &mut ostatnie_przerwanie) {
            blad = Some(E::from(Blad::bez_sciezki(e)));
            break;
        }
        let surowa = match wiadomosc {
            Ok(b) => b,
            Err(e) => {
                blad = Some(E::from(Blad::bez_sciezki(e)));
                break;
            }
        };
        let tekst = String::from_utf8_lossy(&surowa);
        let po_ansi = usun_ansi(&tekst);
        let po_przycieciu = trim_end_py(&po_ansi);
        let linia = bez_sekretow(po_przycieciu);
        if system::py_strip(&linia).is_empty() {
            continue;
        }
        ogon.push_back(linia.clone());
        if ogon.len() > 40 {
            ogon.pop_front();
        }
        if przemilcz(&linia) {
            continue;
        }
        if ma_postep(&linia) && !linia.contains("100%") {
            let teraz = Instant::now();
            if let Some(ostatni) = ostatni_postep
                && teraz.duration_since(ostatni) < Duration::from_secs(5)
            {
                continue;
            }
            ostatni_postep = Some(teraz);
        }
        if let Err(e) = log(&format!("    {linia}")) {
            blad = Some(e);
            break;
        }
    }
    if let Some(e) = blad {
        zakoncz_drzewo(&mut child);
        drop(rx);
        let _ = dolacz_ograniczone(h_out);
        let _ = dolacz_ograniczone(h_err);
        return Err(e);
    }
    let _ = h_out.join();
    let _ = h_err.join();
    match czekaj_na_dziecko(&mut child, &mut *przerwanie) {
        Ok(status) => Ok((kod_status(status), ogon.into_iter().collect())),
        Err(blad) => {
            zakoncz_drzewo(&mut child);
            Err(E::from(blad))
        }
    }
}

fn powod_bledu(ogon: &[String]) -> &'static str {
    let niski = ogon.join("\n").to_lowercase();
    if niski.contains("hash") && (niski.contains("mismatch") || niski.contains("does not match")) {
        "suma pliku z PyPI nie zgadza się z lockiem"
    } else if niski.contains("no matching distribution") || (niski.contains("wheel") && niski.contains("platform")) {
        "w locku nie ma gotowej paczki (koła) dla tego systemu"
    } else {
        "uv zakończył się błędem"
    }
}

/// Polecenie uv z wyjściem w logu (paski co 5 s, linie paczek „ + …” pomijane), błąd = BladVenvu z ogonem.
pub fn uruchom<E: From<Blad>>(
    argv: &[String],
    env: &Env,
    cwd: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), E> {
    let (kod, ogon) = strumien(
        argv,
        env,
        cwd,
        log,
        &mut |linia| {
            [" + ", " - ", " ~ ", " Downloaded "]
                .iter()
                .any(|p| linia.starts_with(p))
        },
        przerwanie,
    )?;
    if kod != 0 {
        let koniec = ogon
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|x| format!("    {x}"))
            .collect::<Vec<_>>()
            .join("\n");
        let powod = powod_bledu(&ogon);
        let czesc = argv
            .iter()
            .skip(1)
            .take(3)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        return Err(E::from(Blad::komunikat(
            Rodzaj::Venv,
            format!(
                "`{czesc} …` nie przeszedł (kod {kod}): {powod}. Nie instaluję niczego bez sum z locka. \
                 Ostatnie linie:\n{koniec}"
            ),
        )));
    }
    Ok(())
}

fn zamek_zajety(blad: &Blad) -> bool {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        } => true,
        Blad::System { zrodlo, .. } => {
            #[cfg(unix)]
            {
                zrodlo.raw_os_error() == Some(libc::EWOULDBLOCK)
            }
            #[cfg(windows)]
            {
                let _ = zrodlo;
                false
            }
        }
        _ => false,
    }
}

fn zwolnij_zamki(mut blokady: Vec<przenosne::Blokada>) -> Result<(), Blad> {
    while let Some(blokada) = blokady.pop() {
        blokada.zwolnij()?;
    }
    Ok(())
}

/// `uv cache clean` w <cache>/uv po udanej instalacji, w środowisku uv instalacji, pod zamkami ZAMKI_CACHE bez
/// czekania. True = uv skończył bez błędu; zajęty zamek, cache w użyciu albo limit czasu = False i wiersz w logu.
pub fn sprzatnij_cache<E: From<Blad>>(
    u: &Uklad,
    uv: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, E> {
    let mut blokady: Vec<przenosne::Blokada> = Vec::new();
    for nazwa in ZAMKI_CACHE {
        let sciezka = system::pathlib(u.stan.join(nazwa).as_os_str());
        let zamek = przenosne::Zamek::new(&sciezka, false);
        match zamek.zajmij(&mut *przerwanie) {
            Ok(blokada) => blokady.push(blokada),
            Err(blad) if zamek_zajety(&blad) => {
                log(
                    "cache uv zostaje do następnej instalacji (drugi instalator właśnie buduje venv albo instaluje \
                     Hermesa)",
                )?;
                return Ok(false);
            }
            Err(blad) => return Err(E::from(blad)),
        }
    }
    let uv_path = system::pathlib(uv.as_os_str());
    let mut env = env_uv_dla(u, &sciezka_tekst(&uv_path)).map_err(E::from)?;
    env_pop(&mut env, "UV_PYTHON");
    let argv = vec![
        sciezka_tekst(uv),
        "cache".to_owned(),
        "clean".to_owned(),
        "--no-config".to_owned(),
    ];
    let cwd = system::pathlib(u.stan.as_os_str());
    let wynik = wywolaj(&argv, &env, &cwd, "uv cache clean", czas as i64, &mut *przerwanie);
    let w = match wynik {
        Ok(w) => w,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Hermes,
            tekst,
        }) => {
            log(&format!("cache uv zostaje do następnej instalacji ({tekst})"))?;
            return Ok(false);
        }
        Err(blad) => return Err(E::from(blad)),
    };
    zwolnij_zamki(blokady).map_err(E::from)?;
    let polaczone = format!("{}\n{}", w.stdout, w.stderr);
    let linie: Vec<String> = polaczone
        .lines()
        .map(|x| system::py_strip(x).to_owned())
        .filter(|x| !x.is_empty())
        .collect();
    if w.returncode != 0 {
        let ostatnia = linie
            .last()
            .map(|x| format!(", {}", pierwsze_znaki(x, 160)))
            .unwrap_or_default();
        log(&format!(
            "cache uv zostaje do następnej instalacji (uv cache clean: kod {}{ostatnia})",
            w.returncode
        ))?;
        return Ok(false);
    }
    if let Some(ostatnia) = linie.last() {
        log(&format!("cache uv: {}", pierwsze_znaki(ostatnia, 160)))?;
    } else {
        log("cache uv: wyczyszczony")?;
    }
    Ok(true)
}

fn oserror_tekst(blad: &Blad) -> Option<String> {
    match blad {
        Blad::System { zrodlo, .. } => {
            if zrodlo.kind() == io::ErrorKind::Interrupted {
                None
            } else if let Some(kod) = zrodlo.raw_os_error() {
                Some(system::opis_bledu(kod))
            } else if zrodlo.kind() == io::ErrorKind::InvalidInput && zrodlo.to_string().contains("NUL") {
                None
            } else {
                Some(zrodlo.to_string())
            }
        }
        Blad::Komunikat { rodzaj, tekst } => match rodzaj {
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => Some(tekst.clone()),
            _ => None,
        },
        Blad::Utf8 { .. } | Blad::Json { .. } => None,
    }
}

fn nazwa_rodzica_python(python: &Path) -> String {
    let p = system::pathlib(python.as_os_str());
    let rodzic = rodzic_pathlib(&p);
    system::nazwa(&rodzic).to_string_lossy().into_owned()
}

fn znacznik_json(nazwa: &str, wpis_map: &Map<String, Value>, python: &Path) -> Result<String, Blad> {
    let lock = wpis_map.get("lock").cloned().unwrap_or(Value::Null);
    let sha = wpis_map.get("sha256").cloned().unwrap_or(Value::Null);
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("lock".to_owned(), lock);
    mapa.insert("lock_sha256".to_owned(), sha);
    mapa.insert("python_bazowy".to_owned(), Value::String(sciezka_tekst(python)));
    mapa.insert(
        "torch_backend".to_owned(),
        wpis_map.get("torch_backend").cloned().unwrap_or(Value::Null),
    );
    mapa.insert(
        "paczek".to_owned(),
        wpis_map.get("paczek").cloned().unwrap_or(Value::Null),
    );
    let tekst = serde_json::to_string_pretty(&Value::Object(mapa))
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
    Ok(format!("{tekst}\n"))
}

/// Venv `nazwa` z locka manifestu; zwraca (wpis do narzedzia.json, czy coś zainstalowano).
// Osiem argumentów wynika z publicznej sygnatury używanej przez wiązanie PyO3 i testy; grupowanie w strukturę
// zmieniłoby to API, więc wyciszamy tylko ten lint.
#[allow(clippy::too_many_arguments)]
pub fn zainstaluj<E: From<Blad>>(
    u: &Uklad,
    app: &Path,
    nazwa: &str,
    wpis: &Value,
    uv: &Path,
    python: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, bool), E> {
    let wpis_map = jako_slownik(wpis, "get").map_err(E::from)?;
    let mut kat = katalog_dla(u, nazwa, wpis, python).map_err(E::from)?;
    if gotowy(&kat, wpis, python).map_err(E::from)? {
        let spis = wpis_spisu(nazwa, wpis, &kat).map_err(E::from)?;
        return Ok((spis, false));
    }
    let lock_val = element_klucz(wpis, "lock").map_err(E::from)?;
    let lock_tekst = tekst_wartosci(&lock_val);
    let app_path = system::pathlib(app.as_os_str());
    let lock = system::pathlib(app_path.join(lock_tekst.as_str()).as_os_str());
    if !lock.is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Venv,
            format!("venv {nazwa}: brak locka {} w kodzie Jarva", sciezka_tekst(&lock)),
        )));
    }
    let suma = sha256_z_przerwaniem(&lock, &mut *przerwanie).map_err(E::from)?;
    let manifest_sha = element_klucz(wpis, "sha256").map_err(E::from)?;
    if !wartosci_rowne(&Value::String(suma.clone()), &manifest_sha) {
        let manifest_sha_tekst = match &manifest_sha {
            Value::String(s) => pierwsze_znaki(s, 12),
            inne => {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not subscriptable", typ_pythona(inne)),
                )));
            }
        };
        return Err(E::from(Blad::komunikat(
            Rodzaj::Venv,
            format!(
                "venv {nazwa}: lock {lock_tekst} ma sumę {}…, a manifest {manifest_sha_tekst}…. Lock zmieniono bez \
                 `python scripts/natywne.py generuj`: nie instaluję go.",
                pierwsze_znaki(&suma, 12)
            ),
        )));
    }
    let python_path = system::pathlib(python.as_os_str());
    let uv_path = system::pathlib(uv.as_os_str());
    let python_ok = python_path.is_file();
    let uv_ok = uv_path.is_file();
    if !python_ok || !uv_ok {
        let brak = if !python_ok {
            sciezka_tekst(python)
        } else {
            sciezka_tekst(uv)
        };
        return Err(E::from(Blad::komunikat(
            Rodzaj::Venv,
            format!("venv {nazwa}: brak {brak} (krok narzędzi się nie wykonał)"),
        )));
    }
    let sciezka_zamka = system::pathlib(u.stan.join(ZAMEK).as_os_str());
    let zamek = przenosne::Zamek::new(&sciezka_zamka, true);
    let blokada = zamek.zajmij(&mut *przerwanie).map_err(E::from)?;
    kat = katalog_dla(u, nazwa, wpis, python).map_err(E::from)?;
    if gotowy(&kat, wpis, python).map_err(E::from)? {
        let spis = wpis_spisu(nazwa, wpis, &kat).map_err(E::from)?;
        return Ok((spis, false));
    }
    let baza = katalog(u, nazwa, wpis).map_err(E::from)?;
    if kat != baza {
        let kat_nazwa = system::nazwa(&kat).to_string_lossy();
        log(&format!(
            "venv {nazwa}: ten lock jest już gotowy na innym Pythonie, więc ten powstaje obok ({kat_nazwa}); \
             tamten zostaje dla działającej wersji"
        ))?;
    }
    if kat.exists() {
        log(&format!("venv {nazwa}: resztka przerwanej instalacji, buduję od nowa"))?;
        if let Err(blad) = usun_z_przerwaniem(&kat, &mut *przerwanie) {
            if let Some(opis) = oserror_tekst(&blad) {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::Venv,
                    format!(
                        "nie usunę {} ({opis}): zamknij programy, które z niego korzystają (np. jarvo down), \
                         i uruchom instalację jeszcze raz",
                        sciezka_tekst(&kat)
                    ),
                )));
            }
            return Err(E::from(blad));
        }
    }
    let rodzic = rodzic_pathlib(&kat);
    fs::create_dir_all(&rodzic).map_err(|e| E::from(Blad::systemu(e, &rodzic)))?;
    let python_norm = sciezka_tekst(&python_path);
    let env = env_uv_dla(u, &python_norm).map_err(E::from)?;
    let paczek = wpis_map
        .get("paczek")
        .map(tekst_wartosci)
        .unwrap_or_else(|| "?".to_owned());
    log(&format!(
        "venv {nazwa}: Python {}, lock {lock_tekst} ({paczek} paczek, sumy sha256)",
        nazwa_rodzica_python(python)
    ))?;
    let cwd = system::pathlib(u.stan.as_os_str());
    let uv_tekst = sciezka_tekst(uv);
    let python_tekst = sciezka_tekst(python);
    let kat_tekst = sciezka_tekst(&kat);
    let argv_venv = vec![
        uv_tekst.clone(),
        "venv".to_owned(),
        "--no-config".to_owned(),
        "--python".to_owned(),
        python_tekst,
        kat_tekst.clone(),
    ];
    uruchom(&argv_venv, &env, &cwd, log, &mut *przerwanie)?;
    let py_venvu = python_venvu(&kat);
    let mut argv_pip = vec![
        uv_tekst,
        "pip".to_owned(),
        "install".to_owned(),
        "--no-config".to_owned(),
        "--python".to_owned(),
        sciezka_tekst(&py_venvu),
        "--no-deps".to_owned(),
        "--require-hashes".to_owned(),
        "--only-binary".to_owned(),
        ":all:".to_owned(),
        "--compile-bytecode".to_owned(),
    ];
    if let Some(torch) = wpis_map.get("torch_backend")
        && prawdziwa(torch)
    {
        argv_pip.push("--torch-backend".to_owned());
        argv_pip.push(tekst_wartosci(torch));
    }
    argv_pip.push("-r".to_owned());
    argv_pip.push(sciezka_tekst(&lock));
    uruchom(&argv_pip, &env, &cwd, log, &mut *przerwanie)?;
    if !py_venvu.is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Venv,
            format!(
                "venv {nazwa}: uv skończył bez błędu, ale nie ma {}",
                sciezka_tekst(&py_venvu)
            ),
        )));
    }
    let znacznik = znacznik_json(nazwa, wpis_map, python).map_err(E::from)?;
    przenosne::zapisz_atomowo(&z_lacz(&kat, ZNACZNIK), znacznik.as_bytes(), None, 20).map_err(E::from)?;
    blokada.zwolnij().map_err(E::from)?;
    log(&format!("venv {nazwa}: gotowy ({kat_tekst})"))?;
    let spis = wpis_spisu(nazwa, wpis, &kat).map_err(E::from)?;
    Ok((spis, true))
}

/// Krótka próba interpretera venvu (doctor): wyjście albo pusty napis przy błędzie.
pub fn sprawdz(
    py: &Path,
    kod: &str,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let mut cmd = Command::new(sciezka_tekst(py));
    cmd.args(["-I", "-c", kod]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    ustaw_nowa_sesje(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => return Ok(String::new()),
    };
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        zakoncz_drzewo(&mut child);
        return Ok(String::new());
    };
    let h_out = thread::spawn(move || {
        let mut r = stdout;
        let mut b = Vec::new();
        r.read_to_end(&mut b).map(|_| b)
    });
    let h_err = thread::spawn(move || {
        let mut r = stderr;
        let mut b = Vec::new();
        r.read_to_end(&mut b).map(|_| b)
    });
    let koniec = Instant::now().checked_add(limit_czasu(czas));
    let mut status = None;
    let mut przerwane = false;
    let mut blad_przerwania = None;
    let mut ostatnie_przerwanie = None;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => {
                if let Err(e) = sprawdz_przerwanie(przerwanie, &mut ostatnie_przerwanie) {
                    blad_przerwania = Some(Blad::bez_sciezki(e));
                    przerwane = true;
                    break;
                }
                if koniec.is_some_and(|k| Instant::now() >= k) {
                    przerwane = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                przerwane = true;
                break;
            }
        }
    }
    if przerwane {
        zakoncz_drzewo(&mut child);
        let _ = dolacz_ograniczone(h_out);
        let _ = dolacz_ograniczone(h_err);
        if let Some(blad) = blad_przerwania {
            return Err(blad);
        }
        return Ok(String::new());
    }
    match czekaj_na_strumienie(&h_out, &h_err, koniec, &mut *przerwanie, &mut ostatnie_przerwanie) {
        Czekanie::Gotowe => {}
        Czekanie::Przerwane(e) => {
            zakoncz_drzewo(&mut child);
            let _ = dolacz_ograniczone(h_out);
            let _ = dolacz_ograniczone(h_err);
            return Err(Blad::bez_sciezki(e));
        }
        Czekanie::PoCzasie => {
            zakoncz_drzewo(&mut child);
            let _ = dolacz_ograniczone(h_out);
            let _ = dolacz_ograniczone(h_err);
            return Ok(String::new());
        }
    }
    let wyjscie = h_out.join().ok().and_then(|r| r.ok()).unwrap_or_default();
    let _ = h_err.join();
    let Some(status) = status else {
        return Ok(String::new());
    };
    if status.code() != Some(0) {
        return Ok(String::new());
    }
    let tekst = dekoduj(&wyjscie);
    Ok(system::py_strip(&tekst).to_owned())
}

#[cfg(test)]
mod testy {
    use std::collections::{BTreeSet, HashMap};

    use serde_json::json;

    use super::*;
    use crate::manifest;
    use crate::otoczenie::slownik;
    use crate::sciezki;
    use crate::testowe::Katalog;

    fn uklad_z_root(root: &Path) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap()
    }

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn wpis_sha(sha: &str) -> Value {
        json!({"sha256": sha})
    }

    fn zbieraj(log: &mut Vec<String>, tekst: &str) -> Result<(), Blad> {
        log.push(tekst.to_owned());
        Ok(())
    }

    fn zapisz_znacznik(kat: &Path, dane: &Value) {
        fs::create_dir_all(kat).unwrap();
        fs::write(z_lacz(kat, ZNACZNIK), serde_json::to_string(dane).unwrap()).unwrap();
    }

    fn zrob_python_venvu(kat: &Path) {
        let py = python_venvu(kat);
        fs::create_dir_all(py.parent().unwrap()).unwrap();
        fs::write(py, b"atrapa").unwrap();
    }

    fn mapa(env: &Env) -> HashMap<String, String> {
        env.iter().cloned().collect()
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

    #[cfg(unix)]
    fn proces_zywy(pid: i32) -> bool {
        // SAFETY: kill z sygnałem 0 tylko sprawdza istnienie procesu.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    fn czekaj_na_smierc(pids: &[i32]) -> bool {
        let koniec = Instant::now() + Duration::from_millis(500);
        while Instant::now() < koniec {
            if pids.iter().all(|&p| !proces_zywy(p)) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        pids.iter().all(|&p| !proces_zywy(p))
    }

    #[cfg(unix)]
    fn pid_z_pliku(p: &Path) -> i32 {
        fs::read_to_string(p).unwrap().trim().parse().unwrap()
    }

    #[test]
    fn stale_i_manifest_venvy() {
        assert_eq!(ZNACZNIK, ".jarvo-venv.json");
        assert_eq!(KATALOG, "venvs");
        assert_eq!(ZAMEK, "venvy.lock");
        assert_eq!(ZAMKI_CACHE, ["venvy.lock", "hermes.lock"]);
        assert_eq!(W_PATH, ["narzedzia"]);
        assert_eq!(WZOR, "windows-x64");
        assert_eq!(WSP_VENVU, 4.5);
        assert_eq!(WSP_CACHE, 0.8);
        assert_eq!(ZMIENNE.len(), 10);
        assert_eq!(
            ZMIENNE.iter().find(|(n, _)| *n == "narzedzia"),
            Some(&("narzedzia", "JARVO_TOOLS_PYTHON"))
        );
        let repo = repo();
        let venvy = manifest::venvy(&repo).unwrap();
        let do_instalacji_: BTreeSet<String> = do_instalacji(&venvy).unwrap().into_iter().collect();
        assert_eq!(
            do_instalacji_,
            ["narzedzia", "ocr", "claude-seo"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        );
        for (nazwa, wpis) in venvy.as_object().unwrap() {
            let lock = repo.join(wpis["lock"].as_str().unwrap());
            assert_eq!(sha256(&lock).unwrap(), wpis["sha256"].as_str().unwrap(), "{nazwa}");
        }
    }

    #[test]
    fn do_instalacji_kolejnosc_i_puste_kiedy() {
        let venvy = json!({
            "a": {"kiedy": "instalacja"},
            "b": {"kiedy": "przy-uzyciu"},
            "c": {},
            "d": {"kiedy": null},
            "e": "nie",
            "f": {"kiedy": ""},
            "g": {"kiedy": "instalacja"}
        });
        assert_eq!(do_instalacji(&venvy).unwrap(), ["a", "c", "d", "f", "g"]);
    }

    #[test]
    fn katalog_python_i_bin() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let sha = "a".repeat(64);
        let wpis = wpis_sha(&sha);
        let kat = katalog(&u, "narzedzia", &wpis).unwrap();
        assert_eq!(kat, u.program.join("venvs").join("narzedzia-aaaaaaaaaaaa"));
        assert_eq!(
            python_venvu(&kat),
            kat.join(if WINDOWS { "Scripts/python.exe" } else { "bin/python" })
        );
        assert_eq!(bin_venvu(&kat), kat.join(if WINDOWS { "Scripts" } else { "bin" }));
        assert_eq!(python_venvu_dla(&kat, true), kat.join("Scripts").join("python.exe"));
        assert_eq!(python_venvu_dla(&kat, false), kat.join("bin").join("python"));
        assert_eq!(bin_venvu_dla(&kat, true), kat.join("Scripts"));
        assert_eq!(bin_venvu_dla(&kat, false), kat.join("bin"));
        let blad = katalog(&u, "x", &json!({})).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
        assert_eq!(
            katalog(&u, "x", &json!({"sha256": 1234567890123_i64})).unwrap(),
            u.program.join("venvs").join("x-123456789012")
        );
    }

    #[test]
    fn sha256_znane_wartosci_i_plik() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let t = Katalog::nowy();
        let p = t.sciezka().join("plik");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dlugi = vec![b'a'; 1000];
        fs::write(&p, &dlugi).unwrap();
        assert_eq!(sha256(&p).unwrap(), sha256_hex(&dlugi));
        let blad = sha256(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn skrot_srodowiska_jak_hermes() {
        let skrot = skrot_srodowiska("/tmp/py-a", &[""]).unwrap();
        assert_eq!(skrot.len(), 8);
        assert!(skrot.chars().all(|z| z.is_ascii_hexdigit()));
        assert_ne!(skrot_srodowiska("/tmp/py-a", &["cpu"]).unwrap(), skrot);
        #[cfg(unix)]
        assert_eq!(skrot, "30ff1e1c");
    }

    #[test]
    fn wpis_spisu_pola_i_kolejnosc() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("venvs").join("narzedzia-abc");
        let wpis = wpis_sha("0123456789abcdef");
        let spis = wpis_spisu("narzedzia", &wpis, &kat).unwrap();
        let mapa = spis.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["wersja", "katalog", "python", "bin", "env"]);
        assert_eq!(spis["wersja"], "0123456789ab");
        assert_eq!(spis["katalog"], sciezka_tekst(&kat));
        let py = sciezka_tekst(&python_venvu(&kat));
        assert_eq!(spis["python"], py);
        assert_eq!(spis["bin"], json!([sciezka_tekst(&bin_venvu(&kat))]));
        assert_eq!(spis["env"], json!({"JARVO_TOOLS_PYTHON": py.clone()}));
        let ocr = wpis_spisu("ocr", &wpis, &kat).unwrap();
        assert_eq!(ocr["env"], json!({"JARVO_OCR_PYTHON": py.clone()}));
        assert_eq!(ocr["bin"], json!([]));
        let inny = wpis_spisu("inny", &wpis, &kat).unwrap();
        assert_eq!(inny["env"], json!({}));
        let blad = wpis_spisu("x", &json!({}), &kat).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
    }

    #[test]
    fn usun_drzewo_i_brak_katalogu() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("drzewo");
        fs::create_dir_all(k.join("a").join("b")).unwrap();
        fs::write(k.join("a").join("b").join("plik"), b"x").unwrap();
        fs::write(k.join("inny"), b"y").unwrap();
        usun(&k).unwrap();
        assert!(!k.exists());
        let blad = usun(&k).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn baza_i_env_uv_jak_w_pythonie() {
        let pary = vec![
            ("HERMES_HOME".to_owned(), "/obcy".to_owned()),
            ("UV_PROJECT_ENVIRONMENT".to_owned(), "/obcy".to_owned()),
            ("UV_NATIVE_TLS".to_owned(), "1".to_owned()),
            ("UV_PYTHON".to_owned(), "obcy".to_owned()),
            ("UV_HTTP_TIMEOUT".to_owned(), "30".to_owned()),
            ("PATH".to_owned(), " \"/a b\" : relative : /a b :: /c ".to_owned()),
            ("XDG_CONFIG_HOME".to_owned(), "/stare".to_owned()),
        ];
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let env = env_uv_z_bazy(&u, "/py/python", &pary, false).unwrap();
        let m = mapa(&env);
        assert!(!m.contains_key("HERMES_HOME"));
        assert!(!m.contains_key("UV_PROJECT_ENVIRONMENT"));
        assert_eq!(m.get("UV_NATIVE_TLS").map(String::as_str), Some("1"));
        assert_eq!(m.get("UV_HTTP_TIMEOUT").map(String::as_str), Some("30"));
        assert_eq!(m.get("PATH").map(String::as_str), Some("/a b:/c"));
        assert_eq!(m.get("UV_PYTHON").map(String::as_str), Some("/py/python"));
        assert_eq!(m.get("UV_PYTHON_DOWNLOADS").map(String::as_str), Some("never"));
        assert_eq!(m.get("UV_LINK_MODE").map(String::as_str), Some("copy"));
        assert_eq!(m.get("UV_NO_SYSTEM_CONFIG").map(String::as_str), Some("1"));
        let pusty = system::pathlib(u.stan.join("bez-konfiguracji-uv").as_os_str());
        assert_eq!(
            m.get("UV_CACHE_DIR").map(String::as_str),
            Some(sciezka_tekst(&system::pathlib(u.cache.join("uv").as_os_str())).as_str())
        );
        assert_eq!(
            m.get("XDG_CONFIG_HOME").map(String::as_str),
            Some(sciezka_tekst(&pusty).as_str())
        );
        assert_eq!(
            m.get("XDG_CONFIG_DIRS").map(String::as_str),
            Some(sciezka_tekst(&pusty).as_str())
        );
        assert!(pusty.is_dir());

        let pary_w = vec![
            ("PATH".to_owned(), "C:\\bin;rel;\"C:\\bin\";C:\\x".to_owned()),
            ("uv_python".to_owned(), "obcy".to_owned()),
        ];
        let env_w = env_uv_z_bazy(&u, "C:\\py\\python.exe", &pary_w, true).unwrap();
        let mw = mapa(&env_w);
        assert_eq!(mw.get("PATH").map(String::as_str), Some("C:\\bin;C:\\x"));
        assert_eq!(
            mw.get("NoDefaultCurrentDirectoryInExePath").map(String::as_str),
            Some("1")
        );
        assert!(!mw.contains_key("uv_python"));
        assert_eq!(
            mw.get("APPDATA").map(String::as_str),
            Some(sciezka_tekst(&pusty).as_str())
        );
        assert!(!mw.contains_key("XDG_CONFIG_HOME"));

        let publiczny = env_uv(&u, Path::new("/py/python")).unwrap();
        assert_eq!(
            mapa(&publiczny).get("UV_PYTHON").map(String::as_str),
            Some("/py/python")
        );
    }

    #[test]
    fn gotowy_i_zainstalowany() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("venvs").join("narzedzia-abc");
        let sha = "a".repeat(64);
        let wpis = wpis_sha(&sha);
        assert!(!gotowy(&kat, &wpis, Path::new("/py/a")).unwrap());
        zrob_python_venvu(&kat);
        zapisz_znacznik(
            &kat,
            &json!({
                "lock_sha256": sha,
                "torch_backend": null,
                "python_bazowy": "/py/a"
            }),
        );
        assert!(gotowy(&kat, &wpis, Path::new("/py/a")).unwrap());
        assert!(!gotowy(&kat, &wpis, Path::new("/py/b")).unwrap());
        assert!(!gotowy(&kat, &wpis_sha(&"b".repeat(64)), Path::new("/py/a")).unwrap());
        assert!(zainstalowany(&kat, &wpis).unwrap());
        let wpis_cpu = json!({"sha256": sha.clone(), "torch_backend": "cpu"});
        assert!(!gotowy(&kat, &wpis_cpu, Path::new("/py/a")).unwrap());
        assert!(zainstalowany(&kat, &wpis_cpu).unwrap());
        zapisz_znacznik(
            &kat,
            &json!({
                "lock_sha256": sha.clone(),
                "torch_backend": "cpu",
                "python_bazowy": "/py/a"
            }),
        );
        assert!(gotowy(&kat, &wpis_cpu, Path::new("/py/a")).unwrap());
        fs::remove_file(python_venvu(&kat)).unwrap();
        assert!(!gotowy(&kat, &wpis_cpu, Path::new("/py/a")).unwrap());
        assert!(!zainstalowany(&kat, &wpis_cpu).unwrap());
    }

    #[test]
    fn katalog_dla_python_i_torch() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let sha = "a".repeat(64);
        let wpis = wpis_sha(&sha);
        let py_a = t.sciezka().join("py-a").join("python.exe");
        let py_b = t.sciezka().join("py-b").join("python.exe");
        let baza = katalog(&u, "narzedzia", &wpis).unwrap();
        assert_eq!(katalog_dla(&u, "narzedzia", &wpis, &py_a).unwrap(), baza);
        zrob_python_venvu(&baza);
        zapisz_znacznik(
            &baza,
            &json!({"lock_sha256": sha.clone(), "torch_backend": null, "python_bazowy": sciezka_tekst(&py_a)}),
        );
        assert_eq!(katalog_dla(&u, "narzedzia", &wpis, &py_a).unwrap(), baza);
        let obok = katalog_dla(&u, "narzedzia", &wpis, &py_b).unwrap();
        assert_ne!(obok, baza);
        let nazwa_obok = obok.file_name().unwrap().to_string_lossy().into_owned();
        let baza_nazwa = baza.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            nazwa_obok,
            format!(
                "{baza_nazwa}-{}",
                skrot_srodowiska(&sciezka_tekst(&py_b), &[""]).unwrap()
            )
        );
        zrob_python_venvu(&obok);
        zapisz_znacznik(
            &obok,
            &json!({"lock_sha256": sha.clone(), "torch_backend": null, "python_bazowy": sciezka_tekst(&py_b)}),
        );
        assert_eq!(katalog_dla(&u, "narzedzia", &wpis, &py_b).unwrap(), obok);
        let wpis_cpu = json!({"sha256": sha.clone(), "torch_backend": "cpu"});
        let obok_cpu = katalog_dla(&u, "narzedzia", &wpis_cpu, &py_a).unwrap();
        assert_ne!(obok_cpu, baza);
        assert_eq!(
            obok_cpu.file_name().unwrap().to_string_lossy(),
            format!(
                "{baza_nazwa}-{}",
                skrot_srodowiska(&sciezka_tekst(&py_a), &["cpu"]).unwrap()
            )
        );
    }

    #[test]
    fn miejsce_z_manifestu() {
        let wpis = json!({
            "pobranie_mb": {"windows-x64": 100, "linux-x64": 150},
            "venv_mb": 400
        });
        let (venv, cache) = miejsce(&wpis, "windows-x64").unwrap();
        assert_eq!(venv, 400_000_000);
        assert!((cache - (400.0 * WSP_CACHE * 1_000_000.0) as i64).abs() <= 10);
        assert_eq!(miejsce(&wpis, "linux-x64").unwrap().0, 600_000_000);
        assert_eq!(miejsce(&wpis, "macos-arm64").unwrap().0, 600_000_000);
        assert_eq!(
            miejsce(&json!({"pobranie_mb": {"linux-x64": 100}}), "linux-x64")
                .unwrap()
                .0,
            (100.0 * WSP_VENVU * 1_000_000.0) as i64
        );
        assert_eq!(miejsce(&json!({}), "linux-x64").unwrap(), (0, 0));
        let venvy = manifest::venvy(&repo()).unwrap();
        for (nazwa, w) in venvy.as_object().unwrap() {
            for platforma in sciezki::PLATFORMY {
                let (v, c) = miejsce(w, platforma).unwrap();
                assert!(v > 100_000_000 && v < 3_000_000_000, "{nazwa} {platforma}");
                assert!(c > 0 && c < v, "{nazwa} {platforma}");
            }
        }
    }

    #[test]
    fn sprzatnij_cache_zamki_i_brak_programu() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let uv = t.sciezka().join("nie-ma-uv");
        let mut log: Vec<String> = Vec::new();
        let z1 = przenosne::Zamek::new(&system::pathlib(u.stan.join(ZAMEK).as_os_str()), false);
        let blokada = z1.zajmij(&mut || Ok(())).unwrap();
        assert!(!sprzatnij_cache(&u, &uv, &mut |t: &str| zbieraj(&mut log, t), 120.0, &mut || Ok(())).unwrap());
        assert_eq!(
            log,
            ["cache uv zostaje do następnej instalacji (drugi instalator właśnie buduje venv albo instaluje Hermesa)"]
        );
        drop(blokada);
        log.clear();
        let z2 = przenosne::Zamek::new(&system::pathlib(u.stan.join("hermes.lock").as_os_str()), false);
        let blokada = z2.zajmij(&mut || Ok(())).unwrap();
        assert!(!sprzatnij_cache(&u, &uv, &mut |t: &str| zbieraj(&mut log, t), 120.0, &mut || Ok(())).unwrap());
        assert_eq!(
            log,
            ["cache uv zostaje do następnej instalacji (drugi instalator właśnie buduje venv albo instaluje Hermesa)"]
        );
        drop(blokada);
        let z3 = przenosne::Zamek::new(&system::pathlib(u.stan.join(ZAMEK).as_os_str()), false);
        z3.zajmij(&mut || Ok(())).unwrap().zwolnij().unwrap();
        log.clear();
        assert!(!sprzatnij_cache(&u, &uv, &mut |t: &str| zbieraj(&mut log, t), 120.0, &mut || Ok(())).unwrap());
        assert!(log[0].starts_with("cache uv zostaje do następnej instalacji (uv cache clean: nie uruchomię "));
        assert!(log[0].contains("nie-ma-uv"));
    }

    #[test]
    fn sprawdz_brak_programu() {
        let t = Katalog::nowy();
        assert_eq!(
            sprawdz(&t.sciezka().join("nie-ma"), KOD_SPRAWDZENIA, 1.0, &mut || Ok(())).unwrap(),
            ""
        );
    }

    #[test]
    fn pomocnicze_napisy() {
        assert_eq!(trim_end_py("a \t\n"), "a");
        assert_eq!(usun_ansi("\x1b[31mczerwona\x1b[0m"), "czerwona");
        assert_eq!(
            bez_sekretow("https://user:haslo@example.com/x"),
            "https://***@example.com/x"
        );
        assert!(ma_postep("Downloading 12%"));
        assert!(ma_postep("1234%"));
        assert!(!ma_postep("100"));
        assert_eq!(
            powod_bledu(&["error: Hash mismatch for numpy".to_owned()]),
            "suma pliku z PyPI nie zgadza się z lockiem"
        );
        assert_eq!(
            powod_bledu(&["No matching distribution found".to_owned()]),
            "w locku nie ma gotowej paczki (koła) dla tego systemu"
        );
        assert_eq!(
            powod_bledu(&["wheel not found for platform".to_owned()]),
            "w locku nie ma gotowej paczki (koła) dla tego systemu"
        );
        assert_eq!(powod_bledu(&["błąd".to_owned()]), "uv zakończył się błędem");
    }

    #[test]
    fn czytaj_linie_universalne() {
        let (tx, rx) = mpsc::channel();
        czytaj_linie(io::Cursor::new(b"a\r\nb\rc\n\n".to_vec()), tx);
        let linie: Vec<String> = rx.iter().map(|w| String::from_utf8(w.unwrap()).unwrap()).collect();
        assert_eq!(linie, ["a", "b", "c", ""]);
    }

    #[cfg(unix)]
    #[test]
    fn sprzatnij_cache_uv_cache_clean() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let dziennik = t.sciezka().join("uv-cache.log");
        let tresc = r#"printf '%s\n' "$@" > __LOG__
printf '%s\n' "${UV_CACHE_DIR-unset}" >> __LOG__
printf '%s\n' "${UV_PYTHON-unset}" >> __LOG__
rm -rf "$UV_CACHE_DIR"
echo "Clearing cache at: $UV_CACHE_DIR"
echo "Removed 2 files (2.0MiB)"
"#
        .replace("__LOG__", &dziennik.to_string_lossy());
        let uv = skrypt(&t.sciezka().join("bin"), "uv", &tresc);
        fs::create_dir_all(u.cache.join("uv").join("archive-v0")).unwrap();
        fs::write(u.cache.join("uv").join("archive-v0").join("a.bin"), b"x").unwrap();
        let mut log: Vec<String> = Vec::new();
        assert!(sprzatnij_cache(&u, &uv, &mut |t: &str| zbieraj(&mut log, t), 120.0, &mut || Ok(())).unwrap());
        assert_eq!(log, ["cache uv: Removed 2 files (2.0MiB)"]);
        let zapisany = fs::read_to_string(&dziennik).unwrap();
        let linie: Vec<&str> = zapisany.lines().collect();
        assert_eq!(linie[..3], ["cache", "clean", "--no-config"]);
        assert_eq!(
            linie[3],
            sciezka_tekst(&system::pathlib(u.cache.join("uv").as_os_str()))
        );
        assert_eq!(linie[4], "unset");
        assert!(!u.cache.join("uv").exists());

        let blad = skrypt(
            &t.sciezka().join("bin2"),
            "uv",
            "echo 'error: cache in use' >&2\nexit 2",
        );
        log.clear();
        assert!(!sprzatnij_cache(&u, &blad, &mut |t: &str| zbieraj(&mut log, t), 120.0, &mut || Ok(())).unwrap());
        assert_eq!(
            log,
            ["cache uv zostaje do następnej instalacji (uv cache clean: kod 2, error: cache in use)"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_strumien_i_bledy() {
        let t = Katalog::nowy();
        let uv = skrypt(
            &t.sciezka().join("bin"),
            "uv",
            r#"printf 'zwykla linia\n'
printf ' + paczka\n'
printf '\033[31mczerwona\033[0m\n'
printf 'https://user:haslo@example.com/x\n'
printf '10%%\n'
printf '20%%\n'"#,
        );
        let mut log: Vec<String> = Vec::new();
        uruchom(
            &[sciezka_tekst(&uv), "pip".to_owned()],
            &Vec::new(),
            t.sciezka(),
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        assert!(log.contains(&"    zwykla linia".to_owned()));
        assert!(log.contains(&"    czerwona".to_owned()));
        assert!(log.contains(&"    https://***@example.com/x".to_owned()));
        assert!(log.contains(&"    10%".to_owned()));
        assert!(!log.iter().any(|x| x.contains("+ paczka")));
        assert!(!log.iter().any(|x| x.contains("20%")));

        let blad_uv = skrypt(
            &t.sciezka().join("bin2"),
            "uv",
            "echo 'error: Hash mismatch for `numpy`'\nexit 2",
        );
        let mut nic = |_: &str| Ok::<(), Blad>(());
        let blad = uruchom(
            &[
                sciezka_tekst(&blad_uv),
                "pip".to_owned(),
                "install".to_owned(),
                "--no-config".to_owned(),
            ],
            &Vec::new(),
            t.sciezka(),
            &mut nic,
            &mut || Ok(()),
        )
        .unwrap_err();
        let tekst = blad.to_string();
        assert!(tekst.contains("`pip install --no-config …`"), "{tekst}");
        assert!(tekst.contains("suma pliku z PyPI nie zgadza się z lockiem"), "{tekst}");
        assert!(tekst.contains("    error: Hash mismatch for `numpy`"), "{tekst}");
        let brak = uruchom(
            &[sciezka_tekst(&t.sciezka().join("nie-ma")), "x".to_owned()],
            &Vec::new(),
            t.sciezka(),
            &mut nic,
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(brak.to_string().starts_with("Nie uruchomię nie-ma: "));
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_venv_z_locka_i_drugi_przebieg() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = t.sciezka().join("app");
        let rel = "infra/python/natywne/narzedzia.lock";
        let tresc_locka =
            "numpy==2.5.4 --hash=sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n";
        let lock = app.join(rel);
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        fs::write(&lock, tresc_locka).unwrap();
        let sha = sha256_hex(tresc_locka.as_bytes());
        let wpis = json!({
            "python": "python312",
            "lock": rel,
            "sha256": sha.clone(),
            "paczek": 1,
            "kiedy": "instalacja"
        });
        let python = t.sciezka().join("py312").join("python.exe");
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        let dziennik = t.sciezka().join("uv.log");
        let fail = t.sciezka().join("fail");
        let szablon = r#"printf '%s\n' "$@" >> __LOG__
if [ "$1" = "venv" ]; then
    mkdir -p "$5/bin"
    : > "$5/bin/python"
    printf 'home = atrapa\n' > "$5/pyvenv.cfg"
elif [ "$1" = "pip" ]; then
    if [ -f __FAIL__ ]; then
        echo "error: Hash mismatch for `numpy`"
        exit 2
    fi
    echo "Installed 1 package"
fi
"#;
        let tresc = szablon
            .replace("__LOG__", &dziennik.to_string_lossy())
            .replace("__FAIL__", &fail.to_string_lossy());
        let uv = skrypt(&t.sciezka().join("bin"), "uv", &tresc);
        let mut log: Vec<String> = Vec::new();
        let (spis, zmiana) = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        assert!(zmiana);
        let kat = katalog(&u, "narzedzia", &wpis).unwrap();
        assert_eq!(spis["katalog"], sciezka_tekst(&kat));
        let py_venvu = sciezka_tekst(&python_venvu(&kat));
        assert_eq!(spis["python"], py_venvu);
        assert_eq!(spis["env"], json!({"JARVO_TOOLS_PYTHON": py_venvu}));
        assert_eq!(spis["bin"], json!([sciezka_tekst(&bin_venvu(&kat))]));
        let marker: Value = serde_json::from_str(&fs::read_to_string(z_lacz(&kat, ZNACZNIK)).unwrap()).unwrap();
        assert_eq!(marker["lock_sha256"], sha.as_str());
        assert_eq!(marker["torch_backend"], Value::Null);
        assert_eq!(marker["python_bazowy"], sciezka_tekst(&python));
        let wywolania: Vec<String> = fs::read_to_string(&dziennik)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert!(wywolania.contains(&"venv".to_owned()));
        assert!(wywolania.contains(&"--require-hashes".to_owned()));
        assert!(wywolania.contains(&"--only-binary".to_owned()));
        assert!(wywolania.contains(&"-r".to_owned()));
        assert!(!wywolania.contains(&"--torch-backend".to_owned()));
        let (spis2, zmiana2) = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(spis2, spis);
        assert!(!zmiana2);
        assert_eq!(fs::read_to_string(&dziennik).unwrap().lines().count(), wywolania.len());
        fs::remove_file(z_lacz(&kat, ZNACZNIK)).unwrap();
        fs::write(kat.join("resztka.txt"), b"x").unwrap();
        let wpis_ocr = json!({
            "python": "python312",
            "lock": rel,
            "sha256": sha.clone(),
            "paczek": 1,
            "kiedy": "instalacja",
            "torch_backend": "cpu"
        });
        let (spis_ocr, zmiana_ocr) = zainstaluj(
            &u,
            &app,
            "ocr",
            &wpis_ocr,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        assert!(zmiana_ocr);
        let ocr = katalog(&u, "ocr", &wpis_ocr).unwrap();
        assert_eq!(
            spis_ocr["env"],
            json!({"JARVO_OCR_PYTHON": sciezka_tekst(&python_venvu(&ocr))})
        );
        assert_eq!(spis_ocr["bin"], json!([]));
        let wywolania_ocr: Vec<String> = fs::read_to_string(&dziennik)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let idx = wywolania_ocr.iter().position(|x| x == "--torch-backend").unwrap();
        assert_eq!(wywolania_ocr[idx + 1], "cpu");
        let marker_ocr: Value = serde_json::from_str(&fs::read_to_string(z_lacz(&ocr, ZNACZNIK)).unwrap()).unwrap();
        assert_eq!(marker_ocr["torch_backend"], "cpu");

        fs::write(&fail, b"1").unwrap();
        let blad = zainstaluj(
            &u,
            &app,
            "claude-seo",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap_err();
        let tekst = blad.to_string();
        assert!(tekst.contains("suma pliku z PyPI nie zgadza się z lockiem"), "{tekst}");
        let claude = katalog(&u, "claude-seo", &wpis).unwrap();
        assert!(!z_lacz(&claude, ZNACZNIK).exists());

        fs::write(&lock, "numpy==9.9.9\n").unwrap();
        let blad = zainstaluj(
            &u,
            &app,
            "inna",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(blad.to_string().contains("natywne.py generuj"));
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_nowy_python_obok_i_braki() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = t.sciezka().join("app");
        let rel = "lock.txt";
        let lock = app.join(rel);
        fs::create_dir_all(&app).unwrap();
        fs::write(&lock, "x==1\n").unwrap();
        let sha = sha256_hex(b"x==1\n");
        let wpis = json!({"lock": rel, "sha256": sha.clone(), "paczek": 1});
        let stary = t.sciezka().join("py-a").join("python.exe");
        let nowy = t.sciezka().join("py-b").join("python.exe");
        for p in [&stary, &nowy] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"").unwrap();
        }
        let dziennik = t.sciezka().join("uv.log");
        let szablon = r#"printf '%s\n' "$@" >> __LOG__
if [ "$1" = "venv" ]; then
    mkdir -p "$5/bin"
    : > "$5/bin/python"
elif [ "$1" = "pip" ]; then
    echo "Installed 1 package"
fi
"#;
        let uv = skrypt(
            &t.sciezka().join("bin"),
            "uv",
            &szablon.replace("__LOG__", &dziennik.to_string_lossy()),
        );
        let mut log: Vec<String> = Vec::new();
        let (pierwszy, _) = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &stary,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        let pierwszy_kat = PathBuf::from(pierwszy["katalog"].as_str().unwrap());
        let znacznik = fs::read_to_string(z_lacz(&pierwszy_kat, ZNACZNIK)).unwrap();
        let (drugi, zmiana) = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &nowy,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap();
        assert!(zmiana);
        let drugi_kat = PathBuf::from(drugi["katalog"].as_str().unwrap());
        assert_ne!(drugi_kat, pierwszy_kat);
        assert_eq!(fs::read_to_string(z_lacz(&pierwszy_kat, ZNACZNIK)).unwrap(), znacznik);
        assert_eq!(
            drugi_kat.file_name().unwrap().to_string_lossy(),
            format!(
                "{}-{}",
                pierwszy_kat.file_name().unwrap().to_string_lossy(),
                skrot_srodowiska(&sciezka_tekst(&nowy), &[""]).unwrap()
            )
        );
        assert_eq!(
            zainstaluj(
                &u,
                &app,
                "narzedzia",
                &wpis,
                &uv,
                &nowy,
                &mut |t: &str| zbieraj(&mut log, t),
                &mut || Ok(())
            )
            .unwrap(),
            (drugi.clone(), false)
        );
        assert_eq!(
            zainstaluj(
                &u,
                &app,
                "narzedzia",
                &wpis,
                &uv,
                &stary,
                &mut |t: &str| zbieraj(&mut log, t),
                &mut || Ok(())
            )
            .unwrap(),
            (pierwszy, false)
        );

        let puste = json!({"lock": "nie-ma.lock", "sha256": sha.clone()});
        let blad = zainstaluj(
            &u,
            &app,
            "brak",
            &puste,
            &uv,
            &stary,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(blad.to_string().contains("brak locka"));
        let blad = zainstaluj(
            &u,
            &app,
            "brak",
            &wpis,
            &t.sciezka().join("nie-ma-uv"),
            &stary,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(blad.to_string().contains("krok narzędzi się nie wykonał"));
    }

    #[cfg(unix)]
    #[test]
    fn sprawdz_interpreter() {
        let t = Katalog::nowy();
        let dziennik = t.sciezka().join("args");
        let tresc = format!("printf '%s\\n' \"$@\" > '{}'\necho ' 3.12.0 '", dziennik.display());
        let py = skrypt(&t.sciezka().join("bin"), "py", &tresc);
        assert_eq!(sprawdz(&py, "kod testowy", 5.0, &mut || Ok(())).unwrap(), "3.12.0");
        let linie: Vec<String> = fs::read_to_string(&dziennik)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(linie, ["-I", "-c", "kod testowy"]);
        let zly = skrypt(&t.sciezka().join("bin2"), "py", "echo 3.12.0\nexit 2");
        assert_eq!(sprawdz(&zly, "kod", 5.0, &mut || Ok(())).unwrap(), "");
        let wolny = skrypt(&t.sciezka().join("bin3"), "py", "sleep 2\necho 3.12.0");
        assert_eq!(sprawdz(&wolny, "kod", 0.05, &mut || Ok(())).unwrap(), "");
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_zatrzymuje_dlugie_procesy() {
        let t = Katalog::nowy();
        let gotowe = |pid: PathBuf, dziecko: Option<PathBuf>| {
            move || -> io::Result<()> {
                let pid_jest = pid.is_file();
                let dziecko_jest = dziecko.as_ref().is_none_or(|p| p.is_file());
                if pid_jest && dziecko_jest {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
                } else {
                    Ok(())
                }
            }
        };
        let zywy = |pid: i32| {
            // SAFETY: kill z sygnałem 0 tylko sprawdza istnienie procesu.
            unsafe { libc::kill(pid, 0) == 0 }
        };
        let czekaj_na_koniec = |pids: &[i32]| {
            let koniec = Instant::now() + Duration::from_millis(500);
            while Instant::now() < koniec {
                if pids.iter().all(|&p| !zywy(p)) {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
            }
            pids.iter().all(|&p| !zywy(p))
        };

        let pid = t.sciezka().join("pid");
        let dziecko = t.sciezka().join("dziecko");
        let skrypt_dlugie = skrypt(
            &t.sciezka().join("bin"),
            "dlugie",
            &format!(
                "echo $$ > '{}'\nsleep 30 &\necho $! > '{}'\nprintf 'gotowe\\n'\nwait",
                pid.display(),
                dziecko.display()
            ),
        );
        let mut przerwanie = gotowe(pid.clone(), Some(dziecko.clone()));
        let poczatek = Instant::now();
        let wynik = uruchom(
            &[sciezka_tekst(&skrypt_dlugie)],
            &Vec::new(),
            t.sciezka(),
            &mut |_: &str| Ok::<(), Blad>(()),
            &mut przerwanie,
        );
        assert_eq!(
            wynik.unwrap_err().zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        let pid_glowny: i32 = fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
        let pid_dziecka: i32 = fs::read_to_string(&dziecko).unwrap().trim().parse().unwrap();
        assert!(czekaj_na_koniec(&[pid_glowny, pid_dziecka]));

        let pid_czas = t.sciezka().join("pid-czas");
        let skrypt_czas = skrypt(
            &t.sciezka().join("bin2"),
            "dlugie",
            &format!("echo $$ > '{}'\nexec sleep 30", pid_czas.display()),
        );
        let mut przerwanie = gotowe(pid_czas.clone(), None);
        let poczatek = Instant::now();
        let wynik = wywolaj(
            &[sciezka_tekst(&skrypt_czas)],
            &Vec::new(),
            t.sciezka(),
            "test",
            30,
            &mut przerwanie,
        );
        assert_eq!(
            wynik.unwrap_err().zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        let pid_czas: i32 = fs::read_to_string(&pid_czas).unwrap().trim().parse().unwrap();
        assert!(czekaj_na_koniec(&[pid_czas]));

        let pid_sprawdz = t.sciezka().join("pid-sprawdz");
        let skrypt_sprawdz = skrypt(
            &t.sciezka().join("bin3"),
            "dlugie",
            &format!("echo $$ > '{}'\nexec sleep 30", pid_sprawdz.display()),
        );
        let mut przerwanie = gotowe(pid_sprawdz.clone(), None);
        let poczatek = Instant::now();
        let wynik = sprawdz(&skrypt_sprawdz, "kod", 30.0, &mut przerwanie);
        assert_eq!(
            wynik.unwrap_err().zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        let pid_sprawdz: i32 = fs::read_to_string(&pid_sprawdz).unwrap().trim().parse().unwrap();
        assert!(czekaj_na_koniec(&[pid_sprawdz]));
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_strumienia_po_zamknieciu_potokow() {
        let t = Katalog::nowy();
        let pid = t.sciezka().join("pid");
        let skrypt_dlugie = skrypt(
            &t.sciezka().join("bin"),
            "dlugie",
            &format!("echo $$ > '{}'\nexec >/dev/null 2>&1\nsleep 30", pid.display()),
        );
        let mut przerwanie = || -> io::Result<()> {
            if pid.is_file() {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let poczatek = Instant::now();
        let blad = uruchom(
            &[sciezka_tekst(&skrypt_dlugie)],
            &Vec::new(),
            t.sciezka(),
            &mut |_: &str| Ok::<(), Blad>(()),
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        assert!(czekaj_na_smierc(&[pid_z_pliku(&pid)]));
    }

    #[cfg(unix)]
    #[test]
    fn potomek_trzymajacy_potoki_nie_blokuje_join() {
        let t = Katalog::nowy();
        let skrypt_potomka = |katalog: &Path, pid: &Path, dziecko: &Path| {
            skrypt(
                katalog,
                "potomek",
                &format!(
                    "echo $$ > '{}'\nsleep 30 &\necho $! > '{}'\necho gotowe",
                    pid.display(),
                    dziecko.display()
                ),
            )
        };

        let pid = t.sciezka().join("w-pid");
        let dziecko = t.sciezka().join("w-dziecko");
        let skrypt_w = skrypt_potomka(&t.sciezka().join("bin"), &pid, &dziecko);
        let poczatek = Instant::now();
        let blad = wywolaj(
            &[sciezka_tekst(&skrypt_w)],
            &Vec::new(),
            t.sciezka(),
            "test",
            1,
            &mut || Ok(()),
        )
        .unwrap_err();
        assert!(blad.to_string().contains("brak odpowiedzi po 1 s."), "{blad}");
        assert!(poczatek.elapsed() < Duration::from_secs(2));
        assert!(czekaj_na_smierc(&[pid_z_pliku(&pid), pid_z_pliku(&dziecko)]));

        let pid = t.sciezka().join("w-przerwanie-pid");
        let dziecko = t.sciezka().join("w-przerwanie-dziecko");
        let skrypt_w = skrypt_potomka(&t.sciezka().join("bin2"), &pid, &dziecko);
        let mut przerwanie = || -> io::Result<()> {
            if pid.is_file() && dziecko.is_file() {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let poczatek = Instant::now();
        let blad = wywolaj(
            &[sciezka_tekst(&skrypt_w)],
            &Vec::new(),
            t.sciezka(),
            "test",
            30,
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        assert!(czekaj_na_smierc(&[pid_z_pliku(&pid), pid_z_pliku(&dziecko)]));

        let dziecko = t.sciezka().join("s-dziecko");
        let skrypt_s = skrypt(
            &t.sciezka().join("bin3"),
            "potomek",
            &format!("sleep 30 &\necho $! > '{}'\necho 3.12.0", dziecko.display()),
        );
        let poczatek = Instant::now();
        assert_eq!(sprawdz(&skrypt_s, "kod", 0.2, &mut || Ok(())).unwrap(), "");
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        assert!(czekaj_na_smierc(&[pid_z_pliku(&dziecko)]));

        let dziecko = t.sciezka().join("s-przerwanie-dziecko");
        let skrypt_s = skrypt(
            &t.sciezka().join("bin4"),
            "potomek",
            &format!("sleep 30 &\necho $! > '{}'\necho 3.12.0", dziecko.display()),
        );
        let mut przerwanie = || -> io::Result<()> {
            if dziecko.is_file() {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let poczatek = Instant::now();
        let blad = sprawdz(&skrypt_s, "kod", 30.0, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(poczatek.elapsed() < Duration::from_secs(1));
        assert!(czekaj_na_smierc(&[pid_z_pliku(&dziecko)]));
    }

    #[test]
    fn przerwanie_sha256_w_trakcie_czytania() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("duzy");
        let dane = vec![b'a'; 3 * (1 << 16)];
        fs::write(&p, &dane).unwrap();
        let mut porcje = 0;
        let mut przerwanie = || -> io::Result<()> {
            porcje += 1;
            if porcje == 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let blad = sha256_z_przerwaniem(&p, &mut przerwanie).unwrap_err();
        assert_eq!(porcje, 2);
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert_eq!(sha256(&p).unwrap(), sha256_hex(&dane));
    }

    #[test]
    fn przerwanie_usuwania_drzewa() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("drzewo");
        fs::create_dir_all(k.join("a")).unwrap();
        fs::write(k.join("a").join("1"), b"1").unwrap();
        fs::write(k.join("a").join("2"), b"2").unwrap();
        fs::write(k.join("b"), b"3").unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            if wywolania == 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let blad = usun_z_przerwaniem(&k, &mut przerwanie).unwrap_err();
        assert_eq!(wywolania, 2);
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(k.exists());
        usun(&k).unwrap();
        assert!(!k.exists());
    }

    #[test]
    fn zainstaluj_przerywa_sha256() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = t.sciezka().join("app");
        let rel = "lock.txt";
        let lock = app.join(rel);
        fs::create_dir_all(&app).unwrap();
        let dane = vec![b'a'; 3 * (1 << 16)];
        fs::write(&lock, &dane).unwrap();
        let wpis = json!({"lock": rel, "sha256": sha256_hex(&dane), "paczek": 1});
        let python = t.sciezka().join("py").join("python.exe");
        let uv = t.sciezka().join("bin").join("uv");
        for p in [&python, &uv] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"").unwrap();
        }
        let mut log: Vec<String> = Vec::new();
        let mut porcje = 0;
        let mut przerwanie = || -> io::Result<()> {
            porcje += 1;
            if porcje == 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let blad = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(porcje, 2);
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
    }

    #[test]
    fn zainstaluj_przerywa_usuwanie() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = t.sciezka().join("app");
        let rel = "lock.txt";
        let lock = app.join(rel);
        fs::create_dir_all(&app).unwrap();
        let tresc = b"x==1\n";
        fs::write(&lock, tresc).unwrap();
        let wpis = json!({"lock": rel, "sha256": sha256_hex(tresc), "paczek": 1});
        let python = t.sciezka().join("py").join("python.exe");
        let uv = t.sciezka().join("bin").join("uv");
        for p in [&python, &uv] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"").unwrap();
        }
        let kat = katalog(&u, "narzedzia", &wpis).unwrap();
        fs::create_dir_all(kat.join("a")).unwrap();
        fs::write(kat.join("a").join("plik"), b"x").unwrap();
        fs::write(kat.join("inny"), b"y").unwrap();
        let mut log: Vec<String> = Vec::new();
        let mut wywolania = 0;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            if wywolania == 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let blad = zainstaluj(
            &u,
            &app,
            "narzedzia",
            &wpis,
            &uv,
            &python,
            &mut |t: &str| zbieraj(&mut log, t),
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(wywolania, 2);
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(kat.exists());
        assert!(kat.join("a").join("plik").exists());
        assert!(kat.join("inny").exists());
        let zamek = przenosne::Zamek::new(&system::pathlib(u.stan.join(ZAMEK).as_os_str()), false);
        assert!(zamek.zajmij(&mut || Ok(())).is_ok());
    }
}
