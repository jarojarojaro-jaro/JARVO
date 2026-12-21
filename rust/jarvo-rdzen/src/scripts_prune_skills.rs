//! Usuwa z profilu skille zarządzane przez repo, których nie ma już w buildzie.
//!
//! Skill jest „zarządzany”, gdy ma `.vendored.json` (skill zewnętrzny) albo `metadata.jarvo` we frontmatterze
//! (skill własny floty). Skille utworzone przez agenta (bez tych znaczników) i skille wbudowane Hermesa
//! nie są ruszane. Aktualizacja dystrybucji Hermesa scala katalogi, ale nie kasuje usuniętych skilli,
//! a ten skrypt domyka tę lukę.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::sciezka::zlacz;
use crate::przenosne;
use crate::system;

/// Wyjście polecenia: tekst i czy trafia na błąd standardowy (`print(..., file=sys.stderr)`).
pub type Wypisz<'a, E> = dyn FnMut(&str, bool) -> Result<(), E> + 'a;

/// Sprawdzenie sygnału Pythona (`py.check_signals`): Ctrl+C daje `KeyboardInterrupt`.
pub type Przerwanie<'a, E> = dyn FnMut() -> Result<(), E> + 'a;

/// Skill zarządzany przez repo: `.vendored.json` albo `metadata.jarvo` (dawniej `tars`) we frontmatterze.
pub fn managed(skill_dir: &Path) -> Result<bool, Blad> {
    let skill_dir = system::pathlib(skill_dir.as_os_str());
    if zlacz(&skill_dir, ".vendored.json").exists() {
        return Ok(true);
    }
    let plik = zlacz(&skill_dir, "SKILL.md");
    // Jedna próba odczytu jak `Path.read_text` w oryginale.
    let dane = przenosne::czytaj(&plik, 1)?;
    let zdekodowany = match String::from_utf8(dane) {
        Ok(tekst) => tekst,
        Err(blad) => dekoduj_utf8_ignoruj(blad.as_bytes()),
    };
    let tekst = przenosne::nowe_linie(&zdekodowany);
    let head = if tekst.starts_with("---") {
        tekst.split("\n---").next().unwrap_or_default()
    } else {
        ""
    };
    Ok(["\n  jarvo:", "\njarvo:", "\n  tars:", "\ntars:"]
        .iter()
        .any(|znacznik| head.contains(znacznik)))
}

/// Tekst jak `bytes.decode("utf-8", errors="ignore")`: błędne bajty są pomijane.
fn dekoduj_utf8_ignoruj(dane: &[u8]) -> String {
    let mut wynik = String::with_capacity(dane.len());
    let mut reszta = dane;
    loop {
        match std::str::from_utf8(reszta) {
            Ok(tekst) => {
                wynik.push_str(tekst);
                return wynik;
            }
            Err(blad) => {
                let poprawna = blad.valid_up_to();
                wynik.push_str(std::str::from_utf8(&reszta[..poprawna]).unwrap_or_default());
                match blad.error_len() {
                    Some(dlugosc) => reszta = &reszta[poprawna + dlugosc..],
                    None => return wynik,
                }
            }
        }
    }
}

/// Polecenie `prune_skills <build/profiles/x/skills> <profil/skills> [--dry-run]`.
pub fn main_z_przerwaniem<E>(
    argv: &[String],
    wypisz: &mut Wypisz<'_, E>,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<i32, E>
where
    E: From<Blad>,
{
    let (build_arg, profile_arg) = match (argv.first(), argv.get(1)) {
        (Some(build), Some(profile)) => (build, profile),
        _ => {
            return Err(E::from(Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range")));
        }
    };
    let build_root = system::pathlib(Path::new(build_arg).as_os_str());
    let profile_root = system::pathlib(Path::new(profile_arg).as_os_str());
    let dry = argv.iter().any(|argument| argument == "--dry-run");
    if !profile_root.exists() {
        return Ok(0);
    }
    if !build_root.is_dir() || jest_symlinkiem(&build_root) || jest_symlinkiem(&profile_root) {
        wypisz("Pominięto porządki: brak pewnego katalogu źródła lub profilu.", true)?;
        return Ok(1);
    }
    let zrodla = spis(&build_root, przerwanie)?;
    if zrodla.is_empty() {
        return Ok(0);
    }
    let zrodla_klucze: BTreeSet<OsString> = zrodla.iter().map(|rel| klucz(rel)).collect();
    let mut relacje: Vec<PathBuf> = spis(&profile_root, przerwanie)?.into_iter().collect();
    relacje.sort_by_key(|rel| std::cmp::Reverse(glebokosc(rel)));
    let mut usun = Vec::new();
    let mut chronione = BTreeSet::new();
    for rel in relacje {
        let katalog = zlacz(&profile_root, &rel);
        let rel_klucz = klucz(&rel);
        let chroniony = if rel.as_os_str().is_empty()
            || chronione.contains(&rel_klucz)
            || zrodla_klucze.contains(&rel_klucz)
            || ukryta(&rel)
            || jest_symlinkiem(&zlacz(&katalog, "SKILL.md"))
        {
            true
        } else {
            !managed(&katalog).map_err(E::from)?
        };
        if chroniony {
            chronione.extend(przodkowie(&rel).iter().map(|przodek| klucz(przodek)));
        } else {
            usun.push(rel);
        }
    }
    let mut usuniete = Vec::new();
    for rel in &usun {
        usuniete.push(as_posix(rel));
        if dry {
            continue;
        }
        let katalog = zlacz(&profile_root, rel);
        usun_drzewo(&katalog, przerwanie)?;
    }
    if !usuniete.is_empty() {
        usuniete.sort();
        let prefiks = if dry { "[dry-run] " } else { "" };
        wypisz(
            &format!("{prefiks}usunięte skille spoza buildu: {}", usuniete.join(", ")),
            false,
        )?;
    }
    Ok(0)
}

/// Wszystkie katalogi z `SKILL.md` względem `root` (`p.parent.relative_to(root)` z `_pliki`).
fn spis<E>(root: &Path, przerwanie: &mut Przerwanie<'_, E>) -> Result<BTreeSet<PathBuf>, E>
where
    E: From<Blad>,
{
    let mut wynik = BTreeSet::new();
    zbierz(root, Path::new(""), &mut wynik, przerwanie)?;
    Ok(wynik)
}

fn zbierz<E>(
    katalog: &Path,
    rel: &Path,
    wynik: &mut BTreeSet<PathBuf>,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<(), E>
where
    E: From<Blad>,
{
    przerwanie()?;
    let wpisy = fs::read_dir(katalog).map_err(|e| E::from(Blad::systemu(e, katalog)))?;
    for wpis in wpisy {
        przerwanie()?;
        let wpis = wpis.map_err(|e| E::from(Blad::systemu(e, katalog)))?;
        let nazwa = wpis.file_name();
        let sciezka = wpis.path();
        let rel_dziecka = rel.join(&nazwa);
        if przenosne::jest_dowiazaniem(&sciezka) {
            if nazwa.as_os_str() == OsStr::new("SKILL.md") {
                wynik.insert(rel.to_path_buf());
            }
        } else if sciezka.is_dir() {
            zbierz(&sciezka, &rel_dziecka, wynik, przerwanie)?;
        } else if nazwa.as_os_str() == OsStr::new("SKILL.md") {
            wynik.insert(rel.to_path_buf());
        }
    }
    Ok(())
}

/// `Path.is_symlink()`: dowiązanie symboliczne (junction to nie symlink).
fn jest_symlinkiem(p: &Path) -> bool {
    #[cfg(windows)]
    {
        system::windows::jest_symlinkiem(p)
    }
    #[cfg(unix)]
    {
        fs::symlink_metadata(p).is_ok_and(|meta| meta.file_type().is_symlink())
    }
}

fn ukryta(rel: &Path) -> bool {
    rel.iter().any(|czesc| czesc.to_string_lossy().starts_with('.'))
}

fn glebokosc(rel: &Path) -> usize {
    rel.iter().count()
}

/// Klucz porównania relacji: na Windows jak `WindowsPath` (wielkość liter bez znaczenia), na POSIX bez zmian.
fn klucz(rel: &Path) -> OsString {
    system::normcase(rel.as_os_str())
}

/// `rel.parents`: przodkowie od najbliższego do `Path('.')` (pustej ścieżki), bez samego `rel`.
fn przodkowie(rel: &Path) -> Vec<PathBuf> {
    let czesci: Vec<&OsStr> = rel.iter().collect();
    (0..czesci.len())
        .rev()
        .map(|koniec| {
            let mut wynik = PathBuf::new();
            for czesc in &czesci[..koniec] {
                wynik.push(czesc);
            }
            wynik
        })
        .collect()
}

/// `rel.as_posix()`.
fn as_posix(rel: &Path) -> String {
    if rel.as_os_str().is_empty() {
        return ".".to_owned();
    }
    rel.iter()
        .map(|czesc| czesc.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Usuwa drzewo jak `shutil.rmtree`: bez zdejmowania ochrony plików, bez wchodzenia w dowiązania i junction.
fn usun_drzewo<E>(p: &Path, przerwanie: &mut Przerwanie<'_, E>) -> Result<(), E>
where
    E: From<Blad>,
{
    przerwanie()?;
    let p = system::pathlib(p.as_os_str());
    let meta = fs::symlink_metadata(&p).map_err(|e| E::from(Blad::systemu(e, &p)))?;
    if meta.file_type().is_symlink() {
        return Err(E::from(Blad::bez_sciezki(io::Error::other(
            "Cannot call rmtree on a symbolic link",
        ))));
    }
    if !meta.is_dir() {
        // rmtree na pliku: Python woła scandir, czyli NotADirectoryError z nazwą pliku
        return fs::read_dir(&p).map(|_| ()).map_err(|e| E::from(Blad::systemu(e, &p)));
    }
    usun_drzewo_wew(&p, przerwanie)?;
    przerwanie()?;
    fs::remove_dir(&p).map_err(|e| E::from(Blad::systemu(e, &p)))
}

fn usun_drzewo_wew<E>(p: &Path, przerwanie: &mut Przerwanie<'_, E>) -> Result<(), E>
where
    E: From<Blad>,
{
    przerwanie()?;
    let wpisy = fs::read_dir(p).map_err(|e| E::from(Blad::systemu(e, p)))?;
    let mut lista = Vec::new();
    for wpis in wpisy {
        przerwanie()?;
        let wpis = wpis.map_err(|e| E::from(Blad::systemu(e, p)))?;
        lista.push(wpis.path());
    }
    for sciezka in lista {
        przerwanie()?;
        let meta = fs::symlink_metadata(&sciezka).map_err(|e| E::from(Blad::systemu(e, &sciezka)))?;
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&sciezka) {
            przenosne::usun_dowiazanie(&sciezka).map_err(E::from)?;
        } else if meta.is_dir() {
            usun_drzewo_wew(&sciezka, przerwanie)?;
            fs::remove_dir(&sciezka).map_err(|e| E::from(Blad::systemu(e, &sciezka)))?;
        } else {
            przenosne::usun_plik(&sciezka).map_err(|e| E::from(Blad::systemu(e, &sciezka)))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    fn skill(kat: &Path, rel: &str, frontmatter: &str) {
        let katalog = kat.join(rel);
        fs::create_dir_all(&katalog).unwrap();
        fs::write(
            katalog.join("SKILL.md"),
            format!("---\nname: test\n{frontmatter}---\n\nTreść\n"),
        )
        .unwrap();
    }

    fn uruchom(argv: &[&str]) -> Result<(i32, Vec<String>, Vec<String>), Blad> {
        let argumenty: Vec<String> = argv.iter().map(|argument| (*argument).to_owned()).collect();
        let mut wyjscie = Vec::new();
        let mut bledy = Vec::new();
        let kod = {
            let mut wypisz = |tekst: &str, blad: bool| -> Result<(), Blad> {
                if blad {
                    bledy.push(tekst.to_owned());
                } else {
                    wyjscie.push(tekst.to_owned());
                }
                Ok(())
            };
            let mut przerwanie = || Ok::<(), Blad>(());
            main_z_przerwaniem(&argumenty, &mut wypisz, &mut przerwanie)?
        };
        Ok((kod, wyjscie, bledy))
    }

    #[test]
    fn managed_po_znacznikach_i_bledach_odczytu() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let zewnetrzny = baza.join("zewnetrzny");
        fs::create_dir_all(&zewnetrzny).unwrap();
        fs::write(zewnetrzny.join(".vendored.json"), b"{}").unwrap();
        assert!(managed(&zewnetrzny).unwrap());

        let wlasny = baza.join("wlasny");
        fs::create_dir_all(&wlasny).unwrap();
        fs::write(
            wlasny.join("SKILL.md"),
            b"---\r\nname: x\r\nmetadata:\r\n  jarvo:\r\n---\r\n",
        )
        .unwrap();
        assert!(managed(&wlasny).unwrap());

        let zly = baza.join("zly");
        fs::create_dir_all(&zly).unwrap();
        fs::write(zly.join("SKILL.md"), b"---\nname: \xff\nmetadata:\n  tars:\n---\n").unwrap();
        assert!(managed(&zly).unwrap());

        let poza = baza.join("poza");
        fs::create_dir_all(&poza).unwrap();
        fs::write(poza.join("SKILL.md"), b"---\nname: x\n---\nmetadata:\n  jarvo:\n").unwrap();
        assert!(!managed(&poza).unwrap());

        let brak = baza.join("brak");
        fs::create_dir_all(&brak).unwrap();
        let blad = managed(&brak).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound),
            "{blad}"
        );
    }

    #[test]
    fn main_pomija_brak_profilu_i_odrzuca_brak_zrodla() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        fs::create_dir_all(&profil).unwrap();
        skill(&profil, "stary", "metadata:\n  jarvo:\n");

        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), profil.to_str().unwrap()]).unwrap();
        assert_eq!(kod, 1);
        assert!(wyjscie.is_empty());
        assert_eq!(
            bledy,
            vec!["Pominięto porządki: brak pewnego katalogu źródła lub profilu.".to_owned()]
        );
        assert!(profil.join("stary").exists());
        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), baza.join("brak").to_str().unwrap()]).unwrap();
        assert_eq!(kod, 0);
        assert!(wyjscie.is_empty() && bledy.is_empty());
        fs::create_dir_all(&build).unwrap();
        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), profil.to_str().unwrap()]).unwrap();
        assert_eq!(kod, 0);
        assert!(wyjscie.is_empty() && bledy.is_empty());
        assert!(profil.join("stary").exists());
    }

    #[test]
    fn main_dry_run_wypisuje_posortowane_sciezki_i_chroni_korzen() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        skill(&build, "obecny", "metadata:\n  jarvo:\n");
        skill(&profil, "b/stary", "metadata:\n  jarvo:\n");
        skill(&profil, "a/nowy", "metadata:\n  jarvo:\n");
        skill(&profil, "", "metadata:\n  jarvo:\n");

        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), profil.to_str().unwrap(), "--dry-run"]).unwrap();
        assert_eq!(kod, 0);
        assert!(bledy.is_empty());
        assert_eq!(
            wyjscie,
            vec!["[dry-run] usunięte skille spoza buildu: a/nowy, b/stary".to_owned()]
        );
        assert!(profil.join("a/nowy").exists());
        assert!(profil.join("b/stary").exists());
        assert!(profil.join("SKILL.md").exists());
    }

    #[test]
    fn main_blad_skanowania_profilu_i_przerwanie_usuwania() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        skill(&build, "obecny", "metadata:\n  jarvo:\n");
        fs::write(&profil, b"plik").unwrap();
        let mut wyjscie = Vec::new();
        let argumenty = vec![build.to_str().unwrap().to_owned(), profil.to_str().unwrap().to_owned()];
        let blad = {
            let mut wypisz = |tekst: &str, _blad: bool| -> Result<(), Blad> {
                wyjscie.push(tekst.to_owned());
                Ok(())
            };
            let mut przerwanie = || Ok::<(), Blad>(());
            main_z_przerwaniem(&argumenty, &mut wypisz, &mut przerwanie).unwrap_err()
        };
        assert!(blad.zrodlo_systemu().is_some(), "{blad}");
        assert!(wyjscie.is_empty());

        let profil = baza.join("profil2");
        skill(&profil, "stary", "metadata:\n  jarvo:\n");
        let stary = profil.join("stary");
        let mut wyjscie = Vec::new();
        let argumenty = vec![build.to_str().unwrap().to_owned(), profil.to_str().unwrap().to_owned()];
        let blad = {
            let mut wypisz = |tekst: &str, _blad: bool| -> Result<(), Blad> {
                wyjscie.push(tekst.to_owned());
                Ok(())
            };
            let mut przerwanie = || -> Result<(), Blad> {
                if stary.join("SKILL.md").exists() {
                    Ok(())
                } else {
                    Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano"))
                }
            };
            main_z_przerwaniem(&argumenty, &mut wypisz, &mut przerwanie).unwrap_err()
        };
        assert_eq!(blad.to_string(), "przerwano");
        assert!(stary.exists());
        assert!(!stary.join("SKILL.md").exists());
        assert!(wyjscie.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn main_odrzuca_dowiazanie_zrodla_albo_profilu() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        skill(&build, "obecny", "metadata:\n  jarvo:\n");
        skill(&profil, "stary", "metadata:\n  jarvo:\n");
        let link_build = baza.join("link-build");
        let link_profil = baza.join("link-profil");
        symlink(&build, &link_build).unwrap();
        symlink(&profil, &link_profil).unwrap();
        for (b, p) in [
            (link_build.as_path(), profil.as_path()),
            (build.as_path(), link_profil.as_path()),
        ] {
            let (kod, wyjscie, bledy) = uruchom(&[b.to_str().unwrap(), p.to_str().unwrap()]).unwrap();
            assert_eq!(kod, 1);
            assert!(wyjscie.is_empty());
            assert_eq!(
                bledy,
                vec!["Pominięto porządki: brak pewnego katalogu źródła lub profilu.".to_owned()]
            );
        }
        assert!(profil.join("stary").exists());
    }

    #[test]
    fn klucz_relacji_jak_windows_path() {
        let rel = Path::new("A/B");
        let wynik = klucz(rel);
        #[cfg(windows)]
        assert_eq!(wynik, OsString::from("a\\b"));
        #[cfg(unix)]
        assert_eq!(wynik.as_os_str(), rel.as_os_str());
    }

    #[cfg(unix)]
    #[test]
    fn usuwanie_blad_zachowuje_prawa_pliku_i_katalogu() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let t = Katalog::nowy();
        let baza = t.sciezka();
        if fs::metadata(baza).unwrap().uid() == 0 {
            return;
        }
        let katalog = baza.join("katalog");
        let plik = katalog.join("plik.txt");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(&plik, b"tresc").unwrap();
        fs::set_permissions(&plik, fs::Permissions::from_mode(0o640)).unwrap();
        fs::set_permissions(&katalog, fs::Permissions::from_mode(0o500)).unwrap();

        let mut przerwanie = || Ok::<(), Blad>(());
        let blad = usun_drzewo(&katalog, &mut przerwanie).unwrap_err();
        assert!(blad.zrodlo_systemu().is_some(), "{blad}");

        let tryb_pliku = fs::metadata(&plik).unwrap().permissions().mode() & 0o777;
        let tryb_katalogu = fs::metadata(&katalog).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(&katalog, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(tryb_pliku, 0o640);
        assert_eq!(tryb_katalogu, 0o500);
        assert!(plik.exists());
    }

    #[cfg(unix)]
    #[test]
    fn usuwanie_bledu_nie_zmienia_praw_celu_dowiazania() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

        let t = Katalog::nowy();
        let baza = t.sciezka();
        if fs::metadata(baza).unwrap().uid() == 0 {
            return;
        }
        let cel = baza.join("cel.txt");
        fs::write(&cel, b"cel").unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o640)).unwrap();
        let katalog = baza.join("katalog");
        fs::create_dir(&katalog).unwrap();
        symlink(&cel, katalog.join("link")).unwrap();
        fs::set_permissions(&katalog, fs::Permissions::from_mode(0o500)).unwrap();

        let mut przerwanie = || Ok::<(), Blad>(());
        let blad = usun_drzewo(&katalog, &mut przerwanie).unwrap_err();
        assert!(blad.zrodlo_systemu().is_some(), "{blad}");

        let tryb_celu = fs::metadata(&cel).unwrap().permissions().mode() & 0o777;
        let tryb_katalogu = fs::metadata(&katalog).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(&katalog, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(tryb_celu, 0o640);
        assert_eq!(tryb_katalogu, 0o500);
        assert!(fs::symlink_metadata(katalog.join("link")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn main_usuwa_skill_z_dowiazaniem_bez_ruszania_celu() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        skill(&build, "obecny", "metadata:\n  jarvo:\n");
        skill(&profil, "stary", "metadata:\n  jarvo:\n");
        let cel = baza.join("cel");
        fs::create_dir(&cel).unwrap();
        fs::write(cel.join("dane.txt"), b"dane").unwrap();
        symlink(&cel, profil.join("stary").join("dowiazanie")).unwrap();

        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), profil.to_str().unwrap()]).unwrap();
        assert_eq!(kod, 0);
        assert!(bledy.is_empty());
        assert_eq!(wyjscie, vec!["usunięte skille spoza buildu: stary".to_owned()]);
        assert!(!profil.join("stary").exists());
        assert_eq!(fs::read(cel.join("dane.txt")).unwrap(), b"dane");
    }

    #[cfg(windows)]
    #[test]
    fn main_nie_usuwa_skilla_o_innej_wielkosci_liter() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let build = baza.join("build");
        let profil = baza.join("profil");
        skill(&build, "Web/Audyt", "metadata:\n  jarvo:\n");
        skill(&profil, "web/audyt", "metadata:\n  jarvo:\n");

        let (kod, wyjscie, bledy) = uruchom(&[build.to_str().unwrap(), profil.to_str().unwrap()]).unwrap();
        assert_eq!(kod, 0);
        assert!(wyjscie.is_empty() && bledy.is_empty());
        assert!(profil.join("web").join("audyt").exists());
    }
}
