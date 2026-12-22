//! Składa wyniki kart misji w jeden pakiet (jarvo skrypt pack).
//!
//! Zbiera `<katalog-misji>/<rola>/out/`, kopiuje do `<out>/pakiet/<rola>/`, zapisuje `MANIFEST.json`
//! i tworzy `<out>/pakiet.zip`. Logika bez Pythona; wiązanie: `rust/jarvo-py/src/profiles_pack.rs`.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz};
use jarvo_fundament::skrot::plik_hex;
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Opis modułu z `jarvo skrypt pack` (treść pomocy CLI).
pub const OPIS_MODULU: &str = "\
Składa wyniki kart misji w jeden pakiet.

    jarvo skrypt pack <katalog-misji> --out <katalog-wyjściowy> [--skip zlozenie]

Zbiera <katalog-misji>/<rola>/out/ (każda karta misji ma własny katalog roboczy), kopiuje do
<out>/pakiet/<rola>/, zapisuje MANIFEST.json (pliki, rozmiary, sha256) i tworzy <out>/pakiet.zip.
Nie zmienia treści plików. INDEX.md pisze agent (skill zlozenie-pakietu).";

/// Domyślna rola pomijana przy pakowaniu (`--skip` dopisuje kolejne role).
pub const DOMYSLNY_SKIP: &str = "zlozenie";

const PORCJA: usize = 64 * 1024;

/// Błąd `main`: błąd rdzenia albo lista błędów kopiowania drzewa (`shutil.Error`).
#[derive(Debug)]
pub enum BladPack {
    /// Błąd rdzenia (OSError, ValueError i inne).
    Rdzen(Blad),
    /// Błędy kopiowania drzewa: pary (źródło, cel, powód) jak w `shutil.Error`.
    Shutil(Vec<(String, String, String)>),
}

impl BladPack {
    /// Błąd systemu z wariantu `Rdzen` (do testów i zgodności z `Blad`).
    pub fn zrodlo_systemu(&self) -> Option<&io::Error> {
        match self {
            BladPack::Rdzen(blad) => blad.zrodlo_systemu(),
            BladPack::Shutil(_) => None,
        }
    }
}

impl From<Blad> for BladPack {
    fn from(blad: Blad) -> Self {
        BladPack::Rdzen(blad)
    }
}

enum BladDrzewa {
    Shutil(Vec<(String, String, String)>),
    OSError(Blad),
    Przerwanie(Blad),
}

/// Wynik `main`: zwykły wydruk, pomoc CLI albo błąd argumentów (oba jak `SystemExit` w argparse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    /// Tekst do `print` i kod wyjścia 0.
    Wynik(String),
    /// Treść pomocy na stdout i `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argumentów na stderr i `SystemExit(2)`.
    BladArgumentow(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opt {
    Help,
    Out,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Opcje {
    mission_dir: String,
    out: String,
    skip: Vec<String>,
}

fn pomoc(prog: &str) -> String {
    format!(
        "usage: {prog} [-h] --out OUT [--skip SKIP] mission_dir\n\n{OPIS_MODULU}\n\npositional arguments:\n  mission_dir\n\noptions:\n  -h, --help   show this help message and exit\n  --out OUT\n  --skip SKIP  role do pominięcia (domyślnie zlozenie)\n"
    )
}

fn blad_argumentu(prog: &str, komunikat: &str) -> WynikMain {
    WynikMain::BladArgumentow(format!(
        "usage: {prog} [-h] --out OUT [--skip SKIP] mission_dir\n{prog}: error: {komunikat}\n"
    ))
}

fn wyglada_na_liczbe_ujemna(arg: &str) -> bool {
    let mut znaki = arg.chars();
    if znaki.next() != Some('-') {
        return false;
    }
    let reszta = znaki.as_str();
    let reszta = reszta.strip_prefix('.').unwrap_or(reszta);
    reszta.chars().next().is_some_and(|z| z.is_ascii_digit())
}

fn wyglada_na_opcje(arg: &str) -> bool {
    arg.starts_with('-') && arg.len() > 1 && !wyglada_na_liczbe_ujemna(arg)
}

enum Dopasowanie {
    Jedno(Opt),
    Brak,
    Bledne(WynikMain),
}

fn dopasuj_dluga(nazwa: &str, caly: &str, prog: &str) -> Dopasowanie {
    const DLUGIE: [(&str, Opt); 3] = [("--help", Opt::Help), ("--out", Opt::Out), ("--skip", Opt::Skip)];
    if let Some((_, opt)) = DLUGIE.iter().find(|(n, _)| *n == nazwa) {
        return Dopasowanie::Jedno(*opt);
    }
    let pasujace: Vec<(&str, Opt)> = DLUGIE.iter().copied().filter(|(n, _)| n.starts_with(nazwa)).collect();
    match pasujace.as_slice() {
        [] => Dopasowanie::Brak,
        [(_, opt)] => Dopasowanie::Jedno(*opt),
        _ => {
            let nazwy: Vec<&str> = pasujace.iter().map(|(n, _)| *n).collect();
            Dopasowanie::Bledne(blad_argumentu(
                prog,
                &format!("ambiguous option: {caly} could match {}", nazwy.join(", ")),
            ))
        }
    }
}

fn parsuj_argumenty(argv: &[String], argv0: &str) -> Result<Opcje, WynikMain> {
    let prog = system::basename(std::ffi::OsStr::new(argv0))
        .to_string_lossy()
        .into_owned();
    let mut mission: Option<String> = None;
    let mut out: Option<String> = None;
    let mut skip = vec![DOMYSLNY_SKIP.to_owned()];
    let mut extras: Vec<String> = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if po_kresce {
            if mission.is_none() {
                mission = Some(arg.clone());
            } else {
                extras.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            if mission.is_some() {
                extras.push("--".to_owned());
            }
            po_kresce = true;
            continue;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wartosc) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (arg.as_str(), None),
            };
            let opt = match dopasuj_dluga(nazwa, arg, &prog) {
                Dopasowanie::Jedno(opt) => opt,
                Dopasowanie::Brak => {
                    extras.push(arg.clone());
                    continue;
                }
                Dopasowanie::Bledne(wynik) => return Err(wynik),
            };
            if opt == Opt::Help {
                if let Some(w) = wartosc {
                    return Err(blad_argumentu(
                        &prog,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(w)
                        ),
                    ));
                }
                return Err(WynikMain::Pomoc(pomoc(&prog)));
            }
            let wartosc = match wartosc {
                Some(w) => w.to_owned(),
                None => {
                    if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                        let nazwa = if opt == Opt::Out { "--out" } else { "--skip" };
                        return Err(blad_argumentu(
                            &prog,
                            &format!("argument {nazwa}: expected one argument"),
                        ));
                    }
                    let w = argv[i].clone();
                    i += 1;
                    w
                }
            };
            match opt {
                Opt::Out => out = Some(wartosc),
                Opt::Skip => skip.push(wartosc),
                Opt::Help => {}
            }
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 && !wyglada_na_liczbe_ujemna(arg) {
            if arg.starts_with("-h") {
                return Err(WynikMain::Pomoc(pomoc(&prog)));
            }
            extras.push(arg.clone());
            continue;
        }
        if mission.is_none() {
            mission = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
    }
    let mut brak = Vec::new();
    if mission.is_none() {
        brak.push("mission_dir");
    }
    if out.is_none() {
        brak.push("--out");
    }
    if !brak.is_empty() {
        return Err(blad_argumentu(
            &prog,
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    if !extras.is_empty() {
        return Err(blad_argumentu(
            &prog,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Opcje {
        mission_dir: mission.unwrap_or_default(),
        out: out.unwrap_or_default(),
        skip,
    })
}

/// Usuwa drzewo jak `shutil.rmtree(p, onexc=zdejmij)`: pliki tylko do odczytu też.
pub fn usun_katalog(p: &Path) -> Result<(), Blad> {
    usun_katalog_z_przerwaniem(p, &mut || Ok(()))
}

/// Jak `usun_katalog`, z przerwaniem sprawdzanym przy wpisach usuwanego drzewa.
pub fn usun_katalog_z_przerwaniem(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    jarvo_logika_instalacji::pobieracz::usun_drzewo(p, przerwanie)
}

/// SHA-256 pliku małymi literami (64 znaki hex).
pub fn sha256(path: &Path) -> Result<String, Blad> {
    sha256_z_przerwaniem(path, &mut || Ok(()))
}

/// Jak `sha256`, z przerwaniem sprawdzanym przy porcjach pliku.
pub fn sha256_z_przerwaniem(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    plik_hex(&system::pathlib(path.as_os_str()), przerwanie)
}

fn klucz_sciezki(p: &Path) -> Vec<String> {
    let tekst = tekst_sciezki(p);
    let tekst = if przenosne::WINDOWS {
        tekst.to_lowercase()
    } else {
        tekst
    };
    let sep = if przenosne::WINDOWS { '\\' } else { '/' };
    tekst.split(sep).map(str::to_owned).collect()
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if przenosne::WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst
    }
}

fn wpis_roli(missing_out: bool, files: Vec<Value>) -> Value {
    let mut rola = Map::new();
    rola.insert("missing_out".to_owned(), Value::Bool(missing_out));
    rola.insert("files".to_owned(), Value::Array(files));
    Value::Object(rola)
}

fn rglob_posortowane(katalog: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<PathBuf>, Blad> {
    let mut wynik = Vec::new();
    let mut stos = vec![system::pathlib(katalog.as_os_str())];
    while let Some(kat) = stos.pop() {
        sprawdz_przerwanie(przerwanie)?;
        let wpisy = fs::read_dir(&kat).map_err(|e| Blad::systemu(e, &kat))?;
        let mut dzieci = Vec::new();
        for wpis in wpisy {
            sprawdz_przerwanie(przerwanie)?;
            let wpis = wpis.map_err(|e| Blad::systemu(e, &kat))?;
            let p = system::pathlib(wpis.path().as_os_str());
            let meta = fs::symlink_metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
            if meta.file_type().is_dir() {
                dzieci.push(p.clone());
            }
            wynik.push(p);
        }
        stos.extend(dzieci);
    }
    wynik.sort_by_key(|p| klucz_sciezki(p));
    Ok(wynik)
}

fn sprawdz_kopiowanie(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladDrzewa> {
    sprawdz_przerwanie(przerwanie).map_err(BladDrzewa::Przerwanie)
}

#[cfg(unix)]
fn jest_fifo(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    meta.file_type().is_fifo()
}

#[cfg(not(unix))]
fn jest_fifo(_meta: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn otworz_do_czasow(p: &Path) -> io::Result<File> {
    File::open(p)
}

#[cfg(windows)]
fn otworz_do_czasow(p: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
    };
    fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
}

#[cfg(not(any(unix, windows)))]
fn otworz_do_czasow(p: &Path) -> io::Result<File> {
    File::open(p)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const ENOATTR: i32 = libc::ENODATA;
#[cfg(target_os = "macos")]
const ENOATTR: i32 = libc::ENOATTR;

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
fn kopiuj_xattr(src: &Path, dst: &Path) -> Result<(), Blad> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    fn cstring_sciezki(p: &Path) -> Result<CString, Blad> {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|_| Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EINVAL)))
    }
    fn ignorowany_lista(kod: Option<i32>) -> bool {
        matches!(kod, Some(k) if k == libc::ENOTSUP || k == ENOATTR || k == libc::EINVAL)
    }
    fn ignorowany_wpis(kod: Option<i32>) -> bool {
        matches!(
            kod,
            Some(k) if k == libc::EPERM
                || k == libc::ENOTSUP
                || k == ENOATTR
                || k == libc::EINVAL
                || k == libc::EACCES
        )
    }

    let src_c = cstring_sciezki(src)?;
    let dst_c = cstring_sciezki(dst)?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let rozmiar = {
        // SAFETY: wskaźnik na ścieżkę jest poprawny; null i zerowy rozmiar pytają tylko o długość listy.
        unsafe { libc::listxattr(src_c.as_ptr(), std::ptr::null_mut(), 0) }
    };
    #[cfg(target_os = "macos")]
    let rozmiar = {
        // SAFETY: wskaźnik na ścieżkę jest poprawny; null i zerowy rozmiar pytają tylko o długość listy.
        unsafe { libc::listxattr(src_c.as_ptr(), std::ptr::null_mut(), 0, 0) }
    };
    if rozmiar < 0 {
        let blad = io::Error::last_os_error();
        if ignorowany_lista(blad.raw_os_error()) {
            return Ok(());
        }
        return Err(Blad::systemu(blad, src));
    }
    if rozmiar == 0 {
        return Ok(());
    }
    let mut bufor: Vec<libc::c_char> = vec![0; rozmiar as usize];
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let n = {
        // SAFETY: bufor ma długość podaną funkcji i jest zapisywany tylko w tych granicach.
        unsafe { libc::listxattr(src_c.as_ptr(), bufor.as_mut_ptr(), bufor.len()) }
    };
    #[cfg(target_os = "macos")]
    let n = {
        // SAFETY: bufor ma długość podaną funkcji i jest zapisywany tylko w tych granicach.
        unsafe { libc::listxattr(src_c.as_ptr(), bufor.as_mut_ptr(), bufor.len(), 0) }
    };
    if n < 0 {
        let blad = io::Error::last_os_error();
        if ignorowany_lista(blad.raw_os_error()) {
            return Ok(());
        }
        return Err(Blad::systemu(blad, src));
    }
    let bajty: Vec<u8> = bufor[..n as usize].iter().map(|&b| b as u8).collect();
    for nazwa_bajty in bajty.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let nazwa =
            CString::new(nazwa_bajty).map_err(|_| Blad::bez_sciezki(io::Error::from_raw_os_error(libc::EINVAL)))?;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let rozm = {
            // SAFETY: nazwa atrybutu jest napisem C zakończonym zerem, a null i zerowy rozmiar pytają o długość wartości.
            unsafe { libc::getxattr(src_c.as_ptr(), nazwa.as_ptr(), std::ptr::null_mut(), 0) }
        };
        #[cfg(target_os = "macos")]
        let rozm = {
            // SAFETY: nazwa atrybutu jest napisem C zakończonym zerem, a null i zerowy rozmiar pytają o długość wartości.
            unsafe { libc::getxattr(src_c.as_ptr(), nazwa.as_ptr(), std::ptr::null_mut(), 0, 0, 0) }
        };
        if rozm < 0 {
            let blad = io::Error::last_os_error();
            if ignorowany_wpis(blad.raw_os_error()) {
                continue;
            }
            return Err(Blad::systemu(blad, src));
        }
        let mut wartosc = vec![0u8; rozm as usize];
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let pobrane = {
            // SAFETY: bufor ma długość podaną funkcji, a nazwa jest poprawnym napisem C.
            unsafe {
                libc::getxattr(
                    src_c.as_ptr(),
                    nazwa.as_ptr(),
                    wartosc.as_mut_ptr().cast(),
                    wartosc.len(),
                )
            }
        };
        #[cfg(target_os = "macos")]
        let pobrane = {
            // SAFETY: bufor ma długość podaną funkcji, a nazwa jest poprawnym napisem C.
            unsafe {
                libc::getxattr(
                    src_c.as_ptr(),
                    nazwa.as_ptr(),
                    wartosc.as_mut_ptr().cast(),
                    wartosc.len(),
                    0,
                    0,
                )
            }
        };
        if pobrane < 0 {
            let blad = io::Error::last_os_error();
            if ignorowany_wpis(blad.raw_os_error()) {
                continue;
            }
            return Err(Blad::systemu(blad, src));
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let kod = {
            // SAFETY: nazwa i wartość mają poprawne wskaźniki i podane długości.
            unsafe {
                libc::setxattr(
                    dst_c.as_ptr(),
                    nazwa.as_ptr(),
                    wartosc.as_ptr().cast(),
                    pobrane as usize,
                    0,
                )
            }
        };
        #[cfg(target_os = "macos")]
        let kod = {
            // SAFETY: nazwa i wartość mają poprawne wskaźniki i podane długości.
            unsafe {
                libc::setxattr(
                    dst_c.as_ptr(),
                    nazwa.as_ptr(),
                    wartosc.as_ptr().cast(),
                    pobrane as usize,
                    0,
                    0,
                )
            }
        };
        if kod != 0 {
            let blad = io::Error::last_os_error();
            if ignorowany_wpis(blad.raw_os_error()) {
                continue;
            }
            return Err(Blad::systemu(blad, dst));
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn kopiuj_xattr(_src: &Path, _dst: &Path) -> Result<(), Blad> {
    Ok(())
}

fn ustaw_czasy(meta: &fs::Metadata, src: &Path, dest: &Path) -> Result<(), Blad> {
    let dostep = meta.accessed().map_err(|e| Blad::systemu(e, src))?;
    let modyf = meta.modified().map_err(|e| Blad::systemu(e, src))?;
    let plik = otworz_do_czasow(dest).map_err(|e| Blad::systemu(e, dest))?;
    plik.set_times(fs::FileTimes::new().set_accessed(dostep).set_modified(modyf))
        .map_err(|e| Blad::systemu(e, dest))?;
    Ok(())
}

fn kopiuj_stat(src: &Path, dest: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladDrzewa> {
    sprawdz_kopiowanie(przerwanie)?;
    let meta = fs::metadata(src).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?;
    sprawdz_kopiowanie(przerwanie)?;
    ustaw_czasy(&meta, src, dest).map_err(BladDrzewa::OSError)?;
    sprawdz_kopiowanie(przerwanie)?;
    kopiuj_xattr(src, dest).map_err(BladDrzewa::OSError)?;
    sprawdz_kopiowanie(przerwanie)?;
    fs::set_permissions(dest, meta.permissions()).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, dest)))?;
    Ok(())
}

fn kopiuj_plik_z_przerwaniem(
    src: &Path,
    dest: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladDrzewa> {
    sprawdz_kopiowanie(przerwanie)?;
    let mut wejscie = File::open(src).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?;
    let mut wyjscie = File::create(dest).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, dest)))?;
    let mut bufor = vec![0u8; PORCJA];
    loop {
        sprawdz_kopiowanie(przerwanie)?;
        match wejscie.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => wyjscie
                .write_all(&bufor[..n])
                .map_err(|e| BladDrzewa::OSError(Blad::systemu(e, dest)))?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(BladDrzewa::OSError(Blad::systemu(e, src))),
        }
    }
    drop(wyjscie);
    drop(wejscie);
    kopiuj_stat(src, dest, przerwanie)
}

fn kopiuj_wpis(src: &Path, dest: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladDrzewa> {
    sprawdz_kopiowanie(przerwanie)?;
    let meta_l = fs::symlink_metadata(src).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?;
    let meta = if meta_l.file_type().is_symlink() {
        fs::metadata(src).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?
    } else {
        meta_l
    };
    if meta.is_dir() {
        kopiuj_drzewo(src, dest, przerwanie)
    } else if jest_fifo(&meta) {
        Err(BladDrzewa::OSError(Blad::komunikat(
            Rodzaj::System,
            format!("`{}` is a named pipe", tekst_sciezki(src)),
        )))
    } else {
        kopiuj_plik_z_przerwaniem(src, dest, przerwanie)
    }
}

fn kopiuj_drzewo(src: &Path, dest: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladDrzewa> {
    sprawdz_kopiowanie(przerwanie)?;
    let wpisy = fs::read_dir(src).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?;
    let mut lista = Vec::new();
    for wpis in wpisy {
        sprawdz_kopiowanie(przerwanie)?;
        let wpis = wpis.map_err(|e| BladDrzewa::OSError(Blad::systemu(e, src)))?;
        lista.push(system::pathlib(wpis.path().as_os_str()));
    }
    fs::create_dir(dest).map_err(|e| BladDrzewa::OSError(Blad::systemu(e, dest)))?;
    let mut bledy: Vec<(String, String, String)> = Vec::new();
    for wpis in lista {
        sprawdz_kopiowanie(przerwanie)?;
        let cel = zlacz(dest, system::nazwa(&wpis));
        match kopiuj_wpis(&wpis, &cel, przerwanie) {
            Ok(()) => {}
            Err(BladDrzewa::Przerwanie(blad)) => return Err(BladDrzewa::Przerwanie(blad)),
            Err(BladDrzewa::Shutil(wiecej)) => bledy.extend(wiecej),
            Err(BladDrzewa::OSError(blad)) => {
                bledy.push((tekst_sciezki(&wpis), tekst_sciezki(&cel), blad.to_string()));
            }
        }
    }
    match kopiuj_stat(src, dest, przerwanie) {
        Ok(()) => {}
        Err(BladDrzewa::Przerwanie(blad)) => return Err(BladDrzewa::Przerwanie(blad)),
        Err(BladDrzewa::Shutil(wiecej)) => bledy.extend(wiecej),
        Err(BladDrzewa::OSError(blad)) => {
            if !(przenosne::WINDOWS && matches!(&blad, Blad::System { .. })) {
                bledy.push((tekst_sciezki(src), tekst_sciezki(dest), blad.to_string()));
            }
        }
    }
    if bledy.is_empty() {
        Ok(())
    } else {
        Err(BladDrzewa::Shutil(bledy))
    }
}

fn tryb_zip(meta: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() { 0o444 } else { 0o644 }
    }
}

fn sekundy_unix(czas: SystemTime) -> i64 {
    match czas.duration_since(UNIX_EPOCH) {
        Ok(od) => od.as_secs() as i64,
        Err(przed) => {
            let od = przed.duration();
            let sekundy = od.as_secs() as i64;
            if od.subsec_nanos() == 0 { -sekundy } else { -sekundy - 1 }
        }
    }
}

fn data_z_czasu_lokalnego(
    rok: i64,
    miesiac: u8,
    dzien: u8,
    godzina: u8,
    minuta: u8,
    sekunda: u8,
) -> Result<DateTime, Blad> {
    if rok < 1980 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "ZIP does not support timestamps before 1980",
        ));
    }
    let rok = u16::try_from(rok).map_err(|_| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("ZIP nie obsługuje daty {rok}-{miesiac:02}-{dzien:02}"),
        )
    })?;
    DateTime::from_date_and_time(rok, miesiac, dzien, godzina, minuta, sekunda).map_err(|_| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("ZIP nie obsługuje daty {rok:04}-{miesiac:02}-{dzien:02} {godzina:02}:{minuta:02}:{sekunda:02}"),
        )
    })
}

#[cfg(unix)]
fn czas_lokalny(czas: SystemTime, sciezka: &Path) -> Result<(i64, u8, u8, u8, u8, u8), Blad> {
    let sekundy = sekundy_unix(czas) as libc::time_t;
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na czas i lokalną strukturę są poprawne, a localtime_r nie współdzieli stanu.
    if unsafe { libc::localtime_r(&sekundy, &mut tm) }.is_null() {
        return Err(Blad::systemu(io::Error::last_os_error(), sciezka));
    }
    Ok((
        tm.tm_year as i64 + 1900,
        (tm.tm_mon + 1) as u8,
        tm.tm_mday as u8,
        tm.tm_hour as u8,
        tm.tm_min as u8,
        tm.tm_sec as u8,
    ))
}

#[cfg(windows)]
fn czas_lokalny(czas: SystemTime, sciezka: &Path) -> Result<(i64, u8, u8, u8, u8, u8), Blad> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    const ROZNICA_EPOK: i64 = 11_644_473_600;
    let od_1601 = sekundy_unix(czas).saturating_add(ROZNICA_EPOK);
    if od_1601 < 0 {
        return Ok((1601, 1, 1, 0, 0, 0));
    }
    let setki = (od_1601 as u64).saturating_mul(10_000_000);
    let utc_ft = FILETIME {
        dwLowDateTime: (setki & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (setki >> 32) as u32,
    };
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut utc_st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na poprawne struktury; FileTimeToSystemTime wypełnia utc_st.
    if unsafe { FileTimeToSystemTime(&utc_ft, &mut utc_st) } == 0 {
        return Err(Blad::systemu(io::Error::last_os_error(), sciezka));
    }
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut lokalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: null oznacza bieżącą strefę czasową, a wskaźniki wejścia i wyniku są poprawne.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut lokalny) } == 0 {
        return Err(Blad::systemu(io::Error::last_os_error(), sciezka));
    }
    Ok((
        lokalny.wYear as i64,
        lokalny.wMonth as u8,
        lokalny.wDay as u8,
        lokalny.wHour as u8,
        lokalny.wMinute as u8,
        lokalny.wSecond as u8,
    ))
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny(_czas: SystemTime, sciezka: &Path) -> Result<(i64, u8, u8, u8, u8, u8), Blad> {
    Err(Blad::komunikat(
        Rodzaj::System,
        format!("nieobsługiwana platforma dla dat ZIP: {}", tekst_sciezki(sciezka)),
    ))
}

fn data_zip(meta: &fs::Metadata, sciezka: &Path) -> Result<DateTime, Blad> {
    let czas = meta.modified().map_err(|e| Blad::systemu(e, sciezka))?;
    let (rok, miesiac, dzien, godzina, minuta, sekunda) = czas_lokalny(czas, sciezka)?;
    data_z_czasu_lokalnego(rok, miesiac, dzien, godzina, minuta, sekunda)
}

fn blad_zip(e: zip::result::ZipError, sciezka: &Path) -> Blad {
    match e {
        zip::result::ZipError::Io(io) => Blad::systemu(io, sciezka),
        inne => Blad::komunikat(Rodzaj::System, inne.to_string()),
    }
}

fn zapisz_manifest(sciezka: &Path, tekst: &str) -> Result<(), Blad> {
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    let mut plik = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(sciezka)
        .map_err(|e| Blad::systemu(e, sciezka))?;
    plik.write_all(tekst.as_bytes())
        .map_err(|e| Blad::systemu(e, sciezka))?;
    Ok(())
}

fn zapisz_zip(pack: &Path, zip_sciezka: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let plik = File::create(zip_sciezka).map_err(|e| Blad::systemu(e, zip_sciezka))?;
    let mut pisarz = ZipWriter::new(plik);
    let rodzic = rodzic_pathlib(pack);
    let wynik = (|| -> Result<(), Blad> {
        for f in rglob_posortowane(pack, przerwanie)? {
            sprawdz_przerwanie(przerwanie)?;
            if !f.is_file() {
                continue;
            }
            let meta = fs::metadata(&f).map_err(|e| Blad::systemu(e, &f))?;
            let rel = wzgledna(&f, &rodzic)?;
            let nazwa = as_posix(&rel);
            let opcje = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(tryb_zip(&meta))
                .last_modified_time(data_zip(&meta, &f)?);
            pisarz.start_file(nazwa, opcje).map_err(|e| blad_zip(e, zip_sciezka))?;
            let mut wejscie = File::open(&f).map_err(|e| Blad::systemu(e, &f))?;
            let mut bufor = vec![0u8; PORCJA];
            loop {
                sprawdz_przerwanie(przerwanie)?;
                match wejscie.read(&mut bufor) {
                    Ok(0) => break,
                    Ok(n) => pisarz
                        .write_all(&bufor[..n])
                        .map_err(|e| Blad::systemu(e, zip_sciezka))?,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(Blad::systemu(e, &f)),
                }
            }
        }
        sprawdz_przerwanie(przerwanie)?;
        Ok(())
    })();
    if let Err(blad) = wynik {
        let _ = pisarz.finish();
        return Err(blad);
    }
    let plik = pisarz.finish().map_err(|e| blad_zip(e, zip_sciezka))?;
    drop(plik);
    Ok(())
}

/// `main(argv=None)`: pakuje misję i zwraca wynik CLI (pomoc albo błąd argumentów jak `SystemExit`).
pub fn main(argv: &[String], argv0: &str) -> Result<WynikMain, BladPack> {
    main_z_przerwaniem(argv, argv0, &mut || Ok(()))
}

/// Jak `main`, z przerwaniem sprawdzanym przy kopiach, sumach i zapisie zip.
pub fn main_z_przerwaniem(
    argv: &[String],
    argv0: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladPack> {
    let opcje = match parsuj_argumenty(argv, argv0) {
        Ok(opcje) => opcje,
        Err(wynik) => return Ok(wynik),
    };
    sprawdz_przerwanie(przerwanie)?;
    let mission_sciezka = Path::new(&opcje.mission_dir);
    let mission = system::realpath(mission_sciezka.as_os_str()).map_err(|e| Blad::systemu(e, mission_sciezka))?;
    let out_sciezka = Path::new(&opcje.out);
    let out = system::realpath(out_sciezka.as_os_str()).map_err(|e| Blad::systemu(e, out_sciezka))?;
    let pack = zlacz(&out, "pakiet");
    fs::create_dir_all(&pack).map_err(|e| Blad::systemu(e, &pack))?;
    let mission_name = nazwa_path(&mission);
    let rodzic_out = rodzic_pathlib(&out);
    let mut roles = Map::new();

    let mut wpisy = Vec::new();
    for wpis in fs::read_dir(&mission).map_err(|e| Blad::systemu(e, &mission))? {
        sprawdz_przerwanie(przerwanie)?;
        let wpis = wpis.map_err(|e| Blad::systemu(e, &mission))?;
        let sciezka = system::pathlib(wpis.path().as_os_str());
        if sciezka.is_dir() {
            let nazwa = nazwa_path(&sciezka);
            if !nazwa.starts_with('.') {
                wpisy.push(sciezka);
            }
        }
    }
    wpisy.sort_by_key(|p| klucz_sciezki(p));

    for role_dir in wpisy {
        sprawdz_przerwanie(przerwanie)?;
        let nazwa = nazwa_path(&role_dir);
        if opcje.skip.iter().any(|s| s == &nazwa) {
            continue;
        }
        let resolved = system::realpath(role_dir.as_os_str()).map_err(|e| Blad::systemu(e, &role_dir))?;
        if system::normcase(resolved.as_os_str()) == system::normcase(rodzic_out.as_os_str()) {
            continue;
        }
        let src = zlacz(&role_dir, "out");
        if !src.is_dir() {
            roles.insert(nazwa, wpis_roli(true, Vec::new()));
            continue;
        }
        let dest = zlacz(&pack, &nazwa);
        if dest.exists() {
            usun_katalog_z_przerwaniem(&dest, przerwanie)?;
        }
        match kopiuj_drzewo(&src, &dest, przerwanie) {
            Ok(()) => {}
            Err(BladDrzewa::Shutil(bledy)) => return Err(BladPack::Shutil(bledy)),
            Err(BladDrzewa::OSError(blad) | BladDrzewa::Przerwanie(blad)) => {
                return Err(BladPack::Rdzen(blad));
            }
        }
        let mut pliki = Vec::new();
        for f in rglob_posortowane(&dest, przerwanie)? {
            sprawdz_przerwanie(przerwanie)?;
            if f.is_file() {
                let meta = fs::metadata(&f).map_err(|e| Blad::systemu(e, &f))?;
                let rel = wzgledna(&f, &pack)?;
                let mut wpis = Map::new();
                wpis.insert("path".to_owned(), Value::String(as_posix(&rel)));
                wpis.insert("bytes".to_owned(), Value::Number(meta.len().into()));
                wpis.insert(
                    "sha256".to_owned(),
                    Value::String(sha256_z_przerwaniem(&f, przerwanie)?),
                );
                pliki.push(Value::Object(wpis));
            }
        }
        roles.insert(nazwa, wpis_roli(false, pliki));
    }

    let role_names: Vec<String> = roles.keys().cloned().collect();
    let missing: Vec<String> = roles
        .iter()
        .filter(|(_, v)| v.get("missing_out").and_then(Value::as_bool) == Some(true))
        .map(|(k, _)| k.clone())
        .collect();
    let total: usize = roles
        .values()
        .map(|v| v.get("files").and_then(Value::as_array).map_or(0, Vec::len))
        .sum();
    let mut manifest = Map::new();
    manifest.insert("mission".to_owned(), Value::String(mission_name));
    manifest.insert("roles".to_owned(), Value::Object(roles));
    let manifest_tekst = dumps(&Value::Object(manifest), false, false, Some(1));
    sprawdz_przerwanie(przerwanie)?;
    let manifest_sciezka = zlacz(&pack, "MANIFEST.json");
    zapisz_manifest(&manifest_sciezka, &manifest_tekst)?;

    let zip_sciezka = zlacz(&out, "pakiet.zip");
    zapisz_zip(&pack, &zip_sciezka, przerwanie)?;

    let mut wynik = Map::new();
    wynik.insert("pakiet".to_owned(), Value::String(as_posix(&pack)));
    wynik.insert("zip".to_owned(), Value::String(as_posix(&zip_sciezka)));
    wynik.insert("plikow".to_owned(), Value::Number((total as u64).into()));
    wynik.insert(
        "role".to_owned(),
        Value::Array(role_names.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "brak_out".to_owned(),
        Value::Array(missing.into_iter().map(Value::String).collect()),
    );
    Ok(WynikMain::Wynik(dumps(&Value::Object(wynik), false, false, Some(1))))
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::time::Duration;

    fn napisy(teksty: &[&str]) -> Vec<String> {
        teksty.iter().map(|s| (*s).to_owned()).collect()
    }

    fn czas_z_sekund(sekundy: i64) -> SystemTime {
        let od = Duration::from_secs(sekundy.unsigned_abs());
        if sekundy >= 0 { UNIX_EPOCH + od } else { UNIX_EPOCH - od }
    }

    fn ustaw_mtime(p: &Path, sekundy: i64) {
        let plik = otworz_do_czasow(p).unwrap();
        plik.set_times(fs::FileTimes::new().set_modified(czas_z_sekund(sekundy)))
            .unwrap();
    }

    fn roznica_czasow(a: SystemTime, b: SystemTime) -> Duration {
        a.duration_since(b).unwrap_or_else(|e| e.duration())
    }

    #[test]
    fn argumenty_jak_argparse() {
        let opcje = parsuj_argumenty(
            &napisy(&["misja", "--out", "o", "--skip", "a", "--skip=b"]),
            "jarvo skrypt pack",
        )
        .unwrap();
        assert_eq!(
            opcje,
            Opcje {
                mission_dir: "misja".to_owned(),
                out: "o".to_owned(),
                skip: napisy(&["zlozenie", "a", "b"]),
            }
        );
        let opcje = parsuj_argumenty(&napisy(&["misja", "--out", "-1"]), "jarvo skrypt pack").unwrap();
        assert_eq!(opcje.out, "-1");
        let opcje = parsuj_argumenty(&napisy(&["--out", "o", "--", "-misja"]), "jarvo skrypt pack").unwrap();
        assert_eq!(opcje.mission_dir, "-misja");
        assert_eq!(
            parsuj_argumenty(&[], "jarvo skrypt pack").unwrap_err(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n\
                 jarvo skrypt pack: error: the following arguments are required: mission_dir, --out\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj_argumenty(&napisy(&["misja", "--out"]), "jarvo skrypt pack").unwrap_err(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n\
                 jarvo skrypt pack: error: argument --out: expected one argument\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj_argumenty(&napisy(&["misja", "--out", "o", "--bad", "x"]), "jarvo skrypt pack").unwrap_err(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n\
                 jarvo skrypt pack: error: unrecognized arguments: --bad x\n"
                    .to_owned()
            )
        );
        let WynikMain::Pomoc(tekst) = parsuj_argumenty(&napisy(&["--help"]), "jarvo skrypt pack").unwrap_err() else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n\n"));
        assert!(tekst.contains("INDEX.md pisze agent (skill zlozenie-pakietu).\n\npositional arguments:"));
        assert!(tekst.ends_with("  --skip SKIP  role do pominięcia (domyślnie zlozenie)\n"));
    }

    #[test]
    fn sha256_pliku_i_blad() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("abc.txt");
        fs::write(&plik, b"abc").unwrap();
        assert_eq!(
            sha256(&plik).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let brak = sha256(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            brak.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn sha256_przerywane() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("dane.bin");
        fs::write(&plik, vec![7u8; PORCJA * 2]).unwrap();
        let mut zostalo = 1;
        let mut przerwanie = || {
            if zostalo == 0 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                zostalo -= 1;
                Ok(())
            }
        };
        assert!(sha256_z_przerwaniem(&plik, &mut przerwanie).is_err());
    }

    #[test]
    fn usun_katalog_i_przerwanie() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("drzewo");
        fs::create_dir_all(katalog.join("podkatalog")).unwrap();
        fs::write(katalog.join("podkatalog").join("plik.txt"), "x").unwrap();
        let mut zostalo = 2;
        let mut przerwanie = || {
            if zostalo == 0 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                zostalo -= 1;
                Ok(())
            }
        };
        assert!(usun_katalog_z_przerwaniem(&katalog, &mut przerwanie).is_err());
        assert!(katalog.is_dir());
        usun_katalog(&katalog).unwrap();
        assert!(!katalog.exists());
        let brak = usun_katalog(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            brak.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn main_pomoc_blad_i_przerwanie() {
        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        fs::create_dir_all(&mission).unwrap();
        let out = t.sciezka().join("wynik");
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
        let blad = main_z_przerwaniem(
            &napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]),
            "jarvo skrypt pack",
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(!out.exists());
        let pomoc = main(&napisy(&["--help"]), "jarvo skrypt pack").unwrap();
        assert!(matches!(pomoc, WynikMain::Pomoc(tekst) if tekst.starts_with("usage: jarvo skrypt pack")));
        let blad = main(&napisy(&["misja"]), "jarvo skrypt pack").unwrap();
        assert_eq!(
            blad,
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n\
                 jarvo skrypt pack: error: the following arguments are required: --out\n"
                    .to_owned()
            )
        );
        let brak = main(
            &napisy(&[
                t.sciezka().join("nie-ma").to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ]),
            "jarvo skrypt pack",
        )
        .unwrap_err();
        assert_eq!(
            brak.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn argumenty_po_separatorze() {
        let usage = "usage: jarvo skrypt pack [-h] --out OUT [--skip SKIP] mission_dir\n";
        let blad = parsuj_argumenty(&napisy(&["misja", "--out", "o", "--", "x"]), "jarvo skrypt pack").unwrap_err();
        assert_eq!(
            blad,
            WynikMain::BladArgumentow(format!(
                "{usage}jarvo skrypt pack: error: unrecognized arguments: -- x\n"
            ))
        );
        let blad = parsuj_argumenty(&napisy(&["misja", "--out", "o", "--"]), "jarvo skrypt pack").unwrap_err();
        assert_eq!(
            blad,
            WynikMain::BladArgumentow(format!("{usage}jarvo skrypt pack: error: unrecognized arguments: --\n"))
        );
        let blad = parsuj_argumenty(&napisy(&["--out", "o", "--", "-misja", "x"]), "jarvo skrypt pack").unwrap_err();
        assert_eq!(
            blad,
            WynikMain::BladArgumentow(format!("{usage}jarvo skrypt pack: error: unrecognized arguments: x\n"))
        );
        let opcje = parsuj_argumenty(&napisy(&["--out", "o", "--", "-misja"]), "jarvo skrypt pack").unwrap();
        assert_eq!(opcje.mission_dir, "-misja");
    }

    #[test]
    fn manifest_zapis_w_miejscu_zachowuje_tryb() {
        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        let src = mission.join("rola").join("out");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("plik.txt"), "x").unwrap();
        let out = mission.join("wynik");
        let argv = napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]);
        main(&argv, "jarvo skrypt pack").unwrap();
        let manifest = out.join("pakiet").join("MANIFEST.json");
        assert!(manifest.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o640)).unwrap();
            let ino = fs::metadata(&manifest).unwrap().ino();
            main(&argv, "jarvo skrypt pack").unwrap();
            let meta = fs::metadata(&manifest).unwrap();
            assert_eq!(meta.permissions().mode() & 0o7777, 0o640);
            assert_eq!(meta.ino(), ino);
            assert!(
                fs::read_to_string(&manifest)
                    .unwrap()
                    .contains("\"mission\": \"misja\"")
            );
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o444)).unwrap();
            // SAFETY: geteuid nie przyjmuje argumentów i nie zmienia pamięci.
            if unsafe { libc::geteuid() } != 0 {
                let blad = main(&argv, "jarvo skrypt pack").unwrap_err();
                assert_eq!(
                    blad.zrodlo_systemu().map(io::Error::kind),
                    Some(io::ErrorKind::PermissionDenied)
                );
                assert!(
                    fs::read_to_string(&manifest)
                        .unwrap()
                        .contains("\"mission\": \"misja\"")
                );
            }
        }
        #[cfg(windows)]
        {
            assert!(fs::read_to_string(&manifest).unwrap().contains("\r\n"));
            let mut prawa = fs::metadata(&manifest).unwrap().permissions();
            prawa.set_readonly(true);
            fs::set_permissions(&manifest, prawa).unwrap();
            let blad = main(&argv, "jarvo skrypt pack").unwrap_err();
            assert_eq!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::PermissionDenied)
            );
            let mut prawa = fs::metadata(&manifest).unwrap().permissions();
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "Windows: sam atrybut tylko do odczytu"
            )]
            prawa.set_readonly(false);
            fs::set_permissions(&manifest, prawa).unwrap();
        }
    }

    #[test]
    fn kopiowanie_zachowuje_metadane() {
        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        let src = mission.join("rola").join("out");
        fs::create_dir_all(&src).unwrap();
        let plik = src.join("plik.txt");
        fs::write(&plik, "treść").unwrap();
        let czas_pliku = 1_577_934_245;
        let czas_katalogu = 1_609_459_200;
        ustaw_mtime(&plik, czas_pliku);
        ustaw_mtime(&src, czas_katalogu);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plik, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let out = mission.join("wynik");
        let wynik = main(
            &napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]),
            "jarvo skrypt pack",
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Wynik(_)));
        let dest_plik = out.join("pakiet").join("rola").join("plik.txt");
        let dest_katalog = out.join("pakiet").join("rola");
        assert_eq!(fs::read_to_string(&dest_plik).unwrap(), "treść");
        assert!(
            roznica_czasow(
                fs::metadata(&dest_plik).unwrap().modified().unwrap(),
                czas_z_sekund(czas_pliku)
            ) < Duration::from_secs(1)
        );
        assert!(
            roznica_czasow(
                fs::metadata(&dest_katalog).unwrap().modified().unwrap(),
                czas_z_sekund(czas_katalogu)
            ) < Duration::from_secs(1)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&dest_plik).unwrap().permissions().mode() & 0o7777, 0o640);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    #[test]
    fn kopiowanie_zachowuje_xattr() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        let src = mission.join("rola").join("out");
        fs::create_dir_all(&src).unwrap();
        let plik = src.join("plik.txt");
        fs::write(&plik, "x").unwrap();
        let sciezka = CString::new(plik.as_os_str().as_bytes()).unwrap();
        let nazwa = CString::new("user.jarvo-test").unwrap();
        let wartosc = b"wartosc";
        #[cfg(any(target_os = "linux", target_os = "android"))]
        // SAFETY: ścieżka i nazwa to poprawne napisy C, a wartość ma podaną długość.
        let kod = unsafe {
            libc::setxattr(
                sciezka.as_ptr(),
                nazwa.as_ptr(),
                wartosc.as_ptr().cast(),
                wartosc.len(),
                0,
            )
        };
        #[cfg(target_os = "macos")]
        // SAFETY: ścieżka i nazwa to poprawne napisy C, a wartość ma podaną długość.
        let kod = unsafe {
            libc::setxattr(
                sciezka.as_ptr(),
                nazwa.as_ptr(),
                wartosc.as_ptr().cast(),
                wartosc.len(),
                0,
                0,
            )
        };
        if kod != 0 {
            let blad = io::Error::last_os_error();
            if matches!(blad.raw_os_error(), Some(libc::ENOTSUP) | Some(libc::EPERM)) {
                return;
            }
            panic!("setxattr: {blad}");
        }
        let out = mission.join("wynik");
        main(
            &napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]),
            "jarvo skrypt pack",
        )
        .unwrap();
        let dest = out.join("pakiet").join("rola").join("plik.txt");
        let dest_c = CString::new(dest.as_os_str().as_bytes()).unwrap();
        let mut bufor = vec![0u8; 32];
        #[cfg(any(target_os = "linux", target_os = "android"))]
        // SAFETY: bufor ma podaną długość, a ścieżka i nazwa są poprawnymi napisami C.
        let n = unsafe { libc::getxattr(dest_c.as_ptr(), nazwa.as_ptr(), bufor.as_mut_ptr().cast(), bufor.len()) };
        #[cfg(target_os = "macos")]
        // SAFETY: bufor ma podaną długość, a ścieżka i nazwa są poprawnymi napisami C.
        let n = unsafe {
            libc::getxattr(
                dest_c.as_ptr(),
                nazwa.as_ptr(),
                bufor.as_mut_ptr().cast(),
                bufor.len(),
                0,
                0,
            )
        };
        assert_eq!(n, wartosc.len() as isize);
        assert_eq!(&bufor[..n as usize], &wartosc[..]);
    }

    #[cfg(unix)]
    #[test]
    fn kopiowanie_zbiera_bledy_i_kopiuje_reszte() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        let src = mission.join("rola").join("out");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("dobry.txt"), "ok").unwrap();
        std::os::unix::fs::symlink("nie-ma", src.join("zly")).unwrap();
        let fifo = src.join("rurka");
        let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: ścieżka jest poprawnym napisem C, a mkfifo tworzy wpis w katalogu testu.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let out = mission.join("wynik");
        let blad = main(
            &napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]),
            "jarvo skrypt pack",
        )
        .unwrap_err();
        let bledy = match blad {
            BladPack::Shutil(bledy) => bledy,
            inne => panic!("oczekiwano shutil.Error, było: {inne:?}"),
        };
        assert_eq!(bledy.len(), 2);
        let powody: Vec<&str> = bledy.iter().map(|(_, _, powod)| powod.as_str()).collect();
        assert!(
            powody
                .iter()
                .any(|powod| powod.contains("No such file or directory") && powod.contains("zly"))
        );
        assert!(
            powody
                .iter()
                .any(|powod| powod.contains("is a named pipe") && powod.contains("rurka"))
        );
        assert!(
            bledy
                .iter()
                .all(|(zrodlo, cel, _)| zrodlo.contains("rola/out/") && cel.contains("pakiet/rola/"))
        );
        assert_eq!(
            fs::read_to_string(out.join("pakiet").join("rola").join("dobry.txt")).unwrap(),
            "ok"
        );
    }

    #[cfg(unix)]
    #[test]
    fn usun_katalog_symlinku_nie_zmienia_celu() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel");
        fs::create_dir(&cel).unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o755)).unwrap();
        let link = t.sciezka().join("link");
        std::os::unix::fs::symlink(&cel, &link).unwrap();
        let blad = usun_katalog(&link).unwrap_err();
        assert!(blad.to_string().contains("Cannot call rmtree on a symbolic link"));
        assert!(fs::symlink_metadata(&link).is_ok());
        assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o7777, 0o755);
    }

    #[test]
    fn zip_odrzuca_date_przed_1980_i_zapisuje_date() {
        match data_z_czasu_lokalnego(1979, 12, 31, 23, 59, 59).unwrap_err() {
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            } => assert_eq!(tekst, "ZIP does not support timestamps before 1980"),
            inne => panic!("oczekiwano ValueError, było: {inne:?}"),
        }
        assert!(data_z_czasu_lokalnego(1980, 1, 1, 0, 0, 0).is_ok());

        let t = Katalog::nowy();
        let mission = t.sciezka().join("misja");
        let src = mission.join("rola").join("out");
        fs::create_dir_all(&src).unwrap();
        let plik = src.join("plik.txt");
        fs::write(&plik, "x").unwrap();
        ustaw_mtime(&plik, 315_360_000);
        let out = mission.join("wynik");
        let blad = main(
            &napisy(&[mission.to_str().unwrap(), "--out", out.to_str().unwrap()]),
            "jarvo skrypt pack",
        )
        .unwrap_err();
        match blad {
            BladPack::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            }) => assert_eq!(tekst, "ZIP does not support timestamps before 1980"),
            inne => panic!("oczekiwano ValueError, było: {inne:?}"),
        }

        let mission2 = t.sciezka().join("misja2");
        let src2 = mission2.join("rola").join("out");
        fs::create_dir_all(&src2).unwrap();
        let plik2 = src2.join("plik.txt");
        fs::write(&plik2, "x").unwrap();
        ustaw_mtime(&plik2, 1_700_000_000);
        let out2 = mission2.join("wynik");
        main(
            &napisy(&[mission2.to_str().unwrap(), "--out", out2.to_str().unwrap()]),
            "jarvo skrypt pack",
        )
        .unwrap();
        let dane = fs::read(out2.join("pakiet.zip")).unwrap();
        let mut pos = 0;
        let mut rok_pliku = None;
        while let Some(rel) = dane[pos..].windows(4).position(|w| w == b"PK\x03\x04") {
            let idx = pos + rel;
            assert!(idx + 30 <= dane.len());
            let nazwa_len = u16::from_le_bytes([dane[idx + 26], dane[idx + 27]]) as usize;
            let extra_len = u16::from_le_bytes([dane[idx + 28], dane[idx + 29]]) as usize;
            let koniec = idx + 30 + nazwa_len;
            assert!(koniec <= dane.len());
            if dane[idx + 30..koniec].ends_with(b"plik.txt") {
                let date = u16::from_le_bytes([dane[idx + 12], dane[idx + 13]]);
                rok_pliku = Some(1980 + ((date >> 9) & 0x7f));
                break;
            }
            pos = idx + 30 + nazwa_len + extra_len;
        }
        assert_eq!(rok_pliku, Some(2023));
    }
}
