//! Instalator Jarva natywnie: `jarvo instaluj` po bootstrapie (docs/NATYWNIE.md, c3, c1, c4, N01, L01–L03, H05,
//! S01, S11, F12; etapy E3 i E4).
//!
//! Moduł woła zależności z innych części repo przez interfejs zwrotny (`Swiat`), a wiązanie `jarvo-py` tłumaczy go na
//! prawdziwe moduły Pythona (`rust/jarvo-logika-instalacji/src/autostart.rs`, `rust/jarvo-logika-instalacji/src/bin_floty.rs`, `rust/jarvo-logika-instalacji/src/cli.rs`, `rust/jarvo-logika-instalacji/src/flota.rs`,
//! `rust/jarvo-logika-instalacji/src/modele.rs`, `rust/jarvo-logika-instalacji/src/nadzorca.rs`, `rust/jarvo-logika-instalacji/src/przy_uzyciu.rs`, `rust/jarvo-logika-instalacji/src/zmiany_hosta.rs` i pozostałe). Logika,
//! komunikaty, kolejność kroków, bilans miejsca i przebieg instalacji zostają tutaj.

pub use crate::nadzorca::PORT_PANELU;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::chrome;
use crate::manifest;
use crate::srodowisko;
use crate::tesseract;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie, Zamek};
use jarvo_fundament::sciezka::{nazwa_path as nazwa_pathlib, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::system;

// --------------------------------------------------------------------------- stałe i typy publiczne

pub const WINDOWS: bool = sciezki::WINDOWS;
pub const MACOS: bool = sciezki::MACOS;

pub const PORT_API: i64 = 8642;
pub const SCIEZKA_PANELU: &str = "/";
pub const ZNACZNIK: &str = "Jarvo natywnie (jarvo instaluj)";
pub const PIERWSZE: [&str; 5] = ["uv", "python313", "python312", "git", "node"];
pub const OPISY: [(&str, &str); 5] = [
    ("uv", "uv"),
    ("python313", "Python 3.13"),
    ("python312", "Python 3.12"),
    ("git", "git i Git Bash"),
    ("node", "Node.js i npm"),
];
pub const CZAS_PANELU: f64 = 180.0;
/// Padnięcia panelu z rzędu (nadzorca ponawia po 5, 10 i 20 s), po których instalator już na niego nie czeka.
pub const PADNIEC_PANELU: i64 = 4;
pub const CZAS_TUR: f64 = 1800.0;
pub const CZAS_NADZORCY: f64 = 30.0;
pub const CZAS_STOPU: f64 = 120.0;
pub const PATH_RC: &str = concat!(
    "case \":$PATH:\" in *\":$HOME/.local/bin:\"*) ;; *) export PATH=\"$HOME/.local/bin:$PATH\" ;; esac  ",
    "# polecenie jarvo (usunie je jarvo uninstall)"
);
pub const W_KORZENIU: [&str; 12] = [
    "program",
    "dane",
    "stan",
    "logi",
    "cache",
    "build",
    "bin",
    "migracja",
    "nakladka",
    "desktop.ini",
    "thumbs.db",
    ".ds_store",
];
pub const PRZYKLAD_KORZENIA: &str = if WINDOWS { "D:\\Jarvo" } else { "~/jarvo-natywnie" };
pub const PORTY_USTAWIEN: [&str; 2] = ["JARVO_PANEL_PORT", "JARVO_API_PORT"];
pub const ZMIENNA_LEKKA: &str = "JARVO_LEKKA";
pub const ZMIENNA_DODATKOW: &str = "JARVO_DODATKI";
pub const WSZYSTKIE_DODATKI: &str = "wszystkie";
pub const USTAWIENIA: [&str; 4] = [PORTY_USTAWIEN[0], PORTY_USTAWIEN[1], ZMIENNA_LEKKA, ZMIENNA_DODATKOW];
pub const SEKCJE_CZESCI: [&str; 5] = ["narzedzia", "venvy", "modele", "kroki", "zrodla_skilli"];
pub const WZOR_LINII_ENV: &str = r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=(.*)$";
pub const ZATRZYMANIE: &str = "zatrzymany.json";
pub const MECHANIZMY_STARTU: [&str; 3] = ["harmonogram", "launchagent", "systemd"];
pub const LOG_STARTU: &str = "serwis-start.log";
pub const MAKS_LOGU_STARTU: i64 = 5 * 2i64.pow(20);
pub const LOKALNE_FS: [&str; 10] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "jfs", "reiserfs", "bcachefs", "zfs",
];
pub const MACOS_FS: [&str; 2] = ["apfs", "hfs"];
pub const WINDOWS_FS: [&str; 2] = ["ntfs", "refs"];
pub const BEZ_UPRAWNIEN: [&str; 6] = ["vfat", "msdos", "exfat", "ntfs", "ntfs3", "fuseblk"];
pub const FILE_PERSISTENT_ACLS: u32 = 0x8;
pub const TYPY_NAPEDU: [(i64, &str); 5] = [
    (2, "wymienny"),
    (3, "staly"),
    (4, "sieciowy"),
    (5, "cd"),
    (6, "ramdysk"),
];
pub const SYSTEM: &str = if WINDOWS {
    "windows"
} else if MACOS {
    "macos"
} else {
    "linux"
};
pub const WZOR_MOUNT_MACOS: &str = r"^(?P<urzadzenie>\S+) on (?P<punkt>.+) \((?P<opcje>[^)]*)\)\s*$";
pub const ODSWIEZ_PATH_PS: &str = "$env:Path = [Environment]::GetEnvironmentVariable('Path','User') + ';' + \
                                  [Environment]::GetEnvironmentVariable('Path','Machine')";
pub const MB: i64 = 1_000_000;
pub const GB: i64 = 1_000_000_000;
pub const ROZPAKOWANIE: [(&str, f64); 7] = [
    ("zip", 3.0),
    ("tar.gz", 3.0),
    ("tgz", 3.0),
    ("tar.xz", 4.5),
    ("tar.bz2", 4.0),
    ("tar", 1.0),
    ("plik", 1.0),
];
pub const HERMES_MB: [(&str, i64); 6] = [
    ("checkout", 1350),
    ("sklep", 1200),
    ("pobrane", 500),
    ("node_modules", 400),
    ("sklep_pnpm", 1200),
    ("front", 80),
];
pub const KATALOGI_HYPERFRAMES: [(&str, &[&str]); 2] = [
    (
        ".hyperframes",
        &[
            "config.json",
            "install-state.json",
            "projects.json",
            "running",
            "cache",
            "catalog",
            "models",
            "gpu-choice.json",
            "outside-files.json",
            "uploads",
            "auto-update.log",
            "cloudrun-state.json",
        ],
    ),
    (
        ".cache/hyperframes",
        &[
            "fonts",
            "whisper",
            "chrome",
            "history",
            "locks",
            "warm",
            "optional",
            "parakeet",
            "tts",
            "background-removal",
            "opencv",
            "animated-gif",
            "audio-helpers",
            "node-compile-cache",
            "template-manifests",
            "state",
        ],
    ),
];
pub const FLOTA_MB: [(&str, i64); 3] = [("zrodla", 150), ("build", 100), ("profile", 150)];
pub const NODE_FLOTY_MB: [(&str, i64); 2] = [("katalog", 490), ("cache", 260)];
pub const ZAPAS: f64 = 0.1;
pub const ZAPAS_MB: i64 = 500;
pub const MIN_WOLNEGO_GB: i64 = 2;
pub const ZALECANE_WOLNE_GB: i64 = 10;
pub const CZESCI: [&str; 4] = ["program", "dane", "cache", "build"];
pub const PROG_SPRZATANIA: i64 = MB;
pub const SWIEZE_S: f64 = 15.0 * 60.0;

/// Kategoria wyjątku Pythona z wywołania zwrotnego.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kategoria {
    ImportError,
    OSError,
    ValueError,
    KeyError,
    BladNodeFloty,
    Inny,
}

/// Błąd operacji instalatora: błąd rdzenia, wyjątek instalatora albo wyjątek z wywołania zwrotnego.
#[derive(Debug)]
pub enum BladI {
    Rdzen(Blad),
    Instalator(String),
    BrakMiejsca(String),
    DyskBezOchrony(String),
    Autostart(String),
    Wyjatek {
        typ: String,
        kategoria: Kategoria,
        tekst: String,
    },
    /// Przerwanie sygnałem albo błąd zapisany w slocie wiązania (`KeyboardInterrupt`).
    Obcy,
    TimeoutProcesu {
        argv: Vec<String>,
        czas: f64,
    },
}

impl From<Blad> for BladI {
    fn from(blad: Blad) -> Self {
        BladI::Rdzen(blad)
    }
}

impl BladI {
    pub fn instalator(tekst: impl Into<String>) -> Self {
        BladI::Instalator(tekst.into())
    }

    pub fn jest_przerwaniem(&self) -> bool {
        matches!(self, BladI::Obcy)
    }

    pub fn tekst(&self) -> String {
        match self {
            BladI::Rdzen(b) => b.to_string(),
            BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) | BladI::Autostart(t) => t.clone(),
            BladI::Wyjatek { typ, tekst, .. } => {
                if tekst.is_empty() {
                    typ.clone()
                } else {
                    tekst.clone()
                }
            }
            BladI::Obcy => "przerwano".to_owned(),
            BladI::TimeoutProcesu { argv, czas } => {
                format!("Command '{}' timed out after {czas} seconds", argv.join(" "))
            }
        }
    }

    pub fn typ_py(&self) -> String {
        match self {
            BladI::Rdzen(b) => nazwa_wyjatku_rdzenia(b),
            BladI::Instalator(_) | BladI::BrakMiejsca(_) | BladI::DyskBezOchrony(_) => "BladInstalacji".to_owned(),
            BladI::Autostart(_) => "BladAutostartu".to_owned(),
            BladI::Wyjatek { typ, .. } => typ.clone(),
            BladI::Obcy => "KeyboardInterrupt".to_owned(),
            BladI::TimeoutProcesu { .. } => "TimeoutExpired".to_owned(),
        }
    }

    pub fn kategoria(&self) -> Option<Kategoria> {
        match self {
            BladI::Wyjatek { kategoria, .. } => Some(*kategoria),
            BladI::Rdzen(b) => match b {
                Blad::System { .. } => Some(Kategoria::OSError),
                Blad::Komunikat { rodzaj, .. } => match rodzaj {
                    Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => {
                        Some(Kategoria::OSError)
                    }
                    Rodzaj::ZlaWartosc => Some(Kategoria::ValueError),
                    Rodzaj::BrakKlucza => Some(Kategoria::KeyError),
                    _ => None,
                },
                Blad::Json { .. } | Blad::Utf8 { .. } => Some(Kategoria::ValueError),
            },
            BladI::TimeoutProcesu { .. } => Some(Kategoria::OSError),
            _ => None,
        }
    }

    pub fn czy_oserror(&self) -> bool {
        self.kategoria() == Some(Kategoria::OSError)
    }

    pub fn czy_import_error(&self) -> bool {
        self.kategoria() == Some(Kategoria::ImportError)
    }

    pub fn czy_value_error(&self) -> bool {
        self.kategoria() == Some(Kategoria::ValueError)
    }

    pub fn czy_key_error(&self) -> bool {
        self.kategoria() == Some(Kategoria::KeyError)
    }

    pub fn czy_blad_ukladu(&self) -> bool {
        matches!(
            self,
            BladI::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::Uklad,
                ..
            })
        )
    }

    pub fn czy_blad_node_floty(&self) -> bool {
        self.kategoria() == Some(Kategoria::BladNodeFloty)
    }
}

/// Błąd instalatora jako błąd rdzenia z zachowaniem komunikatu.
pub fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) => Blad::komunikat(Rodzaj::System, t),
        BladI::Autostart(t) => Blad::komunikat(Rodzaj::Autostart, t),
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            let tekst = if tekst.is_empty() { typ } else { tekst };
            Blad::komunikat(rodzaj, tekst)
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

/// Nazwa wyjątku Pythona dla błędu rdzenia (np. `ValueError`, `FileNotFoundError`).
pub fn nazwa_wyjatku_rdzenia(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            _ => "OSError",
        }
        .to_owned(),
        Blad::Komunikat { rodzaj, .. } => rodzaj.nazwa().to_owned(),
        Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
    }
}

/// Wynik uruchomienia procesu z przechwyconym wyjściem.
#[derive(Debug, Clone)]
pub struct WynikProcesu {
    pub kod: i32,
    pub stdout: String,
    pub stderr: String,
    pub timeout: bool,
}

/// System plików, na którym leży ścieżka.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wolumin {
    pub urzadzenie: String,
    pub punkt: String,
    pub typ: String,
    pub opcje: BTreeSet<String>,
}

impl Wolumin {
    pub fn nowy(urzadzenie: impl Into<String>, punkt: impl Into<String>, typ: impl Into<String>) -> Self {
        Wolumin {
            urzadzenie: urzadzenie.into(),
            punkt: punkt.into(),
            typ: typ.into(),
            opcje: BTreeSet::new(),
        }
    }

    pub fn z_opcjami(
        urzadzenie: impl Into<String>,
        punkt: impl Into<String>,
        typ: impl Into<String>,
        opcje: impl IntoIterator<Item = String>,
    ) -> Self {
        Wolumin {
            urzadzenie: urzadzenie.into(),
            punkt: punkt.into(),
            typ: typ.into(),
            opcje: opcje.into_iter().collect(),
        }
    }

    pub fn ma_opcje(&self, opcja: &str) -> bool {
        self.opcje.contains(opcja)
    }
}

/// Miejsce jednej części instalacji w bajtach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Potrzeba {
    pub opis: String,
    pub gdzie: PathBuf,
    pub szczyt: i64,
    pub zostaje: i64,
}

impl Potrzeba {
    pub fn nowa(opis: impl Into<String>, gdzie: PathBuf, szczyt: i64, zostaje: i64) -> Self {
        Potrzeba {
            opis: opis.into(),
            gdzie,
            szczyt,
            zostaje,
        }
    }
}

/// Wybór części instalacji.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Profil {
    pub lekka: bool,
    pub dodatki: Vec<String>,
    pub czesci: Option<BTreeMap<String, BTreeSet<String>>>,
    pub wszystkie: bool,
    pub nieznane: Vec<String>,
    pub bez_zrodel: Vec<String>,
}

impl Profil {
    pub fn nazwa(&self) -> &'static str {
        if self.lekka { "lekka" } else { "pelna" }
    }

    pub fn dozwolone(&self, sekcja: &str, nazwa: &str) -> bool {
        match &self.czesci {
            None => true,
            Some(mapa) => mapa.get(sekcja).is_some_and(|zbior| zbior.contains(nazwa)),
        }
    }

    pub fn ustawienia(&self) -> Vec<(String, String)> {
        if !self.lekka {
            return Vec::new();
        }
        let dodatki = if self.wszystkie {
            WSZYSTKIE_DODATKI.to_owned()
        } else {
            self.dodatki.join(",")
        };
        let mut wynik = vec![(ZMIENNA_LEKKA.to_owned(), "1".to_owned())];
        if !dodatki.is_empty() {
            wynik.push((ZMIENNA_DODATKOW.to_owned(), dodatki));
        }
        wynik
    }
}

/// Wynik autostartu w kroku „Autostart” (wyjątek `BladAutostartu` obsłużony w wiązaniu).
#[derive(Debug, Clone)]
pub enum WynikAutostartu {
    Wynik(Value),
    Blad(String),
}

// --------------------------------------------------------------------------- interfejs świata i zależności Pythona

/// Moduł `rust/jarvo-skrypty/src/node_floty.rs` wersji `app`.
pub trait NodeFloty {
    fn suma_locka(&self) -> Result<String, BladI>;
    fn katalog_wersji(&self, program: &Path, suma: &str) -> Result<PathBuf, BladI>;
    fn gotowy(&self, kat: &Path, suma: &str) -> Result<bool, BladI>;
    fn cache_npm(&self) -> Result<String, BladI>;
    fn zainstaluj(
        &self,
        program: &Path,
        npm: &Path,
        cache: &Path,
        stan: &Path,
        bin_ffmpeg: &[PathBuf],
    ) -> Result<(Value, bool), BladI>;
}

/// Interfejs zwrotny: wszystko, co instalator bierze z Pythona albo z systemu przez wywołania zwrotne.
pub trait Swiat {
    fn dom(&self) -> Result<PathBuf, BladI>;
    fn windows(&self) -> bool;
    fn app_domyslne(&self) -> Result<PathBuf, BladI>;
    fn python_biezacy(&self) -> Result<PathBuf, BladI>;
    fn python_wersja(&self) -> Result<String, BladI>;
    /// Ścieżka natywnej binarki `jarvo` do poleceń, autostartu i usługi, gdy instalator działa bez Pythona i
    /// `jarvo/start.py`; `None` w wiązaniu PyO3 (wtedy jak w oryginale).
    fn binarka(&self) -> Result<Option<PathBuf>, BladI> {
        Ok(None)
    }
    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI>;
    fn env(&self) -> Result<Vec<(String, String)>, BladI>;
    fn czas_znacznik(&self) -> Result<String, BladI>;
    fn czas_iso(&self) -> Result<String, BladI>;
    fn czas_teraz(&self) -> f64;
    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI>;
    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, BladI>;
    fn zapytaj_http(
        &self,
        url: &str,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI>;
    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI>;
    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI>;
    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI>;
    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI>;
    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI>;
    fn czekaj_ot(&self, s: f64) -> Result<(), BladI>;
    fn zegar_ot(&self) -> Result<f64, BladI>;
    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI>;
    fn slad(&self, blad: &BladI) -> String {
        format!("{blad:?}\n")
    }

    fn modul_ma_funkcje(&self, modul: &str, nazwa: &str) -> Result<bool, BladI>;
    fn nadzorca_status(&self, u: &Uklad) -> Result<Value, BladI>;
    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI>;
    fn nadzorca_ma_oznacz(&self) -> Result<bool, BladI>;
    fn nadzorca_oznacz(&self, u: &Uklad, powod: &str) -> Result<(), BladI>;
    fn nadzorca_ma_zdejmij(&self) -> Result<bool, BladI>;
    fn nadzorca_zdejmij(&self, u: &Uklad) -> Result<(), BladI>;
    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, BladI>;
    fn nadzorca_stop(&self, u: &Uklad, czekaj: f64, powod: &str) -> Result<(), BladI>;
    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), BladI>;
    fn autostart_stan(&self, u: &Uklad) -> Result<Value, BladI>;
    fn autostart_wlacz(
        &self,
        u: &Uklad,
        argv: &[String],
        start: bool,
        uzyj_log: bool,
        env: &[(String, String)],
    ) -> Result<WynikAutostartu, BladI>;
    fn autostart_wylacz(&self, u: &Uklad, env: &[(String, String)]) -> Result<(), BladI>;
    fn venvy_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
    ) -> Result<(Value, bool), BladI>;
    fn venvy_sprzatnij_cache(&self, u: &Uklad, uv: &Path) -> Result<bool, BladI>;
    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI>;
    fn venvy_zainstalowany(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI>;
    fn venvy_miejsce(&self, wpis: &Value, platforma: &str) -> Result<(i64, i64), BladI>;
    fn modele_zainstaluj(&self, nazwa: &str, wpis: &Value, katalog: &Path) -> Result<(Value, bool), BladI>;
    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI>;
    fn modele_gotowy(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI>;
    fn tesseract_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        pixi: &Path,
        env_narzedzia: &Value,
        platforma: &str,
        modele: &Path,
    ) -> Result<(Value, bool), BladI>;
    fn tesseract_sprawdz(&self, tess: &Path, tessdata: &Path) -> Result<(bool, String), BladI>;
    fn tesseract_sprzatnij_cache(&self, u: &Uklad) -> Result<bool, BladI>;
    fn bin_floty_przygotuj(
        &self,
        u: &Uklad,
        venv_python: &Path,
        uv: Option<&Path>,
        tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI>;
    fn flota_zainstaluj(&self, u: &Uklad, env: &Value, bez_zrodel: &[String]) -> Result<Value, BladI>;
    fn flota_uslugi_do_restartu(&self, wynik: &Value) -> Result<Vec<String>, BladI>;
    fn flota_potwierdz_restart_panelu(&self, u: &Uklad, odcisk: &str) -> Result<(), BladI>;
    fn hermes_zainstaluj(&self, u: &Uklad, pin: &Value, git: &Path, python: &Path) -> Result<PathBuf, BladI>;
    fn hermes_web_dist(&self, u: &Uklad, checkout: &Path) -> Result<PathBuf, BladI>;
    fn hermes_konfiguracja(&self, u: &Uklad, checkout: &Path, env: &Value) -> Result<(), BladI>;
    fn hermes_znacznik_web(&self) -> Result<Option<String>, BladI>;
    fn hermes_znacznik_web_staly(&self) -> Result<String, BladI>;
    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI>;
    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI>;
    fn pobieracz_zainstaluj(
        &self,
        nazwa: &str,
        wersja: &str,
        wpis: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
    ) -> Result<PathBuf, BladI>;
    fn zmiany_zapisz_plik(&self, u: &Uklad, sciezka: &Path, tresc: &[u8], tryb: Option<u32>) -> Result<bool, BladI>;
    fn zmiany_dodaj_do_path(&self, u: &Uklad, katalog: &Path) -> Result<bool, BladI>;
    fn zmiany_dodaj_blok_rc(&self, u: &Uklad, rc: &Path, tresc: &str) -> Result<bool, BladI>;
    fn zmiany_katalog_przed_zmiana(&self, u: &Uklad, cel: &Path, dozwolone: &[String]) -> Result<(), BladI>;
    fn przy_uzyciu_zamek(&self) -> Result<String, BladI>;
    fn cli_bootstrap(&self) -> Result<String, BladI>;
    fn node_floty(&self, app: &Path) -> Result<Option<Box<dyn NodeFloty>>, BladI>;
    fn manimgx_zainstaluj(&self, app: &Path, bin_floty: &Path, python: &Path) -> Result<Vec<String>, BladI>;
}

/// `Path.home()` z domyślnego środowiska rdzenia (testy czystego rdzenia).
#[derive(Debug)]
pub struct SwiatRdzen;

impl Swiat for SwiatRdzen {
    fn dom(&self) -> Result<PathBuf, BladI> {
        Ok(system::dom()?)
    }
    fn windows(&self) -> bool {
        WINDOWS
    }
    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        Ok(PathBuf::from("."))
    }
    fn python_biezacy(&self) -> Result<PathBuf, BladI> {
        std::env::current_exe().map_err(|e| BladI::from(Blad::bez_sciezki(e)))
    }
    fn python_wersja(&self) -> Result<String, BladI> {
        Ok("3".to_owned())
    }
    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        let env: HashMap<String, String> = std::env::vars().collect();
        Ok(systemowy_core(nazwa, WINDOWS, &env))
    }
    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        Ok(std::env::vars().collect())
    }
    fn czas_znacznik(&self) -> Result<String, BladI> {
        Ok(format!("{}", czas_epoka() as i64))
    }
    fn czas_iso(&self) -> Result<String, BladI> {
        Ok(format!("{}", czas_epoka() as i64))
    }
    fn czas_teraz(&self) -> f64 {
        czas_epoka()
    }
    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        Ok(przenosne::program(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned()))
    }
    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, BladI> {
        uruchom_w_tle_core(argv, env, log, WINDOWS)
    }
    fn zapytaj_http(
        &self,
        url: &str,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI> {
        zapytaj_http_core(url, czas, przerwanie)
    }
    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        let env: HashMap<String, String> = std::env::vars().collect();
        sluchacz_core(port, WINDOWS, &mut |n| Ok(systemowy_core(n, WINDOWS, &env)), przerwanie)
    }
    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI> {
        wolne_miejsce(p).map_err(BladI::from)
    }
    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI> {
        Ok(Value::Number(dysk(p).map_err(BladI::from)?.into()))
    }
    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI> {
        let env: HashMap<String, String> = std::env::vars().collect();
        wolumin_core(p, WINDOWS, MACOS, &mut |n| Ok(systemowy_core(n, WINDOWS, &env)))
    }
    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        let env: HashMap<String, String> = std::env::vars().collect();
        dyski_lokalne_core(WINDOWS, MACOS, SYSTEM, &system::dom()?, &mut |n| {
            Ok(systemowy_core(n, WINDOWS, &env))
        })
    }
    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        if s > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(s));
        }
        Ok(())
    }
    fn zegar_ot(&self) -> Result<f64, BladI> {
        Ok(czas_epoka())
    }
    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI> {
        Ok(aktywne_tury(u))
    }
    fn modul_ma_funkcje(&self, _modul: &str, _nazwa: &str) -> Result<bool, BladI> {
        Ok(false)
    }
    fn nadzorca_status(&self, _u: &Uklad) -> Result<Value, BladI> {
        Err(BladI::Wyjatek {
            typ: "ImportError".to_owned(),
            kategoria: Kategoria::ImportError,
            tekst: "No module named 'jarvo.nadzorca'".to_owned(),
        })
    }
    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI> {
        Ok(0.0)
    }
    fn nadzorca_ma_oznacz(&self) -> Result<bool, BladI> {
        Ok(false)
    }
    fn nadzorca_oznacz(&self, _u: &Uklad, _powod: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn nadzorca_ma_zdejmij(&self) -> Result<bool, BladI> {
        Ok(false)
    }
    fn nadzorca_zdejmij(&self, _u: &Uklad) -> Result<(), BladI> {
        Ok(())
    }
    fn nadzorca_stan_z_pliku(&self, _u: &Uklad) -> Result<Value, BladI> {
        Ok(Value::Object(Map::new()))
    }
    fn nadzorca_stop(&self, _u: &Uklad, _czekaj: f64, _powod: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn nadzorca_restart(&self, _u: &Uklad, _nazwa: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn autostart_stan(&self, _u: &Uklad) -> Result<Value, BladI> {
        Err(BladI::Wyjatek {
            typ: "ImportError".to_owned(),
            kategoria: Kategoria::ImportError,
            tekst: "No module named 'jarvo.autostart'".to_owned(),
        })
    }
    fn autostart_wlacz(
        &self,
        _u: &Uklad,
        _argv: &[String],
        _start: bool,
        _uzyj_log: bool,
        _env: &[(String, String)],
    ) -> Result<WynikAutostartu, BladI> {
        Err(BladI::Wyjatek {
            typ: "ImportError".to_owned(),
            kategoria: Kategoria::ImportError,
            tekst: "No module named 'jarvo.autostart'".to_owned(),
        })
    }
    fn autostart_wylacz(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<(), BladI> {
        Ok(())
    }
    fn venvy_zainstaluj(
        &self,
        _u: &Uklad,
        _app: &Path,
        _nazwa: &str,
        _wpis: &Value,
        _uv: &Path,
        _python: &Path,
    ) -> Result<(Value, bool), BladI> {
        Err(BladI::instalator("brak modułu venvy"))
    }
    fn venvy_sprzatnij_cache(&self, _u: &Uklad, _uv: &Path) -> Result<bool, BladI> {
        Ok(false)
    }
    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI> {
        let sha = wpis.get("sha256").map(tekst_pythona).unwrap_or_default();
        Ok(u.program
            .join("venvs")
            .join(format!("{nazwa}-{}", &sha[..sha.len().min(12)])))
    }
    fn venvy_zainstalowany(&self, _kat: &Path, _wpis: &Value) -> Result<bool, BladI> {
        Ok(false)
    }
    fn venvy_miejsce(&self, _wpis: &Value, _platforma: &str) -> Result<(i64, i64), BladI> {
        Ok((0, 0))
    }
    fn modele_zainstaluj(&self, _nazwa: &str, _wpis: &Value, _katalog: &Path) -> Result<(Value, bool), BladI> {
        Err(BladI::instalator("brak modułu modele"))
    }
    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI> {
        Ok(katalog_modeli.join(wpis.get("katalog").map(tekst_pythona).unwrap_or_default()))
    }
    fn modele_gotowy(&self, _kat: &Path, _wpis: &Value) -> Result<bool, BladI> {
        Ok(false)
    }
    fn tesseract_zainstaluj(
        &self,
        _u: &Uklad,
        _app: &Path,
        _pixi: &Path,
        _env_narzedzia: &Value,
        _platforma: &str,
        _modele: &Path,
    ) -> Result<(Value, bool), BladI> {
        Err(BladI::instalator("brak modułu tesseract"))
    }
    fn tesseract_sprawdz(&self, _tess: &Path, _tessdata: &Path) -> Result<(bool, String), BladI> {
        Ok((true, String::new()))
    }
    fn tesseract_sprzatnij_cache(&self, _u: &Uklad) -> Result<bool, BladI> {
        Ok(false)
    }
    fn bin_floty_przygotuj(
        &self,
        _u: &Uklad,
        _venv_python: &Path,
        _uv: Option<&Path>,
        _tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI> {
        Ok(Vec::new())
    }
    fn flota_zainstaluj(&self, _u: &Uklad, _env: &Value, _bez_zrodel: &[String]) -> Result<Value, BladI> {
        Err(BladI::instalator("brak modułu flota"))
    }
    fn flota_uslugi_do_restartu(&self, _wynik: &Value) -> Result<Vec<String>, BladI> {
        Ok(Vec::new())
    }
    fn flota_potwierdz_restart_panelu(&self, _u: &Uklad, _odcisk: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn hermes_zainstaluj(&self, _u: &Uklad, _pin: &Value, _git: &Path, _python: &Path) -> Result<PathBuf, BladI> {
        Err(BladI::instalator("brak modułu hermes"))
    }
    fn hermes_web_dist(&self, _u: &Uklad, _checkout: &Path) -> Result<PathBuf, BladI> {
        Err(BladI::instalator("brak modułu hermes"))
    }
    fn hermes_konfiguracja(&self, _u: &Uklad, _checkout: &Path, _env: &Value) -> Result<(), BladI> {
        Ok(())
    }
    fn hermes_znacznik_web(&self) -> Result<Option<String>, BladI> {
        Ok(None)
    }
    fn hermes_znacznik_web_staly(&self) -> Result<String, BladI> {
        Ok(".jarvo-web-dist.json".to_owned())
    }
    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI> {
        Ok(u.program.join("hermes").join(&commit[..commit.len().min(12)]))
    }
    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI> {
        Ok(wersja.split('+').next().unwrap_or("").to_owned())
    }
    fn pobieracz_zainstaluj(
        &self,
        _nazwa: &str,
        _wersja: &str,
        _wpis: &Value,
        _katalog_narzedzi: &Path,
        _pobrane: &Path,
    ) -> Result<PathBuf, BladI> {
        Err(BladI::instalator("brak modułu pobieracz"))
    }
    fn zmiany_zapisz_plik(
        &self,
        _u: &Uklad,
        _sciezka: &Path,
        _tresc: &[u8],
        _tryb: Option<u32>,
    ) -> Result<bool, BladI> {
        Ok(false)
    }
    fn zmiany_dodaj_do_path(&self, _u: &Uklad, _katalog: &Path) -> Result<bool, BladI> {
        Ok(false)
    }
    fn zmiany_dodaj_blok_rc(&self, _u: &Uklad, _rc: &Path, _tresc: &str) -> Result<bool, BladI> {
        Ok(false)
    }
    fn zmiany_katalog_przed_zmiana(&self, _u: &Uklad, _cel: &Path, _dozwolone: &[String]) -> Result<(), BladI> {
        Ok(())
    }
    fn przy_uzyciu_zamek(&self) -> Result<String, BladI> {
        Ok("przy-uzyciu.lock".to_owned())
    }
    fn cli_bootstrap(&self) -> Result<String, BladI> {
        Ok("https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap".to_owned())
    }
    fn node_floty(&self, _app: &Path) -> Result<Option<Box<dyn NodeFloty>>, BladI> {
        Ok(None)
    }
    fn manimgx_zainstaluj(&self, _app: &Path, _bin_floty: &Path, _python: &Path) -> Result<Vec<String>, BladI> {
        Ok(Vec::new())
    }
}

// --------------------------------------------------------------------------- dane JSON, ścieżki i przerwania

fn czas_epoka() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `int(x)` z wartości JSON; `None`, gdy nie da się (jak ValueError/TypeError).
fn int_wartosci(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => jarvo_fundament::json::parsuj::<i64>(s),
        _ => None,
    }
}

/// Wartość słownika jako obiekt albo pusty obiekt.
fn obiekt(v: &Value) -> Option<&Map<String, Value>> {
    match v {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    }
}

fn pobierz<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    obiekt(v).and_then(|m| m.get(klucz))
}

/// Wartość `x.get(klucz) or domyslna` jako napis.
fn tekst_z_or(v: &Value, klucz: &str, domyslna: &str) -> String {
    match pobierz(v, klucz) {
        Some(w) if prawdziwa(w) => tekst_pythona(w),
        _ => domyslna.to_owned(),
    }
}

fn bool_z_or(v: &Value, klucz: &str, domyslna: bool) -> bool {
    match pobierz(v, klucz) {
        Some(w) => prawdziwa(w),
        None => domyslna,
    }
}

fn lista_napisow(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else { return Vec::new() };
    if !prawdziwa(v) {
        return Vec::new();
    }
    match v {
        Value::Array(lista) => lista.iter().map(tekst_pythona).collect(),
        Value::String(s) => s.chars().map(|z| z.to_string()).collect(),
        Value::Object(mapa) => mapa.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `json.dumps(dane, ensure_ascii=False, indent=2, sort_keys=True) + "\n"`.
pub fn json_instalatora(dane: &Value) -> String {
    format!("{}\n", dumps(dane, false, true, Some(2)))
}

fn wartosc_z_par(par: &[(String, String)]) -> Value {
    let mut mapa = Map::new();
    for (k, v) in par {
        mapa.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(mapa)
}

fn mapa_z_par(par: &[(String, String)]) -> HashMap<String, String> {
    par.iter().cloned().collect()
}

fn scalona_mapa(a: &Value, b: &Value) -> Value {
    let mut mapa = Map::new();
    if let Some(ma) = obiekt(a) {
        for (k, v) in ma {
            mapa.insert(k.clone(), v.clone());
        }
    }
    if let Some(mb) = obiekt(b) {
        for (k, v) in mb {
            mapa.insert(k.clone(), v.clone());
        }
    }
    Value::Object(mapa)
}

/// `shlex.quote` z Pythona.
pub fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let bezpieczne = s
        .chars()
        .all(|z| z.is_ascii_alphanumeric() || matches!(z, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-'));
    if bezpieczne {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

/// `shlex.split(tekst)[0]` dla pojedynczego tokenu z apostrofami w stylu `shlex.quote`.
fn shlex_pierwszy(token: &str) -> String {
    let mut wynik = String::new();
    let znaki: Vec<char> = token.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        if z == '\'' {
            i += 1;
            while i < znaki.len() {
                if znaki[i] == '\'' {
                    if i + 5 <= znaki.len() && znaki[i..i + 5].iter().collect::<String>() == "'\"'\"'" {
                        wynik.push('\'');
                        i += 5;
                        continue;
                    }
                    i += 1;
                    break;
                }
                wynik.push(znaki[i]);
                i += 1;
            }
        } else if z == '"' {
            i += 1;
            while i < znaki.len() && znaki[i] != '"' {
                if znaki[i] == '\\' && i + 1 < znaki.len() {
                    i += 1;
                }
                wynik.push(znaki[i]);
                i += 1;
            }
            if i < znaki.len() {
                i += 1;
            }
        } else if z == '\\' && i + 1 < znaki.len() {
            wynik.push(znaki[i + 1]);
            i += 2;
        } else {
            wynik.push(z);
            i += 1;
        }
    }
    wynik
}

/// `os.path.isabs` (ścieżka napisu).
pub fn isabs(p: &str) -> bool {
    system::isabs(OsStr::new(p))
}

pub fn klucz(p: &Path) -> Result<String, BladI> {
    let pelna = system::abspath(p.as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
    let norm = system::normcase(pelna.as_os_str());
    Ok(norm.to_string_lossy().into_owned())
}

fn klucz_str(p: &str) -> Result<String, BladI> {
    klucz(&system::pathlib(OsStr::new(p)))
}

/// `os.path.samefile` (na Windows porównanie ścieżek kanonicznych).
fn samefile(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ma.dev() == mb.dev() && ma.ino() == mb.ino()
    }
    #[cfg(windows)]
    {
        let _ = (ma, mb);
        match (system::realpath(a.as_os_str()), system::realpath(b.as_os_str())) {
            (Ok(pa), Ok(pb)) => system::normcase(pa.as_os_str()) == system::normcase(pb.as_os_str()),
            _ => false,
        }
    }
}

fn z_nazwa_plus(p: &Path, koncowka: &str) -> Result<PathBuf, BladI> {
    let nazwa = nazwa_pathlib(p);
    if nazwa.is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(BladI::instalator(format!(
            "{klasa}({}) has an empty name",
            system::repr_napisu(&tekst_sciezki(p))
        )));
    }
    let rodzic = rodzic_pathlib(p);
    Ok(zlacz(&rodzic, &format!("{nazwa}{koncowka}")))
}

fn oserror_strerror(e: &Blad) -> String {
    match e {
        Blad::System { zrodlo, .. } => {
            if let Some(kod) = zrodlo.raw_os_error() {
                system::opis_bledu(kod)
            } else {
                zrodlo.to_string()
            }
        }
        _ => e.to_string(),
    }
}

/// `str(e)` dla błędu systemowego jak w Pythonie.
fn tekst_oserror(e: &Blad) -> String {
    match e {
        Blad::System { zrodlo, sciezka, .. } => {
            let opis = oserror_strerror(e);
            if let Some(kod) = zrodlo.raw_os_error() {
                match sciezka {
                    Some(p) => format!("[Errno {kod}] {opis}: {}", system::repr_napisu(&tekst_sciezki(p))),
                    None => format!("[Errno {kod}] {opis}"),
                }
            } else {
                opis
            }
        }
        _ => e.to_string(),
    }
}

// --------------------------------------------------------------------------- procesy, programy systemu i HTTP

/// Zamienia błąd przerwania wywołania zwrotnego na błąd instalatora (Ctrl+C to `KeyboardInterrupt`).
fn przerwanie_do_blad(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladI> {
    match przerwanie() {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(BladI::Obcy),
        Err(e) => Err(BladI::from(Blad::bez_sciezki(e))),
    }
}

/// Uruchomienie procesu z przechwyconym wyjściem, z limitem czasu i przerywaniem sygnałem.
pub fn uruchom_captured(
    argv: &[OsString],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladI> {
    uruchom_captured_env(argv, czas, None, przerwanie)
}

fn uruchom_captured_env(
    argv: &[OsString],
    czas: f64,
    env: Option<&[(String, String)]>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladI> {
    if argv.is_empty() {
        return Err(BladI::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "empty argv")));
    }
    let mut polecenie = Command::new(&argv[0]);
    polecenie.args(&argv[1..]);
    polecenie.stdin(Stdio::null());
    if let Some(env) = env {
        polecenie.env_clear();
        polecenie.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    let limit = if czas.is_finite() && czas >= 0.0 {
        Duration::try_from_secs_f64(czas).unwrap_or(Duration::MAX)
    } else {
        Duration::MAX
    };
    let mut sprawdz = || przerwanie_do_blad(przerwanie);
    let wynik = proces::wynik(
        &mut polecenie,
        limit,
        false,
        Some(Duration::from_millis(500)),
        &mut sprawdz,
        &mut |s| -> Result<(), BladI> {
            std::thread::sleep(Duration::from_secs_f64(s));
            Ok(())
        },
    )?;
    match wynik {
        Err(e) => Err(BladI::from(Blad::systemu(e, Path::new(&argv[0])))),
        Ok(None) => Err(BladI::TimeoutProcesu {
            argv: argv.iter().map(|x| x.to_string_lossy().into_owned()).collect(),
            czas,
        }),
        Ok(Some(wyjscie)) => Ok(WynikProcesu {
            kod: proces::kod(wyjscie.status),
            stdout: proces::tekst(&wyjscie.stdout),
            stderr: proces::tekst(&wyjscie.stderr),
            timeout: false,
        }),
    }
}

/// `_uruchom(argv, czas=20)`.
pub fn uruchom_polecenie(
    argv: &[String],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladI> {
    let os: Vec<OsString> = argv.iter().map(OsString::from).collect();
    uruchom_captured(&os, czas, przerwanie)
}

fn uruchom_polecenie_env(
    argv: &[String],
    czas: f64,
    env: Option<&[(String, String)]>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladI> {
    let os: Vec<OsString> = argv.iter().map(OsString::from).collect();
    uruchom_captured_env(&os, czas, env, przerwanie)
}

/// Proces odłączony od terminala, wyjście dopisywane do `log`.
pub fn uruchom_w_tle_core(argv: &[String], env: &[(String, String)], log: &Path, windows: bool) -> Result<i64, BladI> {
    let _ = windows;
    if argv.is_empty() {
        return Err(BladI::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "empty argv")));
    }
    let rodzic = Path::new(&argv[0]);
    let katalog = rodzic
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Some(p) = log.parent() {
        fs::create_dir_all(p).map_err(|e| BladI::from(Blad::systemu(e, p)))?;
    }
    let plik = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .map_err(|e| BladI::from(Blad::systemu(e, log)))?;
    let plik2 = plik.try_clone().map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
    let mut polecenie = Command::new(&argv[0]);
    polecenie.args(&argv[1..]);
    polecenie.stdin(Stdio::null());
    polecenie.stdout(Stdio::from(plik));
    polecenie.stderr(Stdio::from(plik2));
    polecenie.env_clear();
    polecenie.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    polecenie.current_dir(katalog);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid w procesie potomnym przed exec, bez użycia pamięci procesu nadrzędnego.
        unsafe {
            polecenie.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let proces = polecenie.spawn().map_err(|e| BladI::from(Blad::systemu(e, rodzic)))?;
        Ok(i64::from(proces.id()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let flagi = przenosne::flagi_tla();
        polecenie.creation_flags(flagi | 0x0100_0000);
        match polecenie.spawn() {
            Ok(proces) => Ok(i64::from(proces.id())),
            Err(_) => {
                polecenie.creation_flags(flagi);
                let proces = polecenie.spawn().map_err(|e| BladI::from(Blad::systemu(e, rodzic)))?;
                Ok(i64::from(proces.id()))
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = windows;
        let proces = polecenie.spawn().map_err(|e| BladI::from(Blad::systemu(e, rodzic)))?;
        Ok(i64::from(proces.id()))
    }
}

/// `systemowy(nazwa)`: pełna ścieżka programu systemu.
pub fn systemowy_core(nazwa: &str, windows: bool, env: &HashMap<String, String>) -> Option<String> {
    if windows {
        let root = env
            .get("SystemRoot")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(r"C:\Windows");
        let p = system::pathlib(
            Path::new(root)
                .join("System32")
                .join(format!("{nazwa}.exe"))
                .as_os_str(),
        );
        return p.is_file().then(|| tekst_sciezki(&p));
    }
    let path = env.get("PATH").cloned().unwrap_or_default();
    let mut katalogi: Vec<String> = Vec::new();
    for k in path.split(':') {
        if system::isabs(OsStr::new(k)) && !katalogi.iter().any(|x| x == k) {
            katalogi.push(k.to_owned());
        }
    }
    for k in ["/usr/sbin", "/sbin", "/usr/bin", "/bin"] {
        if !katalogi.iter().any(|x| x == k) {
            katalogi.push(k.to_owned());
        }
    }
    let polaczone = katalogi.join(":");
    system::ktory(OsStr::new(nazwa), Some(OsStr::new(&polaczone))).map(|p| p.to_string_lossy().into_owned())
}

/// `port_zajety(port, czas=0.3)`.
pub fn port_zajety(port: i64, czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladI> {
    if !(0..=65535).contains(&port) {
        return Ok(false);
    }
    let addr: SocketAddr = format!("127.0.0.1:{port}")
        .parse::<SocketAddr>()
        .map_err(|e| BladI::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string())))?;
    let koniec = Instant::now() + Duration::from_secs_f64(czas.max(0.0));
    loop {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(Blad::bez_sciezki(e))
            });
        }
        let zostalo = koniec.saturating_duration_since(Instant::now());
        if zostalo.is_zero() {
            return Ok(false);
        }
        let krok = zostalo.min(Duration::from_millis(50));
        match TcpStream::connect_timeout(&addr, krok) {
            Ok(_) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= koniec {
                    return Ok(false);
                }
            }
            Err(_) => return Ok(false),
        }
    }
}

/// `_sluchacz_proc(port)` na Linuksie: gniazdo LISTEN z /proc/net/tcp{,6}.
pub fn sluchacz_proc(port: i64) -> Option<(i64, String)> {
    let mut inody = HashSet::new();
    for plik in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(tekst) = fs::read_to_string(plik) else {
            continue;
        };
        for linia in tekst.lines().skip(1) {
            let cz: Vec<&str> = system::py_split(linia).collect();
            if cz.len() > 9 && cz[3] == "0A" {
                let port_hex = cz[1].rsplit(':').next().unwrap_or("");
                if i64::from_str_radix(port_hex, 16).ok() == Some(port) {
                    inody.insert(format!("socket:[{}]", cz[9]));
                }
            }
        }
    }
    if inody.is_empty() {
        return None;
    }
    let wpisy = fs::read_dir("/proc").ok()?;
    for proc in wpisy.flatten() {
        let nazwa = proc.file_name();
        let nazwa = nazwa.to_string_lossy();
        if !nazwa.chars().all(|z| z.is_ascii_digit()) {
            continue;
        }
        let Ok(fd_wpisy) = fs::read_dir(proc.path().join("fd")) else {
            continue;
        };
        for fd in fd_wpisy.flatten() {
            let Ok(cel) = fs::read_link(fd.path()) else {
                continue;
            };
            if inody.contains(&cel.to_string_lossy().into_owned()) {
                let comm = fs::read_to_string(proc.path().join("comm"))
                    .map(|s| system::py_strip(&s).to_owned())
                    .unwrap_or_default();
                let nazwa_proc = if comm.is_empty() { "?".to_owned() } else { comm };
                let pid = nazwa.parse::<i64>().ok()?;
                return Some((pid, nazwa_proc));
            }
        }
    }
    None
}

/// `sluchacz(port)`: (PID, nazwa programu) albo None.
pub fn sluchacz_core(
    port: i64,
    windows: bool,
    systemowy: &mut dyn FnMut(&str) -> Result<Option<String>, BladI>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<(i64, String)>, BladI> {
    let wynik = (|| -> Result<Option<(i64, String)>, BladI> {
        if windows {
            let netstat = systemowy("netstat")?;
            let tasklist = systemowy("tasklist")?;
            let Some(netstat) = netstat else {
                return Ok(None);
            };
            let wyj = uruchom_polecenie(&[netstat, "-ano".into(), "-p".into(), "TCP".into()], 20.0, przerwanie)?;
            for linia in wyj.stdout.lines() {
                let cz: Vec<&str> = system::py_split(linia).collect();
                if cz.len() == 5
                    && cz[1].rsplit(':').next().unwrap_or("") == port.to_string()
                    && (cz[2] == "0.0.0.0:0" || cz[2] == "[::]:0")
                    && cz[4].chars().all(|z| z.is_ascii_digit())
                {
                    let mut nazwa = "?".to_owned();
                    if let Some(tasklist) = &tasklist {
                        let wynik = uruchom_polecenie(
                            &[
                                tasklist.clone(),
                                "/FI".into(),
                                format!("PID eq {}", cz[4]),
                                "/FO".into(),
                                "CSV".into(),
                                "/NH".into(),
                            ],
                            20.0,
                            przerwanie,
                        )?;
                        let wynik = system::py_strip(&wynik.stdout);
                        if wynik.starts_with('"') {
                            nazwa = wynik.split(',').next().unwrap_or("").trim_matches('"').to_owned();
                        }
                    }
                    return Ok(Some((cz[4].parse().unwrap_or(0), nazwa)));
                }
            }
            return Ok(None);
        }
        let lsof = systemowy("lsof")?;
        if lsof.is_none() {
            return Ok(if system::SYS_PLATFORM.starts_with("linux") {
                sluchacz_proc(port)
            } else {
                None
            });
        }
        let wyj = uruchom_polecenie(
            &[
                lsof.unwrap(),
                "-nP".into(),
                format!("-iTCP:{port}"),
                "-sTCP:LISTEN".into(),
                "-Fpc".into(),
            ],
            20.0,
            przerwanie,
        )?;
        let mut pid: Option<String> = None;
        let mut nazwa: Option<String> = None;
        for linia in wyj.stdout.lines() {
            if let Some(wartosc) = linia.strip_prefix('p')
                && pid.is_none()
            {
                pid = Some(wartosc.to_owned());
            } else if let Some(wartosc) = linia.strip_prefix('c')
                && nazwa.is_none()
            {
                nazwa = Some(wartosc.to_owned());
            }
        }
        if let Some(pid) = pid
            && pid.chars().all(|z| z.is_ascii_digit())
            && !pid.is_empty()
        {
            return Ok(Some((
                pid.parse().unwrap_or(0),
                nazwa.unwrap_or_else(|| "?".to_owned()),
            )));
        }
        Ok(None)
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(e) if e.jest_przerwaniem() => Err(e),
        Err(e) if e.czy_oserror() || matches!(e, BladI::TimeoutProcesu { .. }) || e.czy_value_error() => Ok(None),
        Err(e) => Err(e),
    }
}

/// `kto_slucha(port)` z podanym `sluchacz`.
pub fn kto_slucha_z(port: i64, sluchacz: Option<(i64, String)>) -> Option<String> {
    let _ = port;
    sluchacz.map(|(pid, nazwa)| format!("{nazwa} (PID {pid})"))
}

fn czas_http(czas: f64) -> Duration {
    if czas.is_finite() && czas > 0.0 {
        Duration::try_from_secs_f64(czas).unwrap_or(Duration::from_secs(60))
    } else {
        Duration::from_millis(1)
    }
}

const LIMIT_HTTP: usize = 1 << 20;
const KROK_HTTP: Duration = Duration::from_millis(50);

#[allow(deprecated)]
fn dostawca_ring_http() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

static TLS_HTTP: LazyLock<Option<Arc<rustls::ClientConfig>>> = LazyLock::new(|| {
    let mut korzenie = rustls::RootCertStore::empty();
    let wynik = rustls_native_certs::load_native_certs();
    let _ = korzenie.add_parsable_certificates(wynik.certs);
    korzenie.roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let budowniczy = rustls::ClientConfig::builder_with_provider(Arc::new(dostawca_ring_http()))
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .ok()?;
    Some(Arc::new(
        budowniczy.with_root_certificates(korzenie).with_no_client_auth(),
    ))
});

fn tls_http() -> Option<Arc<rustls::ClientConfig>> {
    (*TLS_HTTP).clone()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StanIo {
    Dane(usize),
    Koniec,
    Blad,
}

enum Strumien {
    Http(TcpStream),
    Tls {
        gniazdo: TcpStream,
        polaczenie: Box<rustls::ClientConnection>,
    },
}

fn wyslij_http(
    gniazdo: &mut TcpStream,
    dane: &[u8],
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladI> {
    let mut pozostalo = dane;
    while !pozostalo.is_empty() {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(false);
        }
        match gniazdo.write(pozostalo) {
            Ok(0) => return Ok(false),
            Ok(n) => pozostalo = &pozostalo[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

fn czytaj_http(
    gniazdo: &mut TcpStream,
    bufor: &mut [u8],
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<StanIo, BladI> {
    loop {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(StanIo::Blad);
        }
        match gniazdo.read(bufor) {
            Ok(0) => return Ok(StanIo::Koniec),
            Ok(n) => return Ok(StanIo::Dane(n)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return Ok(StanIo::Blad),
        }
    }
}

fn wyslij_tls(
    polaczenie: &mut rustls::ClientConnection,
    gniazdo: &mut TcpStream,
    dane: &[u8],
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladI> {
    let mut pozostalo = dane;
    while !pozostalo.is_empty() {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let zapis = {
            let mut pisarz = polaczenie.writer();
            pisarz.write(pozostalo)
        };
        match zapis {
            Ok(0) => return Ok(false),
            Ok(n) => pozostalo = &pozostalo[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(_) => return Ok(false),
        }
        while polaczenie.wants_write() {
            przerwanie_do_blad(przerwanie)?;
            if Instant::now() >= deadline {
                return Ok(false);
            }
            match polaczenie.write_tls(gniazdo) {
                Ok(0) => return Ok(false),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    przerwanie_do_blad(przerwanie)?;
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(_) => return Ok(false),
            }
        }
    }
    while polaczenie.wants_write() {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(false);
        }
        match polaczenie.write_tls(gniazdo) {
            Ok(0) => return Ok(false),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

fn czytaj_tls(
    polaczenie: &mut rustls::ClientConnection,
    gniazdo: &mut TcpStream,
    bufor: &mut [u8],
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<StanIo, BladI> {
    loop {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(StanIo::Blad);
        }
        match polaczenie.reader().read(bufor) {
            Ok(0) => return Ok(StanIo::Koniec),
            Ok(n) => return Ok(StanIo::Dane(n)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(StanIo::Koniec),
            Err(_) => return Ok(StanIo::Blad),
        }
        match polaczenie.read_tls(gniazdo) {
            Ok(0) => return Ok(StanIo::Koniec),
            Ok(_) => {
                if polaczenie.process_new_packets().is_err() {
                    return Ok(StanIo::Blad);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return Ok(StanIo::Blad),
        }
    }
}

impl Strumien {
    fn wyslij(
        &mut self,
        dane: &[u8],
        deadline: Instant,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, BladI> {
        match self {
            Strumien::Http(gniazdo) => wyslij_http(gniazdo, dane, deadline, przerwanie),
            Strumien::Tls { gniazdo, polaczenie } => wyslij_tls(polaczenie, gniazdo, dane, deadline, przerwanie),
        }
    }

    fn czytaj(
        &mut self,
        bufor: &mut [u8],
        deadline: Instant,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<StanIo, BladI> {
        match self {
            Strumien::Http(gniazdo) => czytaj_http(gniazdo, bufor, deadline, przerwanie),
            Strumien::Tls { gniazdo, polaczenie } => czytaj_tls(polaczenie, gniazdo, bufor, deadline, przerwanie),
        }
    }
}

fn tls_polacz(
    mut gniazdo: TcpStream,
    nazwa: rustls::pki_types::ServerName<'static>,
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Strumien>, BladI> {
    let Some(konfig) = tls_http() else {
        return Ok(None);
    };
    let Ok(mut polaczenie) = rustls::ClientConnection::new(konfig, nazwa) else {
        return Ok(None);
    };
    loop {
        przerwanie_do_blad(przerwanie)?;
        if Instant::now() >= deadline {
            return Ok(None);
        }
        while polaczenie.wants_write() {
            match polaczenie.write_tls(&mut gniazdo) {
                Ok(0) => return Ok(None),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    przerwanie_do_blad(przerwanie)?;
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    przerwanie_do_blad(przerwanie)?;
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                }
                Err(_) => return Ok(None),
            }
        }
        if !polaczenie.is_handshaking() {
            return Ok(Some(Strumien::Tls {
                gniazdo,
                polaczenie: Box::new(polaczenie),
            }));
        }
        match polaczenie.read_tls(&mut gniazdo) {
            Ok(0) => return Ok(None),
            Ok(_) => {
                if polaczenie.process_new_packets().is_err() {
                    return Ok(None);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                przerwanie_do_blad(przerwanie)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return Ok(None),
        }
    }
}

fn polacz_http(
    url: &url::Url,
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Strumien>, BladI> {
    let Some(host) = url.host() else {
        return Ok(None);
    };
    let Some(port) = url.port_or_known_default() else {
        return Ok(None);
    };
    let adresy: Vec<SocketAddr> = match &host {
        url::Host::Domain(d) => match (*d, port).to_socket_addrs() {
            Ok(a) => a.collect(),
            Err(_) => return Ok(None),
        },
        url::Host::Ipv4(ip) => vec![SocketAddr::new(std::net::IpAddr::V4(*ip), port)],
        url::Host::Ipv6(ip) => vec![SocketAddr::new(std::net::IpAddr::V6(*ip), port)],
    };
    if adresy.is_empty() {
        return Ok(None);
    }
    let mut gniazdo: Option<TcpStream> = None;
    for addr in adresy {
        let mut krok = KROK_HTTP;
        loop {
            przerwanie_do_blad(przerwanie)?;
            let zostalo = deadline.saturating_duration_since(Instant::now());
            if zostalo.is_zero() {
                return Ok(None);
            }
            let proba = zostalo.min(krok);
            match TcpStream::connect_timeout(&addr, proba) {
                Ok(s) => {
                    gniazdo = Some(s);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    przerwanie_do_blad(przerwanie)?;
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    krok = (krok * 2).min(Duration::from_millis(500));
                }
                Err(_) => break,
            }
        }
        if gniazdo.is_some() {
            break;
        }
    }
    let Some(gniazdo) = gniazdo else {
        przerwanie_do_blad(przerwanie)?;
        return Ok(None);
    };
    let _ = gniazdo.set_read_timeout(Some(KROK_HTTP));
    let _ = gniazdo.set_write_timeout(Some(KROK_HTTP));
    if url.scheme() == "https" {
        let nazwa_tekst = match &host {
            url::Host::Domain(d) => (*d).to_owned(),
            url::Host::Ipv4(ip) => ip.to_string(),
            url::Host::Ipv6(ip) => ip.to_string(),
        };
        let Ok(nazwa) = rustls::pki_types::ServerName::try_from(nazwa_tekst) else {
            return Ok(None);
        };
        return tls_polacz(gniazdo, nazwa, deadline, przerwanie);
    }
    Ok(Some(Strumien::Http(gniazdo)))
}

fn naglowek_hosta(url: &url::Url) -> Option<String> {
    let host = url.host()?;
    let port = url.port_or_known_default()?;
    let domyslny = match url.scheme() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let baza = match host {
        url::Host::Domain(d) => d.to_owned(),
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(ip) => format!("[{ip}]"),
    };
    Some(if port == domyslny {
        baza
    } else {
        format!("{baza}:{port}")
    })
}

fn sciezka_http(url: &url::Url) -> String {
    let mut sciezka = url.path().to_owned();
    if sciezka.is_empty() {
        sciezka.push('/');
    }
    if let Some(q) = url.query() {
        sciezka.push('?');
        sciezka.push_str(q);
    }
    sciezka
}

fn json_z_bajtow(dane: &[u8]) -> Option<Value> {
    let tekst = std::str::from_utf8(dane).ok()?;
    serde_json::from_str(tekst).ok()
}

fn parse_status(linia: &[u8]) -> Option<u16> {
    let tekst = std::str::from_utf8(linia).ok()?;
    let mut czesci = tekst.split_whitespace();
    let wersja = czesci.next()?;
    if !wersja.starts_with("HTTP/") {
        return None;
    }
    let kod = czesci.next()?;
    if kod.len() != 3 || !kod.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    kod.parse::<u16>().ok()
}

enum Linia {
    Dana(Vec<u8>),
    Koniec,
    Blad,
}

struct BuforHttp<'a> {
    strumien: Strumien,
    bufor: Vec<u8>,
    poczatek: usize,
    deadline: Instant,
    przerwanie: &'a mut dyn FnMut() -> io::Result<()>,
}

impl<'a> BuforHttp<'a> {
    fn nowy(strumien: Strumien, deadline: Instant, przerwanie: &'a mut dyn FnMut() -> io::Result<()>) -> Self {
        Self {
            strumien,
            bufor: Vec::new(),
            poczatek: 0,
            deadline,
            przerwanie,
        }
    }

    fn zuzyj(&mut self, n: usize) {
        self.poczatek += n;
        if self.poczatek > 8192 && self.poczatek * 2 >= self.bufor.len() {
            self.bufor.drain(..self.poczatek);
            self.poczatek = 0;
        }
    }

    fn wyslij(&mut self, dane: &[u8]) -> Result<bool, BladI> {
        let Self {
            strumien,
            deadline,
            przerwanie,
            ..
        } = self;
        strumien.wyslij(dane, *deadline, &mut **przerwanie)
    }

    fn linia(&mut self, maks: usize) -> Result<Linia, BladI> {
        loop {
            if let Some(pos) = self.bufor[self.poczatek..].iter().position(|&b| b == b'\n') {
                let mut linia = self.bufor[self.poczatek..self.poczatek + pos].to_vec();
                if linia.last() == Some(&b'\r') {
                    linia.pop();
                }
                self.zuzyj(pos + 1);
                return Ok(Linia::Dana(linia));
            }
            if self.bufor.len() - self.poczatek > maks {
                return Ok(Linia::Blad);
            }
            let mut tmp = [0u8; 8192];
            let stan = self.strumien.czytaj(&mut tmp, self.deadline, &mut *self.przerwanie)?;
            match stan {
                StanIo::Dane(n) => self.bufor.extend_from_slice(&tmp[..n]),
                StanIo::Koniec => {
                    if self.bufor.len() > self.poczatek {
                        let mut linia = self.bufor[self.poczatek..].to_vec();
                        self.poczatek = self.bufor.len();
                        if linia.last() == Some(&b'\r') {
                            linia.pop();
                        }
                        return Ok(Linia::Dana(linia));
                    }
                    return Ok(Linia::Koniec);
                }
                StanIo::Blad => return Ok(Linia::Blad),
            }
        }
    }

    fn dokladnie(&mut self, n: usize) -> Result<Option<Vec<u8>>, BladI> {
        let mut wynik = Vec::with_capacity(n.min(LIMIT_HTTP));
        let mut pozostalo = n;
        while pozostalo > 0 {
            if self.bufor.len() == self.poczatek {
                let mut tmp = [0u8; 8192];
                let stan = self.strumien.czytaj(&mut tmp, self.deadline, &mut *self.przerwanie)?;
                match stan {
                    StanIo::Dane(k) => self.bufor.extend_from_slice(&tmp[..k]),
                    StanIo::Koniec => return Ok(Some(wynik)),
                    StanIo::Blad => return Ok(None),
                }
            }
            let dostepne = self.bufor.len() - self.poczatek;
            let bierz = dostepne.min(pozostalo);
            wynik.extend_from_slice(&self.bufor[self.poczatek..self.poczatek + bierz]);
            self.zuzyj(bierz);
            pozostalo -= bierz;
        }
        Ok(Some(wynik))
    }

    fn do_konca(&mut self, maks: usize) -> Result<Option<Vec<u8>>, BladI> {
        let mut wynik = Vec::new();
        loop {
            if wynik.len() >= maks {
                break;
            }
            if self.bufor.len() == self.poczatek {
                let mut tmp = [0u8; 8192];
                let stan = self.strumien.czytaj(&mut tmp, self.deadline, &mut *self.przerwanie)?;
                match stan {
                    StanIo::Dane(k) => self.bufor.extend_from_slice(&tmp[..k]),
                    StanIo::Koniec => break,
                    StanIo::Blad => return Ok(None),
                }
            }
            let dostepne = self.bufor.len() - self.poczatek;
            let bierz = dostepne.min(maks - wynik.len());
            wynik.extend_from_slice(&self.bufor[self.poczatek..self.poczatek + bierz]);
            self.zuzyj(bierz);
        }
        Ok(Some(wynik))
    }

    fn chunked(&mut self, maks: usize) -> Result<Option<Vec<u8>>, BladI> {
        let mut wynik = Vec::new();
        loop {
            let linia = match self.linia(4096)? {
                Linia::Dana(l) => l,
                Linia::Koniec => return Ok(Some(wynik)),
                Linia::Blad => return Ok(None),
            };
            let tekst = match std::str::from_utf8(&linia) {
                Ok(t) => t.trim(),
                Err(_) => return Ok(None),
            };
            let rozmiar_txt = tekst.split(';').next().unwrap_or("").trim();
            let Ok(rozmiar) = usize::from_str_radix(rozmiar_txt, 16) else {
                return Ok(None);
            };
            if rozmiar == 0 {
                loop {
                    match self.linia(65536)? {
                        Linia::Dana(l) if l.is_empty() => break,
                        Linia::Dana(_) => continue,
                        Linia::Koniec | Linia::Blad => break,
                    }
                }
                return Ok(Some(wynik));
            }
            let bierz = rozmiar.min(maks.saturating_sub(wynik.len()));
            if bierz > 0 {
                let Some(d) = self.dokladnie(bierz)? else {
                    return Ok(None);
                };
                wynik.extend_from_slice(&d);
            }
            if wynik.len() >= maks {
                return Ok(Some(wynik));
            }
            if bierz < rozmiar {
                return Ok(None);
            }
            match self.dokladnie(2)? {
                Some(d) if d.len() == 2 => {}
                _ => return Ok(None),
            }
        }
    }
}

struct OdpowiedzHttp {
    kod: i64,
    tresc: Option<Value>,
    przekierowanie: Option<String>,
}

fn odpowiedz_http(kod: i64, tresc: Option<Value>, przekierowanie: Option<String>) -> Option<OdpowiedzHttp> {
    Some(OdpowiedzHttp {
        kod,
        tresc,
        przekierowanie,
    })
}

fn zapytaj_http_raz(
    url: &url::Url,
    deadline: Instant,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<OdpowiedzHttp>, BladI> {
    let Some(host_naglowek) = naglowek_hosta(url) else {
        return Ok(None);
    };
    let Some(strumien) = polacz_http(url, deadline, przerwanie)? else {
        return Ok(None);
    };
    let mut bufor = BuforHttp::nowy(strumien, deadline, przerwanie);
    let sciezka = sciezka_http(url);
    let zadanie = format!(
        "GET {sciezka} HTTP/1.1\r\nHost: {host_naglowek}\r\nUser-Agent: jarvo\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    if !bufor.wyslij(zadanie.as_bytes())? {
        return Ok(None);
    }
    let linia = match bufor.linia(65536)? {
        Linia::Dana(l) => l,
        Linia::Koniec | Linia::Blad => return Ok(None),
    };
    let status = match parse_status(&linia) {
        Some(s) => s,
        None => return Ok(odpowiedz_http(0, None, None)),
    };
    let mut naglowki: HashMap<String, String> = HashMap::new();
    let mut ostatni_klucz: Option<String> = None;
    let mut rozmiar_naglowkow = 0usize;
    loop {
        let linia = match bufor.linia(65536)? {
            Linia::Dana(l) => l,
            Linia::Koniec => return Ok(odpowiedz_http(0, None, None)),
            Linia::Blad => return Ok(None),
        };
        if linia.is_empty() {
            break;
        }
        rozmiar_naglowkow += linia.len();
        if rozmiar_naglowkow > 256 * 1024 {
            return Ok(odpowiedz_http(0, None, None));
        }
        if linia.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
            let wartosc = String::from_utf8_lossy(&linia).trim().to_owned();
            if let Some(k) = &ostatni_klucz
                && let Some(v) = naglowki.get_mut(k)
            {
                v.push(' ');
                v.push_str(&wartosc);
                continue;
            }
            return Ok(odpowiedz_http(0, None, None));
        }
        let Some(pos) = linia.iter().position(|&b| b == b':') else {
            return Ok(odpowiedz_http(0, None, None));
        };
        let klucz = String::from_utf8_lossy(&linia[..pos]).trim().to_ascii_lowercase();
        if klucz.is_empty() {
            return Ok(odpowiedz_http(0, None, None));
        }
        let wartosc = String::from_utf8_lossy(&linia[pos + 1..]).trim().to_owned();
        naglowki
            .entry(klucz.clone())
            .and_modify(|v| {
                v.push_str(", ");
                v.push_str(&wartosc);
            })
            .or_insert(wartosc);
        ostatni_klucz = Some(klucz);
    }
    let lokalizacja = naglowki
        .get("location")
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty());
    if matches!(status, 301 | 302 | 303 | 307 | 308)
        && let Some(l) = lokalizacja
    {
        return Ok(odpowiedz_http(i64::from(status), None, Some(l)));
    }
    let chunked = naglowki
        .get("transfer-encoding")
        .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("chunked")));
    let dlugosc = match naglowki.get("content-length") {
        Some(v) => match v.trim().parse::<usize>() {
            Ok(n) => Some(n),
            Err(_) => return Ok(None),
        },
        None => None,
    };
    let cialo_wynik = if chunked {
        bufor.chunked(LIMIT_HTTP)?
    } else if let Some(n) = dlugosc {
        let bierz = n.min(LIMIT_HTTP);
        if bierz == 0 {
            Some(Vec::new())
        } else {
            bufor.dokladnie(bierz)?
        }
    } else {
        bufor.do_konca(LIMIT_HTTP)?
    };
    let Some(cialo) = cialo_wynik else {
        if status >= 400 {
            return Ok(odpowiedz_http(i64::from(status), None, None));
        }
        return Ok(None);
    };
    Ok(odpowiedz_http(i64::from(status), json_z_bajtow(&cialo), None))
}

/// `zapytaj_http(url, czas=2.0)`: GET na tym komputerze, bez proxy z ustawień systemu; (kod HTTP, treść JSON albo
/// None) albo None, gdy nikt nie odpowiada. Kod 0: ktoś słucha, ale nie mówi po HTTP.
pub fn zapytaj_http_core(
    url: &str,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<(i64, Option<Value>)>, BladI> {
    przerwanie_do_blad(przerwanie)?;
    let limit = czas_http(czas);
    let teraz = Instant::now();
    let deadline = teraz.checked_add(limit).unwrap_or(teraz + Duration::from_secs(60));
    let mut url = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => return Ok(None),
    };
    if url.scheme() != "http" && url.scheme() != "https" {
        return Ok(None);
    }
    for _ in 0..=10 {
        przerwanie_do_blad(przerwanie)?;
        let wynik = zapytaj_http_raz(&url, deadline, przerwanie)?;
        przerwanie_do_blad(przerwanie)?;
        let Some(odp) = wynik else {
            return Ok(None);
        };
        let kod = odp.kod;
        let tresc = odp.tresc;
        let przekierowanie = odp.przekierowanie;
        if let Some(lokalizacja) = przekierowanie {
            let mut nastepny = match url.join(&lokalizacja) {
                Ok(u) => u,
                Err(_) => return Ok(None),
            };
            nastepny.set_fragment(None);
            if nastepny.scheme() != "http" && nastepny.scheme() != "https" {
                return Ok(None);
            }
            url = nastepny;
            continue;
        }
        return Ok(Some((kod, tresc)));
    }
    Ok(None)
}

// --------------------------------------------------------------------------- dyski, miejsce i systemy plików

/// `istniejacy(sciezka)`: najbliższy istniejący katalog nad ścieżką (albo ona sama).
pub fn istniejacy(sciezka: &Path) -> Result<PathBuf, BladI> {
    let mut p = system::pathlib(
        system::abspath(sciezka.as_os_str())
            .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?
            .as_os_str(),
    );
    while !p.exists() {
        let rodzic = rodzic_pathlib(&p);
        if rodzic == p {
            break;
        }
        p = rodzic;
    }
    Ok(p)
}

/// `wolne_miejsce(sciezka)`: wolne bajty na dysku.
pub fn wolne_miejsce(sciezka: &Path) -> Result<i64, Blad> {
    let p = istniejacy(sciezka).map_err(|e| match e {
        BladI::Rdzen(b) => b,
        _ => Blad::komunikat(Rodzaj::System, e.tekst()),
    })?;
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let Ok(c) = CString::new(system::bajty(p.as_os_str())) else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"));
        };
        // SAFETY: wskaźnik na ścieżkę zakończoną zerem i strukturę statvfs.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` to napis zakończony zerem, a `st` to poprawna, zainicjowana struktura statvfs.
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return Err(Blad::systemu(io::Error::last_os_error(), &p));
        }
        let frsize = if st.f_frsize != 0 { st.f_frsize } else { st.f_bsize };
        Ok((st.f_bavail as u64).saturating_mul(frsize as u64) as i64)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let szeroki: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut wolne: u64 = 0;
        // SAFETY: ścieżka zakończona zerem, wskaźnik na u64.
        let ok =
            unsafe { GetDiskFreeSpaceExW(szeroki.as_ptr(), &mut wolne, std::ptr::null_mut(), std::ptr::null_mut()) };
        if ok == 0 {
            return Err(Blad::systemu(io::Error::last_os_error(), &p));
        }
        Ok(wolne as i64)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        Err(Blad::komunikat(Rodzaj::System, "brak informacji o dysku"))
    }
}

/// `dysk(sciezka)`: identyfikator dysku (`st_dev`, na Windows numer seryjny woluminu).
pub fn dysk(sciezka: &Path) -> Result<i64, Blad> {
    let p = istniejacy(sciezka).map_err(|e| match e {
        BladI::Rdzen(b) => b,
        _ => Blad::komunikat(Rodzaj::System, e.tekst()),
    })?;
    numer_dysku(&p).map_err(|e| Blad::systemu(e, &p))
}

fn numer_dysku(p: &Path) -> io::Result<i64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(fs::metadata(p)?.dev() as i64)
    }
    #[cfg(windows)]
    {
        Ok(i64::from(informacje_wolumenu_windows(p)?.numer_seryjny))
    }
}

/// `punkt_dysku(sciezka)`: dysk do komunikatu.
pub fn punkt_dysku(sciezka: &Path, windows: bool) -> Result<String, BladI> {
    let mut p = istniejacy(sciezka)?;
    if windows {
        if let Some(std::path::Component::Prefix(prefiks)) = p.components().next() {
            let naped = tekst_sciezki(Path::new(prefiks.as_os_str()));
            return Ok(if naped.starts_with(r"\\") {
                naped
            } else {
                format!("{naped}\\")
            });
        }
        return Ok(tekst_sciezki(&p));
    }
    if let Ok(numer) = numer_dysku(&p) {
        loop {
            let rodzic = rodzic_pathlib(&p);
            if rodzic == p || numer_dysku(&rodzic).ok() != Some(numer) {
                break;
            }
            p = rodzic;
        }
    }
    Ok(tekst_sciezki(&p))
}

/// `_bez_ucieczek(tekst)`: ścieżka z /proc/self/mounts.
pub fn bez_ucieczek(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        if znaki[i] == '\\'
            && i + 3 < znaki.len()
            && ('0'..='7').contains(&znaki[i + 1])
            && ('0'..='7').contains(&znaki[i + 2])
            && ('0'..='7').contains(&znaki[i + 3])
        {
            let kod = znaki[i + 1..i + 4]
                .iter()
                .fold(0u32, |acc, z| acc * 8 + (*z as u32 - '0' as u32));
            if let Some(z) = char::from_u32(kod) {
                wynik.push(z);
                i += 4;
                continue;
            }
        }
        wynik.push(znaki[i]);
        i += 1;
    }
    wynik
}

/// `woluminy_linux(tekst)`.
pub fn woluminy_linux(tekst: &str) -> Vec<Wolumin> {
    let mut wynik = Vec::new();
    for linia in tekst.lines() {
        let cz: Vec<&str> = system::py_split(linia).collect();
        if cz.len() >= 4 {
            wynik.push(Wolumin::z_opcjami(
                cz[0],
                bez_ucieczek(cz[1]),
                cz[2],
                cz[3].split(',').map(str::to_owned),
            ));
        }
    }
    wynik
}

/// `woluminy_macos(tekst)`.
pub fn woluminy_macos(tekst: &str) -> Vec<Wolumin> {
    let mut wynik = Vec::new();
    for linia in tekst.lines() {
        let linia = system::py_strip(linia);
        let Some(po_urzadzeniu) = linia.find(' ') else {
            continue;
        };
        if !linia[po_urzadzeniu..].starts_with(" on ") {
            continue;
        }
        let urzadzenie = &linia[..po_urzadzeniu];
        let reszta = &linia[po_urzadzeniu + 4..];
        let Some(otwarcie) = reszta.rfind(" (") else {
            continue;
        };
        if !reszta.ends_with(')') {
            continue;
        }
        let punkt = &reszta[..otwarcie];
        let opcje_tekst = &reszta[otwarcie + 2..reszta.len() - 1];
        if opcje_tekst.contains(')') {
            continue;
        }
        let opcje: Vec<String> = opcje_tekst.split(',').map(|o| system::py_strip(o).to_owned()).collect();
        let typ = opcje.first().cloned().unwrap_or_default();
        wynik.push(Wolumin::z_opcjami(urzadzenie, punkt, typ, opcje.into_iter().skip(1)));
    }
    wynik
}

/// `bez_ochrony(w, system)`.
pub fn bez_ochrony(w: &Wolumin, system: &str) -> Option<String> {
    if system == "windows" {
        return if w.ma_opcje("acl") {
            None
        } else {
            let typ = if w.typ.is_empty() { "?" } else { w.typ.as_str() };
            Some(format!("system plików {typ} nie przechowuje uprawnień (ACL)"))
        };
    }
    if system == "macos" && w.ma_opcje("noowners") {
        return Some(
            "wolumin ignoruje właścicieli plików (opcja noowners, domyślna dla dysków zewnętrznych): każde konto na \
             tym Macu jest tam właścicielem każdego pliku"
                .to_owned(),
        );
    }
    if BEZ_UPRAWNIEN.contains(&w.typ.to_lowercase().as_str()) {
        return Some(format!(
            "system plików {} nie przechowuje uprawnień właściciela plików",
            w.typ
        ));
    }
    None
}

/// `polecany(w, system, systemowy)`.
pub fn polecany(w: &Wolumin, system: &str, systemowy: bool) -> bool {
    if bez_ochrony(w, system).is_some() {
        return false;
    }
    let typ = w.typ.to_lowercase();
    if system == "windows" {
        return WINDOWS_FS.contains(&typ.as_str()) && w.ma_opcje("staly");
    }
    if system == "macos" {
        return MACOS_FS.contains(&typ.as_str())
            && w.urzadzenie.starts_with("/dev/")
            && w.ma_opcje("local")
            && !w.ma_opcje("read-only")
            && (systemowy || !w.ma_opcje("nobrowse"));
    }
    LOKALNE_FS.contains(&typ.as_str()) && !w.ma_opcje("ro") && (w.urzadzenie.starts_with("/dev/") || typ == "zfs")
}

/// `_woluminy()`.
pub fn woluminy_core(
    macos: bool,
    systemowy: &mut dyn FnMut(&str) -> Result<Option<String>, BladI>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Wolumin>, BladI> {
    if macos {
        let mount = systemowy("mount")?;
        let Some(mount) = mount else {
            return Ok(Vec::new());
        };
        let wyj = uruchom_polecenie(&[mount], 20.0, przerwanie)?;
        return Ok(woluminy_macos(&wyj.stdout));
    }
    let tekst = przenosne::czytaj_tekst(Path::new("/proc/self/mounts"), Kodowanie::Utf8, 10)?;
    Ok(woluminy_linux(&tekst))
}

/// Indeks woluminu z `woluminy`, na którym leży `sciezka` (`wolumin_posix`).
pub fn wolumin_posix_indeks(sciezka: &Path, woluminy: &[Wolumin]) -> Option<usize> {
    let p = istniejacy(sciezka).ok()?;
    let numer = numer_dysku(&p).ok()?;
    let mut trafione = Vec::new();
    for (i, w) in woluminy.iter().enumerate() {
        if !(w.urzadzenie.starts_with("/dev/") || w.typ == "zfs") {
            continue;
        }
        if w.punkt != "/" && w.ma_opcje("root data") && isabs(&tekst_sciezki(&p)) {
            let kandydat = format!("{}{}", w.punkt.trim_end_matches('/'), tekst_sciezki(&p));
            if samefile(&p, Path::new(&kandydat)) {
                return Some(i);
            }
        }
        if numer_dysku(Path::new(&w.punkt)).ok() == Some(numer) {
            trafione.push(i);
        }
    }
    trafione
        .iter()
        .copied()
        .find(|&i| !woluminy[i].ma_opcje("read-only") && !woluminy[i].ma_opcje("ro"))
        .or_else(|| trafione.first().copied())
}

#[cfg(windows)]
#[derive(Debug)]
struct InformacjeWolumenu {
    punkt: String,
    typ: String,
    opcje: BTreeSet<String>,
    numer_seryjny: u32,
}

/// Stabilne API Win32: GetVolumePathNameW, GetVolumeInformationW (typ, flagi, numer seryjny) i GetDriveTypeW.
#[cfg(windows)]
fn informacje_wolumenu_windows(sciezka: &Path) -> io::Result<InformacjeWolumenu> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumePathNameW};
    let szeroki = |s: &OsStr| -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() };
    let sciezka = system::pathlib(sciezka.as_os_str());
    let sciezka_w = szeroki(sciezka.as_os_str());
    let mut bufor = vec![0u16; (sciezka_w.len() + 2).max(1024)];
    // SAFETY: bufor ma podaną długość, ścieżka kończy się zerem.
    if unsafe { GetVolumePathNameW(sciezka_w.as_ptr(), bufor.as_mut_ptr(), bufor.len() as u32) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let koniec = bufor.iter().position(|&z| z == 0).unwrap_or(bufor.len());
    let punkt = OsString::from_wide(&bufor[..koniec]).to_string_lossy().into_owned();
    let punkt_w = szeroki(OsStr::new(&punkt));
    let mut typ = vec![0u16; 64];
    let mut flagi: u32 = 0;
    let mut numer_seryjny: u32 = 0;
    // SAFETY: wskaźniki na poprawne bufory o podanych długościach.
    if unsafe {
        GetVolumeInformationW(
            punkt_w.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut numer_seryjny,
            std::ptr::null_mut(),
            &mut flagi,
            typ.as_mut_ptr(),
            typ.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let koniec_typu = typ.iter().position(|&z| z == 0).unwrap_or(typ.len());
    let typ = OsString::from_wide(&typ[..koniec_typu]).to_string_lossy().into_owned();
    // SAFETY: napis zakończony zerem.
    let rodzaj = unsafe { GetDriveTypeW(punkt_w.as_ptr()) } as i64;
    let nazwa_rodzaju = TYPY_NAPEDU
        .iter()
        .find(|(k, _)| *k == rodzaj)
        .map(|(_, v)| *v)
        .unwrap_or("inny");
    let mut opcje = BTreeSet::new();
    opcje.insert(nazwa_rodzaju.to_owned());
    if flagi & FILE_PERSISTENT_ACLS != 0 {
        opcje.insert("acl".to_owned());
    }
    Ok(InformacjeWolumenu {
        punkt,
        typ,
        opcje,
        numer_seryjny,
    })
}

/// `wolumin_windows(sciezka)` na Windows.
#[cfg(windows)]
pub fn wolumin_windows_core(sciezka: &Path) -> Option<Wolumin> {
    let info = informacje_wolumenu_windows(sciezka).ok()?;
    Some(Wolumin {
        urzadzenie: info.punkt.clone(),
        punkt: info.punkt,
        typ: info.typ,
        opcje: info.opcje,
    })
}

#[cfg(not(windows))]
pub fn wolumin_windows_core(_sciezka: &Path) -> Option<Wolumin> {
    None
}

/// `wolumin(sciezka)` z callbackami.
pub fn wolumin_core(
    sciezka: &Path,
    windows: bool,
    macos: bool,
    systemowy: &mut dyn FnMut(&str) -> Result<Option<String>, BladI>,
) -> Result<Option<Wolumin>, BladI> {
    let mut bez_przerwania = || Ok(());
    let wynik = (|| -> Result<Option<Wolumin>, BladI> {
        if windows {
            let p = istniejacy(sciezka)?;
            return Ok(wolumin_windows_core(&p));
        }
        let woluminy = woluminy_core(macos, systemowy, &mut bez_przerwania)?;
        Ok(wolumin_posix_indeks(sciezka, &woluminy).map(|i| woluminy[i].clone()))
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(e)
            if e.jest_przerwaniem()
                || !(e.czy_oserror() || matches!(e, BladI::TimeoutProcesu { .. }) || e.czy_value_error()) =>
        {
            Err(e)
        }
        Err(_) => Ok(None),
    }
}

fn ma_spacje(s: &str) -> bool {
    s.chars().any(system::py_isspace)
}

fn dostep_zapis(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let Ok(c) = CString::new(system::bajty(p.as_os_str())) else {
            return false;
        };
        // SAFETY: napis zakończony zerem.
        unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
    #[cfg(windows)]
    {
        p.is_dir()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        false
    }
}

/// `dyski_lokalne()`.
pub fn dyski_lokalne_core(
    windows: bool,
    macos: bool,
    system: &str,
    dom: &Path,
    systemowy: &mut dyn FnMut(&str) -> Result<Option<String>, BladI>,
) -> Result<Vec<PathBuf>, BladI> {
    if windows {
        return Ok(dyski_windows_core());
    }
    let mut bez_przerwania = || Ok(());
    let woluminy = match woluminy_core(macos, systemowy, &mut bez_przerwania) {
        Ok(w) => w,
        Err(e) if e.czy_oserror() || matches!(e, BladI::TimeoutProcesu { .. }) || e.czy_value_error() => {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };
    let dom_w = wolumin_posix_indeks(dom, &woluminy).map(|i| &woluminy[i]);
    let mut wynik: Vec<PathBuf> = Vec::new();
    if dom_w.is_some_and(|w| polecany(w, system, true)) {
        wynik.push(dom.to_path_buf());
    }
    let mut gorne: Vec<(String, &Wolumin)> = Vec::new();
    for w in &woluminy {
        if let Some(pozycja) = gorne.iter().position(|(p, _)| p == &w.punkt) {
            gorne[pozycja].1 = w;
        } else {
            gorne.push((w.punkt.clone(), w));
        }
    }
    for (punkt, w) in gorne {
        let p = PathBuf::from(&punkt);
        if polecany(w, system, false) && !wynik.contains(&p) && !ma_spacje(&punkt) && p.is_dir() && dostep_zapis(&p) {
            wynik.push(p);
        }
    }
    Ok(wynik)
}

#[cfg(windows)]
pub fn dyski_windows_core() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mut wynik = Vec::new();
    // SAFETY: brak argumentów.
    let maska = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if maska & (1 << i) == 0 {
            continue;
        }
        let litera = format!("{}:\\", char::from(b'A' + i as u8));
        let szeroki: Vec<u16> = OsStr::new(&litera).encode_wide().chain(Some(0)).collect();
        // SAFETY: napis zakończony zerem.
        if unsafe { GetDriveTypeW(szeroki.as_ptr()) } != 3 {
            continue;
        }
        if let Some(w) = wolumin_windows_core(Path::new(&litera))
            && polecany(&w, "windows", false)
        {
            wynik.push(system::pathlib(OsStr::new(&litera)));
        }
    }
    wynik
}

#[cfg(not(windows))]
pub fn dyski_windows_core() -> Vec<PathBuf> {
    Vec::new()
}

/// `rozmiar_katalogu(katalog, widziane, wlasne)`.
pub fn rozmiar_katalogu(katalog: &Path, widziane: &mut HashSet<(u64, u64)>, wlasne: bool) -> Result<i64, BladI> {
    // Na Windows os.scandir nie zwraca numeru pliku, więc nie dodaje go do zbioru.
    #[cfg(windows)]
    let _ = widziane;
    let mut razem: i64 = 0;
    let mut stos = vec![system::pathlib(katalog.as_os_str())];
    while let Some(kat) = stos.pop() {
        let Ok(wpisy) = fs::read_dir(&kat) else {
            continue;
        };
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            let typ = meta.file_type();
            if typ.is_symlink() || przenosne::jest_dowiazaniem(&p) {
                continue;
            }
            if typ.is_dir() {
                stos.push(p);
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let nlink = meta.nlink();
                if wlasne && nlink > 1 {
                    continue;
                }
                if nlink > 1 && meta.ino() != 0 {
                    let klucz = (meta.dev(), meta.ino());
                    if !widziane.insert(klucz) {
                        continue;
                    }
                }
            }
            #[cfg(windows)]
            if wlasne && !system::windows::informacje_pliku(&p, false).is_ok_and(|info| info.nNumberOfLinks <= 1) {
                continue;
            }
            razem = razem.saturating_add(meta.len() as i64);
        }
    }
    Ok(razem)
}

/// Usuwa katalog z zawartością, zdejmując atrybut tylko do odczytu i pomijając zajęte pliki.
pub fn usun_drzewo(p: &Path) -> Result<(), BladI> {
    let p = system::pathlib(p.as_os_str());
    let meta = fs::symlink_metadata(&p).map_err(|e| BladI::from(Blad::systemu(e, &p)))?;
    if przenosne::jest_dowiazaniem(&p) {
        if meta.is_dir() {
            let _ = fs::remove_dir(&p);
        } else {
            let _ = fs::remove_file(&p);
        }
        return Ok(());
    }
    if !meta.is_dir() {
        let _ = usun_plik_odpornie(&p);
        return Ok(());
    }
    usun_zawartosc_katalogu(&p);
    let _ = fs::remove_dir(&p);
    Ok(())
}

fn usun_plik_odpornie(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(_) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o600));
            }
            #[cfg(windows)]
            {
                let _ = system::windows::ustaw_zapisywalne(p);
            }
            fs::remove_file(p)
        }
    }
}

fn usun_zawartosc_katalogu(kat: &Path) {
    let Ok(wpisy) = fs::read_dir(kat) else {
        return;
    };
    for wpis in wpisy.flatten() {
        let p = wpis.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&p) {
            let _ = przenosne::usun_dowiazanie(&p);
            continue;
        }
        if meta.is_dir() {
            usun_zawartosc_katalogu(&p);
            let _ = fs::remove_dir(&p);
        } else {
            let _ = usun_plik_odpornie(&p);
        }
    }
}

/// Wpis katalogu widziany przez `zostaw` w `usun_zawartosc`.
#[derive(Debug, Clone)]
pub struct WpisKatalogu {
    pub nazwa: String,
    pub sciezka: PathBuf,
    pub katalog: bool,
    pub dowiazanie: bool,
    pub mtime: f64,
    pub rozmiar: i64,
}

/// `usun_zawartosc(katalog, zostaw)`: usuwa wpisy poza tymi, dla których `zostaw` zwraca true.
pub fn usun_zawartosc(
    katalog: &Path,
    zostaw: &mut dyn FnMut(&WpisKatalogu) -> Result<bool, BladI>,
) -> Result<i64, BladI> {
    let wpisy = match fs::read_dir(katalog) {
        Ok(w) => w,
        Err(_) => return Ok(0),
    };
    let mut zostalo = 0i64;
    for wpis in wpisy.flatten() {
        let p = wpis.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        let dowiazanie = meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&p);
        if dowiazanie {
            continue;
        }
        let mtime = mtime_sekundy(&meta);
        let info = WpisKatalogu {
            nazwa: wpis.file_name().to_string_lossy().into_owned(),
            sciezka: p.clone(),
            katalog: meta.is_dir(),
            dowiazanie,
            mtime,
            rozmiar: meta.len() as i64,
        };
        match zostaw(&info) {
            Ok(true) => {
                zostalo += 1;
                continue;
            }
            Ok(false) => {}
            Err(e) => return Err(e),
        }
        if meta.is_dir() {
            let _ = usun_drzewo(&p);
        } else {
            let _ = usun_plik_odpornie(&p);
        }
    }
    Ok(zostalo)
}

fn mtime_sekundy(meta: &fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Dopasowanie wzoru `_LINIA_ENV` do jednej linii pliku .env.
fn dopasuj_linie_env(linia: &str) -> Option<(String, String)> {
    let znaki: Vec<char> = linia.chars().collect();
    let mut i = 0;
    while i < znaki.len() && system::py_isspace(znaki[i]) {
        i += 1;
    }
    if i < znaki.len() && znaki[i] == '#' {
        return None;
    }
    if znaki[i..].starts_with(&['e', 'x', 'p', 'o', 'r', 't'])
        && i + 6 < znaki.len()
        && system::py_isspace(znaki[i + 6])
    {
        i += 6;
        while i < znaki.len() && system::py_isspace(znaki[i]) {
            i += 1;
        }
    }
    let poczatek = i;
    if i >= znaki.len() || !(znaki[i].is_ascii_alphabetic() || znaki[i] == '_') {
        return None;
    }
    i += 1;
    while i < znaki.len() && (znaki[i].is_ascii_alphanumeric() || znaki[i] == '_') {
        i += 1;
    }
    let nazwa: String = znaki[poczatek..i].iter().collect();
    while i < znaki.len() && system::py_isspace(znaki[i]) {
        i += 1;
    }
    if i >= znaki.len() || znaki[i] != '=' {
        return None;
    }
    i += 1;
    let wartosc: String = znaki[i..].iter().collect();
    Some((nazwa, wartosc))
}

// --------------------------------------------------------------------------- konfiguracja, manifest i profil lekkiej instalacji

/// `czytaj_env(plik)`: {nazwa: wartość} z pliku .env; brak pliku = {}.
pub fn czytaj_env(plik: &Path) -> Result<Map<String, Value>, BladI> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8Sig, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(BladI::Rdzen(e)),
    };
    let mut wynik = Map::new();
    for linia in tekst.lines() {
        let Some((nazwa, mut wartosc)) = dopasuj_linie_env(linia) else {
            continue;
        };
        wartosc = system::py_strip(&wartosc).to_owned();
        let znaki: Vec<char> = wartosc.chars().collect();
        if znaki.len() >= 2 && znaki[0] == znaki[znaki.len() - 1] && (znaki[0] == '\'' || znaki[0] == '"') {
            wartosc = znaki[1..znaki.len() - 1].iter().collect();
        }
        wynik.insert(nazwa, Value::String(wartosc));
    }
    Ok(wynik)
}

/// `czytaj_env` jako mapę napisów.
pub fn czytaj_env_map(plik: &Path) -> Result<HashMap<String, String>, BladI> {
    Ok(czytaj_env(plik)?
        .into_iter()
        .map(|(k, v)| (k, tekst_pythona(&v)))
        .collect())
}

/// `ustaw_w_env(tekst, nazwa, wartosc)`.
pub fn ustaw_w_env(tekst: &str, nazwa: &str, wartosc: &str) -> String {
    let tekst = tekst.replace("\r\n", "\n");
    let mut linie: Vec<String> = tekst.split('\n').map(str::to_owned).collect();
    if linie.last().is_some_and(String::is_empty) {
        linie.pop();
    }
    let mut wynik: Vec<String> = Vec::new();
    let mut jest = false;
    for linia in linie {
        if let Some((k, _)) = dopasuj_linie_env(&linia)
            && k == nazwa
        {
            if !jest {
                wynik.push(format!("{nazwa}={wartosc}"));
                jest = true;
            }
            continue;
        }
        wynik.push(linia);
    }
    if !jest {
        wynik.push(format!("{nazwa}={wartosc}"));
    }
    format!("{}\n", wynik.join("\n"))
}

/// `port_poprawny(wartosc)`.
pub fn port_poprawny(wartosc: &str) -> bool {
    let w = system::py_strip(wartosc);
    !w.is_empty() && w.chars().all(|z| z.is_ascii_digit()) && w.parse::<i64>().is_ok_and(|n| n > 0 && n < 65536)
}

/// `port_panelu(env)`: JARVO_PANEL_PORT albo 9119.
pub fn port_panelu_env(env: Option<&HashMap<String, String>>) -> i64 {
    let proces: HashMap<String, String>;
    let env = match env {
        Some(e) => e,
        None => {
            proces = std::env::vars().collect();
            &proces
        }
    };
    let wartosc = env
        .get("JARVO_PANEL_PORT")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| PORT_PANELU.to_string());
    let wartosc = system::py_strip(&wartosc);
    if port_poprawny(wartosc) {
        wartosc.parse().unwrap_or(PORT_PANELU)
    } else {
        PORT_PANELU
    }
}

/// `adres_panelu(env)`.
pub fn adres_panelu_env(env: Option<&HashMap<String, String>>) -> String {
    format!("http://127.0.0.1:{}{}", port_panelu_env(env), SCIEZKA_PANELU)
}

/// `port_api(u, env)`.
pub fn port_api(u: &Uklad, env: Option<&HashMap<String, String>>) -> Result<i64, BladI> {
    let proces: HashMap<String, String>;
    let env = match env {
        Some(e) => e,
        None => {
            proces = std::env::vars().collect();
            &proces
        }
    };
    let wartosc = env.get("JARVO_API_PORT").cloned().unwrap_or_default();
    let wartosc = system::py_strip(&wartosc);
    if port_poprawny(wartosc) {
        return Ok(wartosc.parse().unwrap_or(PORT_API));
    }
    let zapisany = czytaj_env_map(&u.dane.join(".env"))?
        .get("API_SERVER_PORT")
        .map(|s| system::py_strip(s).to_owned())
        .unwrap_or_default();
    if port_poprawny(&zapisany) {
        return Ok(zapisany.parse().unwrap_or(PORT_API));
    }
    Ok(PORT_API)
}

/// `klucz_api_dobry(klucz)`.
pub fn klucz_api_dobry(klucz: &str) -> bool {
    let k = system::py_strip(klucz);
    if k.chars().count() < 16 {
        return false;
    }
    let male = k.to_lowercase();
    let zle = male == "changeme"
        || male == "change-me"
        || ((male.starts_with("your-") || male.starts_with("your_")) && !male.contains('\n'))
        || (!male.is_empty() && male.chars().all(|z| z == 'x'))
        || (!male.is_empty() && male.chars().all(|z| z == '*'))
        || (male.len() >= 2 && male.starts_with('<') && male.ends_with('>') && !male.contains('\n'))
        || (male.len() >= 3 && male.chars().all(|z| z == '.'));
    !zle
}

/// `lista_dodatkow(tekst)`.
pub fn lista_dodatkow(tekst: &str) -> Vec<String> {
    let male = system::py_strip(tekst).to_lowercase();
    let mut wynik = Vec::new();
    let mut biezacy = String::new();
    let mut widziane = HashSet::new();
    let dodaj = |czesci: &mut Vec<String>, biezacy: &mut String, widziane: &mut HashSet<String>| {
        if !biezacy.is_empty() && widziane.insert(biezacy.clone()) {
            czesci.push(biezacy.clone());
        }
        biezacy.clear();
    };
    for z in male.chars() {
        if z == ',' || z == ';' || system::py_isspace(z) {
            dodaj(&mut wynik, &mut biezacy, &mut widziane);
        } else {
            biezacy.push(z);
        }
    }
    dodaj(&mut wynik, &mut biezacy, &mut widziane);
    wynik
}

/// `narzedzia_instalacji(narz, platforma)`.
pub fn narzedzia_instalacji(narz: &Value, platforma: &str) -> Result<Vec<String>, BladI> {
    let mut nazwy = Vec::new();
    let Some(mapa) = obiekt(narz) else {
        return Ok(nazwy);
    };
    for (nazwa, wpis) in mapa {
        let Some(w) = obiekt(wpis) else {
            continue;
        };
        let kiedy = match w.get("kiedy") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "instalacja".to_owned(),
        };
        if kiedy != "instalacja" {
            continue;
        }
        match manifest::plik(narz, nazwa, platforma) {
            Ok(_) => nazwy.push(nazwa.clone()),
            Err(manifest::BladPliku::BrakNarzedzia(_)) => continue,
            Err(manifest::BladPliku::Wartosc(e)) => return Err(BladI::Rdzen(e)),
        }
    }
    nazwy.sort_by_key(|n| {
        let indeks = PIERWSZE.iter().position(|p| *p == n.as_str()).unwrap_or(PIERWSZE.len());
        (indeks, n.clone())
    });
    Ok(nazwy)
}

/// `ustawienia(u)`: zmienne z `<stan>/ustawienia.json`.
pub fn ustawienia(u: &Uklad) -> Result<Vec<(String, String)>, BladI> {
    let dane = wczytaj_json(&zlacz(&u.stan, "ustawienia.json"));
    let mut wynik = Vec::new();
    for k in USTAWIENIA {
        let wartosc = pobierz(&dane, k).map(tekst_pythona).unwrap_or_default();
        let czyste = system::py_strip(&wartosc);
        if !czyste.is_empty() {
            wynik.push((k.to_owned(), czyste.to_owned()));
        }
    }
    Ok(wynik)
}

/// `wartosc_ustawienia(u, env, nazwa)`.
pub fn wartosc_ustawienia(u: &Uklad, env: Option<&HashMap<String, String>>, nazwa: &str) -> Result<String, BladI> {
    let proces: HashMap<String, String>;
    let env = match env {
        Some(e) => e,
        None => {
            proces = std::env::vars().collect();
            &proces
        }
    };
    let wartosc = env
        .get(nazwa)
        .map(|s| system::py_strip(s).to_owned())
        .unwrap_or_default();
    if !wartosc.is_empty() {
        return Ok(wartosc);
    }
    Ok(ustawienia(u)?
        .into_iter()
        .find(|(k, _)| k == nazwa)
        .map(|(_, v)| v)
        .unwrap_or_default())
}

/// `jest_lekka(u)`.
pub fn jest_lekka(u: &Uklad) -> Result<bool, BladI> {
    Ok(ustawienia(u)?.into_iter().any(|(k, v)| k == ZMIENNA_LEKKA && v == "1"))
}

/// `env_floty(env)`.
pub fn env_floty(pary: &[(String, Value)]) -> Vec<(String, Value)> {
    pary.iter()
        .filter(|(k, _)| srodowisko::przechodzi(k))
        .cloned()
        .collect()
}

/// `_tesseract_w_kodzie(app)`.
pub fn tesseract_w_kodzie(app: &Path) -> bool {
    app.join("vendor")
        .join("pixi")
        .join("tesseract")
        .join("pixi.lock")
        .is_file()
}

/// `klucze_czesci(app, platforma, czesci)`.
pub fn klucze_czesci(app: &Path, platforma: &str, czesci: &Value, swiat: &dyn Swiat) -> Result<Vec<String>, BladI> {
    let narz = manifest::wczytaj(app)?;
    let mut klucze = Vec::new();
    for nazwa in lista_napisow(pobierz(czesci, "narzedzia")) {
        match manifest::plik(&narz, &nazwa, platforma) {
            Ok(_) => klucze.push(nazwa),
            Err(manifest::BladPliku::BrakNarzedzia(_)) => continue,
            Err(manifest::BladPliku::Wartosc(e)) => return Err(BladI::Rdzen(e)),
        }
    }
    for n in lista_napisow(pobierz(czesci, "venvy")) {
        klucze.push(format!("venv-{n}"));
    }
    for n in lista_napisow(pobierz(czesci, "modele")) {
        klucze.push(format!("model-{n}"));
    }
    for krok in lista_napisow(pobierz(czesci, "kroki")) {
        if krok == "tesseract" && klucze.iter().any(|k| k == "pixi") && tesseract_w_kodzie(app) {
            klucze.push("tesseract".to_owned());
        } else if krok == "node-floty"
            && narzedzia_instalacji(&narz, platforma)?.iter().any(|n| n == "node")
            && swiat.node_floty(app)?.is_some()
        {
            klucze.push("node-floty".to_owned());
        }
    }
    let mut widziane = HashSet::new();
    klucze.retain(|k| widziane.insert(k.clone()));
    Ok(klucze)
}

/// `braki_dodatkow(u, app, platforma, spis)`.
pub fn braki_dodatkow(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    spis: Option<&Value>,
    swiat: &dyn Swiat,
) -> Result<Vec<(String, Vec<String>)>, BladI> {
    let wlasny;
    let spis = match spis {
        Some(s) => s,
        None => {
            wlasny = srodowisko::narzedzia(u);
            &wlasny
        }
    };
    let lekka = manifest::lekka(app)?;
    let mut wynik = Vec::new();
    let Some(dodatki) = pobierz(&lekka, "dodatki").and_then(obiekt) else {
        return Ok(wynik);
    };
    for (nazwa, wpis) in dodatki {
        if obiekt(wpis).is_none() {
            continue;
        }
        let klucze = klucze_czesci(app, platforma, wpis, swiat)?;
        let braki = klucze
            .into_iter()
            .filter(|k| obiekt(spis).is_none_or(|m| !m.contains_key(k)))
            .collect();
        wynik.push((nazwa.clone(), braki));
    }
    Ok(wynik)
}

/// `profil_instalacji(u, app, env, platforma)`.
pub fn profil_instalacji(
    u: &Uklad,
    app: &Path,
    env: Option<&HashMap<String, String>>,
    platforma: &str,
    swiat: &dyn Swiat,
) -> Result<Profil, BladI> {
    if wartosc_ustawienia(u, env, ZMIENNA_LEKKA)? != "1" {
        return Ok(Profil::default());
    }
    let sekcja = manifest::lekka(app)?;
    let mut dodatki: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(mapa) = pobierz(&sekcja, "dodatki").and_then(obiekt) {
        for (nazwa, wpis) in mapa {
            if obiekt(wpis).is_some() {
                dodatki.insert(nazwa.clone(), wpis.clone());
            }
        }
    }
    if pobierz(&sekcja, "rdzen").and_then(obiekt).is_none() {
        return Ok(Profil::default());
    }
    let chciane = lista_dodatkow(&wartosc_ustawienia(u, env, ZMIENNA_DODATKOW)?);
    let wszystkie = chciane.iter().any(|n| n == WSZYSTKIE_DODATKI);
    let obecne: Vec<String> = braki_dodatkow(u, app, platforma, None, swiat)?
        .into_iter()
        .filter(|(_, brak)| brak.is_empty())
        .map(|(n, _)| n)
        .collect();
    let wybrane: Vec<String> = if wszystkie {
        dodatki.keys().cloned().collect()
    } else {
        let mut zbior: BTreeSet<String> = chciane.iter().filter(|n| dodatki.contains_key(*n)).cloned().collect();
        zbior.extend(obecne);
        zbior.into_iter().collect()
    };
    let mut czesci: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for s in SEKCJE_CZESCI {
        let mut zbior: BTreeSet<String> = lista_napisow(pobierz(&sekcja, "rdzen").and_then(|r| pobierz(r, s)))
            .into_iter()
            .collect();
        for nazwa in &wybrane {
            if let Some(wpis) = dodatki.get(nazwa)
                && let Some(lista) = pobierz(wpis, s)
            {
                zbior.extend(lista_napisow(Some(lista)));
            }
        }
        czesci.insert(s.to_owned(), zbior);
    }
    let mut pominiete: BTreeSet<String> = BTreeSet::new();
    let zrodla_rdzenia = czesci.get("zrodla_skilli").cloned().unwrap_or_default();
    for wpis in dodatki.values() {
        for z in lista_napisow(pobierz(wpis, "zrodla_skilli")) {
            if !zrodla_rdzenia.contains(&z) {
                pominiete.insert(z);
            }
        }
    }
    let nieznane: Vec<String> = chciane
        .into_iter()
        .filter(|n| n != WSZYSTKIE_DODATKI && !dodatki.contains_key(n))
        .collect();
    Ok(Profil {
        lekka: true,
        dodatki: wybrane,
        czesci: Some(czesci),
        wszystkie,
        nieznane,
        bez_zrodel: pominiete.into_iter().collect(),
    })
}

/// `_do_instalacji(wpis)`.
pub fn do_instalacji(wpis: &Value) -> bool {
    obiekt(wpis).is_some()
        && match pobierz(wpis, "kiedy") {
            Some(v) if prawdziwa(v) => tekst_pythona(v) == "instalacja",
            _ => true,
        }
}

/// `rozpakowane(wpis)`.
pub fn rozpakowane(wpis: &Value) -> i64 {
    if let Some(v) = pobierz(wpis, "rozpakowane") {
        let liczba = match v {
            Value::Bool(b) => Some(i64::from(*b)),
            Value::Number(n) if n.is_i64() || n.is_u64() => int_wartosci(v),
            _ => None,
        };
        if let Some(n) = liczba
            && n > 0
        {
            return n;
        }
    }
    let rozmiar = pobierz(wpis, "rozmiar").and_then(int_wartosci).unwrap_or(0);
    let format = match pobierz(wpis, "format") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "zip".to_owned(),
    };
    let wsp = ROZPAKOWANIE.iter().find(|(k, _)| *k == format).map_or(3.0, |(_, w)| *w);
    (rozmiar as f64 * wsp) as i64
}

/// `_tekst_pliku(p)`.
pub fn tekst_pliku(p: &Path) -> Result<String, BladI> {
    match przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10) {
        Ok(t) => Ok(system::py_strip(&t).to_owned()),
        Err(Blad::System { .. }) => Ok(String::new()),
        Err(e) => Err(BladI::Rdzen(e)),
    }
}

/// `head_gita(katalog)`: SHA commitu HEAD bez uruchamiania gita.
pub fn head_gita(katalog: &Path) -> Result<Option<String>, BladI> {
    let czytaj = |p: &Path| -> Result<Option<String>, BladI> {
        match przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10) {
            Ok(t) => Ok(Some(system::py_strip(&t).to_owned())),
            Err(Blad::System { .. }) => Ok(None),
            Err(e) => Err(BladI::Rdzen(e)),
        }
    };
    let mut git = katalog.join(".git");
    if git.is_file() {
        let Some(wskazanie) = czytaj(&git)? else {
            return Ok(None);
        };
        let Some(reszta) = wskazanie.strip_prefix("gitdir:") else {
            return Ok(None);
        };
        let cel = system::realpath(katalog.join(system::py_strip(reszta)).as_os_str())
            .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        git = system::pathlib(cel.as_os_str());
    }
    let Some(head) = czytaj(&git.join("HEAD"))? else {
        return Ok(None);
    };
    if !head.starts_with("ref:") {
        let ok = head.len() == 40 && head.chars().all(|z| z.is_ascii_digit() || matches!(z, 'a'..='f'));
        return Ok(ok.then_some(head));
    }
    let Some((_, refname)) = head.split_once(':') else {
        return Ok(None);
    };
    let refname = system::py_strip(refname);
    let mut bazy = vec![git.clone()];
    let commondir = git.join("commondir");
    if commondir.is_file()
        && let Some(cel) = czytaj(&commondir)?
    {
        let cel = system::realpath(git.join(cel).as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        bazy.push(system::pathlib(cel.as_os_str()));
    }
    for baza in bazy {
        let plik = baza.join(refname);
        if plik.is_file() {
            return Ok(czytaj(&plik)?.filter(|s| !s.is_empty()));
        }
        let spakowane = baza.join("packed-refs");
        if spakowane.is_file()
            && let Some(tekst) = czytaj(&spakowane)?
        {
            for linia in tekst.lines() {
                let czesci: Vec<&str> = system::py_split(linia).collect();
                if czesci.len() == 2 && czesci[1] == refname {
                    return Ok(Some(czesci[0].to_owned()));
                }
            }
        }
    }
    Ok(None)
}

/// `wersja_aplikacji(app)`.
pub fn wersja_aplikacji(app: &Path) -> Result<String, BladI> {
    let plik = app.join(".jarvo-wersja");
    let sha = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => {
            let mut pierwszy = system::py_split(&tekst);
            match pierwszy.next() {
                Some(s) => s.to_owned(),
                None => head_gita(app)?.unwrap_or_default(),
            }
        }
        Err(Blad::System { .. }) => head_gita(app)?.unwrap_or_default(),
        Err(e) => return Err(BladI::Rdzen(e)),
    };
    let ok = (7..=40).contains(&sha.len()) && sha.chars().all(|z| z.is_ascii_digit() || matches!(z, 'a'..='f'));
    if ok {
        Ok(sha.chars().take(12).collect())
    } else {
        Ok("dev".to_owned())
    }
}

/// `tresc_jarvo_cmd(python, start, korzen)`.
pub fn tresc_jarvo_cmd(python: &Path, start: &Path, korzen: &[String]) -> Result<Vec<u8>, BladI> {
    let dodatki: String = korzen
        .iter()
        .map(|a| {
            if a == "--korzen" {
                " --korzen".to_owned()
            } else {
                format!(" \"{a}\"")
            }
        })
        .collect();
    let python_tekst = tekst_sciezki(python);
    let start_tekst = tekst_sciezki(start);
    let tekst = format!(
        "@echo off\r\nrem {ZNACZNIK}: polecenie jarvo. Instalator nadpisuje ten plik przy kazdej wersji.\r\n\
         \"{python_tekst}\" -I -X utf8 \"{start_tekst}\"{dodatki} %*\r\nexit /b %ERRORLEVEL%\r\n"
    );
    let ma_procent = korzen.iter().any(|k| k.contains('%'));
    if !tekst.is_ascii() || ma_procent {
        return Err(BladI::Instalator(format!(
            "ścieżka {python_tekst}, {start_tekst} albo {} ma znaki spoza ASCII albo %, a cmd.exe ich nie odczyta. Ustaw \
             JARVO_ROOT na katalog z samymi literami ASCII (np. C:\\Jarvo) i zainstaluj ponownie.",
            korzen.join(" ")
        )));
    }
    Ok(tekst.into_bytes())
}

/// `tresc_jarvo_cmd` dla natywnej binarki `jarvo` (bez Pythona i `start.py`).
pub fn tresc_jarvo_bin_cmd(exe: &Path, korzen: &[String]) -> Result<Vec<u8>, BladI> {
    let dodatki: String = korzen
        .iter()
        .map(|a| {
            if a == "--korzen" {
                " --korzen".to_owned()
            } else {
                format!(" \"{a}\"")
            }
        })
        .collect();
    let exe_tekst = tekst_sciezki(exe);
    // Wywołanie i wyjście w jednej linii: cmd.exe czyta całą linię przed uruchomieniem exe, więc gdy
    // aktualizacja podmieni jarvo.cmd na dłuższy, nie odczyta już kolejnej linii od starego offsetu (błąd 123).
    // `call exit /b %%errorlevel%%` rozwija kod dziecka dopiero po jego wyjściu: pierwszy przebieg zostawia
    // `%errorlevel%`, a drugi przebieg `call` rozwija go już po exe. Bez `!` i bez `call` na linii z `%*`.
    // `setlocal DisableDelayedExpansion` chroni argumenty z `!`, a wyczyszczenie zmiennej `ERRORLEVEL`
    // pozwala użyć wbudowanego kodu wyjścia. Krótki komentarz trzyma plik mniejszym niż offset starego,
    // dłuższego launchera Pythona po jego linii wywołania.
    let tekst = format!(
        "@echo off\r\nrem {ZNACZNIK}\r\nsetlocal DisableDelayedExpansion\r\nset \"ERRORLEVEL=\"\r\n\
         \"{exe_tekst}\"{dodatki} %* & call exit /b %%errorlevel%%\r\n"
    );
    let ma_procent = korzen.iter().any(|k| k.contains('%'));
    if !tekst.is_ascii() || ma_procent {
        return Err(BladI::Instalator(format!(
            "ścieżka {exe_tekst} albo {} ma znaki spoza ASCII albo %, a cmd.exe ich nie odczyta. Ustaw \
             JARVO_ROOT na katalog z samymi literami ASCII (np. C:\\Jarvo) i zainstaluj ponownie.",
            korzen.join(" ")
        )));
    }
    Ok(tekst.into_bytes())
}

/// `tresc_jarvo_sh` dla natywnej binarki `jarvo` (bez Pythona i `start.py`).
fn tresc_jarvo_bin_sh(exe: &Path, korzen: &[String]) -> String {
    let argv = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(korzen.iter().cloned())
        .map(|a| shlex_quote(&a))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "#!/bin/sh\n# {ZNACZNIK}: polecenie jarvo. Instalator nadpisuje ten plik przy każdej wersji.\nexec {argv} \"$@\"\n"
    )
}

/// `tresc_jarvo_sh(python, start, korzen)`.
pub fn tresc_jarvo_sh(python: &Path, start: &Path, korzen: &[String]) -> String {
    let argv = [
        python.to_string_lossy().into_owned(),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        start.to_string_lossy().into_owned(),
    ]
    .into_iter()
    .chain(korzen.iter().cloned())
    .map(|a| shlex_quote(&a))
    .collect::<Vec<_>>()
    .join(" ");
    format!(
        "#!/bin/sh\n# {ZNACZNIK}: polecenie jarvo. Instalator nadpisuje ten plik przy każdej wersji.\nexec {argv} \"$@\"\n"
    )
}

/// `korzen_polecenia(tekst)`.
pub fn korzen_polecenia(tekst: &str) -> Option<String> {
    let znaki: Vec<char> = tekst.chars().collect();
    let wzor: Vec<char> = "--korzen ".chars().collect();
    let mut start = 0;
    while start + wzor.len() <= znaki.len() {
        if znaki[start..start + wzor.len()] == wzor[..] {
            let mut i = start + wzor.len();
            if i >= znaki.len() {
                break;
            }
            if znaki[i] == '"' {
                i += 1;
                let poczatek = i;
                while i < znaki.len() && znaki[i] != '"' {
                    i += 1;
                }
                if i < znaki.len() {
                    return Some(znaki[poczatek..i].iter().collect());
                }
            } else if znaki[i] == '\'' {
                let poczatek = i;
                i += 1;
                let mut ok = false;
                while i < znaki.len() {
                    if znaki[i] == '\'' {
                        if i + 5 <= znaki.len() && znaki[i..i + 5].iter().collect::<String>() == "'\"'\"'" {
                            i += 5;
                            continue;
                        }
                        i += 1;
                        ok = true;
                        break;
                    }
                    i += 1;
                }
                if ok {
                    let token: String = znaki[poczatek..i].iter().collect();
                    return Some(shlex_pierwszy(&token));
                }
            } else if !system::py_isspace(znaki[i]) {
                let poczatek = i;
                while i < znaki.len() && !system::py_isspace(znaki[i]) {
                    i += 1;
                }
                return Some(znaki[poczatek..i].iter().collect());
            }
        }
        start += 1;
    }
    None
}

/// `plik_rc(dom, powloka, macos)`.
pub fn plik_rc(dom: &Path, powloka: &str, macos: bool) -> PathBuf {
    let nazwa = nazwa_pathlib(Path::new(powloka));
    if macos || nazwa == "zsh" {
        return zlacz(dom, ".zprofile");
    }
    let bash_profile = dom.join(".bash_profile");
    if bash_profile.is_file() {
        zlacz(dom, ".bash_profile")
    } else {
        zlacz(dom, ".profile")
    }
}

/// `katalog_aliasow(env)`.
pub fn katalog_aliasow(env: &HashMap<String, String>, windows: bool) -> Result<Option<PathBuf>, BladI> {
    if !windows {
        return Ok(None);
    }
    let Some(lad) = env.get("LOCALAPPDATA").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let aliasy = system::pathlib(Path::new(lad).join("Microsoft").join("WindowsApps").as_os_str());
    let path = env.get("PATH").cloned().unwrap_or_default();
    let mut w_path = HashSet::new();
    for p in path.split(';') {
        if !p.trim().is_empty() {
            w_path.insert(klucz_str(p.trim_end_matches(['\\', '/']))?);
        }
    }
    if aliasy.is_dir() && w_path.contains(&klucz(&aliasy)?) {
        Ok(Some(aliasy))
    } else {
        Ok(None)
    }
}

/// `kiedy_dziala_path()`.
pub fn kiedy_dziala_path(windows: bool, macos: bool) -> String {
    if windows {
        return format!(
            "w nowym oknie terminala (Windows Terminal przekazuje kartom stare zmienne, dopóki nie zamkniesz \
             wszystkich jego okien); w otwartym oknie: {ODSWIEZ_PATH_PS}"
        );
    }
    if macos {
        return "w nowym oknie Terminala".to_owned();
    }
    "po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta ~/.profile)".to_owned()
}

/// `obca_instalacja(u, dom, polecenie_w_domu)`.
pub fn obca_instalacja(
    u: &Uklad,
    dom: Option<&Path>,
    polecenie_w_domu: bool,
    swiat: &dyn Swiat,
) -> Result<Option<String>, BladI> {
    if swiat.windows() {
        if u.root.join("wsl").is_dir() {
            return Ok(Some(format!(
                "w {} jest stara instalacja Jarvo z WSL (katalog wsl)",
                u.root.display()
            )));
        }
        let cmd = u.root.join("bin").join("jarvo.cmd");
        if cmd.is_file() {
            let tekst = przenosne::czytaj(&cmd, 20)?;
            let tekst = String::from_utf8_lossy(&tekst);
            if !tekst.contains(ZNACZNIK) {
                return Ok(Some(format!(
                    "{cmd} należy do starej instalacji Jarvo (WSL)",
                    cmd = tekst_sciezki(&cmd)
                )));
            }
        }
        return Ok(None);
    }
    if !polecenie_w_domu {
        return Ok(None);
    }
    let dom = match dom {
        Some(d) => d.to_path_buf(),
        None => swiat.dom()?,
    };
    let cel = zlacz_wiele(&dom, &[".local", "bin", "jarvo"]);
    if przenosne::jest_dowiazaniem(&cel) || cel.exists() {
        let nasz = cel.is_file()
            && !przenosne::jest_dowiazaniem(&cel)
            && przenosne::czytaj(&cel, 20)
                .ok()
                .is_some_and(|d| String::from_utf8_lossy(&d).contains(ZNACZNIK));
        if !nasz {
            let link = if przenosne::jest_dowiazaniem(&cel) {
                fs::read_link(&cel)
                    .map(|l| format!(" (dowiązanie do {})", l.display()))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            return Ok(Some(format!(
                "{}{} należy do innej instalacji Jarvo (np. starej z Dockerem)",
                tekst_sciezki(&cel),
                link
            )));
        }
    }
    Ok(None)
}

/// `rada_autostartu(start)`.
pub fn rada_autostartu(start: bool, windows: bool, macos: bool) -> String {
    let teraz = if start { "Serwis uruchamiam bezpośrednio. " } else { "" };
    let tekst = if windows {
        "Harmonogram zadań odmówił. Po zalogowaniu serwis trzeba uruchamiać ręcznie (`jarvo up`)."
    } else if macos {
        "Bez sesji graficznej (np. przez ssh) launchctl nie wczyta LaunchAgenta: zrobi to następne logowanie na \
         pulpit, a do tego czasu serwis uruchamia `jarvo up`."
    } else {
        "Bez usług systemd użytkownika (WSL bez systemd, kontener, sesja przez su albo sudo) serwis po ponownym \
         uruchomieniu komputera wstanie dopiero po `jarvo up`. Po zalogowaniu zwykłą sesją: `jarvo autostart on`."
    };
    format!("{teraz}{tekst} Instalacja bez autostartu: JARVO_NO_AUTOSTART=1 (albo jarvo instaluj --bez-autostartu).")
}

/// `gb(bajty)`.
pub fn gb(bajty: f64) -> String {
    let wartosc = bajty / GB as f64;
    let tekst = if wartosc.abs() >= 1.0 {
        format!("{wartosc:.1}")
    } else {
        format!("{wartosc:.2}")
    };
    tekst.replace('.', ",")
}

/// `_w_korzeniu(katalog, root)`.
pub fn w_korzeniu(katalog: &Path, root: &Path) -> Result<bool, BladI> {
    let k = klucz(katalog)?;
    let r = klucz(root)?;
    let r = r.trim_end_matches(['\\', '/']);
    let sep = if WINDOWS { "\\" } else { "/" };
    Ok(k.starts_with(&format!("{r}{sep}")))
}

/// `_pasek(i, n, szerokosc=24)`.
pub fn pasek(i: usize, n: usize, szerokosc: usize) -> String {
    let pelne = if n == 0 {
        0
    } else {
        (szerokosc as f64 * i as f64 / n as f64).round_ties_even() as usize
    };
    let pelne = pelne.min(szerokosc);
    format!("[{}{}] {i:>2}/{n}", "#".repeat(pelne), "-".repeat(szerokosc - pelne))
}

/// `sprzatnij_pobrane(u, nasze, log, teraz)`.
pub fn sprzatnij_pobrane(
    u: &Uklad,
    nasze: &HashSet<String>,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    teraz: Option<f64>,
    swiat: &dyn Swiat,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladI> {
    let teraz = teraz.unwrap_or_else(|| swiat.czas_teraz());
    let zamek_nazwa = swiat.przy_uzyciu_zamek()?;
    let zamek = Zamek::new(&zlacz(&u.stan, &zamek_nazwa), false);
    let blokada = match zamek.zajmij(przerwanie) {
        Ok(b) => b,
        Err(e) => {
            let zajety = match &e {
                Blad::System { zrodlo, .. } => {
                    zrodlo.kind() == io::ErrorKind::WouldBlock || matches!(zrodlo.raw_os_error(), Some(11) | Some(35))
                }
                Blad::Komunikat {
                    rodzaj: Rodzaj::Zajety, ..
                } => true,
                _ => false,
            };
            if zajety {
                log(
                    "archiwa w <cache>/pobrane zostają do następnej instalacji: trwa instalacja narzędzia przy \
                     pierwszym użyciu",
                )?;
                return Ok(false);
            }
            return Err(BladI::Rdzen(e));
        }
    };
    let pobrane = zlacz(&u.cache, "pobrane");
    let zostalo = usun_zawartosc_pobranych(&pobrane, nasze, teraz)?;
    drop(blokada);
    if zostalo != 0 {
        log(&format!(
            "w {} zostają świeże pliki, które pobiera albo rozpakowuje inny proces ({zostalo}): usunie je następne \
             sprzątanie",
            tekst_sciezki(&pobrane)
        ))?;
    }
    Ok(true)
}

fn usun_zawartosc_pobranych(pobrane: &Path, nasze: &HashSet<String>, teraz: f64) -> Result<i64, BladI> {
    let mut zostaw = |wpis: &WpisKatalogu| -> Result<bool, BladI> {
        let nazwa = &wpis.nazwa;
        let nasz = !nazwa.ends_with(".czesc")
            && nazwa.chars().nth(16) == Some('-')
            && nasze.contains(&nazwa.chars().take(16).collect::<String>());
        Ok(!nasz && teraz - wpis.mtime < SWIEZE_S)
    };
    usun_zawartosc(pobrane, &mut zostaw)
}

/// `zajete_miejsce(u)`.
pub fn zajete_miejsce(u: &Uklad) -> Result<Vec<(String, i64)>, BladI> {
    let mut widziane = HashSet::new();
    let mut wynik: Vec<(String, i64)> = CZESCI
        .iter()
        .chain(std::iter::once(&"inne"))
        .map(|c| ((*c).to_owned(), 0))
        .collect();
    let wpisy = match fs::read_dir(&u.root) {
        Ok(w) => w,
        Err(_) => {
            let _ = widziane;
            return Ok(wynik);
        }
    };
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let czesc = if CZESCI.contains(&nazwa.to_lowercase().as_str()) {
            nazwa.to_lowercase()
        } else {
            "inne".to_owned()
        };
        let p = wpis.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&p) {
            continue;
        }
        let rozmiar = if meta.is_dir() {
            rozmiar_katalogu(&p, &mut widziane, false).unwrap_or(0)
        } else {
            meta.len() as i64
        };
        if let Some((_, v)) = wynik.iter_mut().find(|(k, _)| k == &czesc) {
            *v += rozmiar;
        }
    }
    for (czesc, k) in [("cache", &u.cache), ("inne", &u.logi)] {
        if !w_korzeniu(k, &u.root)? {
            let rozmiar = rozmiar_katalogu(k, &mut widziane, false)?;
            if let Some((_, v)) = wynik.iter_mut().find(|(n, _)| n == czesc) {
                *v += rozmiar;
            }
        }
    }
    Ok(wynik)
}

/// `opis_zajetego(zajete)`.
pub fn opis_zajetego(zajete: &[(String, i64)]) -> String {
    let czesci: Vec<String> = zajete
        .iter()
        .filter(|(_, v)| *v >= GB / 100)
        .map(|(k, v)| format!("{k} {}", gb(*v as f64)))
        .collect();
    let razem: i64 = zajete.iter().map(|(_, v)| *v).sum();
    if czesci.is_empty() {
        format!("{} GB", gb(razem as f64))
    } else {
        format!("{} GB ({})", gb(razem as f64), czesci.join(", "))
    }
}

fn wynik_miejsca(stan: &str, opis: impl Into<String>, rada: impl Into<String>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String("wolne miejsce".to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.into()));
    mapa.insert("rada".to_owned(), Value::String(rada.into()));
    Value::Object(mapa)
}

/// `sprawdz_miejsce(u, ot)` (nazwa w Pythonie: `sprawdz_miejsce`).
pub fn sprawdz_miejsce(
    u: &Uklad,
    swiat: &dyn Swiat,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladI> {
    let _ = przerwanie;
    let wolne = match swiat.wolne_miejsce_ot(&u.root) {
        Ok(w) => w,
        Err(e) if e.czy_oserror() => {
            return Ok(wynik_miejsca(
                "uwaga",
                format!("nie umiem sprawdzić ({})", e.tekst()),
                "Sprawdź dysk ręcznie.",
            ));
        }
        Err(e) => return Err(e),
    };
    let punkt = punkt_dysku(&u.root, swiat.windows())?;
    let app = katalog_aplikacji_z(u, swiat)?;
    let platforma = match sciezki::platforma(None, None) {
        Ok(p) => p,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Uklad, ..
        }) => String::new(),
        Err(e) => return Err(BladI::Rdzen(e)),
    };
    if !u.program.join("current.json").is_file() {
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let potrzeby = if platforma.is_empty() {
            None
        } else {
            match profil_instalacji(u, &app, Some(&env_map), &platforma, swiat)
                .and_then(|profil| potrzebne_miejsce(u, &app, &platforma, false, Some(&profil), true, swiat))
            {
                Ok(p) => Some(p),
                Err(e)
                    if e.czy_oserror()
                        || e.czy_value_error()
                        || e.czy_key_error()
                        || matches!(e, BladI::Rdzen(Blad::System { .. })) =>
                {
                    None
                }
                Err(e) => return Err(e),
            }
        };
        let Some(potrzeby) = potrzeby else {
            return Ok(wynik_miejsca(
                "ok",
                format!(
                    "{} GB wolnego na dysku {punkt} (Jarva tu jeszcze nie ma)",
                    gb(wolne as f64)
                ),
                "",
            ));
        };
        let bilans = bilans_dyskow(u, &potrzeby, swiat)?;
        let zostaje: i64 = potrzeby.iter().map(|p| p.zostaje).sum();
        let opis = format!(
            "{} GB wolnego na dysku {punkt}; instalacja potrzebuje ok. {} GB (po sprzątaniu zostaje ok. {} GB)",
            gb(wolne as f64),
            gb(bilans[0].potrzeba as f64),
            gb(zostaje as f64)
        );
        let brak: Vec<BilansDysk> = bilans
            .iter()
            .filter(|b| b.wolne.is_some_and(|w| w < b.potrzeba))
            .cloned()
            .collect();
        if !brak.is_empty() {
            let rada = komunikat_braku_miejsca(u, &app, &platforma, &brak, swiat, false)?;
            return Ok(wynik_miejsca("blad", opis, rada));
        }
        return Ok(wynik_miejsca("ok", opis, ""));
    }
    let zajete = zajete_miejsce(u)?;
    let opis = format!(
        "Jarvo zajmuje {}; wolne {} GB na dysku {punkt}",
        opis_zajetego(&zajete),
        gb(wolne as f64)
    );
    if wolne < MIN_WOLNEGO_GB * GB {
        return Ok(wynik_miejsca(
            "blad",
            opis,
            format!(
                "Przy zapełnionym dysku bazy (SQLite), logi i rendery przestają się zapisywać: zwolnij miejsce na \
                 dysku {punkt}."
            ),
        ));
    }
    if wolne < ZALECANE_WOLNE_GB * GB {
        let dodatki = if platforma.is_empty() {
            "kilka GB".to_owned()
        } else {
            match miejsce_przy_uzyciu(&app, &platforma, swiat) {
                Ok(rozmiar) => format!("ok. {} GB", gb(rozmiar as f64)),
                Err(e)
                    if e.czy_oserror()
                        || e.czy_value_error()
                        || e.czy_key_error()
                        || matches!(e, BladI::Rdzen(Blad::System { .. })) =>
                {
                    "kilka GB".to_owned()
                }
                Err(e) => return Err(e),
            }
        };
        return Ok(wynik_miejsca(
            "uwaga",
            opis,
            format!(
                "Aktualizacja stawia nową wersję obok działającej, a narzędzia przy pierwszym użyciu (Camoufox, \
                 Parakeet, CAD, ManimGX…) zajmą jeszcze {dodatki}: zwolnij miejsce, zanim je doinstalujesz."
            ),
        ));
    }
    Ok(wynik_miejsca("ok", opis, ""))
}

/// `katalog_aplikacji(u)`: kod aktywnej wersji Jarva.
pub fn katalog_aplikacji_z(u: &Uklad, swiat: &dyn Swiat) -> Result<PathBuf, BladI> {
    let biez = srodowisko::biezace(u);
    if let Some(Value::String(app)) = pobierz(&biez, "app")
        && !app.is_empty()
    {
        let p = system::pathlib(OsStr::new(app));
        let ma_start = p.join("jarvo").join("start.py").is_file();
        let ma_manifest = p.join("vendor").join("natywne.lock.json").is_file();
        if ma_start || (ma_manifest && swiat.binarka()?.is_some()) {
            return Ok(p);
        }
    }
    swiat.app_domyslne()
}

/// `katalog_aplikacji` z domyślnym APP z rdzenia.
pub fn katalog_aplikacji(u: &Uklad) -> Result<PathBuf, BladI> {
    katalog_aplikacji_z(u, &SwiatRdzen)
}

fn wlasna_sciezka(u: &Uklad) -> PathBuf {
    system::pathlib(u.jarvo_dane().as_os_str())
}

fn wartosc_mb(tabela: &[(&str, i64)], klucz: &str) -> i64 {
    tabela.iter().find(|(k, _)| *k == klucz).map_or(0, |(_, v)| *v)
}

/// `potrzebne_miejsce(u, app, platforma, wszystko, profil, hermes_i_flota)`.
pub fn potrzebne_miejsce(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    wszystko: bool,
    profil: Option<&Profil>,
    hermes_i_flota: bool,
    swiat: &dyn Swiat,
) -> Result<Vec<Potrzeba>, BladI> {
    let domyslny = Profil::default();
    let profil = profil.unwrap_or(&domyslny);
    let narz = manifest::wczytaj(app)?;
    let wszystkie_narzedzia = narzedzia_instalacji(&narz, platforma)?;
    let nazwy: Vec<String> = wszystkie_narzedzia
        .iter()
        .filter(|n| profil.dozwolone("narzedzia", n))
        .cloned()
        .collect();
    let mut wynik: Vec<Potrzeba> = Vec::new();
    let (mut archiwa, mut rozp, mut ile) = (0i64, 0i64, 0i64);
    for nazwa in &nazwy {
        let wpis = match manifest::plik(&narz, nazwa, platforma) {
            Ok(w) => w,
            Err(manifest::BladPliku::BrakNarzedzia(_)) => continue,
            Err(manifest::BladPliku::Wartosc(e)) => return Err(BladI::Rdzen(e)),
        };
        let wersja = manifest::wersja(&narz, nazwa)?;
        let kat_wersji = swiat.pobieracz_katalog_wersji(&wersja)?;
        let kat = u.program.join("narzedzia").join(nazwa).join(&kat_wersji);
        let suma = pobierz(&wpis, "sha256")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        if !wszystko && tekst_pliku(&kat.join(".jarvo-suma"))? == suma {
            continue;
        }
        archiwa += pobierz(&wpis, "rozmiar").and_then(int_wartosci).unwrap_or(0);
        rozp += rozpakowane(&wpis);
        ile += 1;
    }
    if ile != 0 {
        wynik.push(Potrzeba::nowa(
            format!("archiwa narzędzi ({ile})"),
            u.cache.clone(),
            archiwa,
            0,
        ));
        wynik.push(Potrzeba::nowa(
            format!("narzędzia ({ile})"),
            u.program.clone(),
            rozp,
            rozp,
        ));
    }
    let (mut venv, mut cache, mut ile) = (0i64, 0i64, 0i64);
    let venvy = manifest::venvy(app)?;
    if let Some(mapa) = obiekt(&venvy) {
        for (nazwa, wpis) in mapa {
            if !do_instalacji(wpis) || !profil.dozwolone("venvy", nazwa) {
                continue;
            }
            if !wszystko {
                let kat = swiat.venvy_katalog(u, nazwa, wpis)?;
                if swiat.venvy_zainstalowany(&kat, wpis)? {
                    continue;
                }
            }
            let (v, c) = swiat.venvy_miejsce(wpis, platforma)?;
            venv += v;
            cache += c;
            ile += 1;
        }
    }
    if ile != 0 {
        wynik.push(Potrzeba::nowa(format!("venvy ({ile})"), u.program.clone(), venv, venv));
        wynik.push(Potrzeba::nowa("cache uv venvów", u.cache.clone(), cache, 0));
    }
    let mut pliki = 0i64;
    let mut ile = 0i64;
    let modele = manifest::modele(app)?;
    if let Some(mapa) = obiekt(&modele) {
        for (nazwa, model) in mapa {
            if !do_instalacji(model) || !profil.dozwolone("modele", nazwa) {
                continue;
            }
            let katalog_modeli = zlacz(&wlasna_sciezka(u), "models");
            if !wszystko {
                let kat = swiat.modele_katalog(&katalog_modeli, model)?;
                if swiat.modele_gotowy(&kat, model)? {
                    continue;
                }
            }
            if let Some(lista) = pobierz(model, "pliki").and_then(Value::as_array) {
                for p in lista {
                    pliki += pobierz(p, "rozmiar").and_then(int_wartosci).unwrap_or(0);
                }
            }
            ile += 1;
        }
    }
    if pliki != 0 {
        wynik.push(Potrzeba::nowa(
            format!("modele ({ile})"),
            zlacz(&wlasna_sciezka(u), "models"),
            pliki,
            pliki,
        ));
    }
    if nazwy.iter().any(|n| n == "pixi")
        && profil.dozwolone("kroki", "tesseract")
        && tesseract::projekt(app).is_some()
        && (wszystko || !tesseract::zainstalowany(u, app)?)
    {
        let (cache, srod, zostaje) = tesseract::miejsce(app, platforma)?;
        wynik.push(Potrzeba::nowa("cache pixi (Tesseract)", u.cache.clone(), cache, 0));
        wynik.push(Potrzeba::nowa("Tesseract", u.program.clone(), srod, zostaje));
    }
    let nf = if wszystkie_narzedzia.iter().any(|n| n == "node") && profil.dozwolone("kroki", "node-floty") {
        swiat.node_floty(app)?
    } else {
        None
    };
    if let Some(nf) = nf {
        let suma = nf.suma_locka()?;
        let kat = nf.katalog_wersji(&u.program, &suma)?;
        if wszystko || !nf.gotowy(&kat, &suma)? {
            let katalog = wartosc_mb(&NODE_FLOTY_MB, "katalog") * MB;
            let cache = wartosc_mb(&NODE_FLOTY_MB, "cache") * MB;
            wynik.push(Potrzeba::nowa(
                "narzędzia npm floty",
                u.program.clone(),
                katalog,
                katalog,
            ));
            wynik.push(Potrzeba::nowa("cache npm narzędzi floty", u.cache.clone(), cache, 0));
        }
    }
    if !hermes_i_flota {
        return Ok(wynik);
    }
    let pin = match manifest::hermes(app) {
        Ok(v) => v,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::BrakKlucza,
            ..
        }) => Value::Object(Map::new()),
        Err(e) => return Err(BladI::Rdzen(e)),
    };
    let commit = match pobierz(&pin, "commit") {
        Some(v) if prawdziwa(v) => tekst_pythona(v).to_lowercase(),
        _ => String::new(),
    };
    if !commit.is_empty() {
        let checkout = swiat.hermes_katalog_checkoutu(u, &commit)?;
        let jest = !wszystko
            && pobierz(&wczytaj_json(&checkout.join(srodowisko::ZNACZNIK_HERMESA)), "commit").and_then(Value::as_str)
                == Some(commit.as_str());
        if !jest {
            let checkout_mb = wartosc_mb(&HERMES_MB, "checkout") * MB;
            let pobrane_mb = wartosc_mb(&HERMES_MB, "pobrane") * MB;
            wynik.push(Potrzeba::nowa(
                "Hermes (checkout i środowisko)",
                u.program.clone(),
                checkout_mb,
                checkout_mb,
            ));
            wynik.push(Potrzeba::nowa(
                "pliki pobrane przez menedżer Hermesa",
                u.program.clone(),
                pobrane_mb,
                0,
            ));
            if wszystko || !u.program.join("hermes-store").is_dir() {
                let sklep = wartosc_mb(&HERMES_MB, "sklep") * MB;
                wynik.push(Potrzeba::nowa(
                    "narzędzia Hermesa (sklep pm)",
                    u.program.clone(),
                    sklep,
                    sklep,
                ));
            }
        }
        let znacznik_web = swiat.hermes_znacznik_web_staly()?;
        let jest_web = pobierz(&wczytaj_json(&checkout.join(&znacznik_web)), "commit").and_then(Value::as_str)
            == Some(commit.as_str());
        if !jest || !jest_web {
            let nm = wartosc_mb(&HERMES_MB, "node_modules") * MB;
            let pnpm = wartosc_mb(&HERMES_MB, "sklep_pnpm") * MB;
            let front = wartosc_mb(&HERMES_MB, "front") * MB;
            wynik.push(Potrzeba::nowa("node_modules frontu", u.program.clone(), nm, 0));
            wynik.push(Potrzeba::nowa("sklep pnpm frontu", u.cache.clone(), pnpm, 0));
            wynik.push(Potrzeba::nowa("front panelu", u.program.clone(), front, front));
        }
    }
    if app.join("fleet.yaml").is_file() {
        let ma_zrodla = fs::read_dir(u.cache.join("build"))
            .ok()
            .is_some_and(|w| w.flatten().any(|e| e.file_name().to_string_lossy().contains('@')));
        if wszystko || !ma_zrodla {
            let zrodla = wartosc_mb(&FLOTA_MB, "zrodla") * MB;
            wynik.push(Potrzeba::nowa("źródła skilli floty", u.cache.clone(), zrodla, zrodla));
        }
        if wszystko || !u.dane.join("profiles").is_dir() {
            let build = wartosc_mb(&FLOTA_MB, "build") * MB;
            let profile = wartosc_mb(&FLOTA_MB, "profile") * MB;
            wynik.push(Potrzeba::nowa("build floty", u.build.clone(), build, build));
            wynik.push(Potrzeba::nowa("profile floty", u.dane.clone(), profile, profile));
        }
    }
    Ok(wynik)
}

/// `miejsce_przy_uzyciu(app, platforma)`.
pub fn miejsce_przy_uzyciu(app: &Path, platforma: &str, swiat: &dyn Swiat) -> Result<i64, BladI> {
    let mut razem = 0i64;
    let narz = manifest::wczytaj(app)?;
    if let Some(mapa) = obiekt(&narz) {
        for (nazwa, wpis) in mapa {
            if obiekt(wpis).is_some() && pobierz(wpis, "kiedy").and_then(Value::as_str) == Some("przy-uzyciu") {
                match manifest::plik(&narz, nazwa, platforma) {
                    Ok(p) => razem += rozpakowane(&p),
                    Err(manifest::BladPliku::BrakNarzedzia(_)) => {}
                    Err(manifest::BladPliku::Wartosc(e)) => return Err(BladI::Rdzen(e)),
                }
            }
        }
    }
    let venvy = manifest::venvy(app)?;
    if let Some(mapa) = obiekt(&venvy) {
        for wpis in mapa.values() {
            if obiekt(wpis).is_some() && pobierz(wpis, "kiedy").and_then(Value::as_str) == Some("przy-uzyciu") {
                razem += swiat.venvy_miejsce(wpis, platforma)?.0;
            }
        }
    }
    let modele = manifest::modele(app)?;
    if let Some(mapa) = obiekt(&modele) {
        for model in mapa.values() {
            if obiekt(model).is_some()
                && pobierz(model, "kiedy").and_then(Value::as_str) == Some("przy-uzyciu")
                && let Some(lista) = pobierz(model, "pliki").and_then(Value::as_array)
            {
                for p in lista {
                    razem += pobierz(p, "rozmiar").and_then(int_wartosci).unwrap_or(0);
                }
            }
        }
    }
    Ok(razem)
}

/// Wynik bilansu jednego dysku.
#[derive(Debug, Clone)]
pub struct BilansDysk {
    pub dysk: Value,
    pub punkt: String,
    pub sciezka: PathBuf,
    pub potrzeba: i64,
    pub zostaje: i64,
    pub wolne: Option<i64>,
    pub korzen: bool,
}

fn klucz_dysku(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| tekst_pythona(v))
}

/// `bilans_dyskow(u, potrzeby, ot)`.
pub fn bilans_dyskow(u: &Uklad, potrzeby: &[Potrzeba], swiat: &dyn Swiat) -> Result<Vec<BilansDysk>, BladI> {
    struct Grupa {
        klucz: String,
        dysk: Value,
        sciezka: PathBuf,
        szczyt: i64,
        zostaje: i64,
    }
    let mut grupy: Vec<Grupa> = Vec::new();
    let mut dodaj = |sciezka: &Path, szczyt: i64, zostaje: i64| -> Result<(), BladI> {
        let (klucz, dysk) = match swiat.dysk_ot(sciezka) {
            Ok(v) => (klucz_dysku(&v), v),
            Err(e) if e.czy_oserror() => {
                let k = klucz(&istniejacy(sciezka)?)?;
                (klucz_dysku(&Value::String(k.clone())), Value::String(k))
            }
            Err(e) => return Err(e),
        };
        if let Some(g) = grupy.iter_mut().find(|g| g.klucz == klucz) {
            g.szczyt += szczyt;
            g.zostaje += zostaje;
        } else {
            grupy.push(Grupa {
                klucz,
                dysk,
                sciezka: system::pathlib(sciezka.as_os_str()),
                szczyt,
                zostaje,
            });
        }
        Ok(())
    };
    dodaj(&u.root, 0, 0)?;
    for p in potrzeby {
        dodaj(&p.gdzie, p.szczyt, p.zostaje)?;
    }
    let mut wynik = Vec::new();
    for (i, g) in grupy.into_iter().enumerate() {
        let wolne = match swiat.wolne_miejsce_ot(&g.sciezka) {
            Ok(w) => Some(w),
            Err(e) if e.czy_oserror() => None,
            Err(e) => return Err(e),
        };
        let punkt = punkt_dysku(&g.sciezka, swiat.windows())?;
        let potrzeba = (g.szczyt as f64 * (1.0 + ZAPAS)) as i64 + if i == 0 { ZAPAS_MB * MB } else { 0 };
        wynik.push(BilansDysk {
            dysk: g.dysk,
            punkt,
            sciezka: g.sciezka,
            potrzeba,
            zostaje: g.zostaje,
            wolne,
            korzen: i == 0,
        });
    }
    Ok(wynik)
}

/// Wynik `inne_dyski`.
#[derive(Debug, Clone)]
pub struct KandydatDysk {
    pub punkt: String,
    pub wolne: i64,
    pub korzen: String,
}

/// `inne_dyski(u, potrzeba, ot, pelne)`.
pub fn inne_dyski(
    u: &Uklad,
    potrzeba: i64,
    swiat: &dyn Swiat,
    pelne: Option<&[Value]>,
) -> Result<Vec<KandydatDysk>, BladI> {
    let mut zajete: HashSet<String> = HashSet::new();
    if let Some(pelne) = pelne {
        for p in pelne {
            zajete.insert(klucz_dysku(p));
        }
    } else {
        for k in [&u.root, &u.cache] {
            match swiat.dysk_ot(k) {
                Ok(v) => {
                    zajete.insert(klucz_dysku(&v));
                }
                Err(e) if e.czy_oserror() => {}
                Err(e) => return Err(e),
            }
        }
    }
    let punkty = match swiat.dyski_ot() {
        Ok(p) => p,
        Err(e) if e.czy_oserror() => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut wynik = Vec::new();
    for punkt in punkty {
        let numer = match swiat.dysk_ot(&punkt) {
            Ok(v) => v,
            Err(e) if e.czy_oserror() => continue,
            Err(e) => return Err(e),
        };
        let wolne = match swiat.wolne_miejsce_ot(&punkt) {
            Ok(w) => w,
            Err(e) if e.czy_oserror() => continue,
            Err(e) => return Err(e),
        };
        let k = klucz_dysku(&numer);
        if zajete.contains(&k) || wolne < potrzeba {
            continue;
        }
        zajete.insert(k);
        let korzen = system::pathlib(punkt.join(if swiat.windows() { "Jarvo" } else { "jarvo" }).as_os_str());
        wynik.push(KandydatDysk {
            punkt: tekst_sciezki(&punkt),
            wolne,
            korzen: tekst_sciezki(&korzen),
        });
    }
    wynik.sort_by_key(|a| std::cmp::Reverse(a.wolne));
    Ok(wynik)
}

/// `polecenie_instalacji(korzen, windows=WINDOWS)`.
pub fn polecenie_instalacji(korzen: &str, windows: bool, swiat: &dyn Swiat) -> Result<String, BladI> {
    let bootstrap = swiat.cli_bootstrap()?;
    if windows {
        Ok(format!(
            "$env:JARVO_ROOT = '{}'; irm {bootstrap}/install.ps1 | iex",
            korzen.replace('\'', "''")
        ))
    } else {
        Ok(format!(
            "curl -fsSL {bootstrap}/install.sh | JARVO_ROOT={} bash",
            shlex_quote(korzen)
        ))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn gdzie_indziej(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    pelne: &[Value],
    swiat: &dyn Swiat,
    punkt: &str,
    zwolnij: &str,
    instalacja: bool,
) -> Result<String, BladI> {
    let potrzeby = potrzebne_miejsce(u, app, platforma, true, None, true, swiat)?;
    let suma: i64 = potrzeby.iter().map(|p| p.szczyt).sum();
    let calosc = (suma as f64 * (1.0 + ZAPAS)) as i64 + ZAPAS_MB * MB;
    let kandydaci = inne_dyski(u, calosc, swiat, Some(pelne))?;
    let mut tekst = if !kandydaci.is_empty() {
        let lista: Vec<String> = kandydaci
            .iter()
            .map(|k| format!("{} ({} GB wolnego)", k.punkt, gb(k.wolne as f64)))
            .collect();
        format!(
            "Wystarczy miejsca na: {}. Zainstaluj Jarvo tam jednym poleceniem{}:\n    {}",
            lista.join(", "),
            if WINDOWS { " w PowerShellu" } else { "" },
            polecenie_instalacji(&kandydaci[0].korzen, WINDOWS, swiat)?
        )
    } else {
        let (przyklad, dysk_ok) = if WINDOWS {
            (
                if punkt.to_uppercase().starts_with("D:") {
                    "E:\\Jarvo"
                } else {
                    "D:\\Jarvo"
                },
                "z NTFS",
            )
        } else if MACOS {
            (
                "/Volumes/Dysk/jarvo",
                "z APFS, bez „Ignoruj prawa własności na tym woluminie”",
            )
        } else {
            (
                "/mnt/dysk/jarvo",
                "np. z ext4, xfs albo btrfs (nie FAT, exFAT ani NTFS)",
            )
        };
        format!(
            "Nie znalazłem innego dysku lokalnego z ok. {} GB wolnego, na którym Jarvo zachowa ochronę dostępu: \
             {zwolnij}podłącz inny dysk ({dysk_ok}) i uruchom polecenie instalacji jeszcze raz z JARVO_ROOT na \
             katalogu na nim, np.:\n    {}",
            gb(calosc as f64),
            polecenie_instalacji(przyklad, WINDOWS, swiat)?
        )
    };
    let startowe = if instalacja && u.root.is_dir() {
        rozmiar_katalogu(&u.root, &mut HashSet::new(), false)?
    } else {
        0
    };
    if startowe != 0 {
        tekst.push_str(&format!(
            "\nPliki programu startowego ({} GB: uv, Python i kod Jarva) są w {}: po instalacji w innym miejscu \
             możesz usunąć ten katalog.",
            gb(startowe as f64),
            tekst_sciezki(&u.root)
        ));
    }
    Ok(tekst)
}

/// `komunikat_braku_miejsca(u, app, platforma, brak, ot, instalacja)`.
pub fn komunikat_braku_miejsca(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    brak: &[BilansDysk],
    swiat: &dyn Swiat,
    instalacja: bool,
) -> Result<String, BladI> {
    let b = &brak[0];
    let nowa = !u.program.join("current.json").is_file();
    let wolne = b.wolne.unwrap_or(0);
    let mut tekst = format!(
        "na dysku {} jest {} GB wolnego miejsca, a {} potrzebuje na nim ok. {} GB (w trakcie, z pobranymi \
         archiwami i cache; po sprzątaniu zostaje ok. {} GB). ",
        b.punkt,
        gb(wolne as f64),
        if nowa {
            "instalacja Jarva"
        } else {
            "ta aktualizacja Jarva"
        },
        gb(b.potrzeba as f64),
        gb(b.zostaje as f64)
    );
    let brakuje = gb((b.potrzeba - wolne) as f64);
    if !nowa {
        tekst.push_str(&format!(
            "Działająca wersja zostaje bez zmian. Zwolnij na tym dysku co najmniej {brakuje} GB i uruchom polecenie \
             instalacji jeszcze raz."
        ));
        return Ok(tekst);
    }
    if instalacja {
        tekst.push_str("Niczego nie zainstalowałem. ");
    }
    let pelne: Vec<Value> = brak.iter().map(|x| x.dysk.clone()).collect();
    let zwolnij = format!("zwolnij na dysku {} co najmniej {brakuje} GB albo ", b.punkt);
    let dalej = gdzie_indziej(u, app, platforma, &pelne, swiat, &b.punkt, &zwolnij, instalacja)?;
    Ok(format!("{tekst}{dalej}"))
}

/// `komunikat_dysku_bez_ochrony(u, app, platforma, w, powod, ot)`.
pub fn komunikat_dysku_bez_ochrony(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    w: &Wolumin,
    powod: &str,
    swiat: &dyn Swiat,
) -> Result<String, BladI> {
    let punkt = punkt_dysku(&u.root, swiat.windows())?;
    let mut tekst = format!(
        "korzeń {} leży na dysku {punkt} ({}), a tam {powod}. Jarvo nie ograniczyłby dostępu do swoich plików \
         (klucze API, sekrety, kod uruchamiany przez autostart) do Twojego konta. Niczego nie zainstalowałem. ",
        tekst_sciezki(&u.root),
        w.typ
    );
    if w.ma_opcje("noowners") {
        tekst.push_str(&format!(
            "Możesz włączyć właścicieli plików na tym woluminie (Finder → Informacje → odznacz „Ignoruj prawa \
             własności na tym woluminie” albo `sudo diskutil enableOwnership {}`) i uruchomić polecenie instalacji \
             jeszcze raz. ",
            w.punkt
        ));
    }
    let pelne = match swiat.dysk_ot(&u.root) {
        Ok(v) => vec![v],
        Err(e) if e.czy_oserror() => Vec::new(),
        Err(e) => return Err(e),
    };
    let dalej = gdzie_indziej(u, app, platforma, &pelne, swiat, &punkt, "", true)?;
    Ok(format!("{tekst}{dalej}"))
}

/// `ten_sam_katalog(a, b)`.
pub fn ten_sam_katalog(a: &Path, b: &Path) -> Result<bool, BladI> {
    if klucz(a)? == klucz(b)? {
        return Ok(true);
    }
    Ok(samefile(a, b))
}

/// `bezwzgledny(u)`: układ ze ścieżkami bezwzględnymi (bez rozwijania dowiązań).
pub fn bezwzgledny(u: &Uklad) -> Result<Uklad, BladI> {
    let pola = u.pola();
    let mut nowe = Vec::with_capacity(pola.len());
    for p in pola {
        let pelna = system::abspath(p.as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        nowe.push(system::pathlib(pelna.as_os_str()));
    }
    let pola: [PathBuf; 7] = nowe
        .try_into()
        .map_err(|_| BladI::instalator("Uklad: zła liczba pól"))?;
    Ok(Uklad::z_pol(pola))
}

/// `korzen_domyslny(u, env)`: czy `u` to domyślny korzeń tego użytkownika.
pub fn korzen_domyslny(u: &Uklad, env: Option<&HashMap<String, String>>) -> Result<bool, BladI> {
    let proces: HashMap<String, String>;
    let env = match env {
        Some(e) => e,
        None => {
            proces = std::env::vars().collect();
            &proces
        }
    };
    let mut mapa: HashMap<String, OsString> = HashMap::new();
    for (k, v) in env {
        if k != "JARVO_ROOT" {
            mapa.insert(k.clone(), OsString::from(v));
        }
    }
    match sciezki::uklad(&mapa) {
        Ok(domyslny) => Ok(klucz(&domyslny.root)? == klucz(&u.root)?),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Uklad, ..
        }) => Ok(false),
        Err(e) => Err(BladI::Rdzen(e)),
    }
}

/// `korzen_nieosobny(u)`.
pub fn korzen_nieosobny(u: &Uklad, swiat: &dyn Swiat) -> Result<Option<String>, BladI> {
    let root = system::pathlib(
        system::abspath(u.root.as_os_str())
            .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?
            .as_os_str(),
    );
    let rodzic = rodzic_pathlib(&root);
    if rodzic == root {
        return Ok(Some(format!("{} to katalog główny dysku", tekst_sciezki(&root))));
    }
    let dom = klucz(&swiat.dom()?)?;
    let kroot = klucz(&root)?;
    let sep = if WINDOWS { "\\" } else { "/" };
    if kroot == dom || dom.starts_with(&format!("{}{sep}", kroot.trim_end_matches(['\\', '/']))) {
        return Ok(Some(format!(
            "{} to katalog domowy albo katalog nad nim",
            tekst_sciezki(&root)
        )));
    }
    let wpisy = match fs::read_dir(&root) {
        Ok(w) => w,
        Err(_) => return Ok(None),
    };
    let mut obce: Vec<String> = wpisy
        .flatten()
        .filter_map(|w| {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            let male = nazwa.to_lowercase();
            if W_KORZENIU.contains(&male.as_str()) || nazwa.starts_with(".doctor-") {
                None
            } else {
                Some(nazwa)
            }
        })
        .collect();
    obce.sort();
    if !obce.is_empty() {
        let lista: Vec<String> = obce.iter().take(5).cloned().collect();
        let wielokropek = if obce.len() > 5 { " …" } else { "" };
        return Ok(Some(format!(
            "w {} są pliki spoza Jarva: {}{wielokropek}",
            tekst_sciezki(&root),
            lista.join(", ")
        )));
    }
    Ok(None)
}

/// `python_jarva(u, okno)`.
pub fn python_jarva(u: &Uklad, okno: bool, windows: bool, swiat: &dyn Swiat) -> Result<PathBuf, BladI> {
    let narz = srodowisko::narzedzia(u);
    if let Some(Value::String(katalog)) = pobierz(&narz, "python313").and_then(|v| pobierz(v, "katalog"))
        && !katalog.is_empty()
    {
        let k = system::pathlib(OsStr::new(katalog));
        let p = if windows {
            if okno {
                k.join("python.exe")
            } else {
                k.join("pythonw.exe")
            }
        } else {
            k.join("bin").join("python3")
        };
        let p = system::pathlib(p.as_os_str());
        if p.is_file() {
            return Ok(p);
        }
    }
    let exe = swiat.python_biezacy()?;
    if windows && !okno {
        let pythonw = exe.with_file_name("pythonw.exe");
        if pythonw.is_file() {
            return Ok(system::pathlib(pythonw.as_os_str()));
        }
    }
    Ok(exe)
}

/// `argumenty_korzenia(u, env)`.
pub fn argumenty_korzenia(u: &Uklad, env: Option<&HashMap<String, String>>) -> Result<Vec<String>, BladI> {
    if korzen_domyslny(u, env)? {
        Ok(Vec::new())
    } else {
        Ok(vec!["--korzen".to_owned(), tekst_sciezki(&u.root)])
    }
}

/// `polecenie_jarva(u, *argumenty, okno, env)`.
pub fn polecenie_jarva(
    u: &Uklad,
    argumenty: &[String],
    okno: bool,
    env: Option<&HashMap<String, String>>,
    swiat: &dyn Swiat,
) -> Result<Vec<String>, BladI> {
    if let Some(binarka) = swiat.binarka()? {
        let mut wynik = vec![tekst_sciezki(&binarka)];
        wynik.extend(argumenty_korzenia(u, env)?);
        wynik.extend(argumenty.iter().cloned());
        return Ok(wynik);
    }
    let start = katalog_aplikacji_z(u, swiat)?.join("jarvo").join("start.py");
    let mut wynik = vec![
        tekst_sciezki(&python_jarva(u, okno, swiat.windows(), swiat)?),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(&start),
    ];
    wynik.extend(argumenty_korzenia(u, env)?);
    wynik.extend(argumenty.iter().cloned());
    Ok(wynik)
}

/// `usluga_nadzorcy(stan, nazwa)`.
pub fn usluga_nadzorcy(stan: Option<&Value>, nazwa: &str) -> Value {
    if let Some(uslugi) = stan.and_then(|s| pobierz(s, "uslugi")).and_then(obiekt)
        && let Some(us) = uslugi.get(nazwa)
        && obiekt(us).is_some()
    {
        return us.clone();
    }
    Value::Object(Map::new())
}

/// `aktywne_tury(u)`.
pub fn aktywne_tury(u: &Uklad) -> i64 {
    let plik = u.dane.join("gateway_state.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) else {
        return 0;
    };
    let Ok(dane) = serde_json::from_str::<Value>(&tekst) else {
        return 0;
    };
    if !obiekt(&dane).is_some_and(|m| m.get("gateway_state").and_then(Value::as_str) == Some("running")) {
        return 0;
    }
    pobierz(&dane, "active_agents")
        .filter(|v| prawdziwa(v))
        .and_then(int_wartosci)
        .unwrap_or(0)
}

// --------------------------------------------------------------------------- serwis, panel i znacznik zatrzymania

/// `stan_serwisu(u, ot)`.
pub fn stan_serwisu(u: &Uklad, swiat: &dyn Swiat) -> Result<(Option<Value>, String), BladI> {
    if !u.stan.is_dir() {
        return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
    }
    match swiat.nadzorca_status(u) {
        Ok(stan) => {
            if obiekt(&stan).is_some() {
                Ok((Some(stan), String::new()))
            } else {
                let mut mapa = Map::new();
                mapa.insert("stan".to_owned(), stan);
                Ok((Some(Value::Object(mapa)), String::new()))
            }
        }
        Err(e) if e.jest_przerwaniem() => Err(e),
        Err(e) if e.czy_import_error() => Ok((None, format!("brak modułu nadzorcy ({})", e.tekst()))),
        Err(e) => {
            let tekst = system::py_strip(&e.tekst()).chars().take(160).collect::<String>();
            let opis = if tekst.is_empty() { e.typ_py() } else { tekst };
            Ok((None, opis))
        }
    }
}

/// `stan_autostartu(u, ot)`.
pub fn stan_autostartu(u: &Uklad, swiat: &dyn Swiat) -> Result<Value, BladI> {
    if !u.stan.is_dir() {
        let mut mapa = Map::new();
        mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
        mapa.insert("powod".to_owned(), Value::String("brak instalacji".to_owned()));
        return Ok(Value::Object(mapa));
    }
    match swiat.autostart_stan(u) {
        Ok(v) => Ok(v),
        Err(e) if e.jest_przerwaniem() => Err(e),
        Err(e) => {
            let mut mapa = Map::new();
            mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
            let tekst = e.tekst();
            let skrot: String = tekst.chars().take(120).collect();
            mapa.insert("powod".to_owned(), Value::String(format!("{}: {skrot}", e.typ_py())));
            Ok(Value::Object(mapa))
        }
    }
}

/// `stan_panelu(u, ot)`.
pub fn stan_panelu(
    u: &Uklad,
    swiat: &dyn Swiat,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, String), BladI> {
    let env = swiat.env()?;
    let env_map = mapa_z_par(&env);
    let url = format!("http://127.0.0.1:{}/api/status", port_panelu_env(Some(&env_map)));
    let odp = swiat.zapytaj_http(&url, 2.0, przerwanie)?;
    let Some((kod, tresc)) = odp else {
        return Ok(("brak".to_owned(), "brak odpowiedzi".to_owned()));
    };
    if kod >= 500 {
        return Ok(("brak".to_owned(), format!("HTTP {kod}")));
    }
    let tresc = tresc.unwrap_or(Value::Null);
    let poprawny = kod == 200 && obiekt(&tresc).is_some_and(|m| m.contains_key("version"));
    if !poprawny {
        let przyczyna = if kod != 0 {
            format!("/api/status: HTTP {kod}")
        } else {
            "odpowiedź spoza HTTP".to_owned()
        };
        return Ok((
            "obcy".to_owned(),
            format!("program, który nie odpowiada jak panel Hermesa ({przyczyna})"),
        ));
    }
    if let Some(dom) = pobierz(&tresc, "hermes_home").and_then(Value::as_str)
        && !system::py_strip(dom).is_empty()
    {
        if ten_sam_katalog(Path::new(dom), &u.dane)? {
            return Ok(("nasz".to_owned(), String::new()));
        }
        return Ok(("obcy".to_owned(), format!("panel innego Hermesa (HERMES_HOME {dom})")));
    }
    let nasz_id = match przenosne::czytaj_tekst(&u.dane.join("install_id"), Kodowanie::Utf8, 10) {
        Ok(t) => system::py_strip(&t).to_lowercase(),
        Err(Blad::System { .. }) => String::new(),
        Err(e) => return Err(BladI::Rdzen(e)),
    };
    let ich_id = match pobierz(&tresc, "install_id") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    if !nasz_id.is_empty() && system::py_strip(&ich_id).to_lowercase() == nasz_id {
        return Ok(("nasz".to_owned(), String::new()));
    }
    Ok((
        "obcy".to_owned(),
        "panel Hermesa, który nie podaje HERMES_HOME (np. za bramką logowania)".to_owned(),
    ))
}

/// `opis_obcego_portu(port, opis, ot)`.
pub fn opis_obcego_portu(
    port: i64,
    opis: &str,
    swiat: &dyn Swiat,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladI> {
    let s = swiat.sluchacz_ot(port, przerwanie)?;
    let kto = match &s {
        Some((pid, nazwa)) => format!("{nazwa} (PID {pid})"),
        None => "inny program".to_owned(),
    };
    let wsl = if s
        .as_ref()
        .is_some_and(|(_, nazwa)| nazwa.to_lowercase().contains("wslrelay"))
    {
        " To port przekazany z WSL: zwykle stara flota Jarvo z Dockerem."
    } else {
        ""
    };
    Ok(format!(
        "port {port} na 127.0.0.1 trzyma {kto}: {opis}.{wsl} Panel Jarva na nim nie wstanie. Zamknij ten program \
         albo daj Jarvu inny port: ustaw JARVO_PANEL_PORT (np. 9129) i uruchom polecenie instalacji jeszcze raz \
         (instalacja zapamięta port)."
    ))
}

/// `czekaj_na_tury(u, log, limit, czekaj, zegar)`.
pub fn czekaj_na_tury(
    aktywne: &mut dyn FnMut() -> Result<i64, BladI>,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    limit: f64,
    czekaj: &mut dyn FnMut(f64) -> Result<(), BladI>,
    zegar: &mut dyn FnMut() -> Result<f64, BladI>,
    wlasna: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i64, BladI> {
    let koniec = zegar()? + limit;
    let mut zglosil = false;
    loop {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(Blad::bez_sciezki(e))
            });
        }
        let n = aktywne()? - wlasna;
        if n <= 0 {
            return Ok(0);
        }
        let minuty = (limit / 60.0).floor() as i64;
        if zegar()? >= koniec {
            log(&format!(
                "Restart bramy przerwie {n} odpowiedź w toku po {minuty} min czekania (brama wznowi ją)."
            ))?;
            return Ok(n);
        }
        if !zglosil {
            log(&format!(
                "Brama ma {n} odpowiedź agenta w toku: czekam na jej koniec przed restartem (najdłużej {minuty} min)."
            ))?;
            zglosil = true;
        }
        czekaj(5.0)?;
    }
}

/// `czekaj_na_panel(u, ot, log, limit)`.
pub fn czekaj_na_panel(
    u: &Uklad,
    swiat: &dyn Swiat,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    limit: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladI> {
    let env = swiat.env()?;
    let env_map = mapa_z_par(&env);
    let adres = adres_panelu_env(Some(&env_map));
    let start = swiat.zegar_ot()?;
    let mut ostatni = 0i64;
    let mut bez_serwisu: Option<f64> = None;
    loop {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(Blad::bez_sciezki(e))
            });
        }
        let (stan, opis) = stan_panelu(u, swiat, przerwanie)?;
        if stan == "nasz" {
            return Ok(adres);
        }
        if stan == "obcy" {
            let port = port_panelu_env(Some(&env_map));
            let tekst = opis_obcego_portu(port, &opis, swiat, przerwanie)?;
            return Err(BladI::Instalator(tekst));
        }
        let teraz = swiat.zegar_ot()?;
        let (serwis, powod) = stan_serwisu(u, swiat)?;
        if serwis.is_none() {
            if bez_serwisu.is_none() {
                bez_serwisu = Some(teraz);
            }
            if teraz - bez_serwisu.unwrap_or(teraz) >= CZAS_NADZORCY {
                return Err(BladI::Instalator(format!(
                    "serwis Jarva nie działa ({powod}), więc panel {adres} nie wstanie. Zobacz `jarvo logs \
                     serwis-start` i `jarvo logs nadzorca`, potem uruchom `jarvo up`."
                )));
            }
        } else {
            bez_serwisu = None;
            let panel = usluga_nadzorcy(serwis.as_ref(), "panel");
            if pobierz(&panel, "stan").and_then(Value::as_str) == Some("postoj") {
                let kod = pobierz(&panel, "ostatni_kod")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let powod_p = pobierz(&panel, "powod")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "bez powodu".to_owned());
                return Err(BladI::Instalator(format!(
                    "nadzorca zatrzymał panel (kod {kod}: {powod_p}). Zobacz `jarvo logs panel`, popraw przyczynę, \
                     potem `jarvo down` i `jarvo up`."
                )));
            }
            // panel, który nadzorca uruchamiał i który padł tyle razy z rzędu, już nie wstanie: aktualizacja wraca
            // do poprzedniej wersji po ok. 40 s zamiast po całym limicie
            let bledy = pobierz(&panel, "bledy_z_rzedu").and_then(Value::as_i64).unwrap_or(0);
            if bledy >= PADNIEC_PANELU && pobierz(&panel, "stan").and_then(Value::as_str) == Some("ponowienie") {
                let powod_p = pobierz(&panel, "powod")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "bez powodu".to_owned());
                return Err(BladI::Instalator(format!(
                    "panel nie wstaje ({bledy} razy z rzędu: {powod_p}). Zobacz `jarvo logs panel`, popraw przyczynę, \
                     potem `jarvo down` i `jarvo up`."
                )));
            }
        }
        let minelo = teraz - start;
        if minelo >= limit {
            return Err(BladI::Instalator(format!(
                "panel {adres} nie odpowiada po {} s ({opis}). Sprawdź `jarvo status` i `jarvo logs panel`, potem \
                 uruchom `jarvo panel` jeszcze raz.",
                limit as i64
            )));
        }
        let przedzial = (minelo as i64) / 15;
        if przedzial > ostatni {
            ostatni = przedzial;
            log(&format!("    czekam na panel… {} s", minelo as i64))?;
        }
        swiat.czekaj_ot(1.0)?;
    }
}

/// `oznacz_zatrzymanie(u, ot, powod)`.
pub fn oznacz_zatrzymanie(u: &Uklad, swiat: &dyn Swiat, powod: &str) -> Result<bool, BladI> {
    let sciezka = zlacz(&u.stan, ZATRZYMANIE);
    if swiat.nadzorca_ma_oznacz()? {
        match swiat.nadzorca_oznacz(u, powod) {
            Ok(()) => return Ok(true),
            Err(e) if e.czy_oserror() => {
                return Err(BladI::Instalator(format!(
                    "nie zapisałem znacznika zatrzymania {} ({}): autostart może uruchomić serwis znowu",
                    tekst_sciezki(&sciezka),
                    e.tekst()
                )));
            }
            Err(e) => return Err(e),
        }
    }
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), Value::Number(1.into()));
    mapa.insert("kiedy".to_owned(), Value::String(swiat.czas_iso()?));
    mapa.insert(
        "powod".to_owned(),
        if powod.is_empty() {
            Value::Null
        } else {
            Value::String(powod.to_owned())
        },
    );
    mapa.insert("pid".to_owned(), Value::Number(i64::from(std::process::id()).into()));
    let tekst = json_instalatora(&Value::Object(mapa));
    match przenosne::zapisz_atomowo(&sciezka, tekst.as_bytes(), None, 20) {
        Ok(()) => Ok(false),
        Err(Blad::System { zrodlo, .. }) => {
            let opis = if let Some(kod) = zrodlo.raw_os_error() {
                system::opis_bledu(kod)
            } else {
                zrodlo.to_string()
            };
            Err(BladI::Instalator(format!(
                "nie zapisałem znacznika zatrzymania {} ({opis}): autostart może uruchomić serwis znowu",
                tekst_sciezki(&sciezka)
            )))
        }
        Err(e) => Err(BladI::Rdzen(e)),
    }
}

/// `zdejmij_zatrzymanie(u, ot)`.
pub fn zdejmij_zatrzymanie(u: &Uklad, swiat: &dyn Swiat) -> Result<(), BladI> {
    let sciezka = zlacz(&u.stan, ZATRZYMANIE);
    if swiat.nadzorca_ma_zdejmij()? {
        match swiat.nadzorca_zdejmij(u) {
            Ok(()) => return Ok(()),
            Err(e) if e.czy_oserror() => {
                return Err(BladI::Instalator(format!(
                    "nie zdjąłem znacznika zatrzymania {} ({}), a przy nim serwis od razu się kończy. Usuń ten plik i \
                     uruchom `jarvo up`.",
                    tekst_sciezki(&sciezka),
                    e.tekst()
                )));
            }
            Err(e) => return Err(e),
        }
    }
    if u.stan.is_dir() {
        match fs::remove_file(&sciezka) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(BladI::Instalator(format!(
                    "nie zdjąłem znacznika zatrzymania {} ({}), a przy nim serwis od razu się kończy. Usuń ten plik i \
                     uruchom `jarvo up`.",
                    tekst_sciezki(&sciezka),
                    oserror_strerror(&Blad::systemu(e, &sciezka))
                )));
            }
        }
    }
    Ok(())
}

/// `zatrzymanie(u)`.
pub fn zatrzymanie(u: &Uklad) -> Option<Value> {
    let p = u.stan.join(ZATRZYMANIE);
    if !p.is_file() {
        return None;
    }
    let dane = wczytaj_json(&p);
    if prawdziwa(&dane) {
        Some(dane)
    } else {
        let mut mapa = Map::new();
        mapa.insert("kiedy".to_owned(), Value::Null);
        Some(Value::Object(mapa))
    }
}

fn nadzorca_zyje(u: &Uklad, swiat: &dyn Swiat) -> Result<bool, BladI> {
    match swiat.nadzorca_stan_z_pliku(u) {
        Ok(v) => Ok(pobierz(&v, "dziala").is_some_and(prawdziwa)),
        Err(e) if e.jest_przerwaniem() => Err(e),
        Err(_) => Ok(false),
    }
}

/// `zatrzymaj_serwis(u, ot, powod, limit)`.
pub fn zatrzymaj_serwis(
    u: &Uklad,
    swiat: &dyn Swiat,
    powod: &str,
    limit: Option<f64>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladI> {
    if stan_serwisu(u, swiat)?.0.is_none() {
        return Ok(false);
    }
    let limit = match limit {
        Some(l) => l,
        None => CZAS_STOPU.max(swiat.nadzorca_czas_zatrzymania()? + 10.0),
    };
    let koniec = swiat.zegar_ot()? + limit;
    let powod_stop = if powod.is_empty() {
        "zatrzymanie z polecenia jarvo"
    } else {
        powod
    };
    match swiat.nadzorca_stop(u, limit, powod_stop) {
        Ok(()) => {}
        Err(e) if e.jest_przerwaniem() => return Err(e),
        Err(_) => {}
    }
    loop {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(Blad::bez_sciezki(e))
            });
        }
        let stan = stan_serwisu(u, swiat)?.0;
        let zyje = if stan.is_none() { nadzorca_zyje(u, swiat)? } else { true };
        if !zyje {
            return Ok(true);
        }
        if swiat.zegar_ot()? >= koniec {
            return Err(BladI::Instalator(format!(
                "serwis nie zatrzymał się w {} s; zobacz `jarvo logs nadzorca` i spróbuj jeszcze raz.",
                limit as i64
            )));
        }
        swiat.czekaj_ot(1.0)?;
    }
}

/// `przytnij_log(p, maks)`.
pub fn przytnij_log(p: &Path, maks: i64) {
    let Ok(meta) = fs::metadata(p) else {
        return;
    };
    if meta.len() as i64 <= maks {
        return;
    }
    let Ok(cel) = z_nazwa_plus(p, ".1") else {
        return;
    };
    let _ = fs::remove_file(&cel);
    let _ = fs::rename(p, &cel);
}

/// `uruchom_serwis(u, ot, log, autostart)`.
pub fn uruchom_serwis(
    u: &Uklad,
    swiat: &dyn Swiat,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    autostart: Option<bool>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladI> {
    zdejmij_zatrzymanie(u, swiat)?;
    let env = swiat.env()?;
    let env_map = mapa_z_par(&env);
    let argv = polecenie_jarva(u, &["serwis".to_owned()], false, Some(&env_map), swiat)?;
    let autostart = match autostart {
        Some(a) => a,
        None => {
            let st = stan_autostartu(u, swiat)?;
            let wlaczony = pobierz(&st, "wlaczony").is_some_and(prawdziwa);
            let nasz = pobierz(&st, "nasz").is_some_and(prawdziwa);
            let mechanizm = pobierz(&st, "mechanizm")
                .and_then(Value::as_str)
                .is_some_and(|m| MECHANIZMY_STARTU.contains(&m));
            wlaczony && nasz && mechanizm
        }
    };
    if autostart {
        let (ruszyl, powod) = match swiat.autostart_wlacz(u, &argv, true, false, &env) {
            Ok(WynikAutostartu::Wynik(v)) => {
                let ruszyl = obiekt(&v).is_some_and(|m| m.get("uruchomiony").is_some_and(prawdziwa));
                let uwagi = pobierz(&v, "uwagi").map(|u| lista_napisow(Some(u))).unwrap_or_default();
                let powod = uwagi.join("; ");
                (ruszyl, powod)
            }
            Ok(WynikAutostartu::Blad(tekst)) => (false, tekst),
            Err(e) if e.jest_przerwaniem() => return Err(e),
            Err(e) => {
                let skrot: String = e.tekst().chars().take(160).collect();
                (false, format!("{}: {skrot}", e.typ_py()))
            }
        };
        if ruszyl {
            let koniec = swiat.zegar_ot()? + CZAS_NADZORCY;
            loop {
                if stan_serwisu(u, swiat)?.0.is_some() {
                    return Ok("przez autostart".to_owned());
                }
                if swiat.zegar_ot()? >= koniec {
                    break;
                }
                if let Err(e) = przerwanie() {
                    return Err(if e.kind() == io::ErrorKind::Interrupted {
                        BladI::Obcy
                    } else {
                        BladI::from(Blad::bez_sciezki(e))
                    });
                }
                swiat.czekaj_ot(1.0)?;
            }
            let powod = format!("nadzorca nie otworzył kanału w {} s", CZAS_NADZORCY as i64);
            log(&format!(
                "autostart nie uruchomił serwisu ({}): uruchamiam go w tle",
                if powod.is_empty() { "bez powodu" } else { &powod }
            ))?;
        } else {
            log(&format!(
                "autostart nie uruchomił serwisu ({}): uruchamiam go w tle",
                if powod.is_empty() { "bez powodu" } else { &powod }
            ))?;
        }
    }
    let log_plik = zlacz(&u.logi, LOG_STARTU);
    przytnij_log(&log_plik, MAKS_LOGU_STARTU);
    let env_f: Vec<(String, String)> = env.iter().filter(|(k, _)| srodowisko::przechodzi(k)).cloned().collect();
    let pid = swiat.uruchom_w_tle(&argv, &env_f, &log_plik)?;
    Ok(format!("w tle (PID {pid})"))
}

fn zamek_zajety(blad: &Blad) -> bool {
    match blad {
        Blad::System { zrodlo, .. } => {
            zrodlo.kind() == io::ErrorKind::WouldBlock || matches!(zrodlo.raw_os_error(), Some(11) | Some(35))
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        } => true,
        _ => false,
    }
}

// --------------------------------------------------------------------------- przebieg instalacji, dziennik i kroki

/// Stan jednego przebiegu instalatora (pola klasy `_Instalacja`).
#[derive(Debug, Clone)]
pub struct Stan {
    pub u: Uklad,
    pub app: PathBuf,
    pub autostart: bool,
    pub web_lokalnie: bool,
    pub start: bool,
    pub bez_path: bool,
    pub platforma: Option<String>,
    pub narz: Value,
    pub checkout: Option<PathBuf>,
    pub nowe: Value,
    pub restart: bool,
    pub autostart_zmieniony: bool,
    pub oznaczone: bool,
    pub autostart_dziala: Option<bool>,
    pub cel_polecenia: Option<PathBuf>,
    pub zmiany: Vec<String>,
    pub uwagi: Vec<String>,
    pub bufor: Vec<String>,
    pub wynik_floty: Option<Value>,
    pub panel_po_flocie: bool,
    pub profil: Profil,
}

#[derive(Debug, Clone)]
enum Krok {
    Sprawdzenie,
    Katalogi,
    Narzedzie(String),
    Venv(String),
    Model(String),
    Tesseract,
    NodeFloty,
    Spis,
    Wersja,
    Hermes,
    Front,
    Konfiguracja,
    KluczApi,
    Przelaczenie,
    ProgramyFloty,
    Flota,
    Srodowisko,
    Polecenie,
    Autostart,
    Serwis,
    Panel,
}

impl Stan {
    pub fn nowy(
        u: Uklad,
        app: &Path,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
        platforma: Option<String>,
    ) -> Result<Self, BladI> {
        let app = system::pathlib(
            system::abspath(app.as_os_str())
                .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?
                .as_os_str(),
        );
        Ok(Stan {
            u,
            app,
            autostart,
            web_lokalnie,
            start,
            bez_path,
            platforma,
            narz: Value::Object(Map::new()),
            checkout: None,
            nowe: Value::Object(Map::new()),
            restart: false,
            autostart_zmieniony: false,
            oznaczone: false,
            autostart_dziala: None,
            cel_polecenia: None,
            zmiany: Vec::new(),
            uwagi: Vec::new(),
            bufor: Vec::new(),
            wynik_floty: None,
            panel_po_flocie: false,
            profil: Profil::default(),
        })
    }

    fn platforma(&mut self) -> Result<String, BladI> {
        if let Some(p) = &self.platforma {
            return Ok(p.clone());
        }
        let p = sciezki::platforma(None, None)?;
        self.platforma = Some(p.clone());
        Ok(p)
    }

    fn podlog(&mut self, tekst: &str, log: &mut dyn FnMut(&str) -> Result<(), BladI>) -> Result<(), BladI> {
        log(&format!("    {tekst}"))
    }

    fn kroki_id(&mut self, swiat: &dyn Swiat) -> Result<Vec<(String, Krok)>, BladI> {
        let platforma = self.platforma()?;
        let narz = manifest::wczytaj(&self.app)?;
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let profil = profil_instalacji(&self.u, &self.app, Some(&env_map), &platforma, swiat)?;
        self.profil = profil.clone();
        let nazwy: Vec<String> = narzedzia_instalacji(&narz, &platforma)?
            .into_iter()
            .filter(|n| profil.dozwolone("narzedzia", n))
            .collect();
        let mut venvy: Vec<String> = Vec::new();
        let venvy_val = manifest::venvy(&self.app)?;
        if let Some(mapa) = obiekt(&venvy_val) {
            for (nazwa, wpis) in mapa {
                if obiekt(wpis).is_some()
                    && tekst_z_or(wpis, "kiedy", "instalacja") == "instalacja"
                    && profil.dozwolone("venvy", nazwa)
                {
                    venvy.push(nazwa.clone());
                }
            }
        }
        let mut modele: Vec<String> = Vec::new();
        let modele_val = manifest::modele(&self.app)?;
        if let Some(mapa) = obiekt(&modele_val) {
            for (nazwa, wpis) in mapa {
                if obiekt(wpis).is_some()
                    && tekst_z_or(wpis, "kiedy", "instalacja") == "instalacja"
                    && profil.dozwolone("modele", nazwa)
                {
                    modele.push(nazwa.clone());
                }
            }
        }
        let mut kroki: Vec<(String, Krok)> = vec![
            ("Sprawdzenie komputera".to_owned(), Krok::Sprawdzenie),
            ("Katalogi".to_owned(), Krok::Katalogi),
        ];
        for nazwa in &nazwy {
            let opis = OPISY
                .iter()
                .find(|(k, _)| k == nazwa)
                .map_or_else(|| nazwa.clone(), |(_, v)| (*v).to_owned());
            kroki.push((opis, Krok::Narzedzie(nazwa.clone())));
        }
        for nazwa in &venvy {
            kroki.push((format!("Venv {nazwa}"), Krok::Venv(nazwa.clone())));
        }
        for nazwa in &modele {
            kroki.push((format!("Model {nazwa}"), Krok::Model(nazwa.clone())));
        }
        if nazwy.iter().any(|n| n == "pixi") && profil.dozwolone("kroki", "tesseract") && tesseract_w_kodzie(&self.app)
        {
            kroki.push(("Tesseract".to_owned(), Krok::Tesseract));
        }
        if nazwy.iter().any(|n| n == "node")
            && profil.dozwolone("kroki", "node-floty")
            && swiat.node_floty(&self.app)?.is_some()
        {
            kroki.push(("Narzędzia npm floty".to_owned(), Krok::NodeFloty));
        }
        kroki.extend([
            ("Spis narzędzi".to_owned(), Krok::Spis),
            ("Wersja Jarva".to_owned(), Krok::Wersja),
            ("Hermes".to_owned(), Krok::Hermes),
            ("Front panelu".to_owned(), Krok::Front),
            ("Bezpieczne ustawienia Hermesa".to_owned(), Krok::Konfiguracja),
            ("Klucz API bramy".to_owned(), Krok::KluczApi),
            ("Przełączenie wersji".to_owned(), Krok::Przelaczenie),
            ("Programy floty".to_owned(), Krok::ProgramyFloty),
            ("Flota".to_owned(), Krok::Flota),
            ("Środowisko procesów".to_owned(), Krok::Srodowisko),
            ("Polecenie jarvo".to_owned(), Krok::Polecenie),
        ]);
        if self.autostart {
            kroki.push(("Autostart".to_owned(), Krok::Autostart));
        }
        if self.start {
            kroki.push(("Serwis".to_owned(), Krok::Serwis));
            kroki.push(("Panel".to_owned(), Krok::Panel));
        }
        Ok(kroki)
    }

    pub fn kroki(&mut self, swiat: &dyn Swiat) -> Result<Vec<String>, BladI> {
        Ok(self.kroki_id(swiat)?.into_iter().map(|(n, _)| n).collect())
    }

    fn wykonaj_krok(
        &mut self,
        krok: &Krok,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        match krok {
            Krok::Sprawdzenie => self.sprawdzenie(swiat, log),
            Krok::Katalogi => self.katalogi(),
            Krok::Narzedzie(n) => self.narzedzie(n, swiat, log),
            Krok::Venv(n) => self.venv(n, swiat, log),
            Krok::Model(n) => self.model(n, swiat, log),
            Krok::Tesseract => self.tesseract(swiat, log),
            Krok::NodeFloty => self.node_floty(swiat, log),
            Krok::Spis => self.spis_narzedzi(swiat, log),
            Krok::Wersja => self.wersja_jarva(swiat, log),
            Krok::Hermes => self.hermes(swiat, log),
            Krok::Front => self.front(swiat, log),
            Krok::Konfiguracja => self.konfiguracja(swiat, log),
            Krok::KluczApi => self.klucz_api(swiat, log),
            Krok::Przelaczenie => self.przelaczenie(swiat, log, przerwanie),
            Krok::ProgramyFloty => self.programy_floty(swiat, log),
            Krok::Flota => self.flota(swiat, log),
            Krok::Srodowisko => self.zapis_srodowiska(swiat, log),
            Krok::Polecenie => self.polecenie(swiat, log),
            Krok::Autostart => self.wlacz_autostart(swiat, log, przerwanie),
            Krok::Serwis => self.serwis(swiat, log, przerwanie),
            Krok::Panel => self.panel(swiat, log, przerwanie),
        }
    }

    pub fn wykonaj_krok_nazwa(
        &mut self,
        nazwa: &str,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let kroki = self.kroki_id(swiat)?;
        let (_, krok) = kroki
            .into_iter()
            .find(|(n, _)| n == nazwa)
            .ok_or_else(|| BladI::instalator(format!("nieznany krok: {nazwa}")))?;
        self.wykonaj_krok(&krok, swiat, log, przerwanie)
    }

    pub fn uruchom(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<i32, BladI> {
        let kroki = match self.kroki_id(swiat) {
            Ok(k) => k,
            Err(e) if e.jest_przerwaniem() => return Err(e),
            Err(e) if e.czy_blad_ukladu() || e.czy_oserror() || e.czy_value_error() || e.czy_key_error() => {
                if e.czy_blad_ukladu() {
                    log(&format!("BŁĄD: {}", e.tekst()))?;
                } else {
                    let lock = zlacz_wiele(&self.app, &manifest::LOCK);
                    log(&format!(
                        "BŁĄD: manifest narzędzi {} jest nieczytelny ({}: {}). Pobierz Jarvo jeszcze raz poleceniem \
                         instalacji.",
                        tekst_sciezki(&lock),
                        e.typ_py(),
                        e.tekst()
                    ))?;
                }
                return Ok(1);
            }
            Err(e) => return Err(e),
        };
        log(&format!("Jarvo natywnie: instalacja w {}", tekst_sciezki(&self.u.root)))?;
        self.opis_profilu(swiat, log)?;
        let n = kroki.len();
        for (i, (nazwa, krok)) in kroki.into_iter().enumerate() {
            log(&format!("{}  {nazwa}", pasek(i + 1, n, 24)))?;
            if let Err(e) = self.wykonaj_krok(&krok, swiat, log, przerwanie) {
                if e.jest_przerwaniem() {
                    return Err(e);
                }
                log(&format!("BŁĄD w kroku „{nazwa}”: {}", e.tekst()))?;
                if matches!(e, BladI::BrakMiejsca(_) | BladI::DyskBezOchrony(_)) {
                    return Ok(1);
                }
                self.slad(swiat, log, &e)?;
                self.po_bledzie(swiat, log)?;
                log("Instalację można uruchomić ponownie: gotowe kroki zostaną pominięte.")?;
                return Ok(1);
            }
        }
        if self.oznaczone {
            zdejmij_zatrzymanie(&self.u, swiat)?;
        }
        self.sprzatanie(swiat, log, przerwanie)?;
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let env_wartosci: Vec<(String, Value)> = env.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
        let dom = swiat.dom()?;
        if chrome_znajdz(&env_wartosci, Some(dom.as_path()))?.is_none() {
            self.uwagi.push(chrome::brak(None, None));
        }
        for uwaga in &self.uwagi {
            log(&format!("Uwaga: {uwaga}"))?;
        }
        let mut widziane = HashSet::new();
        let zmiany: Vec<String> = self
            .zmiany
            .iter()
            .filter(|z| widziane.insert((*z).clone()))
            .cloned()
            .collect();
        let zmiany = if zmiany.is_empty() {
            "brak".to_owned()
        } else {
            zmiany.join(", ")
        };
        log(&format!("Gotowe. Zmiany w tym przebiegu: {zmiany}."))?;
        if self.start {
            log(&format!("Panel: {}", adres_panelu_env(Some(&env_map))))?;
        }
        let polecenia = self.polecenia(swiat)?;
        log(&polecenia)?;
        Ok(0)
    }

    pub fn opis_profilu(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let p = self.profil.clone();
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        if !p.lekka {
            if wartosc_ustawienia(&self.u, Some(&env_map), ZMIENNA_LEKKA)? == "1" {
                self.uwagi.push(
                    "JARVO_LEKKA=1, a manifest tej wersji nie ma profilu lekkiego: instalacja w całości".to_owned(),
                );
            }
            return Ok(());
        }
        let dodatki = if p.dodatki.is_empty() {
            "bez dodatków".to_owned()
        } else {
            p.dodatki.join(", ")
        };
        log(&format!(
            "Lekka instalacja (JARVO_LEKKA=1): rdzeń, dodatki: {dodatki}. Pozostałe doinstaluje `jarvo dodatki \
             <nazwa>` (lista: jarvo dodatki)."
        ))?;
        if !p.nieznane.is_empty() {
            let sekcja = manifest::lekka(&self.app)?;
            let znane = pobierz(&sekcja, "dodatki")
                .and_then(obiekt)
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            self.uwagi.push(format!(
                "JARVO_DODATKI: tej wersji nieznane {} (są: {znane}); pomijam je",
                p.nieznane.join(", ")
            ));
        }
        Ok(())
    }

    pub fn po_bledzie(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        if self.oznaczone {
            match zdejmij_zatrzymanie(&self.u, swiat) {
                Ok(()) => {}
                Err(e) if e.jest_przerwaniem() => return Err(e),
                Err(_) => {}
            }
            log(
                "Serwis Jarva stoi (zatrzymany na czas aktualizacji): uruchom go poleceniem `jarvo up` albo uruchom \
                 instalację jeszcze raz.",
            )?;
        }
        Ok(())
    }

    pub fn zatrzymaj(
        &mut self,
        powod: &str,
        swiat: &dyn Swiat,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        self.oznaczone = true;
        oznacz_zatrzymanie(&self.u, swiat, powod)?;
        zatrzymaj_serwis(&self.u, swiat, powod, None, przerwanie)?;
        Ok(())
    }

    pub fn slad(
        &mut self,
        swiat: &dyn Swiat,
        _log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        blad: &BladI,
    ) -> Result<(), BladI> {
        let tresc = swiat.slad(blad);
        self.slad_tekst(&tresc)
    }

    pub fn slad_tekst(&mut self, tresc: &str) -> Result<(), BladI> {
        if self.u.logi.is_dir() {
            let _ = dopisz_dziennik(&self.u.logi, tresc);
        }
        Ok(())
    }

    /// Czy katalog polecenia `jarvo` jest już w PATH tego terminala.
    fn polecenie_w_path(&self, path: &str, windows: bool) -> bool {
        self.cel_polecenia.as_ref().is_some_and(|cel| {
            let katalog = tekst_sciezki(&rodzic_pathlib(cel));
            path.split(if windows { ';' } else { ':' }).any(|p| p == katalog)
        })
    }

    /// Polecenie rozmowy, które działa od razu w tym terminalu: `jarvo` albo pełna ścieżka. Na Windows bootstrap
    /// dopisuje katalog do PATH otwartego okna, więc wystarcza nazwa.
    pub fn polecenie_rozmowy(&self, swiat: &dyn Swiat) -> Result<Option<PathBuf>, BladI> {
        let Some(cel) = &self.cel_polecenia else {
            return Ok(None);
        };
        let env = mapa_z_par(&swiat.env()?);
        let path = env.get("PATH").map_or("", String::as_str);
        let sama_nazwa = !self.bez_path && (swiat.windows() || self.polecenie_w_path(path, false));
        Ok(Some(if sama_nazwa {
            PathBuf::from("jarvo")
        } else {
            cel.clone()
        }))
    }

    pub fn polecenia(&mut self, swiat: &dyn Swiat) -> Result<String, BladI> {
        let chat = if self.u.dane.join("profiles").join("jarvo").is_dir() {
            "jarvo chat"
        } else {
            "jarvo chat --profil default"
        };
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let path = env_map.get("PATH").map_or("", String::as_str);
        let gdzie = if self.bez_path {
            match &self.cel_polecenia {
                Some(cel) => format!("pełną ścieżką {}", tekst_sciezki(cel)),
                None => "pełną ścieżką".to_owned(),
            }
        } else if self.polecenie_w_path(path, swiat.windows()) {
            "działają już w tym terminalu".to_owned()
        } else {
            let mut gdzie = kiedy_dziala_path(swiat.windows(), MACOS);
            if let Some(cel) = &self.cel_polecenia
                && !swiat.windows()
            {
                gdzie.push_str(&format!("; od razu: {}", tekst_sciezki(cel)));
            }
            gdzie
        };
        Ok(format!(
            "Polecenia: jarvo panel, jarvo status, jarvo doctor, {chat} ({gdzie})."
        ))
    }
}

fn chrome_znajdz(env: &[(String, Value)], dom: Option<&Path>) -> Result<Option<OsString>, BladI> {
    struct EnvMapa<'a>(&'a [(String, Value)]);
    impl Otoczenie for EnvMapa<'_> {
        fn surowa(&self, nazwa: &str) -> Option<OsString> {
            self.0.iter().find(|(k, _)| k == nazwa).map(|(_, v)| {
                if prawdziwa(v) {
                    OsString::from(tekst_pythona(v))
                } else {
                    OsString::new()
                }
            })
        }
    }
    let mut szukaj = |nazwa: &str, sciezka: Option<&OsStr>| -> Result<Option<OsString>, BladI> {
        Ok(system::ktory(OsStr::new(nazwa), sciezka))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, BladI> { Ok(chrome::jest_plikiem(p)) };
    chrome::znajdz(
        &EnvMapa(env),
        None,
        &mut szukaj,
        &mut istnieje,
        dom.map(Path::as_os_str),
    )
}

fn tekst_bledu(b: &Blad) -> String {
    match b {
        Blad::System { .. } => tekst_oserror(b),
        _ => b.to_string(),
    }
}

fn klucz_wymagany<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladI> {
    pobierz(v, klucz).ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz)))
}

pub fn zapisz_jesli_inne(cel: &Path, dane: &[u8]) -> Result<bool, BladI> {
    if cel.is_file() && przenosne::czytaj(cel, 20).ok().as_deref() == Some(dane) {
        return Ok(false);
    }
    przenosne::zapisz_atomowo(cel, dane, None, 20)?;
    Ok(true)
}

/// Dopisuje tekst do `<logi>/instalacja.log` w UTF-8; na Windows końce linii jak w trybie tekstowym Pythona.
pub fn dopisz_dziennik(logi: &Path, tresc: &str) -> io::Result<()> {
    let plik = zlacz(logi, "instalacja.log");
    let tresc = if WINDOWS {
        std::borrow::Cow::Owned(tresc.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(tresc)
    };
    let mut f = fs::OpenOptions::new().create(true).append(true).open(&plik)?;
    f.write_all(tresc.as_bytes())
}

/// `secrets.token_hex(ile)`: bajty z generatora losowego systemu.
fn token_hex(ile: usize) -> Result<String, Blad> {
    let mut bajty = vec![0u8; ile];
    getrandom::getrandom(&mut bajty)
        .map_err(|e| Blad::komunikat(Rodzaj::System, format!("brak losowych bajtów: {e}")))?;
    Ok(jarvo_fundament::skrot::hex(&bajty))
}

fn ustaw_w_objekcie(obj: &mut Value, klucz: &str, wartosc: Value) {
    if !matches!(obj, Value::Object(_)) {
        *obj = Value::Object(Map::new());
    }
    if let Value::Object(mapa) = obj {
        mapa.insert(klucz.to_owned(), wartosc);
    }
}

impl Stan {
    pub fn sprzatanie(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let mut zwolnione: Vec<(String, i64)> = Vec::new();
        let nasze = self.archiwa_przebiegu(swiat)?;
        let u = self.u.clone();
        let app = self.app.clone();
        let narz = self.narz.clone();
        let pobrane = zlacz(&u.cache, "pobrane");
        mierz_sprzatanie(self, &mut zwolnione, "archiwa narzędzi", &pobrane, 1, &mut |s| {
            sprzatnij_pobrane(&s.u, &nasze, log, None, swiat, przerwanie)?;
            Ok(())
        })?;
        if swiat.modul_ma_funkcje("venvy", "sprzatnij_cache")? && obiekt(&narz).is_some_and(|m| m.contains_key("uv")) {
            let uv = self.bin_narzedzia("uv", swiat.windows())?;
            let katalog = zlacz(&u.cache, "uv");
            mierz_sprzatanie(self, &mut zwolnione, "cache uv", &katalog, PROG_SPRZATANIA, &mut |s| {
                swiat.venvy_sprzatnij_cache(&s.u, &uv)?;
                Ok(())
            })?;
        }
        if swiat.modul_ma_funkcje("tesseract", "sprzatnij_cache")? {
            let katalog = zlacz(&u.cache, "pixi");
            mierz_sprzatanie(
                self,
                &mut zwolnione,
                "cache pixi",
                &katalog,
                PROG_SPRZATANIA,
                &mut |s| {
                    swiat.tesseract_sprzatnij_cache(&s.u)?;
                    Ok(())
                },
            )?;
        }
        if let Some(nf) = swiat.node_floty(&app)? {
            let katalog = zlacz(&u.cache, &nf.cache_npm()?);
            mierz_sprzatanie(
                self,
                &mut zwolnione,
                "cache npm narzędzi floty",
                &katalog,
                1,
                &mut |_s| usun_drzewo(&katalog),
            )?;
        }
        let pnpm = zlacz(&u.cache, "pnpm");
        mierz_sprzatanie(
            self,
            &mut zwolnione,
            "sklep pnpm frontu",
            &pnpm,
            PROG_SPRZATANIA,
            &mut |s| s.pod_zamkiem("hermes.lock", &pnpm, swiat, log),
        )?;
        let narzedzia = self.u.program.join("narzedzia");
        let mut stare = Vec::new();
        if let Ok(narzedzia_wpisy) = fs::read_dir(&narzedzia) {
            for wpis in narzedzia_wpisy.flatten() {
                let p = wpis.path();
                if !p.is_dir() {
                    continue;
                }
                if let Ok(dzieci) = fs::read_dir(&p) {
                    for dziecko in dzieci.flatten() {
                        let nazwa = dziecko.file_name().to_string_lossy().into_owned();
                        if nazwa.contains(".stary-") {
                            stare.push(dziecko.path());
                        }
                    }
                }
            }
        }
        stare.sort();
        for stary in stare {
            let opis = format!("stara wersja {}", nazwa_pathlib(&rodzic_pathlib(&stary)));
            mierz_sprzatanie(self, &mut zwolnione, &opis, &stary, 1, &mut |_s| usun_drzewo(&stary))?;
        }
        let razem: i64 = zwolnione.iter().map(|(_, z)| *z).sum();
        if razem != 0 {
            let lista: Vec<String> = zwolnione
                .iter()
                .filter(|(_, z)| *z != 0)
                .map(|(o, z)| format!("{o} {} GB", gb(*z as f64)))
                .collect();
            log(&format!(
                "Sprzątanie: zwolnione {} GB ({})",
                gb(razem as f64),
                lista.join(", ")
            ))?;
        }
        let wolne = match swiat.wolne_miejsce_ot(&self.u.root) {
            Ok(w) => w,
            Err(e) if e.czy_oserror() => return Ok(()),
            Err(e) => return Err(e),
        };
        let zajete = zajete_miejsce(&self.u)?;
        let punkt = punkt_dysku(&self.u.root, swiat.windows())?;
        log(&format!(
            "Miejsce: Jarvo zajmuje {}; wolne {} GB na dysku {punkt}",
            opis_zajetego(&zajete),
            gb(wolne as f64)
        ))?;
        Ok(())
    }

    pub fn archiwa_przebiegu(&self, _swiat: &dyn Swiat) -> Result<HashSet<String>, BladI> {
        let narz = match manifest::wczytaj(&self.app) {
            Ok(n) => n,
            Err(Blad::System { .. })
            | Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc | Rodzaj::BrakKlucza,
                ..
            })
            | Err(Blad::Json { .. }) => return Ok(HashSet::new()),
            Err(e) => return Err(BladI::Rdzen(e)),
        };
        let mut wynik = HashSet::new();
        if let Some(mapa) = obiekt(&self.narz) {
            for nazwa in mapa.keys() {
                if obiekt(&narz).is_some_and(|m| m.get(nazwa).is_some_and(|v| obiekt(v).is_some())) {
                    let platforma = self.platforma.as_deref().unwrap_or("");
                    if let Ok(p) = manifest::plik(&narz, nazwa, platforma) {
                        let suma = pobierz(&p, "sha256").map(tekst_pythona).unwrap_or_default();
                        let suma: String = suma.chars().take(16).collect();
                        if !suma.is_empty() {
                            wynik.insert(suma);
                        }
                    }
                }
            }
        }
        Ok(wynik)
    }

    pub fn pod_zamkiem(
        &mut self,
        zamek: &str,
        katalog: &Path,
        _swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let zamek_sciezka = zlacz(&self.u.stan, zamek);
        let mut bez_przerwania = || Ok(());
        match Zamek::new(&zamek_sciezka, false).zajmij(&mut bez_przerwania) {
            Ok(blokada) => {
                let wynik = usun_drzewo(katalog);
                drop(blokada);
                wynik
            }
            Err(e) if zamek_zajety(&e) => {
                self.podlog(
                    &format!(
                        "{}: zostaje do następnego sprzątania (drugi instalator go używa)",
                        tekst_sciezki(katalog)
                    ),
                    log,
                )?;
                Ok(())
            }
            Err(e) => Err(BladI::Rdzen(e)),
        }
    }

    pub fn sprawdzenie(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let platforma = self.platforma()?;
        let wersja = swiat.python_wersja()?;
        self.podlog(&format!("platforma {platforma}, Python {wersja}"), log)?;
        if let Some(powod) = obca_instalacja(&self.u, None, !self.bez_path, swiat)? {
            let obok = if swiat.windows() {
                format!("ustaw JARVO_ROOT na osobny katalog (np. {PRZYKLAD_KORZENIA})")
            } else {
                "uruchom polecenie z JARVO_BEZ_PATH=1 (polecenie jarvo tylko w <korzeń>/bin)".to_owned()
            };
            return Err(BladI::Instalator(format!("{powod}. Obok starej instalacji: {obok}.")));
        }
        if let Some(powod) = korzen_nieosobny(&self.u, swiat)? {
            return Err(BladI::Instalator(format!(
                "{powod}. Jarvo potrzebuje osobnego katalogu, bo dostęp do całego korzenia dostaje tylko właściciel: \
                 ustaw JARVO_ROOT na nowy katalog (np. {PRZYKLAD_KORZENIA}) i uruchom polecenie instalacji ponownie."
            )));
        }
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        for zmienna in PORTY_USTAWIEN {
            let port = env_map
                .get(zmienna)
                .map(|s| system::py_strip(s).to_owned())
                .unwrap_or_default();
            if !port.is_empty() && !port_poprawny(&port) {
                return Err(BladI::Instalator(format!(
                    "{zmienna}={}: potrzebny numer portu od 1 do 65535.",
                    system::repr_napisu(&port)
                )));
            }
        }
        let port_panelu = port_panelu_env(Some(&env_map));
        if port_api(&self.u, Some(&env_map))? == port_panelu {
            return Err(BladI::Instalator(format!(
                "panel i API bramy nie mogą mieć tego samego portu ({port_panelu}): zmień JARVO_PANEL_PORT albo \
                 JARVO_API_PORT."
            )));
        }
        self.bilans_miejsca(swiat, log)
    }

    pub fn bilans_miejsca(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let platforma = self.platforma()?;
        let w = match swiat.wolumin_ot(&self.u.root) {
            Ok(w) => w,
            Err(e) if e.czy_oserror() => None,
            Err(e) => return Err(e),
        };
        let powod = w.as_ref().and_then(|w| bez_ochrony(w, SYSTEM));
        if let Some(powod) = &powod
            && !self.u.program.join("current.json").is_file()
        {
            let w = w.as_ref().expect("wolumin przy powodzie");
            let tekst = komunikat_dysku_bez_ochrony(&self.u, &self.app, &platforma, w, powod, swiat)?;
            return Err(BladI::DyskBezOchrony(tekst));
        }
        if let Some(powod) = &powod {
            let w = w.as_ref().expect("wolumin przy powodzie");
            let punkt = punkt_dysku(&self.u.root, swiat.windows())?;
            let mut uwaga = format!(
                "korzeń {} leży na dysku {punkt} ({}), a tam {powod}: ochrona dostępu do plików Jarva nie działa. \
                 Zainstaluj Jarvo od nowa na dysku z ochroną dostępu (JARVO_ROOT)",
                tekst_sciezki(&self.u.root),
                w.typ
            );
            if w.ma_opcje("noowners") {
                uwaga.push_str(&format!(
                    " albo włącz właścicieli plików na tym woluminie (sudo diskutil enableOwnership {})",
                    w.punkt
                ));
            }
            self.podlog(&format!("uwaga: {uwaga}"), log)?;
            self.uwagi.push(uwaga);
        }
        let potrzeby = potrzebne_miejsce(&self.u, &self.app, &platforma, false, Some(&self.profil), true, swiat)?;
        let bilans = bilans_dyskow(&self.u, &potrzeby, swiat)?;
        for b in &bilans {
            let wolne = match b.wolne {
                None => "nie wiem, ile".to_owned(),
                Some(w) => format!("{} GB", gb(w as f64)),
            };
            if potrzeby.is_empty() {
                self.podlog(
                    &format!(
                        "miejsce na dysku {}: wszystkie części instalacji już są (zapas {} GB), wolne {wolne}",
                        b.punkt,
                        gb(b.potrzeba as f64)
                    ),
                    log,
                )?;
            } else {
                self.podlog(
                    &format!(
                        "miejsce na dysku {}: potrzeba ok. {} GB w trakcie instalacji (po sprzątaniu zostaje ok. {} \
                         GB), wolne {wolne}",
                        b.punkt,
                        gb(b.potrzeba as f64),
                        gb(b.zostaje as f64)
                    ),
                    log,
                )?;
            }
        }
        let brak: Vec<BilansDysk> = bilans
            .iter()
            .filter(|b| b.wolne.is_some_and(|w| w < b.potrzeba))
            .cloned()
            .collect();
        if !brak.is_empty() {
            let tekst = komunikat_braku_miejsca(&self.u, &self.app, &platforma, &brak, swiat, true)?;
            return Err(BladI::BrakMiejsca(tekst));
        }
        let korzen = &bilans[0];
        let po = korzen.wolne.map(|w| w - korzen.zostaje);
        if let Some(po) = po
            && !potrzeby.is_empty()
            && po < ZALECANE_WOLNE_GB * GB
        {
            let uwaga = format!(
                "po instalacji zostanie ok. {} GB wolnego na dysku {}: aktualizacja i narzędzia przy pierwszym \
                 użyciu (Camoufox, Parakeet, CAD…) potrzebują więcej (`jarvo doctor` pokazuje zajęte i wolne \
                 miejsce)",
                gb(po as f64),
                korzen.punkt
            );
            self.podlog(&format!("uwaga: {uwaga}"), log)?;
            self.uwagi.push(uwaga);
        }
        Ok(())
    }

    pub fn katalogi(&mut self) -> Result<(), BladI> {
        let mut wszystkie = self.u.katalogi();
        wszystkie.push(self.u.stan.join("gateway-locks"));
        let nowe: Vec<PathBuf> = wszystkie.into_iter().filter(|k| !k.is_dir()).collect();
        for k in &nowe {
            fs::create_dir_all(k).map_err(|e| BladI::from(Blad::systemu(e, k)))?;
        }
        for k in [&self.u.root, &self.u.dane, &self.u.stan] {
            przenosne::chron(k, Some(true))?;
        }
        if !nowe.is_empty() {
            self.zmiany.push("katalogi".to_owned());
        }
        Ok(())
    }

    pub fn narzedzie(
        &mut self,
        nazwa: &str,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let n = manifest::wczytaj(&self.app)?;
        let platforma = self.platforma()?;
        let wpis = match manifest::plik(&n, nazwa, &platforma) {
            Ok(w) => w,
            Err(manifest::BladPliku::BrakNarzedzia(t)) => {
                return Err(BladI::Rdzen(Blad::komunikat(Rodzaj::BrakNarzedzia, t)));
            }
            Err(manifest::BladPliku::Wartosc(e)) => return Err(BladI::Rdzen(e)),
        };
        let wersja = manifest::wersja(&n, nazwa)?;
        let kat_wersji = swiat.pobieracz_katalog_wersji(&wersja)?;
        let docelowy = self.u.program.join("narzedzia").join(nazwa).join(&kat_wersji);
        let sha = tekst_pythona(klucz_wymagany(&wpis, "sha256")?);
        let bylo = tekst_pliku(&docelowy.join(".jarvo-suma"))? == sha;
        let katalog = swiat.pobieracz_zainstaluj(
            nazwa,
            &wersja,
            &wpis,
            &self.u.program.join("narzedzia"),
            &self.u.cache.join("pobrane"),
        )?;
        let mut wpis_spisu = Map::new();
        wpis_spisu.insert("wersja".to_owned(), Value::String(wersja.clone()));
        wpis_spisu.insert("katalog".to_owned(), Value::String(tekst_sciezki(&katalog)));
        let mut bin = Vec::new();
        if let Some(lista) = pobierz(&wpis, "bin").and_then(Value::as_array) {
            for b in lista {
                let b = tekst_pythona(b);
                bin.push(Value::String(tekst_sciezki(&system::pathlib(
                    katalog.join(&b).as_os_str(),
                ))));
            }
        }
        wpis_spisu.insert("bin".to_owned(), Value::Array(bin));
        let mut env = Map::new();
        if let Some(mapa) = pobierz(&wpis, "env").and_then(obiekt) {
            for (k, v) in mapa {
                let tekst = tekst_pythona(v).replace("{katalog}", &tekst_sciezki(&katalog));
                env.insert(k.clone(), Value::String(tekst));
            }
        }
        wpis_spisu.insert("env".to_owned(), Value::Object(env));
        ustaw_w_objekcie(&mut self.narz, nazwa, Value::Object(wpis_spisu));
        self.podlog(
            &format!(
                "{nazwa} {wersja}: {} ({})",
                if bylo { "już jest" } else { "zainstalowany" },
                tekst_sciezki(&katalog)
            ),
            log,
        )?;
        if !bylo {
            self.zmiany.push(nazwa.to_owned());
        }
        Ok(())
    }

    pub fn venv(
        &mut self,
        nazwa: &str,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let venvy = manifest::venvy(&self.app)?;
        let wpis = klucz_wymagany_obj(&venvy, nazwa)?.clone();
        let python = tekst_z_or(&wpis, "python", "python312");
        let ma_python = obiekt(&self.narz).is_some_and(|m| m.contains_key(&python));
        let ma_uv = obiekt(&self.narz).is_some_and(|m| m.contains_key("uv"));
        if !ma_python || !ma_uv {
            return Err(BladI::Instalator(format!(
                "venv {nazwa} potrzebuje {python} i uv z manifestu, a ich nie ma dla platformy {}",
                self.platforma()?
            )));
        }
        let uv = self.bin_narzedzia("uv", swiat.windows())?;
        let py = self.bin_narzedzia(&python, swiat.windows())?;
        let (spis, zmiana) = swiat.venvy_zainstaluj(&self.u, &self.app, nazwa, &wpis, &uv, &py)?;
        ustaw_w_objekcie(&mut self.narz, &format!("venv-{nazwa}"), spis.clone());
        let katalog = pobierz(&spis, "katalog").map(tekst_pythona).unwrap_or_default();
        self.podlog(
            &format!(
                "venv {nazwa}: {} ({katalog})",
                if zmiana { "zainstalowany" } else { "już jest" }
            ),
            log,
        )?;
        if zmiana {
            self.zmiany.push(format!("venv {nazwa}"));
        }
        Ok(())
    }

    pub fn model(
        &mut self,
        nazwa: &str,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let modele = manifest::modele(&self.app)?;
        let wpis = klucz_wymagany_obj(&modele, nazwa)?.clone();
        let katalog_modeli = zlacz(&wlasna_sciezka(&self.u), "models");
        let (spis, zmiana) = swiat.modele_zainstaluj(nazwa, &wpis, &katalog_modeli)?;
        ustaw_w_objekcie(&mut self.narz, &format!("model-{nazwa}"), spis.clone());
        let katalog = pobierz(&spis, "katalog").map(tekst_pythona).unwrap_or_default();
        self.podlog(
            &format!(
                "model {nazwa}: {} ({katalog})",
                if zmiana { "pobrany" } else { "już jest" }
            ),
            log,
        )?;
        if zmiana {
            self.zmiany.push(format!("model {nazwa}"));
        }
        Ok(())
    }
}

fn klucz_wymagany_obj<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladI> {
    obiekt(v)
        .and_then(|m| m.get(klucz))
        .ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz)))
}

fn mierz_sprzatanie(
    stan: &mut Stan,
    zwolnione: &mut Vec<(String, i64)>,
    opis: &str,
    katalog: &Path,
    prog: i64,
    sprzataj: &mut dyn FnMut(&mut Stan) -> Result<(), BladI>,
) -> Result<(), BladI> {
    let rozmiar = |k: &Path| -> i64 {
        if k.exists() {
            rozmiar_katalogu(k, &mut HashSet::new(), true).unwrap_or(0)
        } else {
            0
        }
    };
    let przed = rozmiar(katalog);
    if przed == 0 || przed < prog {
        return Ok(());
    }
    match sprzataj(stan) {
        Ok(()) => {}
        Err(e) if e.jest_przerwaniem() => return Err(e),
        Err(e) => {
            let skrot: String = e.tekst().chars().take(200).collect();
            stan.uwagi
                .push(format!("sprzątanie ({opis}) nie przeszło: {}: {skrot}", e.typ_py()));
        }
    }
    let po = rozmiar(katalog);
    zwolnione.push((opis.to_owned(), (przed - po).max(0)));
    Ok(())
}

fn czytaj_tekst_replace(p: &Path) -> Result<String, BladI> {
    let dane = przenosne::czytaj(p, 20)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

impl Stan {
    pub fn tesseract(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let pixi = klucz_wymagany_obj(&self.narz, "pixi")?.clone();
        let katalog_pixi = pobierz(&pixi, "katalog").map(tekst_pythona).unwrap_or_default();
        let windows = swiat.windows();
        let program_pixi = system::pathlib(
            Path::new(&katalog_pixi)
                .join(if windows { "pixi.exe" } else { "pixi" })
                .as_os_str(),
        );
        let env_narzedzia = pobierz(&pixi, "env")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let modele = zlacz(&wlasna_sciezka(&self.u), "models");
        let platforma = self.platforma()?;
        let (spis, zmiana) =
            swiat.tesseract_zainstaluj(&self.u, &self.app, &program_pixi, &env_narzedzia, &platforma, &modele)?;
        let program = pobierz(&spis, "program")
            .map(tekst_pythona)
            .ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "program")))?;
        let tessdata = pobierz(&spis, "env")
            .and_then(|e| pobierz(e, "TESSDATA_PREFIX"))
            .map(tekst_pythona)
            .ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "TESSDATA_PREFIX")))?;
        let (ok, opis) = swiat.tesseract_sprawdz(Path::new(&program), Path::new(&tessdata))?;
        let wersja = pobierz(&spis, "wersja")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        if !ok {
            let male = opis.to_lowercase();
            if windows
                && (opis.contains("4551")
                    || male.contains("kontroli aplikacji")
                    || male.contains("application control"))
            {
                self.uwagi.push(
                    "Tesseract (OCR) zablokowany przez Inteligentną kontrolę aplikacji Windows: Jarvo działa bez \
                     rozpoznawania tekstu ze zdjęć i skanów"
                        .to_owned(),
                );
                self.podlog(
                    &format!("Tesseract {wersja}: zablokowany przez kontrolę aplikacji Windows, pomijam OCR"),
                    log,
                )?;
                return Ok(());
            }
            return Err(BladI::Instalator(format!(
                "Tesseract {wersja} nie działa ({opis}). Zobacz <logi>/instalacja.log i uruchom instalację jeszcze raz."
            )));
        }
        ustaw_w_objekcie(&mut self.narz, "tesseract", spis);
        self.podlog(
            &format!(
                "Tesseract {wersja}: {}, języki: {opis}",
                if zmiana { "zainstalowany" } else { "już jest" }
            ),
            log,
        )?;
        if zmiana {
            self.zmiany.push("tesseract".to_owned());
        }
        Ok(())
    }

    pub fn node_floty(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let nf = swiat
            .node_floty(&self.app)?
            .ok_or_else(|| BladI::Instalator("brak infra/node w kodzie Jarva".to_owned()))?;
        let windows = swiat.windows();
        let npm = self.program_narzedzia("node", "npm", windows)?;
        let Some(npm) = npm else {
            let katalog = pobierz(&self.narz, "node")
                .and_then(|n| pobierz(n, "katalog"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| "katalogu Node.js".to_owned());
            return Err(BladI::Instalator(format!(
                "narzędzia npm floty potrzebują npm z Node.js z manifestu, a w {katalog} go nie ma: usuń ten katalog \
                 i uruchom instalację jeszcze raz"
            )));
        };
        let mut bin_ffmpeg = Vec::new();
        for nazwa in ["ffmpeg", "ffmpeg-macos", "ffprobe-macos"] {
            if let Some(bin) = pobierz(&self.narz, nazwa)
                .and_then(|w| pobierz(w, "bin"))
                .and_then(Value::as_array)
            {
                for b in bin {
                    bin_ffmpeg.push(system::pathlib(Path::new(&tekst_pythona(b)).as_os_str()));
                }
            }
        }
        let (spis, zmiana) = match nf.zainstaluj(&self.u.program, &npm, &self.u.cache, &self.u.stan, &bin_ffmpeg) {
            Ok(w) => w,
            Err(e) if e.jest_przerwaniem() => return Err(e),
            Err(e) if e.czy_blad_node_floty() => {
                let cache = nf.cache_npm()?;
                return Err(BladI::Instalator(format!(
                    "{}\nPrzy błędzie sieci uruchom instalację jeszcze raz: pobrane już paczki zostają w {}.",
                    e.tekst(),
                    tekst_sciezki(&zlacz(&self.u.cache, &cache))
                )));
            }
            Err(e) => return Err(e),
        };
        ustaw_w_objekcie(&mut self.narz, "node-floty", spis.clone());
        let katalog = pobierz(&spis, "katalog").map(tekst_pythona).unwrap_or_default();
        self.podlog(
            &format!(
                "narzędzia npm floty: {} ({katalog})",
                if zmiana { "zainstalowane" } else { "już są" }
            ),
            log,
        )?;
        let dom = swiat.dom()?;
        for (cel, dozwolone) in KATALOGI_HYPERFRAMES {
            let pelna = zlacz(&dom, cel);
            let dozwolone_vec: Vec<String> = dozwolone.iter().map(|s| (*s).to_owned()).collect();
            swiat.zmiany_katalog_przed_zmiana(&self.u, &pelna, &dozwolone_vec)?;
        }
        if zmiana {
            self.zmiany.push("narzędzia npm floty".to_owned());
        }
        Ok(())
    }

    pub fn spis_narzedzi(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let _ = swiat;
        let _ = log;
        let znane = manifest::wczytaj(&self.app)?;
        let biez = srodowisko::narzedzia(&self.u);
        let scalone = scalona_mapa(&biez, &self.narz);
        let mut spis = Map::new();
        if let Some(mapa) = obiekt(&scalone) {
            for (k, v) in mapa {
                let znane_klucz = obiekt(&znane).is_some_and(|m| m.contains_key(k));
                if znane_klucz
                    || k.starts_with("venv-")
                    || k.starts_with("model-")
                    || k == "tesseract"
                    || k == "node-floty"
                {
                    spis.insert(k.clone(), v.clone());
                }
            }
        }
        let tekst = json_instalatora(&Value::Object(spis));
        let cel = zlacz(&self.u.stan, "narzedzia.json");
        if zapisz_jesli_inne(&cel, tekst.as_bytes())? {
            self.zmiany.push("narzedzia.json".to_owned());
        }
        Ok(())
    }

    pub fn wersja_jarva(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let wyglada = self.app.join("jarvo").join("start.py").is_file()
            || (self.app.join("vendor").join("natywne.lock.json").is_file() && swiat.binarka()?.is_some());
        if !wyglada {
            return Err(BladI::Instalator(format!(
                "{} nie wygląda na kod Jarva (brak vendor/natywne.lock.json ani jarvo/start.py)",
                tekst_sciezki(&self.app)
            )));
        }
        let wersja = wersja_aplikacji(&self.app)?;
        ustaw_w_objekcie(&mut self.nowe, "app", Value::String(tekst_sciezki(&self.app)));
        ustaw_w_objekcie(&mut self.nowe, "wersja", Value::String(wersja.clone()));
        let biez = srodowisko::biezace(&self.u);
        let app_biez = pobierz(&biez, "app").filter(|v| prawdziwa(v)).map(tekst_pythona);
        if let Some(app_biez) = app_biez
            && app_biez != tekst_sciezki(&self.app)
        {
            let wersja_biez = tekst_z_or(&biez, "wersja", "?");
            self.podlog(
                &format!(
                    "wersja {wersja}: {} (obok działającej {wersja_biez}; przełączenie po udanych krokach)",
                    tekst_sciezki(&self.app)
                ),
                log,
            )?;
        } else {
            self.podlog(&format!("wersja {wersja}: {}", tekst_sciezki(&self.app)), log)?;
        }
        Ok(())
    }

    pub fn bin_narzedzia(&self, nazwa: &str, windows: bool) -> Result<PathBuf, BladI> {
        let wpis = klucz_wymagany_obj(&self.narz, nazwa)?;
        let katalog = pobierz(wpis, "katalog")
            .map(tekst_pythona)
            .ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "katalog")))?;
        let k = PathBuf::from(&katalog);
        if nazwa == "uv" {
            return Ok(system::pathlib(
                k.join(if windows { "uv.exe" } else { "uv" }).as_os_str(),
            ));
        }
        if windows {
            Ok(system::pathlib(k.join("python.exe").as_os_str()))
        } else {
            Ok(system::pathlib(k.join("bin").join("python3").as_os_str()))
        }
    }

    pub fn program_narzedzia(&self, nazwa: &str, program: &str, windows: bool) -> Result<Option<PathBuf>, BladI> {
        let wpis = match pobierz(&self.narz, nazwa) {
            Some(w) if prawdziwa(w) => w,
            _ => return Ok(None),
        };
        let nazwy: Vec<String> = if windows {
            vec![format!("{program}.exe"), format!("{program}.cmd")]
        } else {
            vec![program.to_owned()]
        };
        if let Some(bin) = pobierz(wpis, "bin").filter(|v| prawdziwa(v)).and_then(Value::as_array) {
            for katalog in bin {
                let katalog = tekst_pythona(katalog);
                for n in &nazwy {
                    let p = system::pathlib(Path::new(&katalog).join(n).as_os_str());
                    if p.is_file() {
                        return Ok(Some(p));
                    }
                }
            }
        }
        Ok(None)
    }

    pub fn git(
        &mut self,
        swiat: &dyn Swiat,
        _log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<PathBuf, BladI> {
        let windows = swiat.windows();
        if obiekt(&self.narz).is_some_and(|m| m.contains_key("git")) {
            if let Some(git) = self.program_narzedzia("git", "git", windows)? {
                return Ok(git);
            }
            let katalog = pobierz(&self.narz, "git")
                .and_then(|g| pobierz(g, "katalog"))
                .map(tekst_pythona)
                .unwrap_or_default();
            return Err(BladI::Instalator(format!(
                "w {katalog} nie ma git.exe (katalog cmd): archiwum Git for Windows jest niepełne. Usuń ten katalog i \
                 uruchom instalację jeszcze raz."
            )));
        }
        let git = swiat.program("git")?;
        let mut ok = false;
        if let Some(git) = &git
            && isabs(git)
        {
            let env = swiat.env()?;
            let env_f: Vec<(String, String)> = env.iter().filter(|(k, _)| srodowisko::przechodzi(k)).cloned().collect();
            let mut bez = || Ok(());
            match uruchom_polecenie_env(&[git.clone(), "--version".to_owned()], 60.0, Some(&env_f), &mut bez) {
                Ok(w) => ok = w.kod == 0,
                Err(e) if e.jest_przerwaniem() => return Err(e),
                Err(_) => ok = false,
            }
        }
        if ok && let Some(git) = git {
            return Ok(system::pathlib(Path::new(&git).as_os_str()));
        }
        let rada = if windows {
            "Zainstaluj Git for Windows (https://git-scm.com/download/win)."
        } else if MACOS {
            "Zainstaluj narzędzia wiersza poleceń Xcode: xcode-select --install."
        } else {
            "Zainstaluj git menedżerem pakietów systemu (np. sudo apt install git)."
        };
        Err(BladI::Instalator(format!(
            "brak działającego programu git (potrzebny do pobrania Hermesa). {rada} Potem uruchom polecenie \
             instalacji ponownie."
        )))
    }

    pub fn hermes(&mut self, swiat: &dyn Swiat, log: &mut dyn FnMut(&str) -> Result<(), BladI>) -> Result<(), BladI> {
        let pin = manifest::hermes(&self.app)?;
        let git = self.git(swiat, log)?;
        let python = self.bin_narzedzia("python313", swiat.windows())?;
        let checkout = swiat.hermes_zainstaluj(&self.u, &pin, &git, &python)?;
        self.checkout = Some(checkout.clone());
        ustaw_w_objekcie(&mut self.nowe, "hermes", Value::String(tekst_sciezki(&checkout)));
        if swiat.binarka()?.is_some() {
            ustaw_w_objekcie(
                &mut self.nowe,
                "hermes_python",
                Value::String(tekst_sciezki(&srodowisko::hermes_python(&checkout))),
            );
        }
        Ok(())
    }

    pub fn checkout(&self) -> Result<PathBuf, BladI> {
        self.checkout
            .clone()
            .ok_or_else(|| BladI::Instalator("brak checkoutu Hermesa (krok „Hermes” się nie wykonał)".to_owned()))
    }

    pub fn front(&mut self, swiat: &dyn Swiat, _log: &mut dyn FnMut(&str) -> Result<(), BladI>) -> Result<(), BladI> {
        let checkout = self.checkout()?;
        if self.web_lokalnie
            && let Some(znacznik) = swiat.hermes_znacznik_web()?
        {
            let p = zlacz(&checkout, &znacznik);
            match fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(BladI::from(Blad::systemu(e, &p))),
            }
        }
        let dist = swiat.hermes_web_dist(&self.u, &checkout)?;
        ustaw_w_objekcie(&mut self.nowe, "web_dist", Value::String(tekst_sciezki(&dist)));
        Ok(())
    }

    pub fn narz(&self, swiat: &dyn Swiat) -> Result<Value, BladI> {
        let _ = swiat;
        Ok(scalona_mapa(&srodowisko::narzedzia(&self.u), &self.narz))
    }

    pub fn env_instalacji(&self, swiat: &dyn Swiat) -> Result<Value, BladI> {
        let env = swiat.env()?;
        let env_val = wartosc_z_par(&env);
        let narz = self.narz(swiat)?;
        let biez = scalona_mapa(&srodowisko::biezace(&self.u), &self.nowe);
        srodowisko::srodowisko(&self.u, &env_val, Some(&biez), Some(&narz), None).map_err(BladI::from)
    }

    pub fn konfiguracja(
        &mut self,
        swiat: &dyn Swiat,
        _log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let checkout = self.checkout()?;
        let env = self.env_instalacji(swiat)?;
        swiat.hermes_konfiguracja(&self.u, &checkout, &env)
    }

    pub fn klucz_api(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let plik = self.u.dane.join(".env");
        let mut tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 10) {
            Ok(t) => t,
            Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e @ Blad::System { .. }) => {
                return Err(BladI::Instalator(format!(
                    "nie czytam {} ({})",
                    tekst_sciezki(&plik),
                    tekst_bledu(&e)
                )));
            }
            Err(e) => return Err(BladI::Rdzen(e)),
        };
        let wartosci = czytaj_env_map(&plik)?;
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let port = port_api(&self.u, Some(&env_map))?.to_string();
        let mut co: Vec<String> = Vec::new();
        if !klucz_api_dobry(wartosci.get("API_SERVER_KEY").map(String::as_str).unwrap_or("")) {
            tekst = ustaw_w_env(&tekst, "API_SERVER_KEY", &token_hex(32)?);
            co.push("klucz API bramy".to_owned());
        }
        if wartosci
            .get("API_SERVER_PORT")
            .map(|s| system::py_strip(s).to_owned())
            .unwrap_or_default()
            != port
        {
            tekst = ustaw_w_env(&tekst, "API_SERVER_PORT", &port);
            co.push(format!("port API {port}"));
        }
        if !co.is_empty() {
            przenosne::zapisz_atomowo(&plik, tekst.as_bytes(), None, 20)?;
            self.zmiany.extend(co.clone());
            self.restart = true;
        }
        if let Err(e) = przenosne::chron(&plik, Some(false)) {
            return Err(BladI::Instalator(format!(
                "nie ograniczę dostępu do {} do właściciela ({})",
                tekst_sciezki(&plik),
                tekst_bledu(&e)
            )));
        }
        let nowy = co.iter().any(|c| c == "klucz API bramy");
        self.podlog(
            &format!(
                "API bramy: http://127.0.0.1:{port} (klucz w {}{})",
                tekst_sciezki(&plik),
                if nowy { ", nowy" } else { "" }
            ),
            log,
        )?;
        Ok(())
    }

    pub fn przelaczenie(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let biez = srodowisko::biezace(&self.u);
        let nowe = scalona_mapa(&biez, &self.nowe);
        if nowe == biez {
            self.podlog(&format!("bez zmian (wersja {})", tekst_z_or(&nowe, "wersja", "?")), log)?;
            self.stale_sciezki(&nowe, swiat, log)?;
            return Ok(());
        }
        if stan_serwisu(&self.u, swiat)?.0.is_some() {
            self.podlog(
                "zatrzymuję serwis poprzedniej wersji (brama kończy trwające tury)…",
                log,
            )?;
            self.zatrzymaj("aktualizacja Jarva", swiat, przerwanie)?;
        }
        if prawdziwa(&biez) {
            przenosne::zapisz_atomowo(
                &self.u.program.join("current.poprzedni.json"),
                json_instalatora(&biez).as_bytes(),
                None,
                20,
            )?;
        }
        przenosne::zapisz_atomowo(
            &self.u.program.join("current.json"),
            json_instalatora(&nowe).as_bytes(),
            None,
            20,
        )?;
        self.zmiany.push("current.json".to_owned());
        self.restart = true;
        let hermes = pobierz(&nowe, "hermes")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let nazwa_hermesa = nazwa_pathlib(Path::new(&hermes));
        self.podlog(
            &format!(
                "current.json: wersja {}, Hermes {nazwa_hermesa}",
                tekst_z_or(&nowe, "wersja", "?")
            ),
            log,
        )?;
        self.stale_sciezki(&nowe, swiat, log)?;
        Ok(())
    }

    pub fn stale_sciezki(
        &mut self,
        biez: &Value,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let narz = self.narz(swiat)?;
        let (zmienione, bledy) = srodowisko::uzgodnij_stale(&self.u, Some(biez), Some(&narz))?;
        for opis in zmienione {
            self.podlog(&format!("stała ścieżka {opis}"), log)?;
        }
        for blad in bledy {
            self.uwagi.push(format!(
                "stała ścieżka {blad}: prompty floty dostaną ścieżki z wersją (do następnej instalacji)"
            ));
        }
        Ok(())
    }

    pub fn zapis_srodowiska(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let _ = log;
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let mut ust: Vec<(String, String)> = Vec::new();
        for k in PORTY_USTAWIEN {
            let wartosc = env_map
                .get(k)
                .map(|s| system::py_strip(s).to_owned())
                .unwrap_or_default();
            if !wartosc.is_empty() {
                ust.push((k.to_owned(), wartosc));
            }
        }
        ust.extend(self.profil.ustawienia());
        let cel = zlacz(&self.u.stan, "ustawienia.json");
        if (!ust.is_empty() || cel.is_file())
            && zapisz_jesli_inne(&cel, json_instalatora(&wartosc_z_par(&ust)).as_bytes())?
        {
            self.zmiany.push("ustawienia.json".to_owned());
            self.restart = true;
        }
        let cel = zlacz(&self.u.stan, "srodowisko.json");
        let przed = if cel.is_file() {
            przenosne::czytaj(&cel, 20)?
        } else {
            Vec::new()
        };
        let narz = self.narz(swiat)?;
        let env_s = srodowisko::srodowisko(&self.u, &wartosc_z_par(&ust), None, Some(&narz), None)?;
        srodowisko::zapisz(&self.u, &env_s, Some(&narz), None)?;
        let po = przenosne::czytaj(&cel, 20)?;
        if po != przed {
            self.zmiany.push("srodowisko.json".to_owned());
            self.restart = true;
        }
        Ok(())
    }

    pub fn programy_floty(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let narz = self.narz(swiat)?;
        let venv = pobierz(&narz, "venv-narzedzia");
        let mut python = if venv.and_then(obiekt).is_some()
            && let Some(venv) = venv
            && let Some(Value::String(py)) = pobierz(venv, "python")
            && !py.is_empty()
        {
            Some(system::pathlib(Path::new(py).as_os_str()))
        } else {
            None
        };
        if python.is_none()
            && self.profil.lekka
            && !swiat.windows()
            && obiekt(&self.narz).is_some_and(|m| m.contains_key("python313"))
        {
            python = Some(self.bin_narzedzia("python313", swiat.windows())?);
            self.podlog(
                "lekka instalacja bez venvu narzędzi: programy floty na Pythonie 3.13 Jarva (lektor i mowa: jarvo \
                 dodatki lektor, jarvo dodatki narzędzia)",
                log,
            )?;
        }
        let mut zmiany: Vec<String> = Vec::new();
        if let Some(python) = &python {
            let tess = pobierz(&narz, "tesseract")
                .and_then(|t| pobierz(t, "program"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .map(|p| system::pathlib(Path::new(&p).as_os_str()));
            let uv = if obiekt(&self.narz).is_some_and(|m| m.contains_key("uv")) {
                Some(self.bin_narzedzia("uv", swiat.windows())?)
            } else {
                None
            };
            zmiany = swiat.bin_floty_przygotuj(&self.u, python, uv.as_deref(), tess.as_deref())?;
        } else {
            self.podlog("ta wersja nie ma venvu narzędzi: programy floty pominięte", log)?;
        }
        zmiany.extend(self.manimgx(swiat)?);
        let bin = self.u.bin_floty();
        for nazwa in ["agent-browser.exe", "agent-browser"] {
            let stary = bin.join(nazwa);
            if stary.is_file() {
                przenosne::usun_plik(&stary).map_err(|e| BladI::from(Blad::systemu(e, &stary)))?;
                zmiany.push(format!("-{nazwa}"));
            }
        }
        self.podlog(
            &format!(
                "programy floty w {}: {}",
                tekst_sciezki(&bin),
                if zmiany.is_empty() { "bez zmian" } else { "zapisane" }
            ),
            log,
        )?;
        if !zmiany.is_empty() {
            self.zmiany.push("programy floty".to_owned());
        }
        Ok(())
    }

    pub fn manimgx(&self, swiat: &dyn Swiat) -> Result<Vec<String>, BladI> {
        if !obiekt(&self.narz).is_some_and(|m| m.contains_key("python313")) {
            return Ok(Vec::new());
        }
        let python = self.bin_narzedzia("python313", swiat.windows())?;
        swiat.manimgx_zainstaluj(&self.app, &self.u.bin_floty(), &python)
    }

    pub fn flota(&mut self, swiat: &dyn Swiat, log: &mut dyn FnMut(&str) -> Result<(), BladI>) -> Result<(), BladI> {
        let env_par = swiat.env()?;
        let env_val = wartosc_z_par(&env_par);
        let narz = self.narz(swiat)?;
        let env = srodowisko::srodowisko(&self.u, &env_val, None, Some(&narz), None).map_err(BladI::from)?;
        let wynik = swiat.flota_zainstaluj(&self.u, &env, &self.profil.bez_zrodel)?;
        let wynik = if obiekt(&wynik).is_some() {
            wynik
        } else {
            Value::Object(Map::new())
        };
        let agenci = lista_napisow(pobierz(&wynik, "agenci"));
        let zmiany = lista_napisow(pobierz(&wynik, "zmiany"));
        let zmiany_tekst = if zmiany.is_empty() {
            "bez zmian".to_owned()
        } else {
            let pierwsze: Vec<String> = zmiany.iter().take(6).cloned().collect();
            format!(
                "zmiany: {}{}",
                pierwsze.join(", "),
                if zmiany.len() > 6 { "…" } else { "" }
            )
        };
        self.podlog(
            &format!(
                "flota: {} agentów ({}); {zmiany_tekst}",
                agenci.len(),
                agenci.join(", ")
            ),
            log,
        )?;
        for ostrzezenie in lista_napisow(pobierz(&wynik, "ostrzezenia")) {
            self.uwagi.push(format!("flota: {ostrzezenie}"));
        }
        if !zmiany.is_empty() {
            self.zmiany.push("flota".to_owned());
        }
        self.wynik_floty = Some(wynik);
        Ok(())
    }

    pub fn uslugi_floty(&self, swiat: &dyn Swiat) -> Result<Vec<String>, BladI> {
        let Some(wynik) = &self.wynik_floty else {
            return Ok(Vec::new());
        };
        if !prawdziwa(wynik) {
            return Ok(Vec::new());
        }
        match swiat.flota_uslugi_do_restartu(wynik) {
            Ok(v) => Ok(v),
            Err(e) if e.czy_import_error() => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    pub fn polecenie(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let windows = swiat.windows();
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let korzen = argumenty_korzenia(&self.u, Some(&env_map))?;
        if let Some(binarka) = swiat.binarka()? {
            if windows {
                let krotki = sciezki::krotka_sciezka(&binarka).unwrap_or(binarka);
                let tresc = tresc_jarvo_bin_cmd(&krotki, &korzen)?;
                let katalog = self.u.root.join("bin");
                self.polecenie_windows_z_tresca(&katalog, tresc, swiat, log)
            } else {
                let tresc = tresc_jarvo_bin_sh(&binarka, &korzen);
                let dom = swiat.dom()?;
                self.polecenie_posix_z_tresca(&dom, tresc.as_bytes(), swiat, log)
            }
        } else {
            let python = python_jarva(&self.u, true, windows, swiat)?;
            let start = self.app.join("jarvo").join("start.py");
            if windows {
                let krotki_py = sciezki::krotka_sciezka(&python).unwrap_or_else(|| python.clone());
                let krotki_start = sciezki::krotka_sciezka(&start).unwrap_or_else(|| start.clone());
                let katalog = self.u.root.join("bin");
                self.polecenie_windows(&katalog, &krotki_py, &krotki_start, &korzen, swiat, log)
            } else {
                let dom = swiat.dom()?;
                self.polecenie_posix(&dom, &python, &start, &korzen, swiat, log)
            }
        }
    }

    pub fn polecenie_windows(
        &mut self,
        katalog: &Path,
        python: &Path,
        start: &Path,
        korzen: &[String],
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let tresc = tresc_jarvo_cmd(python, start, korzen)?;
        self.polecenie_windows_z_tresca(katalog, tresc, swiat, log)
    }

    fn polecenie_windows_z_tresca(
        &mut self,
        katalog: &Path,
        tresc: Vec<u8>,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let cel = katalog.join("jarvo.cmd");
        self.cel_polecenia = Some(cel.clone());
        if swiat.zmiany_zapisz_plik(&self.u, &cel, &tresc, None)? {
            self.zmiany.push(tekst_sciezki(&cel));
        }
        self.podlog(&format!("polecenie: {}", tekst_sciezki(&cel)), log)?;
        if self.bez_path {
            self.podlog(
                "PATH użytkownika bez zmian (--bez-path): polecenie uruchomisz pełną ścieżką",
                log,
            )?;
            return Ok(());
        }
        if swiat.zmiany_dodaj_do_path(&self.u, katalog)? {
            self.zmiany.push("PATH użytkownika".to_owned());
            self.podlog(
                &format!(
                    "PATH użytkownika: dopisany {} (nowe okna terminala go widzą)",
                    tekst_sciezki(katalog)
                ),
                log,
            )?;
        }
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let aliasy = katalog_aliasow(&env_map, swiat.windows())?;
        if let Some(aliasy) = &aliasy {
            let alias_cel = aliasy.join("jarvo.cmd");
            if swiat.zmiany_zapisz_plik(&self.u, &alias_cel, &tresc, None)? {
                self.zmiany.push(tekst_sciezki(&alias_cel));
                self.podlog(
                    &format!(
                        "polecenie także w {} (działa od razu w otwartych oknach terminala)",
                        tekst_sciezki(aliasy)
                    ),
                    log,
                )?;
            }
        }
        let path = env_map.get("PATH").cloned().unwrap_or_default();
        let inne = system::ktory(OsStr::new("jarvo"), Some(OsStr::new(&path)));
        let mut nasze = HashSet::new();
        let k_real = system::realpath(katalog.as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        nasze.insert(klucz(&system::pathlib(k_real.as_os_str()))?);
        if let Some(aliasy) = &aliasy {
            let a_real = system::realpath(aliasy.as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
            nasze.insert(klucz(&system::pathlib(a_real.as_os_str()))?);
        }
        if let Some(inne) = inne {
            let inne_tekst = inne.to_string_lossy().into_owned();
            let real = system::realpath(inne.as_os_str()).map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
            let rodzic = real.parent().map(Path::to_path_buf).unwrap_or_default();
            if !nasze.contains(&klucz(&rodzic)?) {
                self.uwagi.push(format!(
                    "w PATH wcześniej jest inne polecenie jarvo ({inne_tekst}); to uruchomisz pełną ścieżką {}",
                    tekst_sciezki(&cel)
                ));
            }
        }
        Ok(())
    }

    pub fn polecenie_posix(
        &mut self,
        dom: &Path,
        python: &Path,
        start: &Path,
        korzen: &[String],
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let tresc = tresc_jarvo_sh(python, start, korzen);
        self.polecenie_posix_z_tresca(dom, tresc.as_bytes(), swiat, log)
    }

    fn polecenie_posix_z_tresca(
        &mut self,
        dom: &Path,
        tresc: &[u8],
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let mut cel = zlacz_wiele(dom, &[".local", "bin", "jarvo"]);
        let jest_linkiem = fs::symlink_metadata(&cel).is_ok_and(|m| m.file_type().is_symlink());
        if !self.bez_path && (jest_linkiem || (cel.is_file() && !czytaj_tekst_replace(&cel)?.contains(ZNACZNIK))) {
            self.uwagi.push(format!(
                "{} należy do innej instalacji Jarvo i zostaje; polecenie tej: {}",
                tekst_sciezki(&cel),
                tekst_sciezki(&self.u.root.join("bin").join("jarvo"))
            ));
            self.bez_path = true;
        }
        if !self.bez_path && cel.is_file() {
            let mut stary = korzen_polecenia(&czytaj_tekst_replace(&cel)?);
            if stary.is_none() {
                let env_bez: HashMap<String, OsString> = env_map
                    .iter()
                    .filter(|(k, _)| k.as_str() != "JARVO_ROOT")
                    .map(|(k, v)| (k.clone(), OsString::from(v)))
                    .collect();
                let uklad_dom = sciezki::uklad(&env_bez)?;
                stary = Some(tekst_sciezki(&uklad_dom.root));
            }
            let stary = stary.unwrap_or_default();
            if klucz_str(&stary)? != klucz(&self.u.root)? {
                self.uwagi.push(format!(
                    "{} uruchamia inną instalację Jarva ({stary}); polecenie tej: {}",
                    tekst_sciezki(&cel),
                    tekst_sciezki(&self.u.root.join("bin").join("jarvo"))
                ));
                self.bez_path = true;
            }
        }
        if self.bez_path {
            cel = self.u.root.join("bin").join("jarvo");
        }
        self.cel_polecenia = Some(cel.clone());
        if swiat.zmiany_zapisz_plik(&self.u, &cel, tresc, Some(0o755))? {
            self.zmiany.push(tekst_sciezki(&cel));
        }
        self.podlog(&format!("polecenie: {}", tekst_sciezki(&cel)), log)?;
        let sep = if swiat.windows() { ';' } else { ':' };
        let path = env_map.get("PATH").cloned().unwrap_or_default();
        let rodzic = rodzic_pathlib(&cel);
        if self.bez_path || path.split(sep).any(|p| p == tekst_sciezki(&rodzic)) {
            return Ok(());
        }
        let rc = plik_rc(dom, env_map.get("SHELL").map(String::as_str).unwrap_or(""), MACOS);
        let tekst = if rc.is_file() {
            czytaj_tekst_replace(&rc)?
        } else {
            String::new()
        };
        let sam_doklada = tekst.contains("$HOME/.local/bin")
            || tekst.contains("${HOME}/.local/bin")
            || tekst.contains("~/.local/bin")
            || tekst.contains(&tekst_sciezki(&rodzic));
        if !tekst.contains("# >>> jarvo >>>") && sam_doklada {
            self.podlog(
                &format!(
                    "PATH: {} dokłada {} sam; polecenie zadziała {}",
                    tekst_sciezki(&rc),
                    tekst_sciezki(&rodzic),
                    kiedy_dziala_path(swiat.windows(), MACOS)
                ),
                log,
            )?;
            return Ok(());
        }
        if swiat.zmiany_dodaj_blok_rc(&self.u, &rc, PATH_RC)? {
            self.zmiany.push(tekst_sciezki(&rc));
        }
        self.podlog(
            &format!(
                "PATH: blok jarvo w {} (zadziała {})",
                tekst_sciezki(&rc),
                kiedy_dziala_path(swiat.windows(), MACOS)
            ),
            log,
        )?;
        Ok(())
    }

    pub fn wlacz_autostart(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let argv = polecenie_jarva(&self.u, &["serwis".to_owned()], false, Some(&env_map), swiat)?;
        let wynik = swiat.autostart_wlacz(&self.u, &argv, false, true, &env)?;
        let wynik = match wynik {
            WynikAutostartu::Wynik(v) => v,
            WynikAutostartu::Blad(tekst) => {
                return self.blad_autostartu(&tekst, swiat, log);
            }
        };
        let wynik = if obiekt(&wynik).is_some() {
            wynik
        } else {
            Value::Object(Map::new())
        };
        if bool_z_or(&wynik, "zmieniony", false)
            && pobierz(&wynik, "mechanizm").and_then(Value::as_str) == Some("launchagent")
            && let Err(e) = self.przeladuj_agenta(&argv, swiat, log, przerwanie)
        {
            if let BladI::Autostart(tekst) = e {
                return self.blad_autostartu(&tekst, swiat, log);
            }
            return Err(e);
        }
        self.autostart_dziala = Some(
            pobierz(&wynik, "mechanizm")
                .and_then(Value::as_str)
                .is_some_and(|m| MECHANIZMY_STARTU.contains(&m)),
        );
        if bool_z_or(&wynik, "zmieniony", false) {
            self.autostart_zmieniony = true;
            self.zmiany.push("autostart".to_owned());
        }
        Ok(())
    }

    fn blad_autostartu(
        &mut self,
        tekst: &str,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    ) -> Result<(), BladI> {
        let skrot: String = tekst.chars().take(300).collect();
        self.autostart_dziala = Some(false);
        self.podlog(&format!("autostart nie włączony: {skrot}"), log)?;
        let rada = rada_autostartu(self.start, swiat.windows(), MACOS);
        self.uwagi.push(format!("autostart nie działa ({skrot}). {rada}"));
        Ok(())
    }

    pub fn przeladuj_agenta(
        &mut self,
        argv: &[String],
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        if stan_serwisu(&self.u, swiat)?.0.is_some() {
            self.podlog(
                "nowa definicja LaunchAgenta: zatrzymuję serwis, żeby launchd wczytał ją od nowa",
                log,
            )?;
            self.zatrzymaj("nowa definicja autostartu", swiat, przerwanie)?;
        }
        let env = swiat.env()?;
        swiat.autostart_wylacz(&self.u, &env)?;
        match swiat.autostart_wlacz(&self.u, argv, false, false, &env)? {
            WynikAutostartu::Wynik(_) => Ok(()),
            WynikAutostartu::Blad(tekst) => Err(BladI::Autostart(tekst)),
        }
    }

    pub fn serwis(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let mut stan = stan_serwisu(&self.u, swiat)?.0;
        if stan.is_some() && (self.restart || self.autostart_zmieniony) {
            self.podlog(
                "serwis działa ze starą wersją, ustawieniami albo poleceniem autostartu: uruchamiam go od nowa",
                log,
            )?;
            self.zatrzymaj("aktualizacja Jarva", swiat, przerwanie)?;
            stan = None;
        }
        if let Some(stan) = stan {
            zdejmij_zatrzymanie(&self.u, swiat)?;
            let uslugi = self.uslugi_floty(swiat)?;
            if uslugi.is_empty() {
                self.podlog("serwis działa", log)?;
            } else {
                self.restart_uslug(&stan, &uslugi, swiat, log, przerwanie)?;
            }
            return Ok(());
        }
        let sposob = uruchom_serwis(
            &self.u,
            swiat,
            log,
            Some(self.autostart_dziala.unwrap_or(false)),
            przerwanie,
        )?;
        self.oznaczone = false;
        self.panel_po_flocie = self.wynik_floty.is_some();
        self.podlog(&format!("serwis uruchomiony {sposob}"), log)?;
        Ok(())
    }

    pub fn restart_uslug(
        &mut self,
        stan: &Value,
        uslugi: &[String],
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let przed: Vec<(String, Option<Value>)> = uslugi
            .iter()
            .map(|n| {
                let us = usluga_nadzorcy(Some(stan), n);
                (n.clone(), pobierz(&us, "pid").cloned())
            })
            .collect();
        if uslugi.iter().any(|n| n == "brama") {
            self.czekaj_na_tury(swiat, log, przerwanie)?;
        }
        self.podlog(
            &format!("flota się zmieniła: restart {} przez nadzorcę", uslugi.join(" i ")),
            log,
        )?;
        for nazwa in uslugi {
            swiat.nadzorca_restart(&self.u, nazwa)?;
        }
        let koniec = swiat.zegar_ot()? + CZAS_PANELU;
        loop {
            if let Err(e) = przerwanie() {
                return Err(if e.kind() == io::ErrorKind::Interrupted {
                    BladI::Obcy
                } else {
                    BladI::from(Blad::bez_sciezki(e))
                });
            }
            let (teraz, _) = stan_serwisu(&self.u, swiat)?;
            let gotowe: Vec<String> = uslugi
                .iter()
                .filter(|n| {
                    let Some(t) = &teraz else {
                        return false;
                    };
                    let us = usluga_nadzorcy(Some(t), n);
                    let gotowa = pobierz(&us, "gotowa") == Some(&Value::Bool(true));
                    let pid = pobierz(&us, "pid");
                    let przed_pid = przed.iter().find(|(k, _)| k == *n).and_then(|(_, v)| v.as_ref());
                    gotowa && pid.is_some_and(|v| v != &Value::Null) && pid != przed_pid
                })
                .cloned()
                .collect();
            if gotowe.len() == uslugi.len() {
                break;
            }
            if swiat.zegar_ot()? >= koniec {
                let mut brakujace: Vec<String> = uslugi.iter().filter(|n| !gotowe.contains(n)).cloned().collect();
                brakujace.sort();
                brakujace.dedup();
                self.uwagi.push(format!(
                    "po restarcie {} nie zgłosiły gotowości w {} s: sprawdź `jarvo status` i `jarvo logs`",
                    brakujace.join(" i "),
                    CZAS_PANELU as i64
                ));
                return Ok(());
            }
            swiat.czekaj_ot(1.0)?;
        }
        self.panel_po_flocie = uslugi.iter().any(|n| n == "panel");
        self.podlog(&format!("po restarcie gotowe: {}", uslugi.join(", ")), log)?;
        Ok(())
    }

    pub fn czekaj_na_tury(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let env = swiat.env()?;
        let env_map = mapa_z_par(&env);
        let wlasna = if env_map.get("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
            1
        } else {
            0
        };
        let koniec = swiat.zegar_ot()? + CZAS_TUR;
        let mut zglosil = false;
        loop {
            if let Err(e) = przerwanie() {
                return Err(if e.kind() == io::ErrorKind::Interrupted {
                    BladI::Obcy
                } else {
                    BladI::from(Blad::bez_sciezki(e))
                });
            }
            let n = swiat.aktywne_tury(&self.u)? - wlasna;
            if n <= 0 {
                break;
            }
            let minuty = (CZAS_TUR / 60.0).floor() as i64;
            if !zglosil {
                self.podlog(
                    &format!(
                        "brama ma {n} odpowiedź w toku: czekam na jej koniec przed restartem (najdłużej {minuty} min)"
                    ),
                    log,
                )?;
                zglosil = true;
            }
            if swiat.zegar_ot()? >= koniec {
                self.uwagi.push(format!(
                    "restart bramy przerwał {n} odpowiedź w toku po {minuty} min czekania (brama wznowi ją po \
                     starcie)"
                ));
                return Ok(());
            }
            swiat.czekaj_ot(5.0)?;
        }
        if zglosil {
            self.podlog("odpowiedzi skończone: restartuję", log)?;
        }
        Ok(())
    }

    pub fn panel(
        &mut self,
        swiat: &dyn Swiat,
        log: &mut dyn FnMut(&str) -> Result<(), BladI>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladI> {
        let adres = czekaj_na_panel(&self.u, swiat, log, CZAS_PANELU, przerwanie)?;
        self.podlog(&format!("panel Jarva odpowiada: {adres}"), log)?;
        let odcisk = self
            .wynik_floty
            .as_ref()
            .and_then(|v| pobierz(v, "odcisk_panelu"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona);
        if self.panel_po_flocie
            && let Some(odcisk) = odcisk
        {
            swiat.flota_potwierdz_restart_panelu(&self.u, &odcisk)?;
        }
        Ok(())
    }
}
