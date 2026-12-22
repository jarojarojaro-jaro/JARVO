//! Błędy rdzenia. Każdy wariant odpowiada wyjątkowi, który rzucał moduł w Pythonie; wiązanie `jarvo-py` tłumaczy
//! je z powrotem na te same klasy, z tymi samymi argumentami (errno, opis, ścieżki), więc komunikaty się zgadzają.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::system;

/// Rodzaj wyjątku z komunikatem modułu (nazwa klasy Pythona w opisie wariantu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rodzaj {
    Kanalu,
    Przepelnienie,
    ZeroDzielenie,
    Przekroczenie,
    Odmowa,
    Nagraj,
    Lista,
    LowcaBlokada,
    Polaczenie,
    Blokada,
    Kodowanie,
    Pakiet,
    SqliteZajety,
    SqliteDane,
    SqliteWewnetrzny,
    SqliteInterfejs,
    SqlitePamiec,
    Nieznana,
    SqliteProgramowanie,
    Runtime,
    NodeFloty,
    SystemExit,
    Sqlite,
    SqliteBaza,
    SqliteIntegralnosc,
    WyjscieKod,
    Timeout,
    Flota,
    Nadzorca,
    NadzorcaJuzDziala,
    NadzorcaNieDziala,
    NadzorcaZatrzymany,
    Aktualizacja,
    Autostart,
    Programy,
    Model,
    Python,
    LokalnyInstalator,
    Sieci,
    Indeks,
    /// `OSError` z komunikatem.
    System,
    /// `FileNotFoundError` z komunikatem.
    BrakPliku,
    /// `FileExistsError` z komunikatem.
    PlikIstnieje,
    /// `BlockingIOError` z komunikatem (zajęty zamek na Windows).
    Zajety,
    /// `AssertionError`: stan, do którego kod nie miał dojść.
    Nieosiagalne,
    /// `RuntimeError`: nie da się ustalić katalogu domowego (`Path.home`, `Path.expanduser`).
    BrakDomu,
    /// `ValueError` z komunikatem.
    ZlaWartosc,
    /// `KeyError`; komunikat to brakujący klucz.
    BrakKlucza,
    /// `TypeError` z komunikatem.
    ZlyTyp,
    /// `AttributeError` z komunikatem.
    BrakAtrybutu,
    /// `sciezki.BladUkladu`: nie da się ustalić katalogów.
    Uklad,
    /// `manifest.BrakNarzedzia`: narzędzia albo pliku platformy nie ma w manifeście.
    BrakNarzedzia,
    /// `venvy.BladVenvu`: venv się nie zbudował.
    Venv,
    /// `pobieracz.BladPobierania`: pobranie albo rozpakowanie się nie udało.
    Pobieranie,
    /// `zipfile.BadZipFile`: złe archiwum zip.
    BadZip,
    /// `tarfile.ReadError`: złe archiwum tar albo błąd kompresji.
    Tar,
    /// `tesseract.BladTesseracta`: Tesseract się nie zainstalował (komunikat po polsku).
    Tesseract,
    /// `hermes.BladHermesa`: błąd instalacji, konfiguracji lub uruchomienia programu przez Hermes, venvy lub Tesseract.
    Hermes,
    /// `ProjectError` edytora HQ (`edytor.py`, `jarvo skrypt projekt`).
    Projekt,
    /// `SystemExit` z komunikatem (skrypty Wideografa kończą się nim po błędzie danych).
    Wyjscie,
    /// `KeyboardInterrupt` (przerwanie pracy).
    Przerwanie,
}

impl Rodzaj {
    /// Nazwa wyjątku w komunikatach diagnostycznych polecenia Jarva.
    pub fn nazwa(self) -> &'static str {
        match self {
            Self::ZeroDzielenie => "ZeroDivisionError",
            Self::Przekroczenie => "OverflowError",
            Self::Odmowa => "Odmowa",
            Self::Nagraj | Self::Lista | Self::Pakiet => "Blad",
            Self::LowcaBlokada | Self::Blokada => "Blokada",
            Self::Polaczenie => "ConnectionError",
            Self::Kodowanie => "LookupError",
            Self::SqliteDane => "DataError",
            Self::SqliteWewnetrzny => "InternalError",
            Self::SqliteInterfejs => "InterfaceError",
            Self::SqlitePamiec => "MemoryError",
            Self::Nieznana => "Nieznana",
            Self::SqliteProgramowanie => "ProgrammingError",
            Self::NodeFloty => "BladNodeFloty",
            Self::SystemExit | Self::WyjscieKod => "SystemExit",
            Self::Sqlite | Self::SqliteZajety => "OperationalError",
            Self::SqliteBaza => "DatabaseError",
            Self::SqliteIntegralnosc => "IntegrityError",
            Self::Kanalu => "BladKanalu",
            Self::Przepelnienie => "OverflowError",
            Self::Timeout => "TimeoutExpired",
            Self::System => "OSError",
            Self::BrakPliku => "FileNotFoundError",
            Self::PlikIstnieje => "FileExistsError",
            Self::Zajety => "BlockingIOError",
            Self::Nieosiagalne => "AssertionError",
            Self::BrakDomu | Self::Python | Self::Runtime => "RuntimeError",
            Self::ZlaWartosc => "ValueError",
            Self::BrakKlucza => "KeyError",
            Self::ZlyTyp => "TypeError",
            Self::BrakAtrybutu => "AttributeError",
            Self::Indeks => "IndexError",
            Self::Uklad => "BladUkladu",
            Self::BrakNarzedzia => "BrakNarzedzia",
            Self::Venv => "BladVenvu",
            Self::Pobieranie => "BladPobierania",
            Self::BadZip => "BadZipFile",
            Self::Tar => "ReadError",
            Self::Tesseract => "BladTesseracta",
            Self::Hermes => "BladHermesa",
            Self::Aktualizacja => "BladAktualizacji",
            Self::Flota => "BladFloty",
            Self::Autostart => "BladAutostartu",
            Self::Programy => "BladProgramow",
            Self::Model => "BladModelu",
            Self::LokalnyInstalator => "BladInstalacjiLokalnej",
            Self::Sieci => "BladSieci",
            Self::Nadzorca => "BladNadzorcy",
            Self::NadzorcaJuzDziala => "NadzorcaJuzDziala",
            Self::NadzorcaNieDziala => "NadzorcaNieDziala",
            Self::NadzorcaZatrzymany => "NadzorcaZatrzymany",
            Self::Projekt => "ProjectError",
            Self::Wyjscie => "SystemExit",
            Self::Przerwanie => "KeyboardInterrupt",
        }
    }
}

/// Błąd operacji rdzenia.
#[derive(Debug)]
pub enum Blad {
    /// Błąd systemu (`OSError` z errno albo kodem Windows); podklasę (`FileNotFoundError`, `PermissionError`…)
    /// wybiera ten kod, jak w Pythonie. Ścieżki jak `filename` i `filename2` wyjątku.
    System {
        zrodlo: io::Error,
        sciezka: Option<PathBuf>,
        sciezka2: Option<PathBuf>,
    },
    /// Wyjątek z komunikatem modułu.
    Komunikat { rodzaj: Rodzaj, tekst: String },
    /// `UnicodeDecodeError` dekodera `utf-8`: bajty podane dekoderowi, zakres złych bajtów i powód jak w Pythonie.
    Utf8 {
        bajty: Vec<u8>,
        start: usize,
        koniec: usize,
        powod: &'static str,
    },
    /// `json.JSONDecodeError`: komunikat parsera, dokument i pozycja (znak) błędu.
    Json {
        komunikat: String,
        dokument: String,
        pozycja: usize,
    },
}

impl Blad {
    /// Błąd systemu przy operacji na jednej ścieżce.
    pub fn systemu(zrodlo: io::Error, sciezka: &Path) -> Self {
        Blad::System {
            zrodlo,
            sciezka: Some(sciezka.to_path_buf()),
            sciezka2: None,
        }
    }

    /// Błąd systemu przy operacji na dwóch ścieżkach (zmiana nazwy, dowiązanie).
    pub fn systemu2(zrodlo: io::Error, sciezka: &Path, sciezka2: &Path) -> Self {
        Blad::System {
            zrodlo,
            sciezka: Some(sciezka.to_path_buf()),
            sciezka2: Some(sciezka2.to_path_buf()),
        }
    }

    /// Błąd systemu bez ścieżki (zapis, synchronizacja deskryptora).
    pub fn bez_sciezki(zrodlo: io::Error) -> Self {
        Blad::System {
            zrodlo,
            sciezka: None,
            sciezka2: None,
        }
    }

    /// Wyjątek z komunikatem.
    pub fn komunikat(rodzaj: Rodzaj, tekst: impl Into<String>) -> Self {
        Blad::Komunikat {
            rodzaj,
            tekst: tekst.into(),
        }
    }

    /// Błąd dekodowania UTF-8 jak `bytes.decode("utf-8")` w Pythonie (zakres i powód tego samego dekodera).
    pub fn utf8(bajty: &[u8], blad: std::str::Utf8Error) -> Self {
        let start = blad.valid_up_to();
        let (koniec, powod) = match blad.error_len() {
            None => (bajty.len(), "unexpected end of data"),
            Some(ile) if (0xC2..=0xF4).contains(&bajty[start]) => (start + ile, "invalid continuation byte"),
            Some(ile) => (start + ile, "invalid start byte"),
        };
        Blad::Utf8 {
            bajty: bajty.to_vec(),
            start,
            koniec,
            powod,
        }
    }

    /// Błąd systemu, z którego powstał wariant `System`.
    pub fn zrodlo_systemu(&self) -> Option<&io::Error> {
        match self {
            Blad::System { zrodlo, .. } => Some(zrodlo),
            _ => None,
        }
    }
}

impl fmt::Display for Blad {
    /// Tekst jak `str(wyjątek)` w Pythonie (bez nazwy klasy).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Blad::System {
                zrodlo,
                sciezka,
                sciezka2,
            } => {
                match zrodlo.raw_os_error() {
                    Some(kod) if cfg!(windows) => write!(f, "[WinError {kod}] {}", system::opis_bledu(kod))?,
                    Some(kod) => write!(f, "[Errno {kod}] {}", system::opis_bledu(kod))?,
                    None => return write!(f, "{zrodlo}"),
                }
                if let Some(s) = sciezka {
                    write!(f, ": {}", system::repr_napisu(&s.as_os_str().to_string_lossy()))?;
                }
                if let Some(s) = sciezka2 {
                    write!(f, " -> {}", system::repr_napisu(&s.as_os_str().to_string_lossy()))?;
                }
                Ok(())
            }
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                tekst,
            } => f.write_str(&system::repr_napisu(tekst)),
            Blad::Komunikat { tekst, .. } => f.write_str(tekst),
            Blad::Utf8 {
                bajty,
                start,
                koniec,
                powod,
            } => {
                if koniec - start == 1 {
                    write!(
                        f,
                        "'utf-8' codec can't decode byte 0x{:02x} in position {start}: {powod}",
                        bajty[*start]
                    )
                } else {
                    write!(
                        f,
                        "'utf-8' codec can't decode bytes in position {start}-{}: {powod}",
                        koniec - 1
                    )
                }
            }
            Blad::Json {
                komunikat,
                dokument,
                pozycja,
            } => {
                let przed: String = dokument.chars().take(*pozycja).collect();
                let wiersz = przed.matches('\n').count() + 1;
                let kolumna = przed.chars().rev().take_while(|&z| z != '\n').count() + 1;
                write!(f, "{komunikat}: line {wiersz} column {kolumna} (char {pozycja})")
            }
        }
    }
}

impl std::error::Error for Blad {}

#[cfg(test)]
mod testy {
    use super::*;

    fn utf8(bajty: &[u8]) -> Blad {
        Blad::utf8(bajty, std::str::from_utf8(bajty).unwrap_err())
    }

    #[test]
    fn utf8_jak_dekoder_pythona() {
        // b"ab\xff".decode() -> invalid start byte w pozycji 2
        let b = utf8(b"ab\xff");
        assert_eq!(
            b.to_string(),
            "'utf-8' codec can't decode byte 0xff in position 2: invalid start byte"
        );
        // b"\xe2\x82(".decode() -> bajty 0-1, invalid continuation byte
        let b = utf8(b"\xe2\x82(");
        assert_eq!(
            b.to_string(),
            "'utf-8' codec can't decode bytes in position 0-1: invalid continuation byte"
        );
        // b"a\xe2\x82".decode() -> unexpected end of data
        let b = utf8(b"a\xe2\x82");
        assert_eq!(
            b.to_string(),
            "'utf-8' codec can't decode bytes in position 1-2: unexpected end of data"
        );
        // zakodowany surogat: Python mówi invalid continuation byte w pozycji 0
        let b = utf8(b"\xed\xa0\x80");
        assert_eq!(
            b.to_string(),
            "'utf-8' codec can't decode byte 0xed in position 0: invalid continuation byte"
        );
    }

    #[test]
    fn blad_systemu_jak_str_oserror() {
        let brak = || io::Error::from_raw_os_error(2);
        let opis = system::opis_bledu(2);
        let przedrostek = if cfg!(windows) { "[WinError 2]" } else { "[Errno 2]" };
        let b = Blad::systemu(brak(), Path::new("/a"));
        assert_eq!(b.to_string(), format!("{przedrostek} {opis}: '/a'"));
        assert_eq!(b.zrodlo_systemu().map(io::Error::kind), Some(io::ErrorKind::NotFound));
        let b = Blad::systemu2(brak(), Path::new("/a"), Path::new("/b"));
        assert_eq!(b.to_string(), format!("{przedrostek} {opis}: '/a' -> '/b'"));
        assert_eq!(Blad::bez_sciezki(brak()).to_string(), format!("{przedrostek} {opis}"));
        assert!(Blad::komunikat(Rodzaj::ZlaWartosc, "x").zrodlo_systemu().is_none());
    }

    #[test]
    fn komunikat_klucza_jak_key_error() {
        let b = Blad::komunikat(Rodzaj::BrakKlucza, "hermes");
        assert_eq!(b.to_string(), "'hermes'");
    }

    #[test]
    fn blad_json_z_wierszem_i_kolumna() {
        let b = Blad::Json {
            komunikat: "Expecting value".into(),
            dokument: "{\n  x".into(),
            pozycja: 4,
        };
        assert_eq!(b.to_string(), "Expecting value: line 2 column 3 (char 4)");
    }
}
