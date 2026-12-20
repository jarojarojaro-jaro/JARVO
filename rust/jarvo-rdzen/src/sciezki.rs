//! Katalogi instalacji natywnej na Windows, macOS i Linuksie (docs/NATYWNIE.md, sekcja c1).
//!
//! ```text
//! <root>      Windows %LOCALAPPDATA%\Jarvo, macOS ~/.jarvo, Linux ${XDG_DATA_HOME:-~/.local/share}/jarvo
//! <program>   <root>/program: kod Jarva, Hermes, Python, narzędzia; wymienny, wersje obok siebie, ścieżka ASCII
//! <dane>      <root>/dane = HERMES_HOME Jarva (profile, sesje, skarbiec, sekrety); przeżywa aktualizacje
//! <stan>      <root>/stan: środowisko procesów, dziennik zmian hosta, blokady bramy, kanał nadzorcy
//! logi        Windows i macOS <root>/logi, Linux ${XDG_STATE_HOME:-~/.local/state}/jarvo/logi
//! cache       Windows i macOS <root>/cache, Linux ${XDG_CACHE_HOME:-~/.cache}/jarvo
//! build       <root>/build: wynik scripts/build.py (odtwarzalny)
//! nakladka    <root>/nakladka: nakładka prywatna z własnymi agentami (docs/FLEET.md „Agenci biznesowi”), gdy jest;
//!             JARVO_NAKLADKA wskazuje inny katalog
//! ```
//!
//! `JARVO_ROOT` przenosi wszystko pod inny korzeń (testy, CI, druga instalacja); równy domyślnemu korzeniowi niczego
//! nie przenosi (na Linuksie logi i cache zostają w katalogach XDG, inaczej proces z tą zmienną zakładałby drugie).
//! Jarvo nie używa domyślnego katalogu Hermesa (%LOCALAPPDATA%\hermes, ~/.hermes): prywatny Hermes właściciela
//! i Jarvo mają się nie widzieć.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::blad::{Blad, Rodzaj};
use crate::otoczenie::{Bez, Otoczenie};
use crate::system;

/// Ten kod działa na Windows.
pub const WINDOWS: bool = cfg!(windows);
/// Ten kod działa na macOS.
pub const MACOS: bool = cfg!(target_os = "macos");
/// Ten kod działa na Linuksie.
pub const LINUX: bool = cfg!(target_os = "linux");

/// Klucze platform z manifestu (vendor/zrodla.yaml, pole `pliki`).
pub const PLATFORMY: [&str; 5] = [
    "windows-x64",
    "windows-arm64",
    "macos-arm64",
    "linux-x64",
    "linux-arm64",
];

/// Klucz rejestru Windows z architekturą procesora (jak w bootstrapie install.ps1).
pub const KLUCZ_ARCHITEKTURY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// Zmienne otoczenia, z których korzystają `uklad` i `korzen`.
pub const ZMIENNE_UKLADU: [&str; 5] = [
    "JARVO_ROOT",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
];

/// Zmienne otoczenia, z których korzysta `nakladka`.
pub const ZMIENNE_NAKLADKI: [&str; 1] = ["JARVO_NAKLADKA"];

/// Architektura procesora Windows z rejestru (jak bootstrap install.ps1), także z procesu x64 w emulacji na ARM64:
/// Python Jarva na Windows arm64 to x64 (python-build-standalone), a architektura procesu zależy od otoczenia,
/// w którym go uruchomiono (CI natywnie, WARM: dwa przebiegi, dwie platformy). Poza Windows i bez wpisu w rejestrze:
/// `PROCESSOR_ARCHITEW6432`, potem architektura komputera.
pub fn maszyna_windows() -> String {
    #[cfg(windows)]
    {
        if let Some(wartosc) = system::windows::wartosc_rejestru(KLUCZ_ARCHITEKTURY, "PROCESSOR_ARCHITECTURE") {
            return wartosc;
        }
    }
    std::env::var("PROCESSOR_ARCHITEW6432")
        .ok()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(system::maszyna)
}

/// Klucz platformy z manifestu dla systemu (`sys.platform`, domyślnie ten) i architektury (domyślnie ta).
/// macOS Intel nie jest wspierany (decyzja I06).
pub fn platforma(system: Option<&str>, maszyna: Option<&str>) -> Result<String, Blad> {
    let system = system
        .filter(|s| !s.is_empty())
        .unwrap_or(system::SYS_PLATFORM)
        .to_lowercase();
    let windows = system.starts_with("win") || system == "nt";
    let z_rejestru = if maszyna.is_none() && windows && WINDOWS {
        Some(maszyna_windows())
    } else {
        None
    };
    let maszyna = z_rejestru
        .as_deref()
        .or(maszyna)
        .filter(|m| !m.is_empty())
        .map_or_else(system::maszyna, str::to_owned)
        .to_lowercase();
    let arm = ["arm64", "aarch64", "armv8", "armv8l"].contains(&maszyna.as_str()) || maszyna.starts_with("arm64");
    if windows {
        return Ok(if arm { "windows-arm64" } else { "windows-x64" }.to_owned());
    }
    if system == "darwin" {
        if !arm {
            return Err(Blad::komunikat(
                Rodzaj::Uklad,
                "Jarvo nie działa na Macach z procesorem Intel: Hermes ich nie wspiera (docs/NATYWNIE.md, decyzja I06). \
                 Potrzebny Mac z Apple Silicon (M1 i nowsze).",
            ));
        }
        return Ok("macos-arm64".to_owned());
    }
    if system.starts_with("linux") {
        return Ok(if arm { "linux-arm64" } else { "linux-x64" }.to_owned());
    }
    Err(Blad::komunikat(
        Rodzaj::Uklad,
        format!(
            "Nieznany system {}: Jarvo działa na Windows 10/11, macOS (Apple Silicon) i Linuksie.",
            system::repr_napisu(&system)
        ),
    ))
}

/// Katalog domowy użytkownika Windows: `USERPROFILE` procesu, inaczej `Path.home()`.
fn domowy_windows() -> Result<PathBuf, Blad> {
    match std::env::var_os("USERPROFILE").filter(|w| !w.is_empty()) {
        Some(profil) => Ok(system::pathlib(&profil)),
        None => system::dom(),
    }
}

/// Korzeń instalacji `<root>` (Pythonowe `sciezki._korzen`).
pub fn korzen(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    if let Some(root) = env.zmienna("JARVO_ROOT") {
        return system::rozwin_dom(&root);
    }
    let sciezka = if WINDOWS {
        let baza = match env.zmienna("LOCALAPPDATA") {
            Some(baza) => PathBuf::from(baza),
            None => domowy_windows()?.join("AppData").join("Local"),
        };
        baza.join("Jarvo")
    } else if MACOS {
        // nie ~/Library/Application Support: spacja w ścieżce psuje niecytowane polecenia w skillach (c1)
        system::dom()?.join(".jarvo")
    } else {
        let baza = match env.zmienna("XDG_DATA_HOME") {
            Some(baza) => PathBuf::from(baza),
            None => system::dom()?.join(".local").join("share"),
        };
        baza.join("jarvo")
    };
    Ok(system::pathlib(sciezka.as_os_str()))
}

/// Ta sama ścieżka po `os.path.abspath` i `os.path.normcase`.
fn ta_sama(a: &Path, b: &Path) -> Result<bool, Blad> {
    let pelna = |p: &Path| {
        system::abspath(p.as_os_str())
            .map(|a| system::normcase(a.as_os_str()))
            .map_err(Blad::bez_sciezki)
    };
    Ok(pelna(a)? == pelna(b)?)
}

/// Na Windows krótka nazwa 8.3 istniejącej ścieżki (GetShortPathNameW), gdy pełna ma znaki spoza ASCII. `None`:
/// ścieżka zostaje bez zmian (inny system, sama ASCII, nie istnieje albo system nie podał krótkiej nazwy ASCII).
/// espeak-ng, OpenCV i Tesseract mają wąskie API ścieżek (B13).
pub fn krotka_sciezka(p: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if system::ascii(p.as_os_str()) || !p.exists() {
            return None;
        }
        system::windows::krotka_nazwa(p).filter(|k| system::ascii(k.as_os_str()))
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        None
    }
}

/// Układ katalogów instalacji.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uklad {
    pub root: PathBuf,
    pub program: PathBuf,
    pub dane: PathBuf,
    pub stan: PathBuf,
    pub logi: PathBuf,
    pub cache: PathBuf,
    pub build: PathBuf,
}

impl Uklad {
    /// Nazwy pól w kolejności klasy Pythona.
    pub const POLA: [&'static str; 7] = ["root", "program", "dane", "stan", "logi", "cache", "build"];

    /// Układ z pól w kolejności `POLA`.
    pub fn z_pol([root, program, dane, stan, logi, cache, build]: [PathBuf; 7]) -> Self {
        Uklad {
            root,
            program,
            dane,
            stan,
            logi,
            cache,
            build,
        }
    }

    /// Pola w kolejności `POLA`.
    pub fn pola(&self) -> [&Path; 7] {
        [
            &self.root,
            &self.program,
            &self.dane,
            &self.stan,
            &self.logi,
            &self.cache,
            &self.build,
        ]
    }

    /// `<dane>/jarvo`: skarbiec, misje, katalogi robocze, skrzynka, modele, konfiguracja Jarva.
    pub fn jarvo_dane(&self) -> PathBuf {
        self.dane.join("jarvo")
    }

    /// Programy tylko dla procesów floty (python3, jarvo-tts, manimgx…), nigdy w PATH właściciela.
    pub fn bin_floty(&self) -> PathBuf {
        self.program.join("bin-floty")
    }

    /// Katalog z poleceniem `jarvo` w PATH właściciela (Windows: jarvo.cmd w `<root>\bin`; macOS i Linux:
    /// ~/.local/bin).
    pub fn bin_wlasciciela(&self) -> Result<PathBuf, Blad> {
        if WINDOWS {
            Ok(self.root.join("bin"))
        } else {
            Ok(system::dom()?.join(".local").join("bin"))
        }
    }

    /// `<root>/nakladka`: miejsce nakładki prywatnej (klon prywatnego repo agentów), gdy nie ma JARVO_NAKLADKA.
    pub fn nakladka_domyslna(&self) -> PathBuf {
        self.root.join("nakladka")
    }

    /// Katalogi, które zakłada instalator (bez katalogu właściciela z poleceniem jarvo).
    pub fn katalogi(&self) -> Vec<PathBuf> {
        let mut k: Vec<PathBuf> = self.pola().iter().map(|p| p.to_path_buf()).collect();
        k.push(self.jarvo_dane());
        k.push(self.bin_floty());
        k
    }
}

/// Układ katalogów dla tego komputera i otoczenia. Nie tworzy niczego na dysku.
pub fn uklad(env: &impl Otoczenie) -> Result<Uklad, Blad> {
    let root = korzen(env)?;
    let (mut logi, mut cache) = if WINDOWS || MACOS {
        (root.join("logi"), root.join("cache"))
    } else {
        let stan_xdg = match env.zmienna("XDG_STATE_HOME") {
            Some(s) => PathBuf::from(s),
            None => system::dom()?.join(".local").join("state"),
        };
        // procesy Jarva mają XDG_CACHE_HOME=<cache>/xdg (srodowisko.py, cache narzędzi floty): instalator wołany
        // z nich (aktualizacja z panelu) liczy ten sam <cache>, a nie <cache>/xdg/jarvo
        let cache = match env.zmienna("XDG_CACHE_HOME").map(|x| system::pathlib(&x)) {
            Some(xdg)
                if system::nazwa(&xdg) == "xdg" && xdg.parent().map(system::nazwa) == Some(OsStr::new("jarvo")) =>
            {
                xdg.parent().map(Path::to_path_buf).unwrap_or(xdg)
            }
            Some(xdg) => xdg.join("jarvo"),
            None => system::dom()?.join(".cache").join("jarvo"),
        };
        (stan_xdg.join("jarvo").join("logi"), cache)
    };
    if env.zmienna("JARVO_ROOT").is_some()
        && !ta_sama(
            &root,
            &korzen(&Bez {
                otoczenie: env,
                nazwa: "JARVO_ROOT",
            })?,
        )?
    {
        (logi, cache) = (root.join("logi"), root.join("cache"));
    }
    let mut program = root.join("program");
    if WINDOWS && !system::ascii(program.as_os_str()) {
        if root.exists()
            && let Some(krotka) = krotka_sciezka(&root)
        {
            program = krotka.join("program");
        }
        if !system::ascii(program.as_os_str()) {
            return Err(Blad::komunikat(
                Rodzaj::Uklad,
                format!(
                    "Ścieżka {} ma znaki spoza ASCII, a system nie podał krótkiej nazwy. Ustaw JARVO_ROOT na katalog \
                     z samymi literami ASCII (np. C:\\Jarvo) i uruchom instalację jeszcze raz.",
                    root.display()
                ),
            ));
        }
    }
    let norm = |p: PathBuf| system::pathlib(p.as_os_str());
    Ok(Uklad {
        dane: root.join("dane"),
        stan: root.join("stan"),
        build: root.join("build"),
        program: norm(program),
        logi: norm(logi),
        cache: norm(cache),
        root,
    })
}

/// Nakładka prywatna tej instalacji: JARVO_NAKLADKA (gdy ustawione, także nieistniejąca: build zgłosi błąd),
/// inaczej `<root>/nakladka`, gdy istnieje; `None` = flota bez nakładki.
pub fn nakladka(u: &Uklad, env: &impl Otoczenie) -> Result<Option<PathBuf>, Blad> {
    if let Some(wartosc) = env
        .zmienna("JARVO_NAKLADKA")
        .map(|w| system::py_strip_os(&w))
        .filter(|w| !w.is_empty())
    {
        return system::rozwin_dom(&wartosc).map(Some);
    }
    let domyslna = u.nakladka_domyslna();
    Ok(domyslna.is_dir().then_some(domyslna))
}

#[cfg(test)]
mod testy {
    use std::ffi::OsStr;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    fn env<'a>(pary: &[(&'a str, &'a Path)]) -> std::collections::HashMap<String, std::ffi::OsString> {
        slownik(pary.iter().map(|(k, v)| (*k, v.as_os_str())))
    }

    #[test]
    fn platforma_bez_intela_na_macu() {
        assert_eq!(platforma(Some("win32"), Some("AMD64")).unwrap(), "windows-x64");
        assert_eq!(platforma(Some("win32"), Some("ARM64")).unwrap(), "windows-arm64");
        assert_eq!(platforma(Some("darwin"), Some("arm64")).unwrap(), "macos-arm64");
        assert_eq!(platforma(Some("linux"), Some("x86_64")).unwrap(), "linux-x64");
        assert_eq!(platforma(Some("linux"), Some("aarch64")).unwrap(), "linux-arm64");
        let blad = platforma(Some("darwin"), Some("x86_64")).unwrap_err();
        assert!(matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::Uklad, tekst } if tekst.contains("Intel")));
        let blad = platforma(Some("SunOS5"), Some("x86_64")).unwrap_err().to_string();
        assert!(blad.starts_with("Nieznany system 'sunos5':"), "{blad}");
        // bez argumentów: ten komputer
        assert!(PLATFORMY.contains(&platforma(None, None).unwrap().as_str()));
    }

    #[test]
    fn uklad_z_jarvo_root() {
        let t = Katalog::nowy();
        let j = t.sciezka().join("j");
        let u = uklad(&env(&[("JARVO_ROOT", &j), ("PATH", Path::new(""))])).unwrap();
        assert!(u.root == j && u.dane == u.root.join("dane") && u.program == u.root.join("program"));
        assert!(u.logi == u.root.join("logi") && u.cache == u.root.join("cache") && u.stan == u.root.join("stan"));
        assert!(u.jarvo_dane() == u.dane.join("jarvo") && u.bin_floty() == u.program.join("bin-floty"));
        assert_eq!(u.katalogi().len(), 9);
        assert_eq!(korzen(&env(&[("JARVO_ROOT", &j)])).unwrap(), j);
    }

    #[cfg(windows)]
    #[test]
    fn uklad_domyslny_windows() {
        let u = uklad(&env(&[("LOCALAPPDATA", Path::new(r"C:\Users\x\AppData\Local"))])).unwrap();
        assert_eq!(u.root, PathBuf::from(r"C:\Users\x\AppData\Local\Jarvo"));
    }

    #[cfg(unix)]
    #[test]
    fn uklad_domyslny_posix() {
        let t = Katalog::nowy();
        let tmp = t.sciezka();
        let (xd, xs, xc) = (tmp.join("xd"), tmp.join("xs"), tmp.join("xc"));
        let xdg = [
            ("XDG_DATA_HOME", xd.as_path()),
            ("XDG_STATE_HOME", xs.as_path()),
            ("XDG_CACHE_HOME", xc.as_path()),
        ];
        let u = uklad(&env(&xdg)).unwrap();
        if MACOS {
            assert!(u.root == system::dom().unwrap().join(".jarvo") && u.logi == u.root.join("logi"));
            return;
        }
        assert!(u.root == xd.join("jarvo") && u.logi == xs.join("jarvo").join("logi"));
        assert_eq!(u.cache, xc.join("jarvo"));
        // JARVO_ROOT równy domyślnemu korzeniowi nic nie przenosi; inny korzeń przenosi wszystko
        let z_rootem = |root: &Path| uklad(&env(&[xdg[0], xdg[1], xdg[2], ("JARVO_ROOT", root)])).unwrap();
        assert_eq!(z_rootem(&xd.join("jarvo")), u);
        let z_ukosnikiem = PathBuf::from(format!("{}/", xd.join("jarvo").display()));
        assert_eq!(z_rootem(&z_ukosnikiem), u);
        let inny = z_rootem(&tmp.join("inny"));
        assert!(inny.logi == tmp.join("inny").join("logi") && inny.cache == tmp.join("inny").join("cache"));
        // otoczenie procesów Jarva (XDG_CACHE_HOME=<cache>/xdg): ten sam <cache>
        let floty = u.cache.join("xdg");
        assert_eq!(uklad(&env(&[xdg[0], xdg[1], ("XDG_CACHE_HOME", &floty)])).unwrap(), u);
    }

    #[test]
    fn nakladka_ze_zmiennej_albo_domyslna() {
        let t = Katalog::nowy();
        let u = uklad(&env(&[("JARVO_ROOT", &t.sciezka().join("root"))])).unwrap();
        assert_eq!(nakladka(&u, &env(&[])).unwrap(), None);
        let inna = t.sciezka().join("inna");
        assert_eq!(nakladka(&u, &env(&[("JARVO_NAKLADKA", &inna)])).unwrap(), Some(inna));
        assert_eq!(
            nakladka(&u, &slownik([("JARVO_NAKLADKA", OsStr::new("  "))])).unwrap(),
            None
        );
        std::fs::create_dir_all(u.nakladka_domyslna()).unwrap();
        assert_eq!(nakladka(&u, &env(&[])).unwrap(), Some(u.nakladka_domyslna()));
    }

    #[test]
    fn uklad_z_pol_w_kolejnosci_pola() {
        let pola = Uklad::POLA.map(|n| PathBuf::from("/x").join(n));
        let u = Uklad::z_pol(pola.clone());
        assert_eq!(u.pola(), pola.each_ref().map(PathBuf::as_path));
        assert_eq!(
            (&u.root, &u.build),
            (&PathBuf::from("/x/root"), &PathBuf::from("/x/build"))
        );
        let bin = u.bin_wlasciciela().unwrap();
        if WINDOWS {
            assert_eq!(bin, pola[0].join("bin"));
        } else {
            assert_eq!(bin, system::dom().unwrap().join(".local").join("bin"));
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn krotka_sciezka_poza_windows_bez_zmian() {
        assert_eq!(krotka_sciezka(Path::new("/zażółć/gęślą")), None);
    }

    #[cfg(windows)]
    #[test]
    fn platforma_windows_z_rejestru_a_nie_z_procesu() {
        let prawdziwa = system::windows::wartosc_rejestru(KLUCZ_ARCHITEKTURY, "PROCESSOR_ARCHITECTURE").unwrap();
        assert_eq!(maszyna_windows(), prawdziwa);
        let oczekiwana = if prawdziwa.eq_ignore_ascii_case("ARM64") {
            "windows-arm64"
        } else {
            "windows-x64"
        };
        assert_eq!(platforma(None, None).unwrap(), oczekiwana);
        assert_eq!(platforma(Some("win32"), Some("ARM64")).unwrap(), "windows-arm64");
    }

    #[cfg(not(windows))]
    #[test]
    fn maszyna_windows_poza_windows_z_architektury_komputera() {
        if std::env::var_os("PROCESSOR_ARCHITEW6432").is_none() {
            assert_eq!(maszyna_windows(), system::maszyna());
        }
    }
}
