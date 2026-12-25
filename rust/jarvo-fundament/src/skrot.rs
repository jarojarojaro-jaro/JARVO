use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{Blad, system};

pub fn hex(bajty: &[u8]) -> String {
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(bajty.len() * 2);
    for &b in bajty {
        wynik.push(char::from(ZNAKI[(b >> 4) as usize]));
        wynik.push(char::from(ZNAKI[(b & 0x0f) as usize]));
    }
    wynik
}

/// Bajty z zapisu szesnastkowego; białe znaki ASCII nie liczą się.
pub fn z_hex(tekst: &str) -> Option<Vec<u8>> {
    let cyfry: Vec<u8> = tekst
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'))
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let (pary, reszta) = cyfry.as_chunks::<2>();
    reszta
        .is_empty()
        .then(|| pary.iter().map(|[a, b]| (a << 4) | b).collect())
}

pub fn sha256_hex(dane: &[u8]) -> String {
    hex(&Sha256::digest(dane))
}

pub fn sha256_pliku<E: From<Blad>>(p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<[u8; 32], E> {
    let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    let mut h = Sha256::new();
    let mut bufor = [0u8; 64 * 1024];
    loop {
        przerwanie()?;
        match plik.read(&mut bufor) {
            Ok(0) => return Ok(h.finalize().into()),
            Ok(n) => h.update(&bufor[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Blad::systemu(e, p).into()),
        }
    }
}

pub fn plik_hex(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    sha256_pliku(p, &mut || super::sprawdz_przerwanie(przerwanie)).map(|s| hex(&s))
}

pub fn skrot_srodowiska(python: &str, reszta: &[impl AsRef<str>]) -> Result<String, Blad> {
    let pelna = system::abspath(python.as_ref()).map_err(Blad::bez_sciezki)?;
    let mut h = Sha256::new();
    h.update(system::normcase(pelna.as_os_str()).to_string_lossy().as_bytes());
    for element in reszta {
        h.update([0]);
        h.update(element.as_ref().as_bytes());
    }
    Ok(hex(&h.finalize()[..4]))
}
