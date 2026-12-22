//! `przygotuj` i `przygotuj_manimgx`: wpisy programów floty w `<program>/bin-floty` z binarki Jarva, bez Pythona jako
//! launchera.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::programy_floty::{NA_ZYWO, WSZYSTKIE, nazwa_pliku};

use crate::METADANE;

/// Programy floty w `u.bin_floty` dla binarki Jarva `exe` i Pythona venvu narzędzi `python` (albo Python 3.13
/// w lekkiej instalacji POSIX). Zwraca nazwy zmienionych plików (pusta lista = bez zmian). `uv` jest przyjmowany
/// dla zgodności z instalatorem i nie jest używany: launcher jest natywny, bez koła i trampolin uv. `Blad` z rodzajem
/// `Programy`, gdy nie ma Pythona albo wpisu binarki.
pub fn przygotuj(
    u: &Uklad,
    exe: &Path,
    python: &Path,
    uv: Option<&Path>,
    tesseract: Option<&Path>,
) -> Result<Vec<String>, Blad> {
    let _ = uv;
    let python_norm = system::pathlib(python.as_os_str());
    if !python_norm.is_file() {
        return Err(Blad::komunikat(
            Rodzaj::Programy,
            format!(
                "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
                tekst_sciezki(&python_norm)
            ),
        ));
    }
    let exe_norm = sprawdz_exe(exe)?;
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    fs::create_dir_all(&bin_dir).map_err(|e| Blad::systemu(e, &bin_dir))?;
    #[cfg(windows)]
    let dane_exe = fs::read(&exe_norm).map_err(|e| Blad::systemu(e, &exe_norm))?;
    #[cfg(unix)]
    let exe_canon = fs::canonicalize(&exe_norm).map_err(|e| Blad::systemu(e, &exe_norm))?;
    let tesseract_norm = tesseract.map(|p| system::pathlib(p.as_os_str()));
    let ma_tesseract = tesseract_norm.as_ref().is_some_and(|p| p.is_file());
    let chce: Vec<&str> = NA_ZYWO
        .iter()
        .copied()
        .chain(ma_tesseract.then_some("tesseract"))
        .collect();
    let mut zmiany: Vec<String> = Vec::new();
    if zapisz_metadane(&bin_dir, &python_norm)? {
        zmiany.push(METADANE.to_owned());
    }
    for &nazwa in &chce {
        let plik_nazwa = nazwa_pliku(nazwa);
        let cel = system::pathlib(bin_dir.join(&plik_nazwa).as_os_str());
        #[cfg(windows)]
        let zmiana = zapisz_kopie(&cel, &dane_exe)?;
        #[cfg(unix)]
        let zmiana = zapisz_wpis_posix(&cel, &exe_canon)?;
        if zmiana {
            zmiany.push(plik_nazwa);
        }
    }
    // jarvo-klucz: program sprzed klucza z `jarvo panel klucz`, po aktualizacji zostawał z dawnej wersji
    for nazwa in WSZYSTKIE.into_iter().chain(["jarvo-klucz"]) {
        let plik_nazwa = nazwa_pliku(nazwa);
        let p = system::pathlib(bin_dir.join(&plik_nazwa).as_os_str());
        if !chce.contains(&nazwa) && istnieje(&p)? {
            przenosne::usun_plik(&p).map_err(|e| Blad::systemu(e, &p))?;
            zmiany.push(format!("-{plik_nazwa}"));
        }
    }
    #[cfg(unix)]
    {
        let stary = system::pathlib(bin_dir.join("jarvo_programy_floty.py").as_os_str());
        if istnieje(&stary)? {
            przenosne::usun_plik(&stary).map_err(|e| Blad::systemu(e, &stary))?;
            zmiany.push("-jarvo_programy_floty.py".to_owned());
        }
    }
    for z in &zmiany {
        wypisz_linie(&format!("programy floty: {z}"))?;
    }
    Ok(zmiany)
}

/// Wpis `manimgx` w katalogu `bin_floty` dla binarki Jarva `exe`: tworzy katalog, zapisuje wpis tak jak pozostałe
/// programy floty (POSIX: dowiązanie twarde albo kopia z prawem wykonywania, Windows: kopia binarki) i jest
/// idempotentne. Nie potrzebuje venvu ani Pythona; zwraca nazwę zmienionego pliku (pusta lista = bez zmian).
pub fn przygotuj_manimgx(bin_floty: &Path, exe: &Path) -> Result<Vec<String>, Blad> {
    let exe_norm = sprawdz_exe(exe)?;
    let bin_dir = system::pathlib(bin_floty.as_os_str());
    fs::create_dir_all(&bin_dir).map_err(|e| Blad::systemu(e, &bin_dir))?;
    let plik_nazwa = nazwa_pliku(crate::manimgx::NAZWA);
    let cel = system::pathlib(bin_dir.join(&plik_nazwa).as_os_str());
    #[cfg(windows)]
    let zmiana = {
        let dane_exe = fs::read(&exe_norm).map_err(|e| Blad::systemu(e, &exe_norm))?;
        zapisz_kopie(&cel, &dane_exe)?
    };
    #[cfg(unix)]
    let zmiana = {
        let exe_canon = fs::canonicalize(&exe_norm).map_err(|e| Blad::systemu(e, &exe_norm))?;
        zapisz_wpis_posix(&cel, &exe_canon)?
    };
    Ok(if zmiana { vec![plik_nazwa] } else { Vec::new() })
}

fn sprawdz_exe(exe: &Path) -> Result<PathBuf, Blad> {
    let exe_norm = system::pathlib(exe.as_os_str());
    let meta_exe = fs::metadata(&exe_norm).map_err(|e| Blad::systemu(e, &exe_norm))?;
    if !meta_exe.is_file() {
        return Err(Blad::systemu(
            io::Error::new(io::ErrorKind::InvalidInput, "to nie jest plik"),
            &exe_norm,
        ));
    }
    Ok(exe_norm)
}

fn istnieje(p: &Path) -> Result<bool, Blad> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn zapisz_metadane(bin_dir: &Path, python: &Path) -> Result<bool, Blad> {
    let mut mapa = Map::new();
    mapa.insert("python".to_owned(), Value::String(tekst_sciezki(python)));
    let mut tresc = dumps(&Value::Object(mapa), false, false, Some(2));
    tresc.push('\n');
    let cel = system::pathlib(bin_dir.join(METADANE).as_os_str());
    if let Ok(stare) = fs::read(&cel)
        && stare == tresc.as_bytes()
    {
        return Ok(false);
    }
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 20)?;
    Ok(true)
}

#[cfg(windows)]
fn zapisz_kopie(cel: &Path, dane: &[u8]) -> Result<bool, Blad> {
    if let Ok(stare) = fs::read(cel)
        && stare == dane
    {
        return Ok(false);
    }
    przenosne::zapisz_program(cel, dane, 0o755, &mut || Ok(()))?;
    Ok(true)
}

#[cfg(unix)]
fn zapisz_wpis_posix(cel: &Path, exe: &Path) -> Result<bool, Blad> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let meta_exe = fs::metadata(exe).map_err(|e| Blad::systemu(e, exe))?;
    let exe_wykonwalny = meta_exe.permissions().mode() & 0o100 != 0;
    if let Ok(meta_cel) = fs::metadata(cel)
        && meta_cel.is_file()
        && meta_cel.permissions().mode() & 0o100 != 0
    {
        if meta_cel.dev() == meta_exe.dev() && meta_cel.ino() == meta_exe.ino() {
            return Ok(false);
        }
        if let (Ok(stare), Ok(nowe)) = (fs::read(cel), fs::read(exe))
            && stare == nowe
        {
            return Ok(false);
        }
    }
    if exe_wykonwalny && sprobuj_hardlink(cel, exe)? {
        return Ok(true);
    }
    let dane = fs::read(exe).map_err(|e| Blad::systemu(e, exe))?;
    przenosne::zapisz_program(cel, &dane, 0o755, &mut || Ok(()))?;
    Ok(true)
}

#[cfg(unix)]
fn sprobuj_hardlink(cel: &Path, exe: &Path) -> Result<bool, Blad> {
    use std::sync::atomic::{AtomicU64, Ordering};

    use jarvo_fundament::sciezka::rodzic_pathlib;

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    let katalog = rodzic_pathlib(cel);
    let nazwa = cel.file_name().unwrap_or_default().to_string_lossy();
    for _ in 0..100 {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let tmp = katalog.join(format!(".{nazwa}.{}.{numer}.tmp", std::process::id()));
        match fs::hard_link(exe, &tmp) {
            Ok(()) => {
                if let Err(e) = fs::rename(&tmp, cel) {
                    let _ = fs::remove_file(&tmp);
                    return Err(Blad::systemu2(e, &tmp, cel));
                }
                return Ok(true);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Ok(false),
        }
    }
    Ok(false)
}

fn wypisz_linie(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    writeln!(wyjscie, "{tekst}")
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

#[cfg(test)]
mod testy {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use crate::testy::Katalog;

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("j");
        let p = |n: &str| root.join(n);
        Uklad::z_pol([
            root.clone(),
            p("program"),
            p("dane"),
            p("stan"),
            p("logi"),
            p("cache"),
            p("build"),
        ])
    }

    fn zapisz(p: &Path, dane: &[u8]) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, dane).unwrap();
    }

    fn exe_wykonwalny(p: &Path, dane: &[u8]) {
        zapisz(p, dane);
        #[cfg(unix)]
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn przygotuj_instaluje_wpisy_i_jest_idempotentne() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let exe = t.sciezka().join("jarvo");
        let python = t.sciezka().join("venv").join("python");
        let tess = t.sciezka().join("tess").join("tesseract");
        let dane_exe = b"binarka jarva";
        exe_wykonwalny(&exe, dane_exe);
        zapisz(&python, b"");
        zapisz(&tess, b"");
        let zmiany = przygotuj(&u, &exe, &python, None, Some(&tess)).unwrap();
        assert!(zmiany.iter().any(|z| z.as_str() == METADANE));
        for nazwa in [
            "python3",
            "jarvo-tts",
            "jarvo-stt",
            "jarvo-model",
            "jarvo-ekran",
            "tesseract",
        ] {
            let plik = u.bin_floty().join(nazwa_pliku(nazwa));
            assert!(plik.is_file(), "brak {}", plik.display());
            assert_eq!(fs::read(&plik).unwrap(), dane_exe);
            #[cfg(unix)]
            assert_ne!(fs::metadata(&plik).unwrap().permissions().mode() & 0o100, 0);
        }
        assert!(!u.bin_floty().join(nazwa_pliku(crate::manimgx::NAZWA)).exists());
        let meta = fs::read_to_string(u.bin_floty().join(METADANE)).unwrap();
        let wartosc: Value = serde_json::from_str(&meta).unwrap();
        assert_eq!(wartosc["python"], Value::String(tekst_sciezki(&python)));
        assert!(przygotuj(&u, &exe, &python, None, Some(&tess)).unwrap().is_empty());
    }

    #[test]
    fn przygotuj_brak_pythona_nie_tworzy_katalogu() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let exe = t.sciezka().join("jarvo");
        exe_wykonwalny(&exe, b"binarka");
        let brak = t.sciezka().join("nie-ma").join("python");
        let blad = przygotuj(&u, &exe, &brak, None, None).unwrap_err();
        assert_eq_komunikat(
            blad,
            &format!(
                "brak Pythona venvu narzędzi {} (krok venvów się nie wykonał)",
                tekst_sciezki(&brak)
            ),
        );
        assert!(!u.bin_floty().exists());
    }

    fn assert_eq_komunikat(blad: Blad, oczekiwany: &str) {
        match blad {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::Programy);
                assert_eq!(tekst, oczekiwany);
            }
            inny => panic!("zły błąd: {inny:?}"),
        }
    }

    #[test]
    fn przygotuj_usuwa_tesseract_i_stary_dyspozytor() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let exe = t.sciezka().join("jarvo");
        let python = t.sciezka().join("venv").join("python");
        let tess = t.sciezka().join("tess").join("tesseract");
        exe_wykonwalny(&exe, b"binarka");
        zapisz(&python, b"");
        zapisz(&tess, b"");
        przygotuj(&u, &exe, &python, None, Some(&tess)).unwrap();
        let stary = u.bin_floty().join("jarvo_programy_floty.py");
        zapisz(&stary, b"stary dyspozytor");
        let zmiany = przygotuj(&u, &exe, &python, None, None).unwrap();
        #[cfg(unix)]
        assert_eq!(
            zmiany,
            vec![
                format!("-{}", nazwa_pliku("tesseract")),
                "-jarvo_programy_floty.py".to_owned()
            ]
        );
        #[cfg(not(unix))]
        assert_eq!(zmiany, vec![format!("-{}", nazwa_pliku("tesseract"))]);
        #[cfg(unix)]
        assert!(!stary.exists());
    }

    #[cfg(unix)]
    #[test]
    fn przygotuj_kopiuje_niewykonywalna_binarke_z_prawem_wykonania() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let exe = t.sciezka().join("jarvo");
        let python = t.sciezka().join("venv").join("python");
        zapisz(&exe, b"binarka");
        zapisz(&python, b"");
        przygotuj(&u, &exe, &python, None, None).unwrap();
        let plik = u.bin_floty().join("jarvo-tts");
        assert_eq!(fs::read(&plik).unwrap(), b"binarka");
        assert_ne!(fs::metadata(&plik).unwrap().permissions().mode() & 0o100, 0);
        assert!(fs::symlink_metadata(&plik).unwrap().is_file());
    }

    #[test]
    fn przygotuj_manimgx_bez_venvu_tworzy_katalog_i_wpis() {
        let t = Katalog::nowy();
        let exe = t.sciezka().join("jarvo");
        let dane_exe = b"binarka jarva";
        exe_wykonwalny(&exe, dane_exe);
        let bin = t.sciezka().join("program").join("bin-floty");
        assert!(!bin.exists());
        let zmiany = przygotuj_manimgx(&bin, &exe).unwrap();
        assert_eq!(zmiany, vec![nazwa_pliku(crate::manimgx::NAZWA)]);
        let plik = bin.join(nazwa_pliku(crate::manimgx::NAZWA));
        assert!(plik.is_file(), "brak {}", plik.display());
        assert_eq!(fs::read(&plik).unwrap(), dane_exe);
        #[cfg(unix)]
        assert_ne!(fs::metadata(&plik).unwrap().permissions().mode() & 0o100, 0);
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 1);
    }

    #[test]
    fn przygotuj_manimgx_ponowna_instalacja_nic_nie_zmienia() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let exe = t.sciezka().join("jarvo");
        let python = t.sciezka().join("venv").join("python");
        exe_wykonwalny(&exe, b"binarka");
        zapisz(&python, b"");
        let bin = u.bin_floty();
        let plik = bin.join(nazwa_pliku(crate::manimgx::NAZWA));
        assert_eq!(
            przygotuj_manimgx(&bin, &exe).unwrap(),
            vec![nazwa_pliku(crate::manimgx::NAZWA)]
        );
        assert!(przygotuj_manimgx(&bin, &exe).unwrap().is_empty());
        assert_eq!(fs::read(&plik).unwrap(), b"binarka");
        let zmiany = przygotuj(&u, &exe, &python, None, None).unwrap();
        assert!(!zmiany.iter().any(|z| z.contains(crate::manimgx::NAZWA)));
        assert!(plik.is_file());
        assert_eq!(fs::read(&plik).unwrap(), b"binarka");
        assert!(przygotuj_manimgx(&bin, &exe).unwrap().is_empty());
    }
}
