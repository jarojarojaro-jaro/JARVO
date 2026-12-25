//! Dystrybucja jednoplikowa `jarvo`: rozpakowanie osadzonego pakietu przy `instaluj` i `up`.
//!
//! Bez pakietu albo z kodem Jarva obok binarki (`jarvo/start.py`, `vendor/natywne.lock.json`) zwracamy `None`
//! i działa zwykły instalator. Inaczej pod `<program>/app/<sha12>` trafia rozpakowane archiwum z kopią bieżącej
//! binarki i `.jarvo-wersja` (pełny SHA), a zamek `<stan>/pakiet.lock` zwalniamy przed startem skopiowanej
//! binarki z `instaluj --korzen <root>`. Istniejący cel używamy tylko, gdy ma ten sam SHA i binarkę o tym samym
//! SHA-256; dowiązań na ścieżce celu ani w celu nie akceptujemy.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::skrot::plik_hex;
use jarvo_fundament::{Blad, Rodzaj, przenosne, system};
use jarvo_logika_instalacji::{instalator, manifest, pobieracz};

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
    let u = match instalator::bezwzgledny(u) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("BŁĄD: {}", crate::zaplecze::blad_z_blad_i(e));
            return Some(1);
        }
    };
    let swiat = jarvo_instalacja::SwiatNatywny::nowy(app.to_path_buf());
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
    let binarka = match przygotuj(&u, archiwum, sha) {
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

fn blad_dowiazania(p: &Path) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!(
            "{} jest dowiązaniem: odmawiam rozpakowania tam pakietu Jarva",
            tekst_sciezki(p)
        ),
    )
}

fn sprawdz_dowiazanie(p: &Path) -> Result<(), Blad> {
    if przenosne::jest_dowiazaniem(p) {
        return Err(blad_dowiazania(p));
    }
    Ok(())
}

fn sprawdz_dowiazania(sciezki: &[&Path]) -> Result<(), Blad> {
    for p in sciezki {
        sprawdz_dowiazanie(p)?;
    }
    Ok(())
}

fn zwykly_plik(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

fn nazwa_panelu(bin_name: &str) -> &'static str {
    if bin_name.ends_with(".exe") {
        "jarvo-panel.exe"
    } else {
        "jarvo-panel"
    }
}

fn panel_w_pakiecie(p: &Path) -> Result<(), Blad> {
    if przenosne::jest_dowiazaniem(p) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{} w pakiecie Jarva jest dowiązaniem", tekst_sciezki(p)),
        ));
    }
    if !zwykly_plik(p) {
        return Err(Blad::komunikat(
            Rodzaj::Pobieranie,
            format!("pakiet Jarva nie zawiera {}", tekst_sciezki(p)),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(Blad::komunikat(
                Rodzaj::Pobieranie,
                format!("{} w pakiecie Jarva nie ma prawa wykonywania", tekst_sciezki(p)),
            ));
        }
    }
    Ok(())
}

fn sprawdz_cel(target: &Path, sha: &str, bin_name: &str, zrodlo: &Path) -> Result<Option<PathBuf>, Blad> {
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
    let vendor = target.join("vendor");
    let bin_dir = target.join("bin");
    sprawdz_dowiazania(&[vendor.as_path(), bin_dir.as_path()])?;
    let manifest_plik = vendor.join("natywne.lock.json");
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
    sprawdz_dowiazanie(&wersja_plik)?;
    let wersja_tekst = przenosne::czytaj_tekst(&wersja_plik, przenosne::Kodowanie::Utf8, 10).ok();
    let wersja = wersja_tekst.as_deref().and_then(|tekst| system::py_split(tekst).next());
    if wersja != Some(sha) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje z inną wersją ({}): nie nadpisuję ani nie kasuję",
                tekst_sciezki(target),
                wersja.unwrap_or("brak .jarvo-wersja")
            ),
        ));
    }
    let bin = bin_dir.join(bin_name);
    sprawdz_dowiazanie(&bin)?;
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
    let skrot_celu = plik_hex(&bin, &mut || Ok(()))?;
    let skrot_zrodla = plik_hex(zrodlo, &mut || Ok(()))?;
    if skrot_celu != skrot_zrodla {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} nie jest kopią bieżącej binarki Jarva: odmawiam uruchomienia podmienionej binarki",
                tekst_sciezki(&bin)
            ),
        ));
    }
    let panel = bin_dir.join(nazwa_panelu(bin_name));
    sprawdz_dowiazanie(&panel)?;
    if !zwykly_plik(&panel) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} już istnieje, ale nie ma w nim {}: nie nadpisuję ani nie kasuję",
                tekst_sciezki(target),
                tekst_sciezki(&panel)
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta_panel = fs::metadata(&panel).map_err(|e| Blad::systemu(e, &panel))?;
        if meta_panel.permissions().mode() & 0o111 == 0 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "{} nie ma prawa wykonywania: nie nadpisuję ani nie kasuję",
                    tekst_sciezki(&panel)
                ),
            ));
        }
    }
    Ok(Some(bin))
}

fn przygotuj_lock(lock: &Path) -> Result<(), Blad> {
    sprawdz_dowiazanie(lock)?;
    let mut opcje = OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o600);
    }
    match opcje.open(lock) {
        Ok(_) => przenosne::chron(lock, Some(false)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => sprawdz_dowiazanie(lock),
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
    let lock = u.stan.join("pakiet.lock");
    let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;

    sprawdz_dowiazania(&[
        u.root.as_path(),
        u.program.as_path(),
        app_dir.as_path(),
        u.stan.as_path(),
        lock.as_path(),
        target.as_path(),
    ])?;
    if let Some(binarka) = sprawdz_cel(&target, sha, bin_name, &exe)? {
        return Ok(binarka);
    }

    for katalog in [
        u.root.as_path(),
        u.program.as_path(),
        app_dir.as_path(),
        u.stan.as_path(),
    ] {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
        przenosne::chron(katalog, Some(true))?;
    }
    przygotuj_lock(&lock)?;
    let zamek = przenosne::Zamek::new(&lock, true);
    let _blokada = zamek.zajmij(&mut || Ok::<(), io::Error>(()))?;

    if let Some(binarka) = sprawdz_cel(&target, sha, bin_name, &exe)? {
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

    let cel_bin = bin_dir.join(bin_name);
    if fs::symlink_metadata(&cel_bin).is_ok() {
        return Err(Blad::komunikat(
            Rodzaj::Pobieranie,
            format!("pakiet Jarva zawiera {}, a ma być bez binarki", tekst_sciezki(&cel_bin)),
        ));
    }
    let cel_panel = bin_dir.join(nazwa_panelu(bin_name));
    panel_w_pakiecie(&cel_panel)?;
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

    if fs::symlink_metadata(&target).is_ok() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{} pojawił się w trakcie instalacji: nie nadpisuję ani nie kasuję",
                tekst_sciezki(&target)
            ),
        ));
    }
    match przenies_z_ponowieniem(&temp_dir, &target) {
        Ok(()) => {
            sprzatanie.katalog = None;
            Ok(target.join("bin").join(bin_name))
        }
        Err(e) => Err(Blad::systemu2(e, &temp_dir, &target)),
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

#[cfg(test)]
mod testy {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            static KOLEJNY: AtomicU64 = AtomicU64::new(0);
            let k = std::env::temp_dir().join(format!(
                "jarvo-pakiet-{}-{}",
                std::process::id(),
                KOLEJNY.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&k).unwrap();
            Katalog(k)
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn odmawia_podmienionej_binarki_w_istniejacym_celu() {
        let t = Katalog::nowy();
        let sha = "a".repeat(40);
        let cel = t.0.join(&sha[..12]);
        let bin = cel.join("bin").join("jarvo");
        fs::create_dir_all(cel.join("vendor")).unwrap();
        fs::create_dir_all(cel.join("bin")).unwrap();
        fs::write(cel.join("vendor").join("natywne.lock.json"), "{}").unwrap();
        fs::write(cel.join(".jarvo-wersja"), format!("{sha}\n")).unwrap();
        fs::write(&bin, b"obca binarka").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let zrodlo = t.0.join("biezaca-binarka");
        fs::write(&zrodlo, b"biezaca binarka").unwrap();
        let blad = sprawdz_cel(&cel, &sha, "jarvo", &zrodlo).unwrap_err();
        assert!(blad.to_string().contains("podmienion"), "{blad}");
    }
}
