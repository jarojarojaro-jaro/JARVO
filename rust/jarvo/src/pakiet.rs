//! Dystrybucja jednoplikowa `jarvo`: rozpakowanie osadzonego pakietu przy `instaluj` i `up`.
//!
//! Kontrakt:
//! - Binarka zbudowana bez `JARVO_PAKIET`/`JARVO_PAKIET_SHA` (`cfg(not(jarvo_pakiet))`) oraz binarka, obok
//!   której leży kod Jarva (`vendor/natywne.lock.json` albo `jarvo/start.py`), działa jak dotąd.
//! - Przy `instaluj` i `up` bez kodu obok: przed zmianami sprawdzamy `instalator::korzen_nieosobny`, odmawiamy
//!   dowiązań na ścieżce celu (`root`, `program`, `program/app`, `stan`, `<program>/app/<sha12>`), tworzymy
//!   katalogi z uprawnieniami właściciela (`przenosne::chron`) i bierzemy zamek `<stan>/pakiet.lock`.
//! - Pod zamkiem: jeśli `<program>/app/<sha12>` już istnieje i jest kompletem z tym samym SHA, używamy go
//!   (ponowienie po przerwaniu); cudzy albo niepełny cel to błąd, nigdy nie kasujemy ani nie nadpisujemy.
//! - Nowy prywatny katalog tymczasowy w `<program>/app` dostaje rozpakowany przez `pobieracz::rozpakuj`
//!   tar.gz bez prefiksu; do `bin/jarvo(.exe)` idzie kopia bieżącej binarki (0755), do `.jarvo-wersja` pełny
//!   SHA z nową linią, a katalog jest przenoszony atomowo (z ponowieniem na Windows) na `<program>/app/<sha12>`.
//! - Zamek zwalniamy przed uruchomieniem `<program>/app/<sha12>/bin/jarvo(.exe)` z `instaluj`, `--korzen
//!   <root>` i tymi samymi opcjami co wywołanie (`up` woła domyślne opcje), żeby polecenie i usługi używały
//!   docelowej ścieżki. Bez Pythona, bez zakleszczenia.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::{Blad, Rodzaj, instalator, manifest, pobieracz, przenosne, system};

#[cfg(jarvo_pakiet)]
static ARCHIWUM: &[u8] = include_bytes!(env!("JARVO_PAKIET"));
#[cfg(jarvo_pakiet)]
const SHA_KOMITU: &str = env!("JARVO_PAKIET_SHA");

/// Osadzone archiwum i SHA commita albo `None` w zwykłej binarce bez pakietu.
fn osadzone() -> Option<(&'static [u8], &'static str)> {
    #[cfg(jarvo_pakiet)]
    {
        Some((ARCHIWUM, SHA_KOMITU))
    }
    #[cfg(not(jarvo_pakiet))]
    {
        None
    }
}

/// Czy `app` to kod Jarva (manifest natywny albo `jarvo/start.py`), a nie katalog obok samej binarki.
fn ma_kod(app: &Path) -> bool {
    app.join("jarvo").join("start.py").is_file() || manifest::sciezka_locka(app).is_file()
}

fn poprawny_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Obsługa `instaluj`/`up` z dystrybucji jednoplikowej. `None`: normalna instalacja z kodu obok binarki.
/// `Some(kod)`: pakiet rozpakowany i uruchomiona skopiowana binarka (albo wypisany błąd).
pub(crate) fn sprobuj(
    u: &Uklad,
    app: &Path,
    autostart: bool,
    web_lokalnie: bool,
    start: bool,
    bez_path: bool,
) -> Option<i32> {
    let (archiwum, sha) = osadzone()?;
    if ma_kod(app) {
        return None;
    }
    let sha = sha.to_ascii_lowercase();
    if !poprawny_sha(&sha) {
        eprintln!("BŁĄD: osadzony JARVO_PAKIET_SHA nie jest 40 znakami hex commita");
        return Some(1);
    }
    let u = match instalator::bezwzgledny(u) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("BŁĄD: {}", crate::zaplecze::blad_z_blad_i(e));
            return Some(1);
        }
    };
    let swiat = instalator::SwiatRdzen;
    match instalator::korzen_nieosobny(&u, &swiat) {
        Ok(None) => {}
        Ok(Some(powod)) => {
            eprintln!(
                "BŁĄD: {powod}. Jarvo potrzebuje osobnego katalogu, bo dostęp do całego korzenia dostaje tylko \
                 właściciel: ustaw JARVO_ROOT na nowy katalog (np. {}) i uruchom polecenie instalacji ponownie.",
                instalator::PRZYKLAD_KORZENIA
            );
            return Some(1);
        }
        Err(e) => {
            eprintln!("BŁĄD: {}", crate::zaplecze::blad_z_blad_i(e));
            return Some(1);
        }
    }
    let binarka = match przygotuj(&u, archiwum, &sha) {
        Ok(binarka) => binarka,
        Err(blad) => {
            eprintln!("BŁĄD: {blad}");
            return Some(1);
        }
    };
    match uruchom(&binarka, &u, autostart, web_lokalnie, start, bez_path) {
        Ok(kod) => Some(kod),
        Err(blad) => {
            eprintln!("BŁĄD: {blad}");
            Some(1)
        }
    }
}

fn sprawdz_dowiazania(sciezki: &[&Path]) -> Result<(), Blad> {
    for p in sciezki {
        if przenosne::jest_dowiazaniem(p) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "{} jest dowiązaniem: odmawiam rozpakowania tam pakietu Jarva",
                    tekst_sciezki(p)
                ),
            ));
        }
    }
    Ok(())
}

fn zwykly_plik(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

fn sprawdz_cel(target: &Path, sha: &str, bin_name: &str) -> Result<Option<PathBuf>, Blad> {
    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Blad::systemu(e, target)),
    };
    if przenosne::jest_dowiazaniem(target) || !meta.is_dir() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje i nie jest katalogiem pakietu Jarva: nie nadpisuję ani nie kasuję",
                tekst_sciezki(target)
            ),
        ));
    }
    let manifest_plik = target.join("vendor").join("natywne.lock.json");
    if !zwykly_plik(&manifest_plik) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje, ale nie ma w nim {}: nie nadpisuję ani nie kasuję",
                tekst_sciezki(target),
                tekst_sciezki(&manifest_plik)
            ),
        ));
    }
    let wersja_plik = target.join(".jarvo-wersja");
    let wersja = przenosne::czytaj_tekst(&wersja_plik, przenosne::Kodowanie::Utf8, 10)
        .ok()
        .and_then(|tekst| system::py_split(&tekst).next().map(str::to_owned));
    if wersja.as_deref() != Some(sha) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje z inną wersją ({}): nie nadpisuję ani nie kasuję",
                tekst_sciezki(target),
                wersja.as_deref().unwrap_or("brak .jarvo-wersja")
            ),
        ));
    }
    let bin = target.join("bin").join(bin_name);
    if !zwykly_plik(&bin) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje, ale nie ma w nim {}: nie nadpisuję ani nie kasuję",
                tekst_sciezki(target),
                tekst_sciezki(&bin)
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta_bin = fs::metadata(&bin).map_err(|e| Blad::systemu(e, &bin))?;
        if meta_bin.permissions().mode() & 0o111 == 0 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "{} nie ma prawa wykonywania: nie nadpisuję ani nie kasuję",
                    tekst_sciezki(&bin)
                ),
            ));
        }
    }
    Ok(Some(bin))
}

fn przygotuj_lock(lock: &Path) -> Result<(), Blad> {
    if przenosne::jest_dowiazaniem(lock) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} jest dowiązaniem: odmawiam rozpakowania tam pakietu Jarva",
                tekst_sciezki(lock)
            ),
        ));
    }
    let mut opcje = OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o600);
    }
    match opcje.open(lock) {
        Ok(_) => przenosne::chron(lock, Some(false)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(Blad::systemu(e, lock)),
    }
}

fn utworz_tymczasowe(app_dir: &Path) -> Result<(PathBuf, PathBuf, File), Blad> {
    let pid = std::process::id();
    for numer in 0u64..100 {
        let baza = format!(".jarvo-pakiet-{pid}-{numer}");
        let katalog = app_dir.join(&baza);
        match fs::create_dir(&katalog) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &katalog)),
        }
        if let Err(blad) = przenosne::chron(&katalog, Some(true)) {
            let _ = fs::remove_dir(&katalog);
            return Err(blad);
        }
        let archiwum = app_dir.join(format!("{baza}.tar.gz"));
        let mut opcje = OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&archiwum) {
            Ok(plik) => return Ok((katalog, archiwum, plik)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_dir(&katalog);
                continue;
            }
            Err(e) => {
                let _ = fs::remove_dir(&katalog);
                return Err(Blad::systemu(e, &archiwum));
            }
        }
    }
    Err(Blad::komunikat(
        Rodzaj::System,
        "nie utworzyłem prywatnego katalogu tymczasowego dla pakietu Jarva",
    ))
}

fn przenies_z_ponowieniem(z: &Path, na: &Path) -> io::Result<()> {
    let mut proba = 0u64;
    loop {
        match fs::rename(z, na) {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && system::odmowa_dostepu(&e) && proba < 11 => {
                proba += 1;
                std::thread::sleep(std::time::Duration::from_millis(50 * proba));
            }
            Err(e) => return Err(e),
        }
    }
}

#[derive(Debug, Default)]
struct Sprzatanie {
    katalog: Option<PathBuf>,
    plik: Option<PathBuf>,
}

impl Drop for Sprzatanie {
    fn drop(&mut self) {
        if let Some(plik) = self.plik.take() {
            let _ = przenosne::usun_plik(&plik);
        }
        if let Some(katalog) = self.katalog.take() {
            let mut przerwanie = || Ok::<(), io::Error>(());
            let _ = pobieracz::usun_drzewo(&katalog, &mut przerwanie);
        }
    }
}

fn przygotuj(u: &Uklad, archiwum: &[u8], sha: &str) -> Result<PathBuf, Blad> {
    let app_dir = u.program.join("app");
    let sha12 = &sha[..12];
    let target = app_dir.join(sha12);
    let bin_name = if sciezki::WINDOWS { "jarvo.exe" } else { "jarvo" };

    sprawdz_dowiazania(&[
        u.root.as_path(),
        u.program.as_path(),
        app_dir.as_path(),
        u.stan.as_path(),
        target.as_path(),
    ])?;
    if let Some(binarka) = sprawdz_cel(&target, sha, bin_name)? {
        return Ok(binarka);
    }

    for katalog in [
        u.root.as_path(),
        u.program.as_path(),
        app_dir.as_path(),
        u.stan.as_path(),
    ] {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    for katalog in [
        u.root.as_path(),
        u.program.as_path(),
        app_dir.as_path(),
        u.stan.as_path(),
    ] {
        przenosne::chron(katalog, Some(true))?;
    }

    let lock = u.stan.join("pakiet.lock");
    przygotuj_lock(&lock)?;
    let zamek = przenosne::Zamek::new(&lock, true);
    let _blokada = zamek.zajmij(&mut || Ok::<(), io::Error>(()))?;

    sprawdz_dowiazania(&[u.program.as_path(), app_dir.as_path()])?;
    if let Some(binarka) = sprawdz_cel(&target, sha, bin_name)? {
        return Ok(binarka);
    }

    let (temp_dir, archiwum_plik, mut plik) = utworz_tymczasowe(&app_dir)?;
    let mut sprzatanie = Sprzatanie {
        katalog: Some(temp_dir.clone()),
        plik: Some(archiwum_plik.clone()),
    };
    plik.write_all(archiwum).map_err(Blad::bez_sciezki)?;
    plik.sync_all().map_err(Blad::bez_sciezki)?;
    drop(plik);
    przenosne::chron(&archiwum_plik, Some(false))?;

    let mut przerwanie = || Ok::<(), io::Error>(());
    pobieracz::rozpakuj(&archiwum_plik, &temp_dir, "tar.gz", 0, None, &mut przerwanie)?;
    przenosne::usun_plik(&archiwum_plik).map_err(|e| Blad::systemu(e, &archiwum_plik))?;
    sprzatanie.plik = None;
    przenosne::chron(&temp_dir, Some(true))?;

    let manifest_plik = temp_dir.join("vendor").join("natywne.lock.json");
    if !zwykly_plik(&manifest_plik) {
        return Err(Blad::komunikat(
            Rodzaj::Pobieranie,
            format!("pakiet Jarva nie zawiera {}", tekst_sciezki(&manifest_plik)),
        ));
    }

    let bin_dir = temp_dir.join("bin");
    match fs::symlink_metadata(&bin_dir) {
        Ok(meta) if meta.is_dir() && !przenosne::jest_dowiazaniem(&bin_dir) => {}
        Ok(_) => {
            return Err(Blad::komunikat(
                Rodzaj::Pobieranie,
                format!("{} w pakiecie Jarva nie jest katalogiem", tekst_sciezki(&bin_dir)),
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&bin_dir).map_err(|e| Blad::systemu(e, &bin_dir))?;
        }
        Err(e) => return Err(Blad::systemu(e, &bin_dir)),
    }
    przenosne::chron(&bin_dir, Some(true))?;

    let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;
    let cel_bin = bin_dir.join(bin_name);
    if fs::symlink_metadata(&cel_bin).is_ok() {
        return Err(Blad::komunikat(
            Rodzaj::Pobieranie,
            format!("pakiet Jarva zawiera {}, a ma być bez binarki", tekst_sciezki(&cel_bin)),
        ));
    }
    skopiuj_binarke(&exe, &cel_bin)?;

    let plik_wersji = temp_dir.join(".jarvo-wersja");
    if przenosne::jest_dowiazaniem(&plik_wersji) {
        return Err(Blad::komunikat(
            Rodzaj::Pobieranie,
            format!("{} w pakiecie Jarva jest dowiązaniem", tekst_sciezki(&plik_wersji)),
        ));
    }
    let tresc_wersji = format!("{sha}\n");
    przenosne::zapisz_atomowo(&plik_wersji, tresc_wersji.as_bytes(), Some(0o600), 20)?;
    przenosne::chron(&plik_wersji, Some(false))?;

    if let Some(binarka) = sprawdz_cel(&target, sha, bin_name)? {
        return Ok(binarka);
    }
    match przenies_z_ponowieniem(&temp_dir, &target) {
        Ok(()) => {
            sprzatanie.katalog = None;
            Ok(target.join("bin").join(bin_name))
        }
        Err(e) => {
            if let Some(binarka) = sprawdz_cel(&target, sha, bin_name)? {
                return Ok(binarka);
            }
            Err(Blad::systemu2(e, &temp_dir, &target))
        }
    }
}

fn skopiuj_binarke(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let mut zrodlo_plik = File::open(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let mut opcje = OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o755);
    }
    let mut cel_plik = opcje.open(cel).map_err(|e| Blad::systemu(e, cel))?;
    io::copy(&mut zrodlo_plik, &mut cel_plik).map_err(Blad::bez_sciezki)?;
    cel_plik.sync_all().map_err(Blad::bez_sciezki)?;
    drop(cel_plik);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(cel, fs::Permissions::from_mode(0o755)).map_err(|e| Blad::systemu(e, cel))?;
    }
    Ok(())
}

fn uruchom(
    binarka: &Path,
    u: &Uklad,
    autostart: bool,
    web_lokalnie: bool,
    start: bool,
    bez_path: bool,
) -> Result<i32, Blad> {
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    let mut polecenie = Command::new(binarka);
    polecenie.arg("--korzen").arg(&u.root).arg("instaluj");
    if !autostart {
        polecenie.arg("--bez-autostartu");
    }
    if web_lokalnie {
        polecenie.arg("--web-lokalnie");
    }
    if !start {
        polecenie.arg("--bez-startu");
    }
    if bez_path {
        polecenie.arg("--bez-path");
    }
    let status = polecenie.status().map_err(|e| Blad::systemu(e, binarka))?;
    if let Some(kod) = status.code() {
        return Ok(kod);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sygnal) = status.signal() {
            return Ok(128 + sygnal);
        }
    }
    Ok(1)
}
