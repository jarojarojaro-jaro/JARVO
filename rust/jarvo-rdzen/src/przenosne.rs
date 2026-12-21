//! Przenośne prymitywy dla Windows, macOS i Linuksa (docs/NATYWNIE.md, sekcja e, punkt 3).
//!
//! - `zapisz_atomowo`: zapis przez plik tymczasowy i podmianę, z ponawianiem, gdy Windows trzyma plik
//!   (WinError 5/32/33).
//! - `czytaj`: odczyt pliku podmienianego przez `zapisz_atomowo` w innym procesie (Windows: chwilowa odmowa dostępu).
//! - `Zamek`: blokada między procesami na pliku (Windows: pierwszy bajt pliku, jak `msvcrt.locking`; POSIX: `flock`).
//! - `chron`: plik albo katalog tylko dla właściciela (POSIX chmod 0600/0700, Windows ACL według SID).
//! - `program`: pełna ścieżka programu jak `shutil.which` (na Windows także .exe i .cmd).
//! - `flagi_tla`: creationflags dla procesów w tle bez okna konsoli (Windows) i nowej grupy procesów.
//! - `ustaw_dowiazanie`, `cel_dowiazania`, `jest_dowiazaniem`: stała ścieżka do katalogu (POSIX dowiązanie
//!   symboliczne, Windows junction), np. `<program>/venvs/narzedzia` → `narzedzia-<skrót locka>`
//!   (srodowisko.uzgodnij_stale, M5).

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::blad::{Blad, Rodzaj};
use crate::fundament::sciezka::rodzic_pathlib as rodzic;
use crate::fundament::{KROK_PRZERWANIA, sprawdz_przerwanie};
use crate::system;

/// Ten kod działa na Windows.
pub const WINDOWS: bool = cfg!(windows);

/// creationflags procesu w tle na Windows: `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`.
pub const FLAGI_TLA_WINDOWS: u32 = 0x0800_0000 | 0x0000_0200;

/// Ponawia `proba` przy odmowie dostępu na Windows (antywirus, indeksowanie, czytelnik w chwili podmiany), z przerwą
/// `krok * numer próby`; na innych systemach i przy innych błędach oddaje wynik od razu. `None`: zero prób.
fn ponawiaj<T>(
    proby: i64,
    krok: Duration,
    windows: bool,
    mut proba: impl FnMut() -> io::Result<T>,
) -> Option<io::Result<T>> {
    for i in 0..proby {
        match proba() {
            Err(e) if windows && system::odmowa_dostepu(&e) && i < proby - 1 => {
                thread::sleep(krok.saturating_mul(u32::try_from(i + 1).unwrap_or(u32::MAX)));
            }
            wynik => return Some(wynik),
        }
    }
    None
}

fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&wyzej)?;
            match fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        // istniejący katalog to nie błąd; system może zgłosić inny błąd niż EEXIST (EACCES, EROFS)
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

/// `os.replace`: na POSIX `rename`, na Windows `MoveFileExW` z zastąpieniem.
pub fn zamien(z: &Path, na: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::zamien(z, na)
    }
    #[cfg(unix)]
    {
        fs::rename(z, na)
    }
}

/// `os.unlink`.
pub fn usun_plik(p: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::usun_plik(p)
    }
    #[cfg(unix)]
    {
        fs::remove_file(p)
    }
}

/// `os.fsync`: `fsync` na POSIX (także na macOS, bez F_FULLFSYNC), `FlushFileBuffers` na Windows.
fn synchronizuj(plik: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        // SAFETY: deskryptor otwartego pliku.
        if unsafe { libc::fsync(plik.as_raw_fd()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        plik.sync_all()
    }
}

/// Losowa nazwa pliku tymczasowego jak w `tempfile`: 8 znaków z małych liter, cyfr i `_`.
fn losowa_nazwa(ziarno: &mut u64) -> String {
    use std::hash::{BuildHasher, Hasher};
    const ZNAKI: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let mut skrot = std::collections::hash_map::RandomState::new().build_hasher();
    skrot.write_u64(*ziarno);
    *ziarno = ziarno.wrapping_add(1);
    let mut liczba = skrot.finish();
    (0..8)
        .map(|_| {
            let z = ZNAKI[(liczba % ZNAKI.len() as u64) as usize];
            liczba /= ZNAKI.len() as u64;
            char::from(z)
        })
        .collect()
}

/// `tempfile.mkstemp(prefix=".<nazwa>.", suffix=".tmp", dir=katalog)`: nowy plik tylko dla właściciela.
fn plik_tymczasowy(katalog: &Path, nazwa: &OsStr, _tryb: u32) -> Result<(File, PathBuf), Blad> {
    const PROB: u64 = 10_000;
    let katalog = system::abspath(katalog.as_os_str()).map_err(Blad::bez_sciezki)?;
    let mut ziarno = 0u64;
    for numer in 0..PROB {
        let mut plik = OsString::from(".");
        plik.push(nazwa);
        plik.push(format!(".{}.tmp", losowa_nazwa(&mut ziarno)));
        let sciezka = katalog.join(plik);
        let mut opcje = OpenOptions::new();
        opcje.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(_tryb).custom_flags(libc::O_NOFOLLOW);
        }
        match opcje.open(&sciezka) {
            Ok(f) => return Ok((f, sciezka)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // Windows zgłasza odmowę dostępu dla nazwy pliku w trakcie usuwania
            Err(e) if WINDOWS && system::odmowa_dostepu(&e) && katalog.is_dir() && numer < PROB - 1 => continue,
            Err(e) => return Err(Blad::systemu(e, &sciezka)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "[Errno 17] No usable temporary file name found",
    ))
}

/// Zapis całego pliku naraz: czytelnik widzi starą albo nową treść, nigdy połowę. Plik tymczasowy obok celu ma
/// prawa 0600 (jak `tempfile.mkstemp`), chyba że podano `tryb` (POSIX). `proby` podmian na Windows, gdy plik trzyma
/// inny proces; zero prób: cel zostaje bez zmian.
pub fn zapisz_atomowo(cel: &Path, dane: &[u8], tryb: Option<u32>, proby: i64) -> Result<(), Blad> {
    zapisz(cel, dane, 0o600, tryb, &mut || Ok(()), |tmp, cel| {
        ponawiaj(proby, Duration::from_millis(50), WINDOWS, || zamien(tmp, cel)).unwrap_or(Ok(()))
    })
}

pub fn zapisz_platformowo(cel: &Path, tekst: &str) -> Result<(), Blad> {
    #[cfg(windows)]
    let tekst = &tekst.replace('\n', "\r\n");
    zapisz_tekst(cel, tekst, None)
}

/// Pliki tworzone jak przez open("w"): 0666 ograniczone maską użytkownika, opcjonalnie prawa poprzedniego pliku.
pub fn zapisz_tekst(cel: &Path, tekst: &str, tryb: Option<u32>) -> Result<(), Blad> {
    zapisz(cel, tekst.as_bytes(), 0o666, tryb, &mut || Ok(()), zamien)
}

pub fn zapisz_program(
    cel: &Path,
    dane: &[u8],
    tryb: u32,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    zapisz(cel, dane, 0o600, Some(tryb), przerwanie, |tmp, cel| {
        match zamien(tmp, cel) {
            Err(e) if WINDOWS && e.kind() == io::ErrorKind::PermissionDenied && cel.exists() => {
                let stary = tmp.with_extension("stary");
                zamien(cel, &stary)?;
                zamien(tmp, cel).inspect_err(|_| {
                    let _ = zamien(&stary, cel);
                })
            }
            wynik => wynik,
        }
    })
}

fn zapisz(
    cel: &Path,
    dane: &[u8],
    poczatkowy: u32,
    _tryb: Option<u32>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    podmien: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let cel = system::pathlib(cel.as_os_str());
    let katalog = rodzic(&cel);
    utworz_katalogi(&katalog)?;
    let (mut plik, tmp) = plik_tymczasowy(&katalog, system::nazwa(&cel), poczatkowy)?;
    let wynik = (|| {
        for porcja in dane.chunks(64 * 1024) {
            sprawdz_przerwanie(przerwanie)?;
            plik.write_all(porcja).map_err(Blad::bez_sciezki)?;
        }
        #[cfg(unix)]
        if let Some(tryb) = _tryb {
            use std::os::unix::fs::PermissionsExt;
            plik.set_permissions(fs::Permissions::from_mode(tryb))
                .map_err(|e| Blad::systemu(e, &tmp))?;
        }
        synchronizuj(&plik).map_err(Blad::bez_sciezki)?;
        drop(plik);
        sprawdz_przerwanie(przerwanie)?;
        podmien(&tmp, &cel).map_err(|e| Blad::systemu2(e, &tmp, &cel))
    })();
    if tmp.exists() {
        let _ = usun_plik(&tmp);
    }
    wynik
}

/// Cały plik. Na Windows otwarcie w chwili, gdy inny proces podmienia plik (`zapisz_atomowo`), kończy się odmową
/// dostępu (próba: 19 na 53 tys. odczytów `nadzorca.json`), choć plik jest i ma pełną treść, więc `proby` prób,
/// zanim błąd pójdzie dalej. Zero prób to `AssertionError` jak w Pythonie.
pub fn czytaj(p: &Path, proby: i64) -> Result<Vec<u8>, Blad> {
    let p = system::pathlib(p.as_os_str());
    match ponawiaj(proby, Duration::from_millis(10), WINDOWS, || fs::read(&p)) {
        Some(wynik) => wynik.map_err(|e| Blad::systemu(e, &p)),
        None => Err(Blad::komunikat(Rodzaj::Nieosiagalne, "nieosiągalne")),
    }
}

/// Kodowanie tekstu w `czytaj_tekst`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kodowanie {
    /// `utf-8`: znak BOM zostaje w tekście.
    Utf8,
    /// `utf-8-sig`: BOM na początku pomijany.
    Utf8Sig,
}

/// Uniwersalne końce linii trybu tekstowego Pythona: `\r\n` i `\r` jako `\n`.
pub fn nowe_linie(s: &str) -> Cow<'_, str> {
    if s.contains('\r') {
        Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(s)
    }
}

/// Cały plik jako tekst, jak `Path.read_text(encoding=...)`: dekodowanie ścisłe, uniwersalne końce linii.
pub fn czytaj_tekst(p: &Path, kodowanie: Kodowanie, proby: i64) -> Result<String, Blad> {
    let dane = czytaj(p, proby)?;
    let tresc = match kodowanie {
        Kodowanie::Utf8Sig => dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&dane),
        Kodowanie::Utf8 => &dane,
    };
    let tekst = std::str::from_utf8(tresc).map_err(|e| Blad::utf8(tresc, e))?;
    Ok(nowe_linie(tekst).into_owned())
}

/// Blokada wyłączna na pliku (tworzony, gdy brak). Działa między procesami na tym samym komputerze i między
/// osobnymi zamkami w jednym procesie.
#[derive(Debug, Clone)]
pub struct Zamek {
    sciezka: PathBuf,
    czekaj: bool,
}

/// Zajęta blokada; zamknięcie pliku (także bez `zwolnij`) ją oddaje.
#[derive(Debug)]
pub struct Blokada {
    plik: File,
}

impl Zamek {
    /// Zamek na pliku `sciezka`; `czekaj = false`: zajęty zamek to od razu błąd.
    pub fn new(sciezka: &Path, czekaj: bool) -> Self {
        Zamek {
            sciezka: system::pathlib(sciezka.as_os_str()),
            czekaj,
        }
    }

    pub fn sciezka(&self) -> &Path {
        &self.sciezka
    }

    pub fn czekaj(&self) -> bool {
        self.czekaj
    }

    /// Zajmuje zamek. Przy czekaniu `przerwanie` jest wołane, gdy sygnał przerwał czekanie (POSIX) albo między
    /// próbami (Windows, co 0,1 s); jego błąd kończy czekanie (Ctrl+C w Pythonie).
    pub fn zajmij(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Blokada, Blad> {
        utworz_katalogi(&rodzic(&self.sciezka))?;
        let mut opcje = OpenOptions::new();
        opcje.read(true).append(true).create(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
            // jak open() z Pythona: bez FILE_SHARE_DELETE
            opcje.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        }
        let plik = opcje.open(&self.sciezka).map_err(|e| Blad::systemu(e, &self.sciezka))?;
        zablokuj(&plik, self.czekaj, przerwanie)?;
        Ok(Blokada { plik })
    }
}

#[cfg(unix)]
fn zablokuj(plik: &File, czekaj: bool, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    use std::os::unix::io::AsRawFd;
    let tryb = libc::LOCK_EX | libc::LOCK_NB;
    loop {
        // SAFETY: deskryptor otwartego pliku.
        if unsafe { libc::flock(plik.as_raw_fd(), tryb) } == 0 {
            return Ok(());
        }
        let blad = io::Error::last_os_error();
        match blad.kind() {
            io::ErrorKind::Interrupted => sprawdz_przerwanie(przerwanie)?,
            io::ErrorKind::WouldBlock if czekaj => {
                sprawdz_przerwanie(przerwanie)?;
                thread::sleep(KROK_PRZERWANIA);
            }
            _ => return Err(Blad::bez_sciezki(blad)),
        }
    }
}

#[cfg(windows)]
fn zablokuj(plik: &File, czekaj: bool, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    loop {
        match system::windows::zablokuj(plik) {
            Ok(()) => return Ok(()),
            // LK_LOCK z msvcrt ponawia tylko 10 razy co sekundę: czekamy sami
            Err(e) if e.raw_os_error() != Some(33) => return Err(Blad::bez_sciezki(e)),
            Err(_) if czekaj => {
                sprawdz_przerwanie(przerwanie)?;
                thread::sleep(KROK_PRZERWANIA);
            }
            // komunikat jak BlockingIOError(str(e)) z błędu msvcrt.locking (errno EACCES)
            Err(_) => return Err(Blad::komunikat(Rodzaj::Zajety, "[Errno 13] Permission denied")),
        }
    }
}

pub fn zajety(blad: &Blad) -> bool {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        } => true,
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::WouldBlock,
        _ => false,
    }
}

impl Blokada {
    /// Zwalnia blokadę i zamyka plik. Na Windows błąd zwolnienia pomijamy (plik i tak się zamyka).
    pub fn zwolnij(self) -> Result<(), Blad> {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: deskryptor otwartego pliku.
            if unsafe { libc::flock(self.plik.as_raw_fd(), libc::LOCK_UN) } != 0 {
                return Err(Blad::bez_sciezki(io::Error::last_os_error()));
            }
        }
        #[cfg(windows)]
        {
            let _ = system::windows::odblokuj(&self.plik);
        }
        Ok(())
    }
}

/// Dostęp tylko dla bieżącego użytkownika. POSIX: 0700 dla katalogu, 0600 dla pliku. Windows: chmod tego nie
/// potrafi, więc ACL bez dziedziczenia z jednym wpisem dla SID użytkownika.
/// `katalog = None`: sprawdzane na dysku.
pub fn chron(sciezka: &Path, katalog: Option<bool>) -> Result<(), Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    let katalog = katalog.unwrap_or_else(|| p.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tryb = if katalog { 0o700 } else { 0o600 };
        fs::set_permissions(&p, fs::Permissions::from_mode(tryb)).map_err(|e| Blad::systemu(e, &p))
    }
    #[cfg(windows)]
    {
        system::windows::chron(&p, katalog).map_err(|e| Blad::systemu(e, &p))
    }
}

/// Pełna ścieżka programu albo `None` (`shutil.which`). Na Windows zna PATHEXT (.exe, .cmd), a goła nazwa
/// w argv nie.
pub fn program(nazwa: &OsStr, sciezka: Option<&OsStr>) -> Option<OsString> {
    system::ktory(nazwa, sciezka)
}

/// creationflags procesu w tle: na Windows bez okna konsoli i we własnej grupie (Ctrl+C rodzica go nie zabija),
/// gdzie indziej 0.
pub fn flagi_tla() -> u32 {
    if WINDOWS { FLAGI_TLA_WINDOWS } else { 0 }
}

/// Czy to junction (Windows); na POSIX nigdy.
fn jest_junction(p: &Path) -> bool {
    #[cfg(windows)]
    {
        system::windows::jest_junction(p)
    }
    #[cfg(unix)]
    {
        let _ = p;
        false
    }
}

/// Dowiązanie symboliczne albo junction (Windows), także takie, którego cel zniknął.
pub fn jest_dowiazaniem(p: &Path) -> bool {
    #[cfg(windows)]
    {
        system::windows::jest_symlinkiem(p) || jest_junction(p)
    }
    #[cfg(unix)]
    {
        fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
    }
}

/// Katalog, który wskazuje dowiązanie albo junction `link` (realpath), albo `None`: to nie dowiązanie albo cel
/// zniknął.
pub fn cel_dowiazania(link: &Path) -> Result<Option<PathBuf>, Blad> {
    if !jest_dowiazaniem(link) {
        return Ok(None);
    }
    let cel = system::realpath(link.as_os_str()).map_err(Blad::bez_sciezki)?;
    Ok(cel.is_dir().then_some(cel))
}

/// Czy wpis dowiązania usuwać jak katalog (`os.rmdir`): na Windows dowiązanie do katalogu i junction, także złamany
/// (cel zniknął, więc nie wygląda na katalog); gdzie indziej zawsze `os.unlink`.
fn przez_rmdir(windows: bool, katalog: impl FnOnce() -> bool, junction: impl FnOnce() -> bool) -> bool {
    windows && (katalog() || junction())
}

/// Sam wpis dowiązania albo junction, bez wchodzenia do celu; brak wpisu to nic (Pythonowe `_usun_dowiazanie`).
pub fn usun_dowiazanie(p: &Path) -> Result<(), Blad> {
    if !jest_dowiazaniem(p) {
        return Ok(());
    }
    let wynik = if przez_rmdir(WINDOWS, || p.is_dir(), || jest_junction(p)) {
        fs::remove_dir(p)
    } else {
        usun_plik(p)
    };
    wynik.map_err(|e| Blad::systemu(e, p))
}

/// Stała ścieżka `link` do katalogu `cel`. POSIX: dowiązanie symboliczne, względne, gdy oba leżą w tym samym
/// katalogu (przeniesiony korzeń instalacji działa dalej), podmienione atomowo (nowe obok i podmiana). Windows:
/// junction (bez administratora i trybu dewelopera, których wymaga dowiązanie symboliczne);
/// katalogu nie da się nadpisać, więc podmiana to dwie zmiany nazwy i przez tę chwilę ścieżki nie ma (nieudana
/// druga przywraca stary junction). Resztki przerwanej podmiany (`.<nazwa>.nowy`, `.<nazwa>.stary`) znikają przy
/// następnej. `true` = zmieniono; ten sam cel = nic. W miejscu `link` zwykły plik albo katalog: `FileExistsError`
/// (cudzego nie usuwamy); system plików bez dowiązań (np. exFAT): błąd systemu, a ścieżki zostają z wersją.
pub fn ustaw_dowiazanie(link: &Path, cel: &Path) -> Result<bool, Blad> {
    let link = system::absolute(link.as_os_str()).map_err(Blad::bez_sciezki)?;
    let cel = system::absolute(cel.as_os_str()).map_err(Blad::bez_sciezki)?;
    if !cel.is_dir() {
        return Err(Blad::komunikat(
            Rodzaj::BrakPliku,
            format!("nie ma katalogu {}", cel.display()),
        ));
    }
    if let Some(teraz) = cel_dowiazania(&link)? {
        let prawdziwy = system::realpath(cel.as_os_str()).map_err(Blad::bez_sciezki)?;
        if system::normcase(teraz.as_os_str()) == system::normcase(prawdziwy.as_os_str()) {
            return Ok(false);
        }
    }
    if fs::symlink_metadata(&link).is_ok() && !jest_dowiazaniem(&link) {
        return Err(Blad::komunikat(
            Rodzaj::PlikIstnieje,
            format!("w miejscu stałej ścieżki {} jest plik albo katalog", link.display()),
        ));
    }
    let nazwa = system::nazwa(&link);
    if nazwa.is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        let repr = system::repr_napisu(&link.to_string_lossy());
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({repr}) has an empty name"),
        ));
    }
    let katalog = rodzic(&link);
    let obok = |koncowka: &str| {
        let mut n = OsString::from(".");
        n.push(nazwa);
        n.push(koncowka);
        katalog.join(n)
    };
    let nowy = obok(".nowy");
    usun_dowiazanie(&nowy)?;
    utworz_katalogi(&katalog)?; // kod spoza <program>/app (instalacja z checkoutu)
    #[cfg(unix)]
    {
        let tresc: &Path = if rodzic(&cel) == katalog {
            Path::new(system::nazwa(&cel))
        } else {
            &cel
        };
        std::os::unix::fs::symlink(tresc, &nowy).map_err(|e| Blad::systemu2(e, tresc, &nowy))?;
        zamien(&nowy, &link).map_err(|e| Blad::systemu2(e, &nowy, &link))?;
        Ok(true)
    }
    #[cfg(windows)]
    {
        let stary = obok(".stary");
        system::windows::utworz_junction(&cel, &nowy).map_err(Blad::bez_sciezki)?;
        usun_dowiazanie(&stary)?;
        if fs::symlink_metadata(&link).is_ok() {
            zamien(&link, &stary).map_err(|e| Blad::systemu2(e, &link, &stary))?;
        }
        if let Err(e) = zamien(&nowy, &link) {
            if fs::symlink_metadata(&stary).is_ok() && fs::symlink_metadata(&link).is_err() {
                zamien(&stary, &link).map_err(|e| Blad::systemu2(e, &stary, &link))?;
            }
            usun_dowiazanie(&nowy)?;
            return Err(Blad::systemu2(e, &nowy, &link));
        }
        let _ = usun_dowiazanie(&stary); // resztka zniknie przy następnej podmianie
        Ok(true)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    fn odmowa() -> io::Error {
        #[cfg(unix)]
        {
            io::Error::from_raw_os_error(libc::EACCES)
        }
        #[cfg(windows)]
        {
            io::Error::from_raw_os_error(5)
        }
    }

    fn bez_przerwania() -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn zapisz_atomowo_i_zamek() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("a").join("stan.json");
        zapisz_atomowo(&p, b"{\"a\": 1}\n", None, 20).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"{\"a\": 1}\n");
        zapisz_atomowo(&p, b"\x00\x01", None, 20).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"\x00\x01");
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        let zamek = t.sciezka().join("zamek");
        let blokada = Zamek::new(&zamek, true).zajmij(&mut bez_przerwania).unwrap();
        let drugi = Zamek::new(&zamek, false).zajmij(&mut bez_przerwania).unwrap_err();
        #[cfg(unix)]
        assert_eq!(
            drugi.zrodlo_systemu().and_then(io::Error::raw_os_error),
            Some(libc::EWOULDBLOCK)
        );
        #[cfg(windows)]
        assert!(matches!(
            drugi,
            Blad::Komunikat {
                rodzaj: Rodzaj::Zajety,
                ..
            }
        ));
        blokada.zwolnij().unwrap();
        Zamek::new(&zamek, false)
            .zajmij(&mut bez_przerwania)
            .unwrap()
            .zwolnij()
            .unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn zapis_ma_prawa_pliku_tymczasowego_albo_podane() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let p = t.sciezka().join("x");
        zapisz_atomowo(&p, b"x", None, 20).unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        zapisz_atomowo(&p, b"x", Some(0o644), 20).unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o644);
    }

    #[test]
    fn zero_prob_zapisu_zostawia_cel_bez_zmian() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("x");
        zapisz_atomowo(&p, b"nowe", None, 0).unwrap();
        assert!(!p.exists());
        assert_eq!(fs::read_dir(t.sciezka()).unwrap().count(), 0);
    }

    #[test]
    fn odczyt_w_trakcie_podmiany_pliku() {
        // Windows: chwilowa odmowa dostępu przy otwarciu (inny proces podmienia plik) to kolejna próba
        let mut proby = 0;
        let wynik = ponawiaj(10, Duration::ZERO, true, || {
            proby += 1;
            if proby < 3 { Err(odmowa()) } else { Ok("treść") }
        });
        assert_eq!(wynik.unwrap().unwrap(), "treść");
        assert_eq!(proby, 3);
        // POSIX: rename nie blokuje czytelników, błąd dostępu jest prawdziwy: jedna próba
        proby = 0;
        let wynik = ponawiaj(10, Duration::ZERO, false, || {
            proby += 1;
            Err::<(), _>(odmowa())
        });
        assert!(system::odmowa_dostepu(&wynik.unwrap().unwrap_err()));
        assert_eq!(proby, 1);
        // trwała odmowa: wszystkie próby, potem błąd; inny błąd od razu
        proby = 0;
        let wynik = ponawiaj(4, Duration::ZERO, true, || {
            proby += 1;
            Err::<(), _>(odmowa())
        });
        assert!(wynik.unwrap().is_err() && proby == 4);
        proby = 0;
        let wynik = ponawiaj(4, Duration::ZERO, true, || {
            proby += 1;
            Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
        });
        assert!(wynik.unwrap().is_err() && proby == 1);
        assert!(ponawiaj(0, Duration::ZERO, true, || Ok(())).is_none());
    }

    #[test]
    fn czytaj_tekst_jak_read_text() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("t.json");
        fs::write(&p, b"\xef\xbb\xbf{\r\n\"a\": 1\r}").unwrap();
        assert_eq!(czytaj_tekst(&p, Kodowanie::Utf8Sig, 10).unwrap(), "{\n\"a\": 1\n}");
        assert_eq!(czytaj_tekst(&p, Kodowanie::Utf8, 10).unwrap(), "\u{feff}{\n\"a\": 1\n}");
        assert!(matches!(
            czytaj(&p, 0),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Nieosiagalne,
                ..
            })
        ));
        let brak = czytaj(&t.sciezka().join("nie-ma"), 10).unwrap_err();
        assert_eq!(
            brak.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
        fs::write(&p, b"a\xff").unwrap();
        assert!(matches!(
            czytaj_tekst(&p, Kodowanie::Utf8, 10),
            Err(Blad::Utf8 {
                start: 1,
                koniec: 2,
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn chron_tylko_wlasciciel() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let p = t.sciezka().join(".env");
        fs::write(&p, "A=1\n").unwrap();
        chron(&p, None).unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&p).unwrap(), "A=1\n");
        chron(t.sciezka(), None).unwrap();
        assert_eq!(fs::metadata(t.sciezka()).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(chron(&t.sciezka().join("nie-ma"), Some(false)).is_err());
    }

    #[test]
    fn flagi_procesu_w_tle() {
        // CREATE_NO_WINDOW i CREATE_NEW_PROCESS_GROUP, bez DETACHED_PROCESS (wyklucza się z CREATE_NO_WINDOW)
        assert_eq!(FLAGI_TLA_WINDOWS, 0x0800_0000 | 0x0000_0200);
        assert_eq!(flagi_tla(), if WINDOWS { FLAGI_TLA_WINDOWS } else { 0 });
    }

    #[test]
    fn zlamany_junction_na_windows_usuwany_jak_katalog() {
        // isdir=False (cel zniknął), isjunction=True: rmdir, nie unlink
        assert!(przez_rmdir(true, || false, || true));
        assert!(przez_rmdir(true, || true, || false));
        assert!(!przez_rmdir(true, || false, || false));
        assert!(!przez_rmdir(false, || true, || true));
    }

    #[test]
    fn nowe_linie_jak_tryb_tekstowy() {
        assert_eq!(nowe_linie("a\r\nb\rc\n\r\n"), "a\nb\nc\n\n");
        assert!(matches!(nowe_linie("bez powrotu\n"), Cow::Borrowed("bez powrotu\n")));
        let t = Katalog::nowy();
        assert!(Zamek::new(&t.sciezka().join("z"), true).czekaj());
        assert!(!Zamek::new(&t.sciezka().join("z"), false).czekaj());
    }

    #[cfg(unix)]
    #[test]
    fn program_z_podanej_sciezki() {
        let t = Katalog::nowy();
        assert_eq!(program("sh".as_ref(), Some(t.sciezka().as_os_str())), None);
        assert!(program("sh".as_ref(), Some("/bin:/usr/bin".as_ref())).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn stale_sciezki_przelaczane_z_wersja() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        let (stara, nowa) = (app.join("aaaa"), app.join("bbbb"));
        fs::create_dir_all(&stara).unwrap();
        fs::create_dir_all(&nowa).unwrap();
        let kod = app.join("current");
        assert!(ustaw_dowiazanie(&kod, &stara).unwrap());
        assert!(jest_dowiazaniem(&kod));
        assert_eq!(fs::read_link(&kod).unwrap(), PathBuf::from("aaaa")); // ten sam katalog: dowiązanie względne
        assert_eq!(cel_dowiazania(&kod).unwrap(), Some(stara.canonicalize().unwrap()));
        assert!(!ustaw_dowiazanie(&kod, &stara).unwrap()); // drugi przebieg: nic
        // resztka przerwanej podmiany znika przy następnej
        assert!(ustaw_dowiazanie(&app.join(".current.nowy"), &stara).unwrap());
        assert!(ustaw_dowiazanie(&kod, &nowa).unwrap());
        assert!(!app.join(".current.nowy").exists());
        assert_eq!(cel_dowiazania(&kod).unwrap(), Some(nowa.canonicalize().unwrap()));
        // cel w innym katalogu: dowiązanie bezwzględne
        let venv = t.sciezka().join("venvs").join("narzedzia");
        assert!(ustaw_dowiazanie(&venv, &nowa).unwrap());
        assert_eq!(fs::read_link(&venv).unwrap(), nowa);
        // cel zniknął: dowiązanie jest, celu nie ma
        fs::remove_dir(&nowa).unwrap();
        assert!(jest_dowiazaniem(&venv) && cel_dowiazania(&venv).unwrap().is_none());
        // cudzy katalog w miejscu stałej ścieżki zostaje, błąd
        usun_dowiazanie(&kod).unwrap();
        assert!(!jest_dowiazaniem(&kod) && stara.is_dir());
        usun_dowiazanie(&kod).unwrap(); // brak wpisu to nic
        fs::create_dir(&kod).unwrap();
        let blad = ustaw_dowiazanie(&kod, &stara).unwrap_err();
        assert!(
            matches!(
                blad,
                Blad::Komunikat {
                    rodzaj: Rodzaj::PlikIstnieje,
                    ..
                }
            ) && kod.is_dir()
        );
        let blad = ustaw_dowiazanie(&app.join("x"), &t.sciezka().join("nie-ma")).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakPliku,
                ..
            }
        ));
    }
}
