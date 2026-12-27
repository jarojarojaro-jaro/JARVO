//! Zgodność z biblioteką standardową Pythona 3.13 tam, gdzie moduły `jarvo/*.py` z niej korzystały: katalog domowy
//! (`Path.home`, `os.path.expanduser`), postać ścieżek (`pathlib`, `os.path.abspath`, `normpath`, `normcase`,
//! `realpath`), szukanie programu (`shutil.which`), architektura (`platform.machine`), odstępy (`str.isspace`,
//! `str.strip`) i rozpoznanie wyjątku (`PermissionError`, opis błędu systemu). Wyniki są te same co w Pythonie,
//! bo testy i reszta kodu porównują ścieżki i napisy wprost.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::blad::{Blad, Rodzaj};

#[cfg(any(windows, test))]
mod nt;
#[cfg(any(unix, test))]
mod posix;
#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
use nt as os_path;
#[cfg(unix)]
use posix as os_path;

/// (st_dev, st_ino) dla stat i lstat. Na POSIX wykorzystaj pobrane już metadane.
pub fn identyfikator_pliku(p: &Path, meta: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = p;
        Ok((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        let info = windows::informacje_pliku(p, !meta.file_type().is_symlink())?;
        Ok((
            u64::from(info.dwVolumeSerialNumber),
            windows::zloz_u64(info.nFileIndexHigh, info.nFileIndexLow),
        ))
    }
}

/// (st_dev, st_ino, st_size) z jednej migawki, również przy podmianie pliku sesji.
pub fn stat_pliku(p: &Path) -> io::Result<(u64, u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(p)?;
        Ok((meta.dev(), meta.ino(), meta.len()))
    }
    #[cfg(windows)]
    {
        let info = windows::informacje_pliku(p, true)?;
        Ok((
            u64::from(info.dwVolumeSerialNumber),
            windows::zloz_u64(info.nFileIndexHigh, info.nFileIndexLow),
            windows::zloz_u64(info.nFileSizeHigh, info.nFileSizeLow),
        ))
    }
}

/// `sys.platform` tego systemu.
pub const SYS_PLATFORM: &str = if cfg!(windows) {
    "win32"
} else if cfg!(target_os = "macos") {
    "darwin"
} else if cfg!(target_os = "linux") {
    "linux"
} else {
    std::env::consts::OS
};

/// `os.pathsep`.
const SEP_LISTY: u8 = if cfg!(windows) { b';' } else { b':' };

/// Bajty ścieżki (na Windows WTF-8, jak `OsStr` w pamięci).
pub fn bajty(s: &OsStr) -> &[u8] {
    s.as_encoded_bytes()
}

/// `OsString` z bajtów powstałych przez cięcie ścieżek na znakach ASCII i doklejanie napisów ASCII albo innych
/// ścieżek: wyłącznie tak powstają wyniki funkcji tego modułu.
pub fn z_bajtow(b: Vec<u8>) -> OsString {
    // SAFETY: bajty pochodzą z `OsStr::as_encoded_bytes` albo z napisów UTF-8 i są cięte tylko na znakach ASCII
    // (separatory, kropki, dwukropek, tylda), co dokumentacja `from_encoded_bytes_unchecked` dopuszcza.
    unsafe { OsString::from_encoded_bytes_unchecked(b) }
}

fn sciezka(b: Vec<u8>) -> PathBuf {
    PathBuf::from(z_bajtow(b))
}

/// `str.isspace()` dla jednego znaku: odstępy Unicode i separatory informacji U+001C..U+001F.
pub fn py_isspace(z: char) -> bool {
    z.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&z)
}

/// `str.strip()`.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// `str(wartosc).strip()` dla wartości zmiennej otoczenia (bajty spoza UTF-8 zostają, odcinane są wtedy tylko
/// odstępy ASCII).
pub fn py_strip_os(s: &OsStr) -> OsString {
    if let Some(tekst) = s.to_str() {
        return OsString::from(py_strip(tekst));
    }
    let odstep = |b: &u8| b"\t\n\x0b\x0c\r \x1c\x1d\x1e\x1f".contains(b);
    let b = bajty(s);
    let start = b.iter().position(|x| !odstep(x)).unwrap_or(b.len());
    let koniec = b.iter().rposition(|x| !odstep(x)).map_or(start, |k| k + 1);
    z_bajtow(b[start..koniec].to_vec())
}

/// `str.split()` bez argumentów.
pub fn py_split(s: &str) -> impl Iterator<Item = &str> {
    s.split(py_isspace).filter(|c| !c.is_empty())
}

// `str.isprintable()` z Pythona: znaki z kategorii Unicode C i Z poza spacją ASCII.
static RE_NIEDRUKOWALNY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{C}\p{Z}]\z").expect("wzorzec znaku niedrukowalnego"));

fn czy_niedrukowalny_python(znak: char) -> bool {
    if znak.is_ascii() {
        return znak.is_control();
    }
    let mut bufor = [0u8; 4];
    let tekst: &str = znak.encode_utf8(&mut bufor);
    RE_NIEDRUKOWALNY.is_match(tekst)
}

/// `repr(napis)` jak w Pythonie: cudzysłów pojedynczy, chyba że napis ma `'` bez `"`, znaki niedrukowalne jako ucieczki.
pub fn repr_napisu(s: &str) -> String {
    let cudzyslow = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push(cudzyslow);
    for z in s.chars() {
        match z {
            '\\' => wynik.push_str("\\\\"),
            '\n' => wynik.push_str("\\n"),
            '\r' => wynik.push_str("\\r"),
            '\t' => wynik.push_str("\\t"),
            z if z == cudzyslow => {
                wynik.push('\\');
                wynik.push(z);
            }
            z if czy_niedrukowalny_python(z) => {
                let k = u32::from(z);
                if k < 0x100 {
                    wynik.push_str(&format!("\\x{k:02x}"));
                } else if k < 0x10000 {
                    wynik.push_str(&format!("\\u{k:04x}"));
                } else {
                    wynik.push_str(&format!("\\U{k:08x}"));
                }
            }
            z => wynik.push(z),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

/// `str(Path(p))`: postać ścieżki z pathlib (bez `.`, pustych elementów i końcowego separatora, `..` zostaje).
pub fn pathlib(p: &OsStr) -> PathBuf {
    sciezka(os_path::pathlib(bajty(p)))
}

/// Nazwa ostatniego elementu jak `Path(p).name` (pusta dla korzenia i samego dysku).
pub fn nazwa(p: &Path) -> &OsStr {
    p.file_name().unwrap_or_default()
}

/// Czy napis ścieżki ma same znaki ASCII (`str(p).isascii()`).
pub fn ascii(p: &OsStr) -> bool {
    bajty(p).is_ascii()
}

/// `os.getcwd()`.
fn biezacy() -> io::Result<Vec<u8>> {
    Ok(bajty(std::env::current_dir()?.as_os_str()).to_vec())
}

/// `os.path.normpath`.
pub fn normpath(p: &OsStr) -> PathBuf {
    sciezka(os_path::normpath(bajty(p)))
}

/// `os.path.isabs`.
pub fn isabs(p: &OsStr) -> bool {
    os_path::isabs(bajty(p))
}

/// `os.path.join(a, b)`.
pub fn join(a: &OsStr, b: &OsStr) -> PathBuf {
    sciezka(os_path::join(bajty(a), bajty(b)))
}

/// `os.path.abspath`. Błąd tylko wtedy, gdy nie ma katalogu bieżącego (jak `os.getcwd()` w Pythonie).
pub fn abspath(p: &OsStr) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        let b = bajty(p);
        if posix::isabs(b) {
            return Ok(sciezka(posix::normpath(b)));
        }
        Ok(sciezka(posix::normpath(&posix::join(&biezacy()?, b))))
    }
    #[cfg(windows)]
    {
        let norm = nt::normpath(bajty(p));
        if let Ok(pelna) = std::path::absolute(z_bajtow(norm)) {
            return Ok(pelna);
        }
        let b = bajty(p);
        if nt::isabs(b) {
            return Ok(sciezka(nt::normpath(b)));
        }
        let (dysk, korzen, reszta) = nt::splitroot(b);
        let pelna = if !dysk.is_empty() || !korzen.is_empty() {
            match std::path::absolute(z_bajtow([dysk, korzen].concat())) {
                Ok(baza) => nt::join(bajty(baza.as_os_str()), reszta),
                Err(_) => [dysk, b"\\", reszta].concat(),
            }
        } else {
            nt::join(&biezacy()?, b)
        };
        Ok(sciezka(nt::normpath(&pelna)))
    }
}

/// `os.path.basename(p)`.
pub fn basename(p: &OsStr) -> OsString {
    z_bajtow(os_path::split(bajty(p)).1)
}

/// `os.path.dirname(p)`.
pub fn dirname(p: &OsStr) -> OsString {
    z_bajtow(os_path::split(bajty(p)).0)
}

/// `os.path.normcase`: bez zmian na POSIX, na Windows `/` na `\` i małe litery.
pub fn normcase(p: &OsStr) -> OsString {
    #[cfg(windows)]
    {
        windows::normcase(p)
    }
    #[cfg(unix)]
    {
        p.to_owned()
    }
}

/// `Path(p).absolute()`: ścieżka bezwzględna bez rozwijania `..` i dowiązań.
pub fn absolute(p: &OsStr) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        let b = bajty(p);
        if posix::isabs(b) {
            return Ok(sciezka(posix::pathlib(b)));
        }
        Ok(sciezka(posix::absolute(b, &biezacy()?)))
    }
    #[cfg(windows)]
    {
        let b = bajty(p);
        let p = nt::pathlib(b);
        if nt::isabs(&p) {
            return Ok(sciezka(p));
        }
        let cwd = biezacy()?;
        Ok(sciezka(nt::absolute(&p, &cwd, |dysk| {
            abspath(&z_bajtow(dysk.to_vec())).map_or_else(|_| dysk.to_vec(), |a| bajty(a.as_os_str()).to_vec())
        })))
    }
}

/// `os.path.realpath(p)` (strict=False): dowiązania rozwiązane tam, gdzie się da, reszta doklejona.
pub fn realpath(p: &OsStr) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        windows::realpath(p)
    }
    #[cfg(unix)]
    {
        realpath_posix(p)
    }
}

/// `posixpath.realpath` z Pythona 3.13 (strict=False).
#[cfg(unix)]
fn realpath_posix(p: &OsStr) -> io::Result<PathBuf> {
    use std::collections::HashMap;
    use std::fs;

    enum Element {
        Czesc(Vec<u8>),
        /// znacznik: następny element to dowiązanie, którego cel właśnie rozwiązano
        Rozwiazane,
    }
    let nazwa = bajty(p);
    let mut reszta: Vec<Element> = nazwa
        .split(|&b| b == b'/')
        .rev()
        .map(|c| Element::Czesc(c.to_vec()))
        .collect();
    let mut do_zrobienia = reszta.len();
    let mut wynik: Vec<u8> = if nazwa.starts_with(b"/") {
        b"/".to_vec()
    } else {
        biezacy()?
    };
    let mut widziane: HashMap<Vec<u8>, Option<Vec<u8>>> = HashMap::new();
    while do_zrobienia > 0 {
        let Some(element) = reszta.pop() else { break };
        let czesc = match element {
            Element::Rozwiazane => {
                if let Some(Element::Czesc(link)) = reszta.pop() {
                    widziane.insert(link, Some(wynik.clone()));
                }
                continue;
            }
            Element::Czesc(c) => c,
        };
        do_zrobienia -= 1;
        if czesc.is_empty() || czesc == b"." {
            continue;
        }
        if czesc == b".." {
            let i = wynik.iter().rposition(|&b| b == b'/').unwrap_or(0);
            wynik.truncate(i);
            if wynik.is_empty() {
                wynik.push(b'/');
            }
            continue;
        }
        let nowa = if wynik == b"/" {
            [&b"/"[..], &czesc].concat()
        } else {
            [&wynik[..], b"/", &czesc].concat()
        };
        let nowa_sciezka = sciezka(nowa.clone());
        let jest_dowiazaniem = fs::symlink_metadata(&nowa_sciezka).is_ok_and(|m| m.file_type().is_symlink());
        if !jest_dowiazaniem {
            wynik = nowa;
            continue;
        }
        if let Some(znane) = widziane.get(&nowa) {
            // znane dowiązanie: cel już rozwiązany albo pętla dowiązań (wtedy ścieżka bez rozwiązania)
            wynik = znane.clone().unwrap_or(nowa);
            continue;
        }
        let Ok(cel) = fs::read_link(&nowa_sciezka) else {
            wynik = nowa;
            continue;
        };
        let cel = bajty(cel.as_os_str()).to_vec();
        if cel.starts_with(b"/") {
            wynik = b"/".to_vec();
        }
        widziane.insert(nowa.clone(), None);
        reszta.push(Element::Czesc(nowa));
        reszta.push(Element::Rozwiazane);
        let czesci: Vec<Element> = cel
            .split(|&b| b == b'/')
            .rev()
            .map(|c| Element::Czesc(c.to_vec()))
            .collect();
        do_zrobienia += czesci.len();
        reszta.extend(czesci);
    }
    Ok(sciezka(wynik))
}

/// Katalog domowy z bazy użytkowników: bieżącego (`None`) albo podanego.
#[cfg(unix)]
fn dom_z_bazy(uzytkownik: Option<&[u8]>) -> Option<Vec<u8>> {
    use std::ffi::{CStr, CString};
    let mut wpis: libc::passwd = pusty_passwd();
    let mut wynik: *mut libc::passwd = std::ptr::null_mut();
    let mut bufor: Vec<libc::c_char> = vec![0; 16384];
    let nazwa = match uzytkownik {
        Some(n) => Some(CString::new(n).ok()?),
        None => None,
    };
    // SAFETY: getpw*_r dostaje poprawne wskaźniki na strukturę, bufor o podanej długości i miejsce na wynik.
    let kod = unsafe {
        match &nazwa {
            Some(n) => libc::getpwnam_r(n.as_ptr(), &mut wpis, bufor.as_mut_ptr(), bufor.len(), &mut wynik),
            None => libc::getpwuid_r(libc::getuid(), &mut wpis, bufor.as_mut_ptr(), bufor.len(), &mut wynik),
        }
    };
    if kod != 0 || wynik.is_null() || wpis.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir wskazuje napis zakończony zerem w `bufor`, który jeszcze żyje.
    Some(unsafe { CStr::from_ptr(wpis.pw_dir) }.to_bytes().to_vec())
}

#[cfg(unix)]
fn pusty_passwd() -> libc::passwd {
    // SAFETY: passwd to struktura C z liczb i wskaźników; zera to jej poprawna wartość przed wypełnieniem.
    unsafe { std::mem::zeroed() }
}

/// `os.path.expanduser(p)`: `~` i `~użytkownik` na początku; bez katalogu domowego ścieżka zostaje bez zmian.
pub fn rozwin_dom_os(p: &OsStr) -> OsString {
    #[cfg(unix)]
    {
        let home = std::env::var_os("HOME");
        z_bajtow(posix::expanduser(bajty(p), home.as_deref().map(bajty), dom_z_bazy))
    }
    #[cfg(windows)]
    {
        z_bajtow(nt::expanduser(bajty(p), |n| {
            std::env::var_os(n).map(|w| bajty(&w).to_vec())
        }))
    }
}

/// `Path(p).expanduser()`: jak wyżej, ale gdy katalogu domowego nie da się ustalić, `RuntimeError`.
pub fn rozwin_dom(p: &OsStr) -> Result<PathBuf, Blad> {
    let p = os_path::pathlib(bajty(p));
    let pierwszy_koniec = p.iter().position(|&b| os_path::jest_sep(b)).unwrap_or(p.len());
    #[cfg(windows)]
    let bez_dysku = {
        let (d, k, _) = nt::splitroot(&p);
        d.is_empty() && k.is_empty()
    };
    #[cfg(unix)]
    let bez_dysku = !posix::isabs(&p);
    if !bez_dysku || p.first() != Some(&b'~') {
        return Ok(sciezka(p));
    }
    let dom = rozwin_dom_os(&z_bajtow(p[..pierwszy_koniec].to_vec()));
    if bajty(&dom).first() == Some(&b'~') {
        return Err(Blad::komunikat(Rodzaj::BrakDomu, "Could not determine home directory."));
    }
    Ok(sciezka(os_path::pathlib(
        &[bajty(&dom), &p[pierwszy_koniec..]].concat(),
    )))
}

/// `Path.home()`.
pub fn dom() -> Result<PathBuf, Blad> {
    rozwin_dom(OsStr::new("~"))
}

/// Katalog domowy konta, na którym działa proces, z bazy użytkowników: nie zależy od `HOME`, które proces agenta
/// ma ustawione na dom swojego profilu. Na Windows brak.
pub fn dom_konta() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        dom_z_bazy(None).map(sciezka)
    }
    #[cfg(windows)]
    {
        None
    }
}

/// `platform.machine()`: `uname -m` na POSIX, na Windows architektura procesora komputera.
pub fn maszyna() -> String {
    #[cfg(unix)]
    {
        // SAFETY: utsname to struktura C z tablic znaków; zera to jej poprawna wartość przed uname().
        let mut u: libc::utsname = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźnik na strukturę lokalną.
        if unsafe { libc::uname(&mut u) } != 0 {
            return String::new();
        }
        // c_char to i8 albo u8 zależnie od platformy: rzutowanie bywa zbędne
        #[allow(clippy::unnecessary_cast)]
        let maszyna: Vec<u8> = u.machine.iter().take_while(|&&z| z != 0).map(|&z| z as u8).collect();
        String::from_utf8_lossy(&maszyna).into_owned()
    }
    #[cfg(windows)]
    {
        if let Some(m) = windows::maszyna_natywna() {
            return m.to_owned();
        }
        let env = |n: &str| std::env::var(n).ok().filter(|w| !w.is_empty());
        env("PROCESSOR_ARCHITEW6432")
            .or_else(|| env("PROCESSOR_ARCHITECTURE"))
            .unwrap_or_default()
    }
}

/// Domyślna lista katalogów programów bez zmiennej PATH: `os.confstr("CS_PATH")`, inaczej `os.defpath`.
fn domyslny_path() -> Vec<u8> {
    #[cfg(unix)]
    {
        let mut bufor = vec![0u8; 1024];
        // SAFETY: bufor o podanej długości; confstr zwraca potrzebną długość z zerem.
        let n = unsafe { libc::confstr(libc::_CS_PATH, bufor.as_mut_ptr().cast(), bufor.len()) };
        if n > 0 && n <= bufor.len() {
            bufor.truncate(n - 1);
            return bufor;
        }
        b"/bin:/usr/bin".to_vec()
    }
    #[cfg(windows)]
    {
        b".;C:\\bin".to_vec()
    }
}

/// Czy plik nadaje się do uruchomienia (`os.path.exists`, `os.access(X_OK)` i nie katalog).
fn uruchamialny(p: &[u8]) -> bool {
    let sciezka = sciezka(p.to_vec());
    let Ok(dane) = std::fs::metadata(&sciezka) else {
        return false;
    };
    if dane.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        let Ok(c) = std::ffi::CString::new(p) else { return false };
        // SAFETY: napis C zakończony zerem.
        unsafe { libc::access(c.as_ptr(), libc::F_OK | libc::X_OK) == 0 }
    }
    #[cfg(windows)]
    {
        true
    }
}

/// `shutil.which(program, path=sciezka)` z Pythona 3.13 (tryb `F_OK | X_OK`).
pub fn ktory(program: &OsStr, sciezka_szukania: Option<&OsStr>) -> Option<OsString> {
    ktory_wew(program, sciezka_szukania, true)
}

/// `shutil.which` bez dokładania bieżącego katalogu (na Windows także z ustawionym
/// `NoDefaultCurrentDirectoryInExePath`): jak `shutil.which(nazwa, path=...)` z listą samych katalogów bezwzględnych.
pub fn ktory_bez_biezacego(program: &OsStr, sciezka_szukania: Option<&OsStr>) -> Option<OsString> {
    ktory_wew(program, sciezka_szukania, false)
}

fn ktory_wew(program: &OsStr, sciezka_szukania: Option<&OsStr>, z_biezacym: bool) -> Option<OsString> {
    let (katalog, nazwa) = os_path::split(bajty(program));
    let katalogi: Vec<Vec<u8>> = if !katalog.is_empty() {
        vec![katalog]
    } else {
        let lista = match sciezka_szukania {
            Some(s) => bajty(s).to_vec(),
            None => std::env::var_os("PATH").map_or_else(domyslny_path, |p| bajty(&p).to_vec()),
        };
        if lista.is_empty() {
            return None;
        }
        let czesci: Vec<Vec<u8>> = lista.split(|&b| b == SEP_LISTY).map(<[u8]>::to_vec).collect();
        if z_biezacym {
            z_katalogiem_biezacym(czesci, &nazwa)
        } else {
            czesci
        }
    };
    let pliki = pliki_programu(nazwa);
    let mut widziane = HashSet::new();
    for k in katalogi {
        if !widziane.insert(normcase(&z_bajtow(k.clone()))) {
            continue;
        }
        for plik in &pliki {
            let pelna = os_path::join(&k, plik);
            if uruchamialny(&pelna) {
                return Some(z_bajtow(pelna));
            }
        }
    }
    None
}

/// Windows: katalog bieżący przed listą, chyba że ustawiono NoDefaultCurrentDirectoryInExePath (Python 3.12+).
#[cfg(windows)]
fn z_katalogiem_biezacym(katalogi: Vec<Vec<u8>>, nazwa: &[u8]) -> Vec<Vec<u8>> {
    if windows::szukaj_w_biezacym(&z_bajtow(nazwa.to_vec())) {
        [vec![b".".to_vec()], katalogi].concat()
    } else {
        katalogi
    }
}

#[cfg(unix)]
fn z_katalogiem_biezacym(katalogi: Vec<Vec<u8>>, _nazwa: &[u8]) -> Vec<Vec<u8>> {
    katalogi
}

/// Nazwy sprawdzane w każdym katalogu: na Windows z rozszerzeniami PATHEXT (sama nazwa tylko wtedy, gdy ma jedno
/// z nich, jak cmd.exe), gdzie indziej sama nazwa.
fn pliki_programu(nazwa: Vec<u8>) -> Vec<Vec<u8>> {
    #[cfg(windows)]
    {
        let zrodlo = std::env::var_os("PATHEXT").filter(|w| !w.is_empty()).map_or_else(
            || b".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".to_vec(),
            |w| bajty(&w).to_vec(),
        );
        let rozszerzenia: Vec<Vec<u8>> = zrodlo
            .split(|&b| b == b';')
            .filter(|r| !r.is_empty())
            .map(|r| r[..r.iter().rposition(|&b| b != b'.').map_or(0, |i| i + 1)].to_vec())
            .collect();
        let duze = |b: &[u8]| String::from_utf8_lossy(b).to_uppercase();
        let nazwa_duza = duze(&nazwa);
        let mut pliki: Vec<Vec<u8>> = rozszerzenia.iter().map(|r| [&nazwa[..], r].concat()).collect();
        if rozszerzenia.iter().any(|r| nazwa_duza.ends_with(&duze(r))) {
            pliki.insert(0, nazwa);
        }
        pliki
    }
    #[cfg(unix)]
    {
        vec![nazwa]
    }
}

/// Czy błąd to `PermissionError` w Pythonie (errno EACCES albo EPERM; na Windows kody, które Python tłumaczy
/// na EACCES, m.in. 5 odmowa dostępu, 32 plik używany przez inny proces, 33 zablokowany fragment).
pub fn odmowa_dostepu(e: &io::Error) -> bool {
    let Some(kod) = e.raw_os_error() else { return false };
    #[cfg(unix)]
    {
        kod == libc::EACCES || kod == libc::EPERM
    }
    #[cfg(windows)]
    {
        matches!(kod, 5 | 16 | 19..=36 | 65 | 82 | 83 | 108 | 132 | 158 | 167)
    }
}

/// Opis błędu systemu jak w wyjątku Pythona: `strerror` na POSIX, na Windows tekst systemu bez końcowej kropki.
pub fn opis_bledu(kod: i32) -> String {
    let pelny = io::Error::from_raw_os_error(kod).to_string();
    let opis = pelny.strip_suffix(&format!(" (os error {kod})")).unwrap_or(&pelny);
    if cfg!(windows) {
        opis.trim_end_matches(|z: char| z <= ' ' || z == '.').to_owned()
    } else {
        opis.to_owned()
    }
}

/// Szerokość terminala jak `shutil.get_terminal_size().columns`: `COLUMNS`, potem terminal na wyjściu, inaczej 80.
pub fn kolumny_terminala() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|tekst| py_strip(&tekst).parse::<usize>().ok())
        .filter(|&n| n > 0)
        .or_else(kolumny_wyjscia)
        .unwrap_or(80)
}

#[cfg(unix)]
fn kolumny_wyjscia() -> Option<usize> {
    // SAFETY: `winsize` z samych zer jest poprawną wartością, a ioctl zapisuje tylko do niej.
    let (wynik, okno) = unsafe {
        let mut okno: libc::winsize = std::mem::zeroed();
        (libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut okno), okno)
    };
    (wynik == 0 && okno.ws_col > 0).then_some(usize::from(okno.ws_col))
}

#[cfg(windows)]
fn kolumny_wyjscia() -> Option<usize> {
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    // SAFETY: struktura z samych zer jest poprawną wartością, a funkcja zapisuje tylko do niej.
    let (wynik, okno) = unsafe {
        let mut okno: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        (
            GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut okno),
            okno,
        )
    };
    let kolumny = i32::from(okno.srWindow.Right) - i32::from(okno.srWindow.Left) + 1;
    (wynik != 0)
        .then(|| usize::try_from(kolumny).ok())
        .flatten()
        .filter(|&n| n > 0)
}
#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn odstepy_jak_w_pythonie() {
        assert!(py_isspace('\u{1c}') && py_isspace('\u{a0}') && py_isspace('\t') && !py_isspace('x'));
        assert_eq!(py_strip("\u{1f} a b\n"), "a b");
        assert_eq!(py_split(" a\u{1d}b  c ").collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn repr_jak_w_pythonie() {
        assert_eq!(repr_napisu("abc"), "'abc'");
        assert_eq!(repr_napisu("a'b"), "\"a'b\"");
        assert_eq!(repr_napisu("a'b\""), "'a\\'b\"'");
        assert_eq!(repr_napisu("C:\\x\n"), "'C:\\\\x\\n'");
        assert_eq!(repr_napisu("zażółć\u{7}"), "'zażółć\\x07'");
        assert_eq!(repr_napisu("a \u{200d}\u{202e}\u{feff}"), "'a \\u200d\\u202e\\ufeff'");
        assert_eq!(repr_napisu("a\u{200b}b"), "'a\\u200bb'");
    }

    #[cfg(unix)]
    #[test]
    fn opis_bledu_jak_strerror() {
        assert_eq!(opis_bledu(libc::ENOENT), "No such file or directory");
        assert!(odmowa_dostepu(&io::Error::from_raw_os_error(libc::EACCES)));
        assert!(!odmowa_dostepu(&io::Error::from_raw_os_error(libc::ENOENT)));
    }

    #[cfg(unix)]
    #[test]
    fn realpath_rozwiazuje_dowiazania_i_zostawia_brakujace() {
        let t = crate::testowe::Katalog::nowy();
        let k = t.sciezka().canonicalize().unwrap();
        std::fs::create_dir(k.join("cel")).unwrap();
        std::os::unix::fs::symlink("cel", k.join("link")).unwrap();
        std::os::unix::fs::symlink(k.join("petla2"), k.join("petla1")).unwrap();
        std::os::unix::fs::symlink(k.join("petla1"), k.join("petla2")).unwrap();
        assert_eq!(realpath(k.join("link").as_os_str()).unwrap(), k.join("cel"));
        assert_eq!(realpath(k.join("link/x/../y").as_os_str()).unwrap(), k.join("cel/y"));
        assert_eq!(realpath(k.join("nie-ma/a").as_os_str()).unwrap(), k.join("nie-ma/a"));
        assert_eq!(realpath(k.join("petla1").as_os_str()).unwrap(), k.join("petla1"));
    }

    #[cfg(unix)]
    #[test]
    fn ktory_jak_shutil_which() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::testowe::Katalog::nowy();
        let k = t.sciezka();
        let program = k.join("prog");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(k.join("bez-x"), "").unwrap();
        std::fs::create_dir(k.join("katalog")).unwrap();
        let lista = OsString::from(format!("/nie/ma:{}", k.display()));
        assert_eq!(
            ktory("prog".as_ref(), Some(&lista)),
            Some(program.clone().into_os_string())
        );
        assert_eq!(ktory("bez-x".as_ref(), Some(&lista)), None);
        assert_eq!(ktory("katalog".as_ref(), Some(&lista)), None);
        assert_eq!(ktory("prog".as_ref(), Some("".as_ref())), None);
        assert_eq!(
            ktory(program.as_os_str(), Some("".as_ref())),
            Some(program.clone().into_os_string())
        );
        let z_ukosnikiem = OsString::from(format!("{}/", k.display()));
        assert_eq!(
            ktory("prog".as_ref(), Some(&z_ukosnikiem)),
            Some(program.into_os_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn abspath_i_absolute() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(abspath("/a/../b/".as_ref()).unwrap(), PathBuf::from("/b"));
        assert_eq!(abspath("x/./y".as_ref()).unwrap(), cwd.join("x/y"));
        assert_eq!(absolute("/a/../b/".as_ref()).unwrap(), PathBuf::from("/a/../b"));
        assert_eq!(absolute("x/../y".as_ref()).unwrap(), cwd.join("x/../y"));
    }

    #[test]
    fn drobne_pomocnicze_jak_w_pythonie() {
        assert_eq!(py_strip_os(OsStr::new(" \t/a b\n\x1c")), OsString::from("/a b"));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            // bajt spoza UTF-8 (surrogateescape w Pythonie) zostaje, odstępy z obu stron znikają
            assert_eq!(
                py_strip_os(OsStr::from_bytes(b" \xff/a\x0b")),
                OsStr::from_bytes(b"\xff/a")
            );
            assert_eq!(pathlib(OsStr::new("a//b/./c/")), PathBuf::from("a/b/c"));
            assert_eq!(normpath(OsStr::new("/a/./b/../c//")), PathBuf::from("/a/c"));
            assert_eq!(normcase(OsStr::new("/A/b")), OsString::from("/A/b"));
        }
        #[cfg(windows)]
        {
            assert_eq!(pathlib(OsStr::new("C:/a//b/./c/")), PathBuf::from(r"C:\a\b\c"));
            assert_eq!(normpath(OsStr::new("C:/a/./b/../c//")), PathBuf::from(r"C:\a\c"));
            assert_eq!(normcase(OsStr::new("C:/A/b")), OsString::from(r"c:\a\b"));
        }
        assert!(ascii(OsStr::new("/home/jarvo")) && !ascii(OsStr::new("/home/użytkownik")));
        assert_eq!(nazwa(Path::new("/a/b.txt")), "b.txt");
        assert_eq!(nazwa(Path::new("/")), "");
    }

    #[test]
    fn katalog_domowy_i_maszyna() {
        assert_eq!(dom().unwrap(), rozwin_dom(OsStr::new("~")).unwrap());
        let m = maszyna();
        assert!(!m.is_empty());
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        assert_eq!(m, "x86_64");
    }

    #[cfg(unix)]
    #[test]
    fn rozwijanie_katalogu_domowego() {
        assert_eq!(rozwin_dom("/a/~".as_ref()).unwrap(), PathBuf::from("/a/~"));
        assert_eq!(rozwin_dom("x/~".as_ref()).unwrap(), PathBuf::from("x/~"));
        let blad = rozwin_dom("~uzytkownik-ktorego-nie-ma-123/x".as_ref()).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakDomu,
                ..
            }
        ));
        assert_eq!(
            rozwin_dom_os("~uzytkownik-ktorego-nie-ma-123/x".as_ref()),
            "~uzytkownik-ktorego-nie-ma-123/x"
        );
    }
}
