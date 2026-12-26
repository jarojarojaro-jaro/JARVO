//! Pliki instalacji floty: spis treści, dowiązania, kopie z atomową podmianą, usuwanie i uprawnienia.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::skrot::{hex, sha256_pliku};
use jarvo_fundament::system;
use jarvo_fundament::{Prawa, usun_drzewo};

/// SHA-256 pliku jako małe litery hex.
pub(crate) fn skrot_pliku(plik: &Path) -> Result<String, Blad> {
    let mut nic = || Ok::<(), Blad>(());
    let dane = sha256_pliku(plik, &mut nic)?;
    Ok(hex(&dane))
}

/// SHA-256 pliku albo `None`, gdy pliku nie da się odczytać (`_soul`).
pub(crate) fn skrot_albo_none(plik: &Path) -> Option<String> {
    skrot_pliku(plik).ok()
}

/// Symlink albo junction (Windows), także taki, którego cel zniknął.
pub(crate) fn link(p: &Path) -> bool {
    przenosne::jest_dowiazaniem(p)
}

fn abspath_tekst(p: &Path) -> String {
    let a = system::abspath(p.as_os_str()).unwrap_or_else(|_| p.to_path_buf());
    let a = system::normcase(a.as_os_str());
    a.to_string_lossy().into_owned()
}

/// `_klucz`: ścieżka bez `\\?\`, `normcase(abspath)`.
pub(crate) fn klucz(p: &Path) -> String {
    let mut tekst = p.to_string_lossy().into_owned();
    if let Some(reszta) = tekst.strip_prefix("\\\\?\\") {
        tekst = reszta.to_owned();
    }
    abspath_tekst(Path::new(&tekst))
}

/// `_cel_linku`: cel dowiązania jako ścieżka bezwzględna i `normcase`.
pub(crate) fn cel_linku(p: &Path) -> String {
    let cel = match fs::read_link(p) {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let pelna = if cel.is_absolute() {
        cel
    } else if let Some(rodzic) = p.parent() {
        rodzic.join(&cel)
    } else {
        cel
    };
    klucz_sciezki(&pelna)
}

fn klucz_sciezki(p: &Path) -> String {
    let a = system::abspath(p.as_os_str()).unwrap_or_else(|_| p.to_path_buf());
    let a = system::normcase(a.as_os_str());
    let mut tekst = a.to_string_lossy().into_owned();
    if let Some(reszta) = tekst.strip_prefix("\\\\?\\") {
        tekst = reszta.to_owned();
    }
    tekst
}

/// `spis`: treść drzewa `{ścieżka względna z "/": "f:<sha256>" | "l:<cel>"}`, bez wchodzenia w dowiązania
/// i bez katalogów `pomin`.
pub(crate) fn spis(korzen: &Path) -> Result<BTreeMap<String, String>, Blad> {
    spis_z_pominem(korzen, &["__pycache__"])
}

pub(crate) fn spis_z_pominem(korzen: &Path, pomin: &[&str]) -> Result<BTreeMap<String, String>, Blad> {
    let mut wynik = BTreeMap::new();
    if link(korzen) {
        wynik.insert(String::new(), format!("l:{}", cel_linku(korzen)));
        return Ok(wynik);
    }
    if korzen.is_file() {
        wynik.insert(String::new(), format!("f:{}", skrot_pliku(korzen)?));
        return Ok(wynik);
    }
    if korzen.is_dir() {
        idz(korzen, "", pomin, &mut wynik)?;
    }
    Ok(wynik)
}

fn idz(katalog: &Path, rel: &str, pomin: &[&str], wynik: &mut BTreeMap<String, String>) -> Result<(), Blad> {
    let czytanie = match fs::read_dir(katalog) {
        Ok(c) => c,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(());
        }
        Err(e) => return Err(Blad::systemu(e, katalog)),
    };
    let mut wpisy: Vec<(OsString, PathBuf)> = Vec::new();
    for wpis in czytanie {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        wpisy.push((wpis.file_name(), wpis.path()));
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa_os, p) in wpisy {
        let nazwa = nazwa_os.to_string_lossy().into_owned();
        let r = format!("{rel}{nazwa}");
        if link(&p) {
            wynik.insert(r, format!("l:{}", cel_linku(&p)));
        } else if p.is_dir() {
            if !pomin.contains(&nazwa.as_str()) {
                idz(&p, &format!("{r}/"), pomin, wynik)?;
            }
        } else if p.is_file() {
            wynik.insert(r, format!("f:{}", skrot_pliku(&p)?));
        }
    }
    Ok(())
}

/// `usun`: plik, katalog albo samo dowiązanie, bez wchodzenia w cel.
pub(crate) fn usun(p: &Path) -> Result<(), Blad> {
    if link(p) {
        return przenosne::usun_dowiazanie(p);
    }
    if p.is_dir() {
        let mut nic = || Ok::<(), Blad>(());
        return usun_drzewo::<Blad>(p, Prawa::Archiwum, &mut nic);
    }
    if p.exists() {
        fs::remove_file(p).map_err(|e| Blad::systemu(e, p))?;
    }
    Ok(())
}

/// `_zmien_nazwe`: `os.replace` z ponawianiem na Windows, komunikat jak w instalatorze.
pub(crate) fn zmien_nazwe(z: &Path, cel: &Path) -> Result<(), Blad> {
    for i in 0..40 {
        match przenosne::zamien(z, cel) {
            Ok(()) => return Ok(()),
            Err(e) if WINDOWS && e.kind() == std::io::ErrorKind::PermissionDenied && i < 39 => {
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => {
                let nazwa = cel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let opis = Blad::systemu(e, z).to_string();
                return Err(Blad::komunikat(
                    Rodzaj::Flota,
                    format!(
                        "Nie mogę zmienić nazwy {} na {nazwa}: {opis}. Zatrzymaj panel i bramę (jarvo down) \
                         i uruchom instalację floty jeszcze raz.",
                        z.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn z_koncowka(p: &Path, koncowka: &str) -> PathBuf {
    let mut nazwa = p.file_name().map(OsString::from).unwrap_or_default();
    nazwa.push(koncowka);
    p.with_file_name(nazwa)
}

/// `podmien_katalog`: kopia `zrodlo` w miejsce `cel` przez `.new`/`.old` i dwie zmiany nazwy.
pub(crate) fn podmien_katalog(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let nowy = z_koncowka(cel, ".new");
    let stary = z_koncowka(cel, ".old");
    for resztka in [&nowy, &stary] {
        if resztka.exists() || link(resztka) {
            usun(resztka)?;
        }
    }
    kopiuj_drzewo(zrodlo, &nowy)?;
    if cel.exists() || link(cel) {
        zmien_nazwe(cel, &stary)?;
    }
    zmien_nazwe(&nowy, cel)?;
    let _ = usun(&stary);
    Ok(())
}

/// `shutil.copytree(..., ignore=ignore_patterns("__pycache__"))`: kopiuje treść i prawa, pomija `__pycache__`.
pub(crate) fn kopiuj_drzewo(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let meta = fs::metadata(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    if !meta.is_dir() {
        return Err(Blad::komunikat(
            Rodzaj::System,
            format!("[Errno 20] Not a directory: '{}'", zrodlo.display()),
        ));
    }
    fs::create_dir_all(cel).map_err(|e| Blad::systemu(e, cel))?;
    let czytanie = fs::read_dir(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let mut wpisy: Vec<(OsString, PathBuf)> = Vec::new();
    for wpis in czytanie {
        let wpis = wpis.map_err(|e| Blad::systemu(e, zrodlo))?;
        wpisy.push((wpis.file_name(), wpis.path()));
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa_os, p) in wpisy {
        if nazwa_os == "__pycache__" {
            continue;
        }
        let dst = cel.join(&nazwa_os);
        let meta_wpisu = match fs::metadata(&p) {
            Ok(m) => m,
            Err(_) => fs::symlink_metadata(&p).map_err(|e| Blad::systemu(e, &p))?,
        };
        if meta_wpisu.is_dir() {
            kopiuj_drzewo(&p, &dst)?;
        } else if meta_wpisu.is_file() {
            if let Some(rodzic) = dst.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
            }
            fs::copy(&p, &dst).map_err(|e| Blad::systemu(e, &p))?;
        }
    }
    let prawa = meta.permissions();
    let _ = fs::set_permissions(cel, prawa);
    Ok(())
}

/// `_kopiuj_plik`: zapis tylko przy innej treści (`przenosne.zapisz_atomowo`, plik 0600 na POSIX).
pub(crate) fn kopiuj_plik(zrodlo: &Path, cel: &Path) -> Result<bool, Blad> {
    let dane = fs::read(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    if cel.is_file()
        && let Ok(obecne) = fs::read(cel)
        && obecne == dane
    {
        return Ok(false);
    }
    przenosne::zapisz_atomowo(cel, &dane, None, 20)?;
    Ok(true)
}
