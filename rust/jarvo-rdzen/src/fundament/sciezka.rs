use std::path::{Path, PathBuf};

use crate::blad::{Blad, Rodzaj};
use crate::sciezki::WINDOWS;
use crate::system;

pub fn zlacz(p: &Path, element: &(impl AsRef<Path> + ?Sized)) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

pub fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

pub fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
pub fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
pub fn rodzic_pathlib(p: &Path) -> PathBuf {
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

/// `p.relative_to(przodek)` dla przodka leksykalnego z `(p, *p.parents)`.
pub fn wzgledna(p: &Path, przodek: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    let przodek = system::pathlib(przodek.as_os_str());
    if przodek == Path::new(".") {
        return Ok(p);
    }
    let sep = if WINDOWS { b'\\' } else { b'/' };
    let bp = system::bajty(p.as_os_str());
    let ba = system::bajty(przodek.as_os_str());
    if bp == ba {
        return Ok(PathBuf::from("."));
    }
    if bp.starts_with(ba) {
        let reszta = &bp[ba.len()..];
        if ba.last() == Some(&sep) {
            if !reszta.is_empty() {
                return Ok(PathBuf::from(system::z_bajtow(reszta.to_vec())));
            }
        } else if reszta.first() == Some(&sep) && reszta.len() > 1 {
            return Ok(PathBuf::from(system::z_bajtow(reszta[1..].to_vec())));
        }
    }
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!(
            "{} is not in the subpath of {}",
            system::repr_napisu(&tekst_sciezki(&p)),
            system::repr_napisu(&tekst_sciezki(&przodek))
        ),
    ))
}

/// `Path(p).with_name(nazwa)` z pathlib.
pub fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if nazwa_path(&p).is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst_sciezki(&p))),
        ));
    }
    if nazwa.is_empty() || nazwa.contains('/') || (WINDOWS && nazwa.contains('\\')) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid name {}", system::repr_napisu(nazwa)),
        ));
    }
    Ok(zlacz(&rodzic_pathlib(&p), nazwa))
}
