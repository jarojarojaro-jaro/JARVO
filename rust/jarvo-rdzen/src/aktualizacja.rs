//! Aktualizacja Jarva natywnie: `jarvo update` i pomocnik aktualizacji dla panelu (docs/NATYWNIE.md: N09, c4
//! „jarvo update”, S09, H16, D07, N15, I30, I40 „wersje obok siebie”). Logika bez Pythona; moduły sąsiadów
//! (agenci, cli, instalator, odinstalowanie, pobieracz, venvy, zmiany_hosta) woła wiązanie przez interfejs
//! zwrotny `Zaleznosci`, a czas, sieć, sqlite i strumienie przez `Otoczenie`/`Zaplecze` i `Zaleznosci`.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::tekst_pythona;
use crate::przenosne::{self, Zamek};
use crate::sciezki::Uklad;
use crate::srodowisko;
use crate::system;

pub const REPO_GH: &str = "jarojarojaro-jaro/JARVO";
pub const API: &str = "https://api.github.com";
pub const KOD: &str = "https://codeload.github.com";
pub const REF_DOMYSLNY: &str = "stabilna";
pub const REF_PRACY: &str = "main";
pub const PLIK_WERSJI: &str = ".jarvo-wersja";
pub const PLIK_REFU: &str = ".jarvo-ref";
pub const STAN: &str = "aktualizacja.json";
pub const ZAMEK: &str = "aktualizacja.lock";
pub const LOG: &str = "aktualizacja.log";
pub const LOG_PANELU: &str = "aktualizacja-panel.log";
pub const STAN_PANELU: [&str; 2] = ["state", "update.json"];
pub const PROSBA_PANELU: [&str; 2] = ["state", "update-request"];
pub const MAGAZYN: &str = "jarvo-github";
pub const PLIK_KLUCZA: [&str; 2] = ["konfig", "github-token"];
pub const CZAS_INSTALATORA: f64 = 3600.0;
pub const CZAS_DOCTORA: f64 = 600.0;
pub const CZAS_RDZENIA: f64 = 1800.0;
pub const CZAS_ROZGRZEWKI: f64 = 120.0;
pub const CO_ILE_ROZGRZEWKA: f64 = 10.0;
pub const CO_ILE_SPRAWDZAC: f64 = 3600.0;
pub const CO_ILE_PULS: f64 = 60.0;
pub const CO_ILE_PROSBA: f64 = 3.0;
pub const CO_ILE_STAN: f64 = 15.0;
pub const CZAS_STARTU: f64 = 120.0;
pub const PROBY_ARCHIWUM: usize = 2;
pub const PROGRAMY_JARVA: [&str; 9] = [
    "python.exe",
    "pythonw.exe",
    "hermes.exe",
    "node.exe",
    "uv.exe",
    "uvx.exe",
    "git.exe",
    "bash.exe",
    "sh.exe",
];
pub const OGON: usize = 40;
pub const ZMIANY_NAJWYZEJ: usize = 50;
pub const FAKE: &str = "JARVO_FAKE_KOD";
pub const CZEKAJ_NA_KARTY_S: f64 = 30.0;
pub const PRZEBIEGI_W_TOKU: [&str; 7] = [
    "kolejka",
    "wysylanie",
    "przyjety",
    "pracuje",
    "czeka_na_ture",
    "zatrzymywanie",
    "dopisany",
];
pub const PRZEBIEG_SWIEZY_S: f64 = 1800.0;
pub const PRACA_SWIEZA_S: f64 = 120.0;
pub const MAX_PLIKU: usize = 1 << 20;
pub const GRANICA: &str = "\"'` \t,;=()[]{}<>";

/// Błąd wywołania Pythona albo sąsiada spoza rdzenia (typ i treść jak wyjątek Pythona).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wywolanie {
    pub typ: String,
    pub tekst: String,
    pub pobierania: bool,
    pub oserror: bool,
    pub archivum: bool,
    pub slad: Option<String>,
}

/// Błąd funkcji aktualizacji: błąd rdzenia, przerwanie sygnałem albo wyjątek sąsiada.
#[derive(Debug)]
pub enum BladAkt {
    Blad(Blad),
    Przerwanie,
    Wywolanie(Wywolanie),
}

impl BladAkt {
    pub fn akt(tekst: impl Into<String>) -> Self {
        BladAkt::Blad(Blad::komunikat(Rodzaj::Aktualizacja, tekst))
    }

    pub fn typ(&self) -> String {
        match self {
            BladAkt::Blad(blad) => match blad {
                Blad::Komunikat {
                    rodzaj: Rodzaj::Aktualizacja,
                    ..
                } => "BladAktualizacji".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::BrakPliku,
                    ..
                } => "FileNotFoundError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::PlikIstnieje,
                    ..
                } => "FileExistsError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::Zajety, ..
                } => "BlockingIOError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlaWartosc,
                    ..
                } => "ValueError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlyTyp, ..
                } => "TypeError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::BrakAtrybutu,
                    ..
                } => "AttributeError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::BrakKlucza,
                    ..
                } => "KeyError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::BrakDomu,
                    ..
                } => "RuntimeError".to_owned(),
                Blad::Komunikat {
                    rodzaj: Rodzaj::Nieosiagalne,
                    ..
                } => "AssertionError".to_owned(),
                Blad::Komunikat { .. } => "Blad".to_owned(),
                Blad::System { .. } => "OSError".to_owned(),
                Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
                Blad::Json { .. } => "JSONDecodeError".to_owned(),
            },
            BladAkt::Przerwanie => "KeyboardInterrupt".to_owned(),
            BladAkt::Wywolanie(w) => w.typ.clone(),
        }
    }

    pub fn tekst(&self) -> String {
        match self {
            BladAkt::Blad(blad) => blad.to_string(),
            BladAkt::Przerwanie => String::new(),
            BladAkt::Wywolanie(w) => w.tekst.clone(),
        }
    }

    /// Pelny slad wyjatku Pythona zlapany przy wywolaniu sasiada.
    pub fn slad(&self) -> Option<&str> {
        match self {
            BladAkt::Wywolanie(w) => w.slad.as_deref(),
            _ => None,
        }
    }
}

impl From<Blad> for BladAkt {
    fn from(blad: Blad) -> Self {
        BladAkt::Blad(blad)
    }
}

pub type Przerwanie<'a> = dyn FnMut() -> io::Result<()> + 'a;
pub type LogFn<'a> = dyn FnMut(&str) -> Result<(), BladAkt> + 'a;
pub type MagazynFn<'a> = dyn FnMut(&Uklad) -> Result<Option<String>, BladAkt> + 'a;
pub type LogBox = Box<dyn FnMut(&str) -> Result<(), BladAkt>>;
pub type MagazynBox = Box<dyn FnMut(&Uklad) -> Result<Option<String>, BladAkt>>;
pub type WynikDoctora = (Option<Value>, Vec<String>, Vec<String>);

/// Proces użytkownika (jarvo/odinstalowanie.Proces): PID, rodzic, program, wiersz polecenia i czas startu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proces {
    pub pid: i32,
    pub rodzic: i32,
    pub program: String,
    pub polecenie: String,
    pub start: Option<i64>,
}

impl Proces {
    pub fn opis(&self) -> String {
        let nazwa = self
            .program
            .rsplit(['\\', '/'])
            .next()
            .filter(|x| !x.is_empty())
            .unwrap_or("?");
        format!("{nazwa} (PID {})", self.pid)
    }
}

/// Otoczenie instalatora (jarvo/instalator.Otoczenie): zmienne, zegar, czekanie i start procesu w tle.
pub trait Otoczenie {
    fn env(&self) -> Result<Map<String, Value>, BladAkt>;
    fn zegar(&mut self) -> Result<f64, BladAkt>;
    fn czekaj(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt>;
    fn uruchom_w_tle(&mut self, argv: &[String], env: &Map<String, Value>, log: &Path) -> Result<Option<i32>, BladAkt>;
    fn jako_any(&self) -> &dyn Any;
}

/// Zaplecze odinstalowania (jarvo/odinstalowanie.Zaplecze): procesy, polecenia i ich wyjście.
pub trait Zaplecze {
    fn procesy(&mut self) -> Result<Vec<Proces>, BladAkt>;
    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladAkt>;
    fn strumien(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        log: Option<&WspolneRef>,
        czas: f64,
    ) -> Result<i32, BladAkt>;
    fn przechwyc(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        czas: f64,
    ) -> Result<(i32, String), BladAkt>;
    fn sesja(&mut self, pid: i32) -> Result<Option<i64>, BladAkt>;
    fn pid(&mut self) -> Result<i32, BladAkt>;
    fn jako_any(&self) -> &dyn Any;
}

/// Zadanie HTTP przygotowane przez rdzeń (naglowki normalne i klucz tylko do API, bez przekierowania).
#[derive(Debug, Clone)]
pub struct ZadanieHttp {
    pub url: String,
    pub naglowki: Vec<(String, String)>,
    pub klucz_api: Option<String>,
    pub czas: f64,
}

/// Błąd pobierania HTTP w kształcie wyjątków Pythona (HTTPError, HTTPException, URLError/OSError).
#[derive(Debug)]
pub enum BladHttp {
    Http { kod: i32, naglowki: Vec<(String, String)> },
    Urwane { nazwa: String },
    Siec { nazwa: String, powod: String },
    Przerwanie,
    Odbior(BladAkt),
}

/// Błąd bazy SQLite: brak tabeli (świeża instalacja) albo inny błąd.
#[derive(Debug, Clone)]
pub enum BladSqlite {
    BrakTabeli,
    Inny(String),
}

/// Wspólne wejście funkcji rdzenia: zależności sąsiadów i przerwanie sygnałem Pythona.
pub struct Kontekst<'a> {
    pub d: &'a mut dyn Zaleznosci,
    pub przerwanie: &'a mut Przerwanie<'a>,
}

impl fmt::Debug for Kontekst<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kontekst")
    }
}

/// Zależności spoza rdzenia: czas, sieć, pliki, sąsiedzi z umowy i globalne funkcje modułu (monkeypatch).
pub trait Zaleznosci {
    fn teraz(&mut self) -> Result<f64, BladAkt>;
    fn mono(&mut self) -> Result<f64, BladAkt>;
    fn strftime(&mut self, format: &str) -> Result<String, BladAkt>;
    fn sen(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt>;
    fn spij(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt>;
    fn ktory(&mut self, nazwa: &str, path: Option<&str>) -> Result<Option<String>, BladAkt>;
    fn getpid(&mut self) -> Result<i32, BladAkt>;
    fn zmienna_os(&mut self, nazwa: &str) -> Option<String>;
    fn czytaj_plik(&mut self, p: &Path, limit: usize) -> Result<Vec<u8>, BladAkt>;
    fn http(
        &mut self,
        zadanie: &ZadanieHttp,
        limit: Option<usize>,
        odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
    ) -> Result<(), BladHttp>;
    fn proces_przechwyc(
        &mut self,
        argv: &[String],
        czas: f64,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i32, Vec<u8>), BladAkt>;
    fn head_gita(&mut self, app: &Path) -> Result<Option<String>, BladAkt>;
    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt>;
    fn python_jarva(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt>;
    fn argumenty_korzenia(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Vec<String>, BladAkt>;
    fn polecenie_jarva(
        &mut self,
        u: &Uklad,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt>;
    fn ten_sam_katalog(&mut self, a: &str, b: &Path) -> Result<bool, BladAkt>;
    fn bezwzgledny(&mut self, u: &Uklad) -> Result<Uklad, BladAkt>;
    fn uklad_instalacji(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Uklad, BladAkt>;
    fn env_podprocesu(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt>;
    fn env_floty(&mut self, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt>;
    fn stan_autostartu(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Map<String, Value>, BladAkt>;
    fn stan_serwisu(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Option<Value>, BladAkt>;
    fn uruchom_serwis(&mut self, u: &Uklad, ot: &dyn Otoczenie, log: Option<&WspolneRef>) -> Result<(), BladAkt>;
    fn wpisy_zmian_hosta(&mut self, u: &Uklad) -> Result<Vec<Value>, BladAkt>;
    fn rada_instalacji(&mut self) -> Result<String, BladAkt>;
    fn agenci_prosba(&mut self, u: &Uklad) -> Result<bool, BladAkt>;
    fn agenci_wez_prosbe(&mut self, u: &Uklad) -> Result<bool, BladAkt>;
    fn agenci_uruchom_w_tle(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Option<i32>, BladAkt>;
    fn rozpakuj(&mut self, archiwum: &Path, cel: &Path) -> Result<(), BladAkt>;
    fn venvy_katalog(&mut self) -> Result<String, BladAkt>;
    fn venvy_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAkt>;
    fn usun_drzewo(&mut self, p: &Path, bledy: &mut Vec<String>) -> bool;
    fn rozmiar(&mut self, p: &Path) -> i64;
    fn uzywaja(&mut self, katalog: &Path, lista: &[Proces], pomin: &HashSet<i32>) -> Vec<Proces>;
    fn zawiera_sciezke(&mut self, tekst: &str, katalog: &Path) -> bool;
    fn sqlite(&mut self, db: &Path, sql: &str, parametry: &[Value]) -> Result<Vec<Vec<Value>>, BladSqlite>;
    fn api(&mut self) -> Result<String, BladAkt>;
    fn kod_url(&mut self) -> Result<String, BladAkt>;
    fn linux(&mut self) -> Result<bool, BladAkt>;
    fn karty_w_toku_global(&mut self, u: &Uklad, przerwanie: &mut Przerwanie<'_>) -> Result<Vec<String>, BladAkt>;
    fn zdalna_wersja_global(
        &mut self,
        r: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<String, BladAkt>;
    fn nowe_zmiany_global(
        &mut self,
        baza: Option<&str>,
        cel: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i64, Vec<Value>, bool), BladAkt>;
    fn sprzataj_global(
        &mut self,
        u: &Uklad,
        z: &mut dyn Zaplecze,
        log: Option<&WspolneRef>,
        app: Option<&Path>,
        dom: Option<&Path>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt>;
    fn w_jednostce_global(&mut self, cgroup: Option<&str>, przerwanie: &mut Przerwanie<'_>) -> Result<bool, BladAkt>;
    fn sprawdz_dla_panelu_global(
        &mut self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        magazyn: &mut MagazynFn<'_>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt>;
    fn doctor_po(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        przed: Option<&Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<WynikDoctora, BladAkt>;
    fn nieudana(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        dane: &DaneNieudanej,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt>;

    /// Dostep do siebie jako obiektu cechy dla domyslnych metod.
    fn jako_dyn(&mut self) -> &mut dyn Zaleznosci;

    /// `_bezpiecznie(przebieg)`: wiazanie podmienia, gdy funkcja modulu zostala podmieniona.
    fn bezpiecznie_global(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        bezpiecznie(p, &mut k, ot, z)
    }

    /// `_Aktualizacja.uruchom`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn uruchom(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_uruchom(p, &mut k, ot, z)
    }

    /// `_Aktualizacja._aktualizuj`: wiazanie podmienia metode, gdy zostala podmieniona.
    #[allow(clippy::too_many_arguments)]
    fn aktualizuj_przebieg(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        stara: &Path,
        zdalna: &str,
        r: &str,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_aktualizuj(p, &mut k, ot, z, stara, zdalna, r)
    }

    /// `_Aktualizacja._kroki`: wiazanie podmienia metode, gdy zostala podmieniona.
    #[allow(clippy::too_many_arguments)]
    fn kroki(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        stara: &Path,
        zdalna: &str,
        r: &str,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_kroki(p, &mut k, ot, z, stara, zdalna, r)
    }

    /// `_Aktualizacja._opcje`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn opcje(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(Vec<String>, bool), BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_opcje(p, &mut k, ot)
    }

    /// `_Aktualizacja._instalator`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn instalator(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        opcje: &[String],
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_instalator(p, &mut k, ot, z, app, opcje)
    }

    /// `_Aktualizacja._rdzen`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn rdzen(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        skrypt: &Path,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_rdzen(p, &mut k, ot, z, app, skrypt)
    }

    /// `_Aktualizacja._doctor`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn doctor(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        kiedy: &str,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Option<Value>, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_doctor(p, &mut k, ot, z, app, kiedy)
    }

    /// `_Aktualizacja._zapisz_wynik`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn zapisz_wynik_przebiegu(
        &mut self,
        p: &mut Przebieg,
        wynik: &str,
        opis: &str,
        wersja: &str,
        extra: &Map<String, Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_zapisz_wynik(p, &mut k, wynik, opis, wersja, extra)
    }

    /// `_Aktualizacja._awaryjnie`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn awaryjnie(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        migawka: &BTreeMap<PathBuf, Option<Vec<u8>>>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_awaryjnie(p, &mut k, ot, z, migawka)
    }

    /// `_Aktualizacja._stale_sciezki`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn stale_sciezki(&mut self, p: &mut Przebieg, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_stale_sciezki(p, &mut k)
    }

    /// `_Aktualizacja._sprzatanie`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn sprzatanie_przebiegu(
        &mut self,
        p: &mut Przebieg,
        z: &mut dyn Zaplecze,
        app: Option<&Path>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_sprzatanie(p, &mut k, z, app)
    }

    /// `_Aktualizacja._koniec`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn koniec(
        &mut self,
        p: &mut Przebieg,
        wynik: &str,
        opis: &str,
        kod: i32,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_koniec(p, &mut k, wynik, opis, kod)
    }

    /// `_Aktualizacja._start_pulsu`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn start_pulsu(&mut self, p: &mut Przebieg) -> Result<(), BladAkt> {
        przebieg_start_pulsu(p);
        Ok(())
    }

    /// `_Aktualizacja._stop_pulsu`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn stop_pulsu(&mut self, p: &mut Przebieg) -> Result<(), BladAkt> {
        przebieg_stop_pulsu(p);
        Ok(())
    }

    /// `_Aktualizacja._env`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn env_przebiegu(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Map<String, Value>, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_env(&mut k, ot, p)
    }

    /// `_Aktualizacja._argv`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn argv_przebiegu(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        app: &Path,
        argumenty: &[String],
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Vec<String>, BladAkt> {
        let mut k = Kontekst {
            d: self.jako_dyn(),
            przerwanie,
        };
        przebieg_argv(&mut k, ot, p, app, argumenty)
    }

    /// `_Aktualizacja.slad`: wiazanie podmienia metode, gdy zostala podmieniona.
    fn slad(
        &mut self,
        p: &mut Przebieg,
        blad: Option<&BladAkt>,
        _przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        przebieg_slad(p, blad);
        Ok(())
    }
}

/// Dane wycofania przy nieudanej aktualizacji.
#[derive(Debug, Clone)]
pub struct DaneNieudanej {
    pub powod: String,
    pub stara: PathBuf,
    pub opcje: Vec<String>,
    pub migawka: BTreeMap<PathBuf, Option<Vec<u8>>>,
    pub wycofaj: bool,
}

fn sciezka_join(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn sciezka_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for e in elementy {
        wynik.push(e);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

fn nazwa_sciezki(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    n.file_name()
        .map_or_else(String::new, |x| x.to_string_lossy().into_owned())
}

fn skroc_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn znak_w_granicy(z: char) -> bool {
    GRANICA.contains(z)
}

fn bez_klucza(tekst: &str, klucz: Option<&str>) -> String {
    match klucz {
        Some(k) if !k.is_empty() => tekst.replace(k, "<ukryty>"),
        _ => tekst.to_owned(),
    }
}

fn dobry_ref(r: &str) -> bool {
    if r.contains("..") {
        return false;
    }
    let znaki: Vec<char> = r.chars().collect();
    if znaki.is_empty() || znaki.len() > 200 {
        return false;
    }
    if !znaki[0].is_ascii_alphanumeric() {
        return false;
    }
    znaki[1..]
        .iter()
        .all(|z| z.is_ascii_alphanumeric() || matches!(z, '.' | '_' | '/' | '+' | '-'))
}

fn dobry_sha(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
}

fn klucz_dobry(k: Option<&str>) -> Option<String> {
    let k = system::py_strip(k.unwrap_or(""));
    let dlugosc = k.chars().count();
    if (8..=512).contains(&dlugosc) && k.is_ascii() && k.chars().all(|z| !z.is_control()) && !k.contains(' ') {
        Some(k.to_owned())
    } else {
        None
    }
}

fn liczba(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => {
            let t = system::py_strip(s);
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(0.0)
            }
        }
        _ => 0.0,
    }
}

fn prawdziwe(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn tekst_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        _ => tekst_pythona(v),
    }
}

fn prawda_wartosci(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwe)
}

fn wartosc_env<'a>(env: &'a Map<String, Value>, nazwa: &str) -> Option<&'a Value> {
    env.get(nazwa)
}

fn env_tekst(env: &Map<String, Value>, nazwa: &str) -> Option<String> {
    match env.get(nazwa) {
        Some(v) if prawdziwe(v) => Some(tekst_wartosci(v)),
        _ => None,
    }
}

fn zapisz_json_bezpiecznie(p: &Path, tekst: &str) {
    let _ = przenosne::zapisz_atomowo(p, tekst.as_bytes(), None, 20);
}

fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

/// `repr(float)` z Pythona: najkrotszy zapis, notacja wykladnicza poza 1e-4..1e16.
fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    let zapis = format!("{x:e}");
    let (mantysa, wykladnik) = zapis.split_once('e').unwrap_or((&zapis, "0"));
    let wykladnik: i32 = wykladnik.parse().unwrap_or(0);
    let znak = if mantysa.starts_with('-') { "-" } else { "" };
    let cyfry: String = mantysa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&wykladnik) {
        let kropka = wykladnik + 1;
        let liczba = if kropka <= 0 {
            format!("0.{}{cyfry}", "0".repeat(kropka.unsigned_abs() as usize))
        } else if kropka as usize >= cyfry.len() {
            format!("{cyfry}{}.0", "0".repeat(kropka as usize - cyfry.len()))
        } else {
            format!("{}.{}", &cyfry[..kropka as usize], &cyfry[kropka as usize..])
        };
        format!("{znak}{liczba}")
    } else {
        let mantysa = if cyfry.len() > 1 {
            format!("{}.{}", &cyfry[..1], &cyfry[1..])
        } else {
            cyfry
        };
        format!(
            "{znak}{mantysa}e{}{:02}",
            if wykladnik < 0 { '-' } else { '+' },
            wykladnik.unsigned_abs()
        )
    }
}

fn liczba_json(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                match n.as_f64() {
                    Some(f) if f.is_nan() => "NaN".to_owned(),
                    Some(f) if f.is_infinite() => {
                        if f.is_sign_negative() {
                            "-Infinity".to_owned()
                        } else {
                            "Infinity".to_owned()
                        }
                    }
                    Some(f) => repr_float(f),
                    None => "0".to_owned(),
                }
            }
        }
        _ => "null".to_owned(),
    }
}

fn dumps_json(v: &Value, indent: Option<usize>, sort_keys: bool, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        Value::Number(_) => liczba_json(v),
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            match indent {
                None => {
                    let elementy: Vec<String> = lista.iter().map(|x| dumps_json(x, None, sort_keys, poziom)).collect();
                    format!("[{}]", elementy.join(", "))
                }
                Some(krok) => {
                    let wciecie = " ".repeat(krok * (poziom + 1));
                    let koncowe = " ".repeat(krok * poziom);
                    let elementy: Vec<String> = lista
                        .iter()
                        .map(|x| format!("{wciecie}{}", dumps_json(x, indent, sort_keys, poziom + 1)))
                        .collect();
                    format!("[\n{}\n{koncowe}]", elementy.join(",\n"))
                }
            }
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            let mut klucze: Vec<&String> = mapa.keys().collect();
            if sort_keys {
                klucze.sort();
            }
            match indent {
                None => {
                    let elementy: Vec<String> = klucze
                        .iter()
                        .map(|k| format!("{}: {}", napis_json(k), dumps_json(&mapa[*k], None, sort_keys, poziom)))
                        .collect();
                    format!("{{{}}}", elementy.join(", "))
                }
                Some(krok) => {
                    let wciecie = " ".repeat(krok * (poziom + 1));
                    let koncowe = " ".repeat(krok * poziom);
                    let elementy: Vec<String> = klucze
                        .iter()
                        .map(|k| {
                            format!(
                                "{wciecie}{}: {}",
                                napis_json(k),
                                dumps_json(&mapa[*k], indent, sort_keys, poziom + 1)
                            )
                        })
                        .collect();
                    format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
                }
            }
        }
    }
}

fn json_dumps(v: &Value, indent: Option<usize>, sort_keys: bool) -> String {
    dumps_json(v, indent, sort_keys, 0)
}

fn zaokraglij(x: f64, miejsca: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    if miejsca <= 0 {
        let skala = 10f64.powi(-miejsca);
        return (x / skala).round_ties_even() * skala;
    }
    format!("{:.*}", miejsca as usize, x).parse::<f64>().unwrap_or(x)
}

fn mapa_z_par(pary: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in pary {
        m.insert(k.to_owned(), v);
    }
    m
}

fn panel_sciezka(u: &Uklad) -> PathBuf {
    sciezka_wiele(&u.jarvo_dane(), &STAN_PANELU)
}

fn prosba_sciezka(u: &Uklad) -> PathBuf {
    sciezka_wiele(&u.jarvo_dane(), &PROSBA_PANELU)
}

fn stan_sciezka(u: &Uklad) -> PathBuf {
    sciezka_join(&u.stan, STAN)
}

fn klucz_sciezka(u: &Uklad) -> PathBuf {
    sciezka_wiele(&u.jarvo_dane(), &PLIK_KLUCZA)
}

fn zamek_sciezka(u: &Uklad) -> PathBuf {
    sciezka_join(&u.stan, ZAMEK)
}

/// `os.path.isabs` bez zaleznosci od platformy.
fn isabs(s: &str) -> bool {
    #[cfg(windows)]
    {
        let b = s.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
            return true;
        }
        if b.len() >= 2 && (b[0] == b'\\' || b[0] == b'/') && (b[1] == b'\\' || b[1] == b'/') {
            return true;
        }
        !b.is_empty() && (b[0] == b'\\' || b[0] == b'/')
    }
    #[cfg(not(windows))]
    {
        s.starts_with('/')
    }
}

fn normcase_abspath(s: &str) -> Option<String> {
    let p = system::abspath(std::ffi::OsStr::new(s)).ok()?;
    Some(system::normcase(p.as_os_str()).to_string_lossy().into_owned())
}

/// `_w_uzyciu`: czy katalog albo cos w nim jest w biezacej instalacji.
pub fn w_uzyciu(k: &Path, zostaja: &HashSet<String>) -> bool {
    let Some(klucz) = normcase_abspath(&tekst_sciezki(k)) else {
        return false;
    };
    let sep = if cfg!(windows) { "\\" } else { "/" };
    let prefiks = format!("{klucz}{sep}");
    zostaja.contains(&klucz) || zostaja.iter().any(|z| z.starts_with(&prefiks))
}

/// `_sciezki_w`: wszystkie bezwzgledne sciezki z wartosci.
pub fn sciezki_w(dane: &Value) -> HashSet<String> {
    let mut wynik = HashSet::new();
    fn zbierz(dane: &Value, wynik: &mut HashSet<String>) {
        match dane {
            Value::Object(mapa) => {
                for v in mapa.values() {
                    zbierz(v, wynik);
                }
            }
            Value::Array(lista) => {
                for v in lista {
                    zbierz(v, wynik);
                }
            }
            Value::String(s) => {
                let t = system::py_strip(s);
                if !t.is_empty()
                    && isabs(t)
                    && let Some(k) = normcase_abspath(t)
                {
                    wynik.insert(k);
                }
            }
            _ => {}
        }
    }
    zbierz(dane, &mut wynik);
    wynik
}

/// `_katalogi_w`: podkatalogi bez dowiazan i junction.
pub fn katalogi_w(katalog: &Path) -> Vec<PathBuf> {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Vec::new();
    };
    let mut wynik = Vec::new();
    for wpis in wpisy.flatten() {
        let sciezka = system::pathlib(wpis.path().as_os_str());
        let Ok(ft) = wpis.file_type() else { continue };
        if ft.is_dir() && !przenosne::jest_dowiazaniem(&sciezka) {
            wynik.push(sciezka);
        }
    }
    wynik.sort();
    wynik
}

fn glob_skladnik(nazwa: &str, wzor: &str) -> bool {
    fn dopasuj(n: &[char], w: &[char]) -> bool {
        if w.is_empty() {
            return n.is_empty();
        }
        if w[0] == '*' {
            if dopasuj(n, &w[1..]) {
                return true;
            }
            if let Some((_, reszta)) = n.split_first() {
                return dopasuj(reszta, w);
            }
            false
        } else if let Some((&pierwszy, reszta)) = n.split_first() {
            pierwszy == w[0] && dopasuj(reszta, &w[1..])
        } else {
            false
        }
    }
    let n: Vec<char> = nazwa.chars().collect();
    let w: Vec<char> = wzor.chars().collect();
    dopasuj(&n, &w)
}

fn glob_w(katalog: &Path, wzor: &str) -> Vec<PathBuf> {
    let czesci: Vec<&str> = wzor.split('/').collect();
    let mut biezace = vec![katalog.to_path_buf()];
    for czesc in czesci {
        let mut nastepne = Vec::new();
        for k in &biezace {
            if czesc.is_empty() || czesc == "." {
                nastepne.push(k.clone());
                continue;
            }
            if !czesc.contains('*') {
                let p = system::pathlib(k.join(czesc).as_os_str());
                if fs::symlink_metadata(&p).is_ok() {
                    nastepne.push(p);
                }
                continue;
            }
            let Ok(wpisy) = fs::read_dir(k) else { continue };
            let mut dopasowane: Vec<PathBuf> = wpisy
                .flatten()
                .filter_map(|w| {
                    let nazwa = w.file_name().to_string_lossy().into_owned();
                    if glob_skladnik(&nazwa, czesc) {
                        Some(system::pathlib(w.path().as_os_str()))
                    } else {
                        None
                    }
                })
                .collect();
            dopasowane.sort();
            nastepne.extend(dopasowane);
        }
        biezace = nastepne;
    }
    biezace.sort();
    biezace
}

fn splitlines_py(s: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut biezacy = String::new();
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        let granica = matches!(
            z,
            '\n' | '\r'
                | '\u{000b}'
                | '\u{000c}'
                | '\u{001c}'
                | '\u{001d}'
                | '\u{001e}'
                | '\u{0085}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if granica {
            wynik.push(std::mem::take(&mut biezacy));
            if z == '\r' && i + 1 < znaki.len() && znaki[i + 1] == '\n' {
                i += 1;
            }
        } else {
            biezacy.push(z);
        }
        i += 1;
    }
    if !biezacy.is_empty() {
        wynik.push(biezacy);
    }
    wynik
}

/// `str(Path(p))` dla komunikatow i porownan.
pub fn tekst_sciezki_pub(p: &Path) -> String {
    tekst_sciezki(p)
}

/// `wersja_kodu`: pelny SHA kodu z `.jarvo-wersja` albo HEAD gita.
pub fn wersja_kodu(ctx: &mut Kontekst<'_>, app: Option<&Path>) -> Result<Option<String>, BladAkt> {
    let Some(app) = app else { return Ok(None) };
    let plik = sciezka_join(app, PLIK_WERSJI);
    let mut sha: Option<String> = None;
    if let Ok(dane) = fs::read(&plik) {
        let tekst = String::from_utf8(dane).map_err(|e| {
            let bajty = e.as_bytes().to_vec();
            BladAkt::Blad(Blad::utf8(&bajty, e.utf8_error()))
        })?;
        let tekst = przenosne::nowe_linie(&tekst);
        let czesci: Vec<&str> = system::py_split(&tekst).collect();
        if let Some(pierwszy) = czesci.first() {
            sha = Some(pierwszy.to_lowercase());
        }
    }
    if sha.is_none() {
        let z_gita = ctx.d.head_gita(app)?;
        sha = z_gita.map(|s| s.to_lowercase());
    }
    Ok(sha.filter(|s| dobry_sha(s)))
}

/// `ref_kodu`: ref z `.jarvo-ref` kodu.
pub fn ref_kodu(app: Option<&Path>) -> Option<String> {
    let app = app?;
    let plik = sciezka_join(app, PLIK_REFU);
    let dane = fs::read(&plik).ok()?;
    let tekst = String::from_utf8(dane).ok()?;
    let ref_ = system::py_strip(&przenosne::nowe_linie(&tekst)).to_owned();
    if dobry_ref(&ref_) { Some(ref_) } else { None }
}

/// `<stan>/aktualizacja.json`.
pub fn stan(u: &Uklad) -> Value {
    srodowisko::wczytaj_json(&stan_sciezka(u))
}

/// Zapis stanu z polaczeniem starych pol i zapisem atomowym.
pub fn zapisz_stan(u: &Uklad, pola: &Map<String, Value>) {
    let mut dane = match stan(u) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (k, v) in pola {
        dane.insert(k.clone(), v.clone());
    }
    let tekst = format!("{}\n", json_dumps(&Value::Object(dane), Some(2), true));
    zapisz_json_bezpiecznie(&stan_sciezka(u), &tekst);
}

/// `_dobry_ref`: wzor nazwy galezi, tagu albo SHA.
pub fn dobry_ref_pub(r: &str) -> bool {
    dobry_ref(r)
}

/// Ref aktualizacji: --ref, JARVO_REF, nowszy z `.jarvo-ref` i zapamietanego --ref, inaczej `stabilna`.
pub fn ustal_ref(
    _ctx: &mut Kontekst<'_>,
    u: &Uklad,
    env: &Map<String, Value>,
    jawny: Option<&str>,
) -> Result<String, BladAkt> {
    for (kandydat, zrodlo) in [(jawny, "--ref"), (env_tekst(env, "JARVO_REF").as_deref(), "JARVO_REF")] {
        if let Some(k) = kandydat {
            if k.is_empty() {
                continue;
            }
            let k = system::py_strip(k);
            if !dobry_ref(k) {
                return Err(BladAkt::akt(format!(
                    "{zrodlo}={}: to nie nazwa gałęzi, tagu ani SHA.",
                    system::repr_napisu(k)
                )));
            }
            return Ok(k.to_owned());
        }
    }
    let biez = srodowisko::biezace(u);
    let app_val = biez.get("app");
    let app = match app_val {
        Some(Value::String(s)) if !s.is_empty() => Some(system::pathlib(std::ffi::OsStr::new(s))),
        _ => None,
    };
    let mut z_kodu = ref_kodu(app.as_deref());
    if z_kodu.as_deref() == Some(REF_PRACY) {
        z_kodu = None;
    }
    let s = stan(u);
    let mapa = s.as_object();
    let zapamietany = mapa
        .and_then(|m| m.get("ref_jawny"))
        .map(tekst_wartosci)
        .unwrap_or_default();
    let zapamietany = system::py_strip(&zapamietany).to_owned();
    if !dobry_ref(&zapamietany) {
        return Ok(z_kodu.unwrap_or_else(|| REF_DOMYSLNY.to_owned()));
    }
    let Some(z_kodu) = z_kodu else {
        return Ok(zapamietany);
    };
    let kiedy_kodu = match app.as_deref() {
        Some(app) => fs::metadata(sciezka_join(app, PLIK_REFU))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64()),
        None => None,
    };
    let kiedy_jawnego = mapa.and_then(|m| m.get("ref_kiedy")).map(liczba);
    match (kiedy_kodu, kiedy_jawnego) {
        (Some(kk), Some(kj)) => Ok(if kj > kk { zapamietany } else { z_kodu }),
        _ => Ok(z_kodu),
    }
}

/// `jarvo update --ref REF`: zapamietanie wybranego refu.
pub fn zapamietaj_ref(ctx: &mut Kontekst<'_>, u: &Uklad, r: &str) -> Result<(), BladAkt> {
    let teraz = ctx.d.teraz()?;
    let mut pola = Map::new();
    pola.insert("ref_jawny".into(), Value::String(r.to_owned()));
    pola.insert("ref_kiedy".into(), Value::from(teraz));
    zapisz_stan(u, &pola);
    Ok(())
}

/// `_klucz_dobry`: klucz GitHuba o rozsadnym ksztalcie.
pub fn klucz_dobry_pub(k: Option<&str>) -> Option<String> {
    klucz_dobry(k)
}

/// `_magazyn_polecenie`: klucz z programu systemu (security albo secret-tool).
pub fn magazyn_polecenie(ctx: &mut Kontekst<'_>, argv: &[String]) -> Result<Option<String>, BladAkt> {
    let Some(pierwszy) = argv.first() else {
        return Ok(None);
    };
    if !isabs(pierwszy) || !Path::new(pierwszy).exists() {
        return Ok(None);
    }
    let wynik = z_d(ctx, |d, pr| d.proces_przechwyc(argv, 20.0, pr));
    match wynik {
        Ok((kod, stdout)) => {
            if kod == 0 {
                let tekst = String::from_utf8_lossy(&stdout);
                Ok(Some(system::py_strip(&tekst).to_owned()))
            } else {
                Ok(None)
            }
        }
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(_) => Ok(None),
    }
}

/// `czytaj_magazyn`: klucz GitHuba z magazynu systemu albo pliku 0600.
pub fn czytaj_magazyn(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<Option<String>, BladAkt> {
    let wynik = (|| -> Result<Option<String>, BladAkt> {
        if cfg!(windows) {
            return Ok(klucz_dobry(magazyn_windows().as_deref()));
        }
        if cfg!(target_os = "macos") {
            let argv = vec![
                "/usr/bin/security".to_owned(),
                "find-generic-password".to_owned(),
                "-s".to_owned(),
                MAGAZYN.to_owned(),
                "-w".to_owned(),
            ];
            let wynik = z_d(ctx, |d, pr| magazyn_polecenie_d(d, pr, &argv))?;
            return Ok(klucz_dobry(wynik.as_deref()));
        }
        let narzedzie = z_d(ctx, |d, _| d.ktory("secret-tool", Some("/usr/bin:/bin:/usr/local/bin")))?;
        if let Some(narzedzie) = narzedzie {
            let argv = vec![narzedzie, "lookup".to_owned(), "service".to_owned(), MAGAZYN.to_owned()];
            let wynik = z_d(ctx, |d, pr| magazyn_polecenie_d(d, pr, &argv))?;
            if let Some(k) = wynik
                && let Some(k) = klucz_dobry(Some(&k))
            {
                return Ok(Some(k));
            }
        }
        let plik = klucz_sciezka(u);
        if plik.is_file() {
            let ok_prawa = if cfg!(windows) {
                true
            } else {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::metadata(&plik)
                        .map(|m| m.permissions().mode() & 0o077 == 0)
                        .unwrap_or(false)
                }
                #[cfg(not(unix))]
                {
                    true
                }
            };
            if ok_prawa {
                let dane = fs::read(&plik).map_err(|e| BladAkt::Blad(Blad::systemu(e, &plik)))?;
                let tekst = String::from_utf8(dane).map_err(|e| {
                    let bajty = e.as_bytes().to_vec();
                    BladAkt::Blad(Blad::utf8(&bajty, e.utf8_error()))
                })?;
                let pierwsza = splitlines_py(&tekst).into_iter().next().unwrap_or_default();
                return Ok(klucz_dobry(Some(&pierwsza)));
            }
        }
        Ok(None)
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(_) => Ok(None),
    }
}

/// Pomocnik do wywolania magazynu z podanym przerwaniem.
fn magazyn_polecenie_d(
    d: &mut dyn Zaleznosci,
    przerwanie: &mut Przerwanie<'_>,
    argv: &[String],
) -> Result<Option<String>, BladAkt> {
    let Some(pierwszy) = argv.first() else { return Ok(None) };
    if !isabs(pierwszy) || !Path::new(pierwszy).exists() {
        return Ok(None);
    }
    match d.proces_przechwyc(argv, 20.0, przerwanie) {
        Ok((kod, stdout)) => {
            if kod == 0 {
                let tekst = String::from_utf8_lossy(&stdout);
                Ok(Some(system::py_strip(&tekst).to_owned()))
            } else {
                Ok(None)
            }
        }
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(_) => Ok(None),
    }
}

fn z_d<T>(
    ctx: &mut Kontekst<'_>,
    f: impl FnOnce(&mut dyn Zaleznosci, &mut Przerwanie<'_>) -> Result<T, BladAkt>,
) -> Result<T, BladAkt> {
    let d = &mut *ctx.d;
    let przerwanie = &mut *ctx.przerwanie;
    f(d, przerwanie)
}

/// `_magazyn_windows`: menedzer poswiadczen Windows (CredReadW); poza Windows None.
pub fn magazyn_windows() -> Option<String> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::ptr;
        #[repr(C)]
        struct FilTime {
            low: u32,
            high: u32,
        }
        #[repr(C)]
        struct CredentialW {
            flags: u32,
            typ: u32,
            target_name: *mut u16,
            comment: *mut u16,
            last_written: FilTime,
            credential_blob_size: u32,
            credential_blob: *mut u8,
            persist: u32,
            attribute_count: u32,
            attributes: *mut u8,
            target_alias: *mut u16,
            user_name: *mut u16,
        }
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn CredReadW(target: *const u16, typ: u32, flags: u32, credential: *mut *mut CredentialW) -> i32;
            fn CredFree(buffer: *mut u8);
        }
        let mut cel: Vec<u16> = OsString::from(MAGAZYN)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut wsk: *mut CredentialW = ptr::null_mut();
        // SAFETY: wskazuje na napis szeroki zakonczony zerem i na wskaznik wyniku.
        let ok = unsafe { CredReadW(cel.as_mut_ptr(), 1, 0, &mut wsk) };
        if ok == 0 || wsk.is_null() {
            return None;
        }
        let dane = {
            // SAFETY: wsk nie jest null, pochodzi z CredReadW i zyje do CredFree.
            let c = unsafe { &*wsk };
            if c.credential_blob.is_null() || c.credential_blob_size == 0 {
                Vec::new()
            } else {
                // SAFETY: blob ma podana dlugosc.
                unsafe { std::slice::from_raw_parts(c.credential_blob, c.credential_blob_size as usize).to_vec() }
            }
        };
        // SAFETY: wsk pochodzi z CredReadW.
        unsafe { CredFree(wsk.cast()) };
        if dane.len() % 2 == 0 && dane.contains(&0) {
            return Some(String::from_utf16_lossy(
                &dane
                    .chunks(2)
                    .map(|p| u16::from_le_bytes([p[0], p[1]]))
                    .collect::<Vec<_>>(),
            ));
        }
        Some(String::from_utf8_lossy(&dane).into_owned())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `klucz_github`: JARVO_TOKEN ze zmiennej albo z magazynu systemu; JARVO_FAKE_KOD nie czyta magazynu.
pub fn klucz_github(
    _ctx: &mut Kontekst<'_>,
    u: &Uklad,
    env: &Map<String, Value>,
    magazyn: &mut MagazynFn<'_>,
) -> Result<Option<String>, BladAkt> {
    if prawda_wartosci(wartosc_env(env, FAKE)) {
        return Ok(None);
    }
    let z_env = env
        .get("JARVO_TOKEN")
        .and_then(|v| if prawdziwe(v) { Some(tekst_wartosci(v)) } else { None });
    if let Some(k) = klucz_dobry(z_env.as_deref()) {
        return Ok(Some(k));
    }
    magazyn(u)
}

/// `_bez_klucza`: ukrycie klucza w tekscie.
pub fn bez_klucza_pub(tekst: &str, klucz: Option<&str>) -> String {
    bez_klucza(tekst, klucz)
}

/// `_otworz`: walidacja adresu i naglowki zadania HTTP (klucz tylko do API, bez przekierowania).
pub fn otworz_zadanie(
    url: &str,
    klucz: Option<&str>,
    accept: &str,
    czas: f64,
    api: &str,
) -> Result<ZadanieHttp, BladAkt> {
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1:")) {
        return Err(BladAkt::akt(format!(
            "tylko adresy https (dostałem {}…)",
            skroc_znaki(url, 40)
        )));
    }
    let mut naglowki = vec![
        ("User-Agent".to_owned(), "jarvo-aktualizacja".to_owned()),
        ("Accept".to_owned(), accept.to_owned()),
    ];
    let mut klucz_api = None;
    if url.starts_with(&format!("{api}/")) {
        naglowki.push(("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned()));
        if let Some(k) = klucz.filter(|k| !k.is_empty()) {
            klucz_api = Some(k.to_owned());
        }
    }
    Ok(ZadanieHttp {
        url: url.to_owned(),
        naglowki,
        klucz_api,
        czas,
    })
}

fn naglowek<'a>(naglowki: &'a [(String, String)], nazwa: &str) -> Option<&'a str> {
    naglowki
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(nazwa))
        .map(|(_, v)| v.as_str())
}

/// `_blad_http`: komunikat po polsku z bledu HTTP/polaczenia.
pub fn blad_http_pub(blad: &BladHttp, co: &str, klucz: Option<&str>) -> BladAkt {
    match blad {
        BladHttp::Http { kod, naglowki } => {
            let limit = naglowek(naglowki, "X-RateLimit-Remaining");
            if (*kod == 403 || *kod == 429) && limit == Some("0") {
                return BladAkt::akt(format!(
                    "{co}: GitHub odmówił, bo skończył się limit zapytań (bez klucza 60 na godzinę z jednego adresu). \
                     Spróbuj za godzinę."
                ));
            }
            if *kod == 401 {
                return BladAkt::akt(format!(
                    "{co}: GitHub odrzucił klucz (JARVO_TOKEN albo magazyn systemu: wygasł albo nie ma prawa \
                     Contents: read)."
                ));
            }
            if *kod == 404 {
                return BladAkt::akt(format!(
                    "{co}: GitHub nie zna tej wersji (HTTP 404). Zły ref albo prywatna kopia repo bez klucza: \
                     ustaw JARVO_TOKEN."
                ));
            }
            BladAkt::akt(format!("{co}: HTTP {kod} od GitHuba."))
        }
        BladHttp::Urwane { nazwa } => BladAkt::akt(format!(
            "{co}: połączenie z GitHubem urwało się w trakcie ({nazwa}). Spróbuj jeszcze raz."
        )),
        BladHttp::Siec { powod, .. } => BladAkt::akt(bez_klucza(
            &format!("{co}: brak połączenia z GitHubem ({powod}). Sprawdź sieć i spróbuj jeszcze raz."),
            klucz,
        )),
        BladHttp::Przerwanie => BladAkt::Przerwanie,
        BladHttp::Odbior(b) => match b {
            BladAkt::Blad(blad) => BladAkt::Blad(Blad::komunikat(Rodzaj::Aktualizacja, blad.to_string())),
            inne => BladAkt::akt(inne.tekst()),
        },
    }
}

fn http_pobierz_male(
    d: &mut dyn Zaleznosci,
    zadanie: &ZadanieHttp,
    limit: Option<usize>,
    _przerwanie: &mut Przerwanie<'_>,
) -> Result<Vec<u8>, BladHttp> {
    let mut dane = Vec::new();
    let wynik = d.http(zadanie, limit, &mut |kawalek| {
        dane.extend_from_slice(kawalek);
        Ok(())
    });
    match wynik {
        Ok(()) => Ok(dane),
        Err(e) => Err(e),
    }
}

fn urzadzenie_http_blad(e: BladHttp, co: &str, klucz: Option<&str>) -> BladAkt {
    if matches!(e, BladHttp::Przerwanie) {
        return BladAkt::Przerwanie;
    }
    blad_http_pub(&e, co, klucz)
}

/// `zdalna_wersja`: pelny SHA refu z JARVO_FAKE_KOD, wprost albo z API GitHuba.
pub fn zdalna_wersja(
    ctx: &mut Kontekst<'_>,
    r: &str,
    klucz: Option<&str>,
    env: &Map<String, Value>,
) -> Result<String, BladAkt> {
    if let Some(fake) = env_tekst(env, FAKE) {
        let fake_path = system::pathlib(std::ffi::OsStr::new(&fake));
        let sha = wersja_kodu(ctx, Some(&fake_path))?;
        let start = sciezka_wiele(&fake_path, &["jarvo", "start.py"]);
        if sha.is_none() || !start.is_file() {
            return Err(BladAkt::akt(format!(
                "{FAKE}={fake}: to nie katalog kodu Jarva z wersją (.jarvo-wersja albo git)."
            )));
        }
        return Ok(sha.unwrap_or_default());
    }
    let niski = r.to_lowercase();
    if dobry_sha(&niski) {
        return Ok(niski);
    }
    let api = ctx.d.api()?;
    let adres = format!("{api}/repos/{REPO_GH}/commits/{}", quote_py(r, '/'));
    let zadanie = otworz_zadanie(&adres, klucz, "application/vnd.github.sha", 30.0, &api)?;
    let d = &mut *ctx.d;
    let wynik = http_pobierz_male(d, &zadanie, Some(200), ctx.przerwanie);
    let dane = match wynik {
        Ok(dane) => dane,
        Err(BladHttp::Http { kod, .. }) if r == REF_DOMYSLNY && (kod == 404 || kod == 422) => {
            return zdalna_wersja(ctx, REF_PRACY, klucz, env);
        }
        Err(e) => return Err(urzadzenie_http_blad(e, &format!("sprawdzenie wersji {r}"), klucz)),
    };
    let tekst = String::from_utf8_lossy(&dane);
    let sha = system::py_strip(&tekst).to_lowercase();
    if !dobry_sha(&sha) {
        return Err(BladAkt::akt(format!(
            "API GitHuba nie podało SHA dla {}.",
            system::repr_napisu(r)
        )));
    }
    Ok(sha)
}

fn quote_py(s: &str, safe: char) -> String {
    let mut wynik = String::new();
    for b in s.bytes() {
        let z = b as char;
        if z.is_ascii_alphanumeric() || matches!(z, '_' | '.' | '-' | '~') || z == safe {
            wynik.push(z);
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    wynik
}

/// `wyprzedza`: czy zainstalowana wersja jest nowsza od celu (status `ahead`).
pub fn wyprzedza(
    ctx: &mut Kontekst<'_>,
    obecna: Option<&str>,
    cel: &str,
    klucz: Option<&str>,
    env: &Map<String, Value>,
) -> Result<bool, BladAkt> {
    if prawda_wartosci(wartosc_env(env, FAKE)) || obecna.is_none() || obecna == Some(cel) {
        return Ok(false);
    }
    let api = ctx.d.api()?;
    let adres = format!("{api}/repos/{REPO_GH}/compare/{cel}...{}", obecna.unwrap_or_default());
    let zadanie = match otworz_zadanie(&adres, klucz, "application/vnd.github+json", 30.0, &api) {
        Ok(z) => z,
        Err(_) => return Ok(false),
    };
    let d = &mut *ctx.d;
    let dane = match http_pobierz_male(d, &zadanie, Some(8 << 20), ctx.przerwanie) {
        Ok(d) => d,
        Err(BladHttp::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(_) => return Ok(false),
    };
    let tekst = match std::str::from_utf8(&dane) {
        Ok(t) => t,
        Err(_) => return Ok(false),
    };
    let wartosc: Value = match serde_json::from_str(tekst) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    Ok(wartosc
        .as_object()
        .and_then(|m| m.get("status"))
        .and_then(Value::as_str)
        == Some("ahead"))
}

/// `nowe_zmiany`: (ile commitow brakuje, do 20 najnowszych, czy liczba pelna).
pub fn nowe_zmiany(
    ctx: &mut Kontekst<'_>,
    baza: Option<&str>,
    cel: &str,
    klucz: Option<&str>,
    env: &Map<String, Value>,
) -> Result<(i64, Vec<Value>, bool), BladAkt> {
    if prawda_wartosci(wartosc_env(env, FAKE)) {
        let mut wpis = Map::new();
        wpis.insert("sha".into(), Value::String(skroc_znaki(cel, 7)));
        wpis.insert("subject".into(), Value::String(format!("wersja z {FAKE}")));
        return Ok((1, vec![Value::Object(wpis)], true));
    }
    let Some(baza) = baza.filter(|b| !b.is_empty()) else {
        return Ok((1, Vec::new(), false));
    };
    let api = ctx.d.api()?;
    let adres = format!("{api}/repos/{REPO_GH}/commits?sha={cel}&per_page={ZMIANY_NAJWYZEJ}");
    let zadanie = match otworz_zadanie(&adres, klucz, "application/vnd.github+json", 30.0, &api) {
        Ok(z) => z,
        Err(_) => return Ok((1, Vec::new(), false)),
    };
    let d = &mut *ctx.d;
    let dane = match http_pobierz_male(d, &zadanie, Some(8 << 20), ctx.przerwanie) {
        Ok(d) => d,
        Err(BladHttp::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(_) => return Ok((1, Vec::new(), false)),
    };
    let tekst = match std::str::from_utf8(&dane) {
        Ok(t) => t,
        Err(_) => return Ok((1, Vec::new(), false)),
    };
    let lista: Value = match serde_json::from_str(tekst) {
        Ok(v) => v,
        Err(_) => return Ok((1, Vec::new(), false)),
    };
    let mut zmiany = Vec::new();
    if let Value::Array(elementy) = lista {
        for c in elementy {
            let mapa = c.as_object();
            let sha = mapa
                .and_then(|m| m.get("sha"))
                .filter(|v| prawdziwe(v))
                .map(tekst_wartosci)
                .unwrap_or_default();
            if sha == baza {
                return Ok((zmiany.len() as i64, zmiany[..zmiany.len().min(20)].to_vec(), true));
            }
            let temat = mapa
                .and_then(|m| m.get("commit"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("message"))
                .filter(|v| prawdziwe(v))
                .map(tekst_wartosci)
                .unwrap_or_default();
            let pierwsza = temat.split('\n').next().unwrap_or("");
            let temat = skroc_znaki(pierwsza, 200);
            let mut wpis = Map::new();
            wpis.insert("sha".into(), Value::String(skroc_znaki(&sha, 7)));
            wpis.insert("subject".into(), Value::String(temat));
            zmiany.push(Value::Object(wpis));
        }
    }
    let ile = (zmiany.len() as i64).max(1);
    let koniec = zmiany.len().min(20);
    Ok((ile, zmiany[..koniec].to_vec(), false))
}

fn kopiuj_drzewo(zrodlo: &Path, cel: &Path) -> Result<(), BladAkt> {
    fs::create_dir_all(cel).map_err(|e| BladAkt::Blad(Blad::systemu(e, cel)))?;
    let wpisy = fs::read_dir(zrodlo).map_err(|e| BladAkt::Blad(Blad::systemu(e, zrodlo)))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| BladAkt::Blad(Blad::systemu(e, zrodlo)))?;
        let nazwa = wpis.file_name();
        let nazwa_tekst = nazwa.to_string_lossy();
        if matches!(
            nazwa_tekst.as_ref(),
            ".git" | "__pycache__" | ".pytest_cache" | "node_modules"
        ) || nazwa_tekst.ends_with(".pyc")
        {
            continue;
        }
        let zrodlo_dziecka = wpis.path();
        let cel_dziecka = cel.join(&nazwa);
        let meta =
            fs::symlink_metadata(&zrodlo_dziecka).map_err(|e| BladAkt::Blad(Blad::systemu(e, &zrodlo_dziecka)))?;
        if meta.file_type().is_symlink() && !cfg!(windows) {
            let wskazanie =
                fs::read_link(&zrodlo_dziecka).map_err(|e| BladAkt::Blad(Blad::systemu(e, &zrodlo_dziecka)))?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&wskazanie, &cel_dziecka)
                .map_err(|e| BladAkt::Blad(Blad::systemu(e, &cel_dziecka)))?;
            #[cfg(not(unix))]
            let _ = (wskazanie, &cel_dziecka);
        } else if meta.is_dir() {
            kopiuj_drzewo(&zrodlo_dziecka, &cel_dziecka)?;
        } else {
            fs::copy(&zrodlo_dziecka, &cel_dziecka)
                .map_err(|e| BladAkt::Blad(Blad::systemu2(e, &zrodlo_dziecka, &cel_dziecka)))?;
        }
    }
    Ok(())
}

fn usun_plik_cicho(p: &Path) {
    let _ = fs::remove_file(p);
}

fn zamien_plik(z: &Path, na: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        if na.exists() {
            let _ = fs::remove_file(na);
        }
    }
    fs::rename(z, na)
}

/// `_pobierz_plik`: archiwum kodu strumieniem do pliku, 3 proby z przerwa.
pub fn pobierz_plik(
    ctx: &mut Kontekst<'_>,
    adres: &str,
    cel: &Path,
    klucz: Option<&str>,
    log: &mut LogFn<'_>,
) -> Result<(), BladAkt> {
    if let Some(rodzic) = cel.parent() {
        fs::create_dir_all(rodzic).map_err(|e| BladAkt::Blad(Blad::systemu(e, rodzic)))?;
    }
    let czesc = cel.with_file_name(format!(
        "{}.czesc",
        cel.file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    ));
    let mut ostatni: Option<BladHttp> = None;
    for proba in 0..3usize {
        let api = ctx.d.api()?;
        let accept = if adres.starts_with(&format!("{api}/")) {
            "application/vnd.github+json"
        } else {
            "application/octet-stream"
        };
        let zadanie = otworz_zadanie(adres, klucz, accept, 60.0, &api)?;
        let otwarcie = File::create(&czesc);
        let mut plik = match otwarcie {
            Ok(p) => p,
            Err(e) => {
                let powod = e.to_string();
                ostatni = Some(BladHttp::Siec {
                    nazwa: "OSError".to_owned(),
                    powod,
                });
                let s = if proba < 2 {
                    format!("    pobieranie przerwane (OSError), próba {} z 3", proba + 2)
                } else {
                    "    pobieranie przerwane (OSError)".to_owned()
                };
                log(&s)?;
                let pauza = (2f64.powi(proba as i32)).min(10.0);
                ctx.d.sen(pauza, ctx.przerwanie)?;
                continue;
            }
        };
        let mut razem = 0usize;
        let mut nastepny = 10usize << 20;
        let wynik = {
            let d = &mut *ctx.d;
            d.http(&zadanie, None, &mut |kawalek| {
                plik.write_all(kawalek)
                    .map_err(|e| BladAkt::Blad(Blad::systemu(e, &czesc)))?;
                razem += kawalek.len();
                if razem >= nastepny {
                    log(&format!("    {:.0} MB", razem as f64 / 1e6))?;
                    nastepny += 10 << 20;
                }
                Ok(())
            })
        };
        drop(plik);
        match wynik {
            Ok(()) => match zamien_plik(&czesc, cel) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    ostatni = Some(BladHttp::Siec {
                        nazwa: "OSError".to_owned(),
                        powod: e.to_string(),
                    });
                    let s = if proba < 2 {
                        format!("    pobieranie przerwane (OSError), próba {} z 3", proba + 2)
                    } else {
                        "    pobieranie przerwane (OSError)".to_owned()
                    };
                    log(&s)?;
                }
            },
            Err(BladHttp::Odbior(BladAkt::Przerwanie)) => {
                usun_plik_cicho(&czesc);
                return Err(BladAkt::Przerwanie);
            }
            Err(BladHttp::Odbior(BladAkt::Blad(Blad::System { zrodlo, .. }))) => {
                ostatni = Some(BladHttp::Siec {
                    nazwa: "OSError".to_owned(),
                    powod: zrodlo.to_string(),
                });
                let s = if proba < 2 {
                    format!("    pobieranie przerwane (OSError), próba {} z 3", proba + 2)
                } else {
                    "    pobieranie przerwane (OSError)".to_owned()
                };
                log(&s)?;
            }
            Err(BladHttp::Odbior(inny)) => {
                usun_plik_cicho(&czesc);
                return Err(inny);
            }
            Err(BladHttp::Przerwanie) => {
                usun_plik_cicho(&czesc);
                return Err(BladAkt::Przerwanie);
            }
            Err(BladHttp::Http { kod, naglowki }) => {
                ostatni = Some(BladHttp::Http { kod, naglowki });
            }
            Err(BladHttp::Urwane { nazwa }) => {
                ostatni = Some(BladHttp::Urwane { nazwa: nazwa.clone() });
                let s = if proba < 2 {
                    format!("    pobieranie przerwane ({nazwa}), próba {} z 3", proba + 2)
                } else {
                    format!("    pobieranie przerwane ({nazwa})")
                };
                log(&s)?;
            }
            Err(BladHttp::Siec { nazwa, powod }) => {
                ostatni = Some(BladHttp::Siec {
                    nazwa: nazwa.clone(),
                    powod,
                });
                let s = if proba < 2 {
                    format!("    pobieranie przerwane ({nazwa}), próba {} z 3", proba + 2)
                } else {
                    format!("    pobieranie przerwane ({nazwa})")
                };
                log(&s)?;
            }
        }
        if let Some(BladHttp::Http { kod, .. }) = &ostatni
            && matches!(kod, 401 | 403 | 404)
        {
            break;
        }
        let pauza = (2f64.powi(proba as i32)).min(10.0);
        ctx.d.sen(pauza, ctx.przerwanie)?;
    }
    usun_plik_cicho(&czesc);
    let blad = ostatni.unwrap_or(BladHttp::Siec {
        nazwa: "OSError".to_owned(),
        powod: "?".to_owned(),
    });
    Err(blad_http_pub(&blad, "pobranie kodu Jarva", klucz))
}

/// `pobierz_kod`: kod wersji `sha` w `<program>/app/<sha12>`.
pub fn pobierz_kod(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    sha: &str,
    r: &str,
    klucz: Option<&str>,
    env: &Map<String, Value>,
    log: &mut LogFn<'_>,
) -> Result<PathBuf, BladAkt> {
    let cel = sciezka_wiele(&u.program, &["app", &skroc_znaki(sha, 12)]);
    let start = sciezka_wiele(&cel, &["jarvo", "start.py"]);
    if start.is_file() && wersja_kodu(ctx, Some(&cel))?.as_deref() == Some(sha) {
        log(&format!(
            "kod {}: już jest ({})",
            skroc_znaki(sha, 12),
            tekst_sciezki(&cel)
        ))?;
        return Ok(cel);
    }
    let nazwa_cel = nazwa_sciezki(&cel);
    let nowy = cel.with_file_name(format!("{nazwa_cel}.new"));
    if fs::symlink_metadata(&nowy).is_ok() {
        let mut bledy = Vec::new();
        ctx.d.usun_drzewo(&nowy, &mut bledy);
    }
    let wynik_wewnatrz: Result<(), BladAkt> = (|| {
        if let Some(fake) = env_tekst(env, FAKE) {
            log(&format!(
                "kod {}: kopia z {fake} ({FAKE}, tylko próby)",
                skroc_znaki(sha, 12)
            ))?;
            let zrodlo = system::pathlib(std::ffi::OsStr::new(&fake));
            kopiuj_drzewo(&zrodlo, &nowy)?;
        } else {
            let api = ctx.d.api()?;
            let kod_url = ctx.d.kod_url()?;
            let adres = if klucz.is_some_and(|k| !k.is_empty()) {
                format!("{api}/repos/{REPO_GH}/tarball/{sha}")
            } else {
                format!("{kod_url}/{REPO_GH}/tar.gz/{sha}")
            };
            let archiwum = sciezka_wiele(&u.cache, &["pobrane", &format!("jarvo-{sha}.tar.gz")]);
            for proba in 1..=PROBY_ARCHIWUM {
                log(&format!("pobieram kod {} ({adres})", skroc_znaki(sha, 12)))?;
                pobierz_plik(ctx, &adres, &archiwum, klucz, log)?;
                let rozpakowanie = ctx.d.rozpakuj(&archiwum, &nowy);
                match rozpakowanie {
                    Ok(()) => {
                        usun_plik_cicho(&archiwum);
                        break;
                    }
                    Err(BladAkt::Wywolanie(w)) if w.archivum => {
                        let mut bledy = Vec::new();
                        ctx.d.usun_drzewo(&nowy, &mut bledy);
                        usun_plik_cicho(&archiwum);
                        let opis = format!("{}: {}", w.typ, skroc_znaki(&w.tekst, 160));
                        if proba == PROBY_ARCHIWUM {
                            return Err(BladAkt::akt(format!(
                                "archiwum kodu wersji {} jest uszkodzone ({opis}) także po ponownym pobraniu. \
                                 Spróbuj później jeszcze raz (jarvo update).",
                                skroc_znaki(sha, 12)
                            )));
                        }
                        log(&format!("    archiwum uszkodzone ({opis}): pobieram jeszcze raz"))?;
                    }
                    Err(e) => {
                        usun_plik_cicho(&archiwum);
                        return Err(e);
                    }
                }
            }
        }
        if !sciezka_wiele(&nowy, &["jarvo", "start.py"]).is_file() {
            return Err(BladAkt::akt(format!(
                "w kodzie wersji {} nie ma jarvo/start.py (zły ref?).",
                skroc_znaki(sha, 12)
            )));
        }
        fs::write(sciezka_join(&nowy, PLIK_WERSJI), format!("{sha}\n"))
            .map_err(|e| BladAkt::Blad(Blad::systemu(e, &nowy)))?;
        fs::write(sciezka_join(&nowy, PLIK_REFU), format!("{r}\n"))
            .map_err(|e| BladAkt::Blad(Blad::systemu(e, &nowy)))?;
        if fs::symlink_metadata(&cel).is_ok() {
            let mut bledy = Vec::new();
            ctx.d.usun_drzewo(&cel, &mut bledy);
        }
        zamien_plik(&nowy, &cel).map_err(|e| BladAkt::Blad(Blad::systemu2(e, &nowy, &cel)))?;
        Ok(())
    })();
    if let Err(e) = wynik_wewnatrz {
        let mut bledy = Vec::new();
        ctx.d.usun_drzewo(&nowy, &mut bledy);
        return Err(e);
    }
    Ok(cel)
}

/// `plik_panelu`: `<dane>/jarvo/state/update.json`.
pub fn plik_panelu(u: &Uklad) -> PathBuf {
    panel_sciezka(u)
}

/// `stan_panelu`: `<dane>/jarvo/state/update.json`.
pub fn stan_panelu(u: &Uklad) -> Value {
    srodowisko::wczytaj_json(&plik_panelu(u))
}

/// `zapisz_panel`: scalenie i zapis update.json dla panelu.
pub fn zapisz_panel(u: &Uklad, pola: &Map<String, Value>) {
    if !u.jarvo_dane().is_dir() {
        return;
    }
    let mut dane = match stan_panelu(u) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (k, v) in pola {
        dane.insert(k.clone(), v.clone());
    }
    dane.insert("mode".into(), Value::String("natywny".into()));
    dane.insert("auto".into(), Value::Bool(false));
    let tekst = format!("{}\n", json_dumps(&Value::Object(dane), None, false));
    zapisz_json_bezpiecznie(&plik_panelu(u), &tekst);
}

/// `_stan_po_sprawdzeniu`: „done” zostaje, „failed” tylko przy wersji starszej.
pub fn stan_po_sprawdzeniu(u: &Uklad, aktualne: bool) -> String {
    let s = stan_panelu(u);
    let stan_str = s
        .as_object()
        .and_then(|m| m.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if stan_str == "done" || (stan_str == "failed" && !aktualne) {
        stan_str.to_owned()
    } else {
        "idle".to_owned()
    }
}

/// `uzgodnij_wynik`: sprawdzenie najnowszej wersji zastepuje nieaktualny wynik „aktualne”.
pub fn uzgodnij_wynik(ctx: &mut Kontekst<'_>, u: &Uklad, obecna: &str, r: &str) -> Result<(), BladAkt> {
    let s = stan(u);
    let mapa = s.as_object();
    let wynik = mapa.and_then(|m| m.get("wynik")).and_then(Value::as_str);
    let wersja = mapa.and_then(|m| m.get("wersja")).and_then(Value::as_str);
    if matches!(wynik, Some("zaktualizowano" | "aktualne")) && wersja == Some(obecna) {
        return Ok(());
    }
    let kiedy = ctx.d.strftime("%Y-%m-%dT%H:%M:%S")?;
    let poprzednia = mapa.and_then(|m| m.get("wersja")).cloned().unwrap_or(Value::Null);
    let mut pola = Map::new();
    pola.insert("wynik".into(), Value::String("aktualne".into()));
    pola.insert("kiedy".into(), Value::String(kiedy));
    pola.insert("wersja".into(), Value::String(obecna.to_owned()));
    pola.insert("poprzednia".into(), poprzednia);
    pola.insert("cel".into(), Value::Null);
    pola.insert(
        "opis".into(),
        Value::String(format!("Działa wersja {obecna}, najnowsza na {r}.")),
    );
    zapisz_stan(u, &pola);
    Ok(())
}

fn resztka(nazwa: &str) -> bool {
    if nazwa.ends_with(".new") {
        return true;
    }
    for prefiks in [".stary-", ".usun-"] {
        if let Some(i) = nazwa.rfind(prefiks) {
            let reszta = &nazwa[i + prefiks.len()..];
            if !reszta.is_empty() && reszta.chars().all(|z| z.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn hex12(s: &str) -> bool {
    s.len() == 12 && s.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
}

fn hex8(s: &str) -> bool {
    s.len() == 8 && s.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
}

/// `do_sprzatniecia`: katalogi wersji, ktorych nie uzywa biezaca instalacja.
pub fn do_sprzatniecia(u: &Uklad) -> Vec<PathBuf> {
    let mut zostaja = sciezki_w(&srodowisko::biezace(u));
    if let Value::Object(mapa) = srodowisko::narzedzia(u) {
        for wpis in mapa.values() {
            if wpis.is_object() {
                zostaja.extend(sciezki_w(wpis));
            }
        }
    }
    let llama = srodowisko::wczytaj_json(&sciezka_join(&u.stan, "llama-server.json"));
    if llama.is_object() {
        zostaja.extend(sciezki_w(&llama));
    }
    let mut kandydaci = Vec::new();
    let mut poziomy = vec![
        sciezka_join(&u.program, "app"),
        sciezka_join(&u.program, "hermes"),
        sciezka_join(&u.program, "venvs"),
        sciezka_join(&u.program, "web-dist"),
    ];
    poziomy.extend(katalogi_w(&sciezka_join(&u.program, "narzedzia")));
    for poziom in poziomy {
        for k in katalogi_w(&poziom) {
            if !w_uzyciu(&k, &zostaja) {
                kandydaci.push(k);
            }
        }
    }
    kandydaci.extend(stare_node_floty(u, &zostaja));
    kandydaci
}

/// `stare_node_floty`: `<program>/node-floty/<skrot locka>` poza biezacym i poprzednim.
pub fn stare_node_floty(u: &Uklad, zostaja: &HashSet<String>) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let mut wersje = Vec::new();
    for k in katalogi_w(&sciezka_join(&u.program, "node-floty")) {
        let nazwa = nazwa_sciezki(&k);
        if resztka(&nazwa) {
            wynik.push(k);
        } else if hex12(&nazwa) && !w_uzyciu(&k, zostaja) {
            wersje.push(k);
        }
    }
    let czas = |k: &Path| -> f64 {
        let znacznik = sciezka_join(k, ".jarvo-lock");
        let p = if znacznik.is_file() { znacznik } else { k.to_path_buf() };
        fs::metadata(&p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64())
    };
    let mut pary: Vec<(PathBuf, f64)> = wersje.into_iter().map(|k| (k.clone(), czas(&k))).collect();
    pary.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    wynik.extend(pary.into_iter().skip(1).map(|(k, _)| k));
    wynik
}

fn zbierz_sha256(v: &Value, wynik: &mut HashSet<String>) {
    match v {
        Value::Object(mapa) => {
            if let Some(Value::String(s)) = mapa.get("sha256")
                && s.len() == 64
                && s.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
            {
                wynik.insert(s[..16].to_owned());
            }
            for x in mapa.values() {
                zbierz_sha256(x, wynik);
            }
        }
        Value::Array(lista) => {
            for x in lista {
                zbierz_sha256(x, wynik);
            }
        }
        _ => {}
    }
}

/// `stare_archiwa`: pliki w `<cache>/pobrane` nieznane manifestowi i resztki pobran.
pub fn stare_archiwa(u: &Uklad, app: &Path) -> Vec<PathBuf> {
    let lock_path = sciezka_wiele(app, &[crate::manifest::LOCK[0], crate::manifest::LOCK[1]]);
    let dane = match fs::read_to_string(&lock_path) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let lock: Value = match serde_json::from_str(&dane) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut znane = HashSet::new();
    zbierz_sha256(&lock, &mut znane);
    let katalog = sciezka_wiele(&u.cache, &["pobrane"]);
    let Ok(wpisy) = fs::read_dir(&katalog) else {
        return Vec::new();
    };
    let mut wynik = Vec::new();
    for wpis in wpisy.flatten() {
        let Ok(ft) = wpis.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let znaki: Vec<char> = nazwa.chars().collect();
        let szesnastka = znaki.len() >= 17
            && znaki[16] == '-'
            && znaki[..16]
                .iter()
                .all(|z| z.is_ascii_digit() || ('a'..='f').contains(z));
        let prefiks: String = znaki[..znaki.len().min(16)].iter().collect();
        let znany = szesnastka && znane.contains(&prefiks);
        let archiwum = znaki.len() == 53
            && nazwa.starts_with("jarvo-")
            && nazwa.ends_with(".tar.gz")
            && znaki[6..46]
                .iter()
                .all(|z| z.is_ascii_digit() || ('a'..='f').contains(z));
        if (szesnastka && !znany) || archiwum || nazwa.ends_with(".czesc") {
            wynik.push(system::pathlib(wpis.path().as_os_str()));
        }
    }
    wynik
}

/// `programy_wersji`: nazwy programow, ktore daja wersje Jarva (bez wielkosci liter).
pub fn programy_wersji(u: &Uklad) -> HashSet<String> {
    let mut nazwy: HashSet<String> = PROGRAMY_JARVA.iter().map(|x| (*x).to_owned()).collect();
    if let Value::Object(mapa) = srodowisko::narzedzia(u) {
        for wpis in mapa.values() {
            let Some(wpis) = wpis.as_object() else { continue };
            let mut katalogi: Vec<String> = Vec::new();
            if let Some(k) = wpis.get("katalog").filter(|v| prawdziwe(v)) {
                katalogi.push(tekst_wartosci(k));
            }
            if let Some(Value::Array(bin)) = wpis.get("bin") {
                for k in bin {
                    if prawdziwe(k) {
                        katalogi.push(tekst_wartosci(k));
                    }
                }
            }
            for k in katalogi {
                if let Ok(wpisy) = fs::read_dir(&k) {
                    for w in wpisy.flatten() {
                        let nazwa = w.file_name().to_string_lossy().to_lowercase();
                        if nazwa.ends_with(".exe") {
                            nazwy.insert(nazwa);
                        }
                    }
                }
            }
        }
    }
    nazwy
}

/// `niewidoczne`: Windows procesy bez widocznej sciezki o nazwie programu Jarva.
pub fn niewidoczne(u: &Uklad, lista: &[Proces], z: &mut dyn Zaplecze) -> Result<Vec<Proces>, BladAkt> {
    if !cfg!(windows) {
        return Ok(Vec::new());
    }
    let pid = z.pid()?;
    let nasza = z.sesja(pid)?;
    let Some(nasza) = nasza else {
        return Ok(Vec::new());
    };
    let nazwy = programy_wersji(u);
    let mut wynik = Vec::new();
    for p in lista {
        if p.pid == pid || isabs(&p.program) || !p.polecenie.is_empty() || !nazwy.contains(&p.program.to_lowercase()) {
            continue;
        }
        if z.sesja(p.pid)? == Some(nasza) {
            wynik.push(p.clone());
        }
    }
    Ok(wynik)
}

/// `wolno_czytac`: czy skaner odwolan moze otworzyc plik o tej nazwie.
pub fn wolno_czytac(p: &Path) -> bool {
    let n = nazwa_sciezki(p).to_lowercase();
    if n == "env"
        || n.ends_with(".env")
        || n.ends_with(".token")
        || n == "auth.json"
        || n.contains("credential")
        || n.contains("sejf")
    {
        return false;
    }
    for slowo in ["token", "key", "secret", "pass", "haslo", "klucz", "auth", "cookie"] {
        if n.contains(slowo) {
            return false;
        }
    }
    true
}

/// `miejsca_odwolan`: pliki, w ktorych moze stac bezwzgledna sciezka wersji: (plik, tylko czytelne dla innych).
pub fn miejsca_odwolan(u: &Uklad, dom: &Path) -> Vec<(PathBuf, bool)> {
    let konfig = sciezka_join(&u.jarvo_dane(), "konfig");
    let mut pliki: Vec<(PathBuf, bool)> = Vec::new();
    for wzor in ["*.json", "*.yaml", "*.yml"] {
        for p in glob_w(&konfig, wzor) {
            pliki.push((p, false));
        }
    }
    for p in glob_w(&u.dane, "profiles/*/memories/*.md") {
        pliki.push((p, false));
    }
    for p in glob_w(&sciezka_wiele(dom, &[".local", "bin"]), "*") {
        pliki.push((p, true));
    }
    if cfg!(target_os = "linux") {
        let jednostki = sciezka_wiele(dom, &[".config", "systemd", "user"]);
        for wzor in ["*.service", "*.timer"] {
            for p in glob_w(&jednostki, wzor) {
                pliki.push((p, false));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for p in glob_w(&sciezka_wiele(dom, &["Library", "LaunchAgents"]), "*.plist") {
            pliki.push((p, false));
        }
    }
    if cfg!(windows)
        && let Some(appdata) = std::env::var("APPDATA").ok().filter(|s| !s.is_empty())
    {
        let start = sciezka_wiele(
            &system::pathlib(std::ffi::OsStr::new(&appdata)),
            &["Microsoft", "Windows", "Start Menu", "Programs", "Startup"],
        );
        for wzor in ["*.cmd", "*.bat", "*.ps1", "*.vbs"] {
            for p in glob_w(&start, wzor) {
                pliki.push((p, false));
            }
        }
    }
    pliki.into_iter().filter(|(p, _)| wolno_czytac(p)).collect()
}

pub fn linie_pliku(ctx: &mut Kontekst<'_>, p: &Path, publiczne: bool) -> Result<Vec<String>, BladAkt> {
    if !wolno_czytac(p) {
        return Ok(Vec::new());
    }
    let meta = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(_) => return Ok(Vec::new()),
    };
    if meta.file_type().is_symlink() {
        return Ok(match fs::read_link(p) {
            Ok(cel) => vec![cel.to_string_lossy().into_owned()],
            Err(_) => Vec::new(),
        });
    }
    if !meta.file_type().is_file() || meta.len() as usize > MAX_PLIKU {
        return Ok(Vec::new());
    }
    if publiczne && !cfg!(windows) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o044 == 0 {
                return Ok(Vec::new());
            }
        }
    }
    let dane = match ctx.d.czytaj_plik(p, MAX_PLIKU) {
        Ok(d) => d,
        Err(BladAkt::Wywolanie(w)) if w.oserror => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let poczatek = &dane[..dane.len().min(8192)];
    if poczatek.contains(&0) {
        return Ok(Vec::new());
    }
    let tekst = String::from_utf8_lossy(&dane);
    Ok(splitlines_py(&tekst))
}

/// `odwolania`: (zrodlo, numer linii, linia) z plikow i harmonogramow.
pub fn odwolania(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    z: &mut dyn Zaplecze,
    dom: Option<&Path>,
) -> Result<Vec<(String, usize, String)>, BladAkt> {
    let dom_wartosc;
    let dom = match dom {
        Some(d) => d,
        None => {
            dom_wartosc = system::dom().map_err(BladAkt::Blad)?;
            &dom_wartosc
        }
    };
    let mut wynik = Vec::new();
    for (p, publiczne) in miejsca_odwolan(u, dom) {
        let linie = linie_pliku(ctx, &p, publiczne)?;
        for (nr, linia) in linie.into_iter().enumerate() {
            wynik.push((tekst_sciezki(&p), nr + 1, linia));
        }
    }
    let (argv, opis): (Vec<&str>, &str) = if cfg!(windows) {
        (vec!["schtasks", "/Query", "/XML"], "Harmonogram zadań")
    } else {
        (vec!["crontab", "-l"], "crontab")
    };
    let argv: Vec<String> = argv.into_iter().map(str::to_owned).collect();
    match z.wykonaj(&argv) {
        Ok((0, tekst)) => {
            for (nr, linia) in splitlines_py(&tekst).into_iter().enumerate() {
                wynik.push((opis.to_owned(), nr + 1, linia));
            }
        }
        Ok(_) => {}
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(_) => {}
    }
    Ok(wynik)
}

fn znajdz_podciag(tekst: &[char], wzor: &[char]) -> Option<usize> {
    if wzor.is_empty() {
        return Some(0);
    }
    if wzor.len() > tekst.len() {
        return None;
    }
    for i in 0..=tekst.len() - wzor.len() {
        if tekst[i..i + wzor.len()] == *wzor {
            return Some(i);
        }
    }
    None
}

/// `odwolanie_do`: pierwsze odwolanie do katalogu `k` (lub czegos w nim).
pub fn odwolanie_do(
    ctx: &mut Kontekst<'_>,
    k: &Path,
    linie: &[(String, usize, String)],
) -> Result<Option<(String, usize, String)>, BladAkt> {
    let nazwa = nazwa_sciezki(k).to_lowercase();
    let nazwa_znaki: Vec<char> = nazwa.chars().collect();
    for (zrodlo, nr, linia) in linie {
        let niska = linia.to_lowercase();
        if !niska.contains(&nazwa) {
            continue;
        }
        let warianty: Vec<String> = if linia.contains("\\\\") {
            vec![linia.clone(), linia.replace("\\\\", "\\")]
        } else {
            vec![linia.clone()]
        };
        let mut pasuje = false;
        for w in &warianty {
            if ctx.d.zawiera_sciezke(w, k) {
                pasuje = true;
                break;
            }
        }
        if !pasuje {
            continue;
        }
        let linia_znaki: Vec<char> = linia.chars().collect();
        let niska_znaki: Vec<char> = niska.chars().collect();
        let Some(i) = znajdz_podciag(&niska_znaki, &nazwa_znaki) else {
            continue;
        };
        let mut a = i;
        while a > 0 && !znak_w_granicy(linia_znaki[a - 1]) {
            a -= 1;
        }
        let mut b = i + nazwa_znaki.len();
        while b < linia_znaki.len() && !znak_w_granicy(linia_znaki[b]) {
            b += 1;
        }
        let sciezka: String = linia_znaki[a..b.min(linia_znaki.len())].iter().collect();
        return Ok(Some((zrodlo.clone(), *nr, sciezka)));
    }
    Ok(None)
}

fn nazwa_venvu(nazwa: &str) -> Option<String> {
    if let Some(pos) = nazwa.rfind('-') {
        let suf = &nazwa[pos + 1..];
        if hex8(suf) {
            let przed = &nazwa[..pos];
            if let Some(pos2) = przed.rfind('-') {
                let suf2 = &przed[pos2 + 1..];
                if hex12(suf2) && pos2 > 0 {
                    return Some(przed[..pos2].to_owned());
                }
            }
        }
        if hex12(suf) && pos > 0 {
            return Some(nazwa[..pos].to_owned());
        }
    }
    None
}

/// `rada_odwolania`: jak naprawic odwolanie do wersji `k`.
pub fn rada_odwolania(ctx: &mut Kontekst<'_>, u: &Uklad, k: &Path) -> Result<String, BladAkt> {
    if let Some(stala) = srodowisko::stala_wersji(u, k) {
        return Ok(format!(
            "wpisz tam stałą ścieżkę {} zamiast {}",
            tekst_sciezki(&stala),
            tekst_sciezki(k)
        ));
    }
    let katalog_venv = ctx.d.venvy_katalog()?;
    let rodzic = k
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let nazwa = nazwa_sciezki(k);
    if rodzic.as_deref() == Some(katalog_venv.as_str())
        && let Some(bez) = nazwa_venvu(&nazwa)
        && let Some(zmienna) = ctx.d.venvy_zmienna(&bez)?
    {
        return Ok(format!(
            "wpisz tam zmienną ${zmienna} procesów Jarva (Python bieżącego venvu) zamiast {}",
            tekst_sciezki(k)
        ));
    }
    Ok("wpisz tam ścieżkę bieżącej wersji z <program>/current.json albo <stan>/narzedzia.json".to_owned())
}

/// `sprzataj`: usuniecie starych wersji poza uzywanymi i stare archiwa.
pub fn sprzataj(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    z: &mut dyn Zaplecze,
    log: &mut LogFn<'_>,
    app: Option<&Path>,
    dom: Option<&Path>,
) -> Result<Value, BladAkt> {
    let mut wynik = Map::new();
    wynik.insert("usuniete".into(), Value::Array(Vec::new()));
    wynik.insert("w_uzyciu".into(), Value::Array(Vec::new()));
    wynik.insert("bledy".into(), Value::Array(Vec::new()));
    wynik.insert("zwolnione_mb".into(), Value::from(0.0));
    wynik.insert("wstrzymane".into(), Value::Array(Vec::new()));
    let mut kandydaci = do_sprzatniecia(u);
    if kandydaci.is_empty() && !u.cache.is_dir() {
        return Ok(Value::Object(wynik));
    }
    let lista = if kandydaci.is_empty() { Vec::new() } else { z.procesy()? };
    let nieznane = if kandydaci.is_empty() {
        Vec::new()
    } else {
        niewidoczne(u, &lista, z)?
    };
    if !nieznane.is_empty() {
        let opisy: Vec<Value> = nieznane.iter().take(5).map(|p| Value::String(p.opis())).collect();
        wynik.insert("wstrzymane".into(), Value::Array(opisy));
        let pierwsze: Vec<String> = nieznane.iter().take(3).map(Proces::opis).collect();
        log(&format!(
            "stare wersje zostają: działa {}, a nie widzę, z którego katalogu (np. uruchomiony jako \
             administrator); usunie je następna aktualizacja",
            pierwsze.join(", ")
        ))?;
        kandydaci = Vec::new();
    }
    let pomin: HashSet<i32> = HashSet::new();
    let mut zwolnione: i64 = 0;
    let katalog_venv = ctx.d.venvy_katalog()?;
    let wersje: Vec<PathBuf> = kandydaci
        .iter()
        .filter(|k| {
            let rodzic = k.parent();
            let nazwa_rodzica = rodzic
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            let dziadek = rodzic.and_then(Path::parent);
            (nazwa_rodzica.as_deref() == Some("app") || nazwa_rodzica.as_deref() == Some(katalog_venv.as_str()))
                && dziadek.map(Path::to_path_buf) == Some(system::pathlib(u.program.as_os_str()))
        })
        .cloned()
        .collect();
    let linie = if wersje.is_empty() {
        Vec::new()
    } else {
        odwolania(ctx, u, z, dom)?
    };
    for k in kandydaci {
        let stala = srodowisko::stala_wersji(u, &k);
        let mut uzywajacy = ctx.d.uzywaja(&k, &lista, &pomin);
        if uzywajacy.is_empty()
            && let Some(stala) = &stala
        {
            uzywajacy = przez_stala(ctx, stala, &lista, &pomin)?;
        }
        if !uzywajacy.is_empty() {
            let mut wpis = Map::new();
            wpis.insert("katalog".into(), Value::String(tekst_sciezki(&k)));
            wpis.insert(
                "procesy".into(),
                Value::Array(uzywajacy.iter().take(5).map(|p| Value::String(p.opis())).collect()),
            );
            if let Some(Value::Array(lista_w)) = wynik.get_mut("w_uzyciu") {
                lista_w.push(Value::Object(wpis));
            }
            let opisy: Vec<String> = uzywajacy.iter().take(3).map(Proces::opis).collect();
            log(&format!(
                "zostaje {} (używa go {})",
                tekst_sciezki(&k),
                opisy.join(", ")
            ))?;
            continue;
        }
        let odw = if wersje.contains(&k) {
            odwolanie_do(ctx, &k, &linie)?
        } else {
            None
        };
        if let Some((zrodlo, nr, sciezka)) = odw {
            let mut wpis = Map::new();
            wpis.insert("katalog".into(), Value::String(tekst_sciezki(&k)));
            wpis.insert("procesy".into(), Value::Array(Vec::new()));
            wpis.insert("odwolanie".into(), Value::String(format!("{zrodlo}:{nr}")));
            if let Some(Value::Array(lista_w)) = wynik.get_mut("w_uzyciu") {
                lista_w.push(Value::Object(wpis));
            }
            let rada = rada_odwolania(ctx, u, &k)?;
            log(&format!(
                "zostaje {}: odwołuje się do niego {zrodlo}:{nr} ({sciezka}); {rada}, a po poprawce usunie go \
                 następna aktualizacja",
                tekst_sciezki(&k)
            ))?;
            continue;
        }
        let bajty = ctx.d.rozmiar(&k);
        let nazwa_k = nazwa_sciezki(&k);
        let cel = if resztka(&nazwa_k) {
            k.clone()
        } else {
            let teraz = ctx.d.teraz()? as i64;
            k.with_file_name(format!("{nazwa_k}.usun-{teraz}"))
        };
        if cel != k
            && let Err(e) = fs::rename(&k, &cel)
        {
            let opis = e
                .raw_os_error()
                .map(system::opis_bledu)
                .unwrap_or_else(|| e.to_string());
            let mut wpis = Map::new();
            wpis.insert("katalog".into(), Value::String(tekst_sciezki(&k)));
            wpis.insert(
                "procesy".into(),
                Value::Array(vec![Value::String(format!("zajęty ({opis})"))]),
            );
            if let Some(Value::Array(lista_w)) = wynik.get_mut("w_uzyciu") {
                lista_w.push(Value::Object(wpis));
            }
            log(&format!("zostaje {}: zajęty ({opis})", tekst_sciezki(&k)))?;
            continue;
        }
        let mut bledy = Vec::new();
        if ctx.d.usun_drzewo(&cel, &mut bledy) {
            if let Some(Value::Array(lista_u)) = wynik.get_mut("usuniete") {
                lista_u.push(Value::String(tekst_sciezki(&k)));
            }
            zwolnione += bajty;
            log(&format!(
                "usunięty {} ({:.0} MB)",
                tekst_sciezki(&k),
                bajty as f64 / 1e6
            ))?;
            if k.parent()
                .and_then(|p| p.file_name())
                .map(|n| n == "web-dist")
                .unwrap_or(false)
            {
                let opis = k.with_file_name(format!("{}.json", nazwa_sciezki(&k)));
                let _ = fs::remove_file(opis);
            }
        } else {
            let skrocone: Vec<Value> = bledy.iter().take(5).map(|b| Value::String(b.clone())).collect();
            if let Some(Value::Array(lista_b)) = wynik.get_mut("bledy") {
                lista_b.extend(skrocone);
            }
            log(&format!(
                "nie cały {}: {} (dokończy następna aktualizacja)",
                tekst_sciezki(&k),
                bledy.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
            ))?;
        }
    }
    let app_path = match app {
        Some(a) => a.to_path_buf(),
        None => ctx.d.katalog_aplikacji(u)?,
    };
    for p in stare_archiwa(u, &app_path) {
        if let Ok(meta) = fs::metadata(&p) {
            let bajty = meta.len() as i64;
            if fs::remove_file(&p).is_ok() {
                zwolnione += bajty;
                if let Some(Value::Array(lista_u)) = wynik.get_mut("usuniete") {
                    lista_u.push(Value::String(tekst_sciezki(&p)));
                }
            }
        }
    }
    wynik.insert(
        "zwolnione_mb".into(),
        Value::from(zaokraglij(zwolnione as f64 / 1e6, 1)),
    );
    Ok(Value::Object(wynik))
}

/// `_przez_stala`: procesy ze stala sciezka w programie albo wierszu polecenia.
pub fn przez_stala(
    _ctx: &mut Kontekst<'_>,
    link: &Path,
    lista: &[Proces],
    pomin: &HashSet<i32>,
) -> Result<Vec<Proces>, BladAkt> {
    let abspath = system::abspath(link.as_os_str()).map_err(|e| BladAkt::Blad(Blad::bez_sciezki(e)))?;
    let rodzic = link.parent().unwrap_or_else(|| Path::new("."));
    let real = system::realpath(rodzic.as_os_str()).map_err(|e| BladAkt::Blad(Blad::bez_sciezki(e)))?;
    let nazwa = nazwa_sciezki(link);
    let drugi = system::pathlib(real.join(&nazwa).as_os_str());
    let mut postaci: HashSet<String> = HashSet::new();
    postaci.insert(tekst_sciezki(&abspath));
    postaci.insert(tekst_sciezki(&drugi));
    if cfg!(windows) {
        let z: HashSet<String> = postaci.iter().map(|x| x.replace('\\', "/")).collect();
        postaci.extend(z);
    }
    if cfg!(windows) || cfg!(target_os = "macos") {
        let z: HashSet<String> = postaci.iter().map(|x| x.to_lowercase()).collect();
        postaci = z;
    }
    let jest = |tekst: &str| -> bool {
        let t = if cfg!(windows) || cfg!(target_os = "macos") {
            tekst.to_lowercase()
        } else {
            tekst.to_owned()
        };
        for x in &postaci {
            let mut od = 0;
            while let Some(i) = t[od..].find(x) {
                let i = od + i;
                let koniec = i + x.len();
                if koniec == t.len() || t[koniec..].starts_with(['\\', '/', '"', '\'', ' ', '\t']) {
                    return true;
                }
                od = i + 1;
            }
        }
        false
    };
    Ok(lista
        .iter()
        .filter(|p| !pomin.contains(&p.pid) && (jest(&p.program) || jest(&p.polecenie)))
        .cloned()
        .collect())
}

/// `_json_z`: pierwszy obiekt JSON w tekscie (np. w wyjsciu doctora).
pub fn json_z(tekst: &str) -> Option<Value> {
    let bajty = tekst.as_bytes();
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == b'{' {
            let mut deser = serde_json::Deserializer::from_str(&tekst[i..]).into_iter::<Value>();
            if let Some(Ok(v)) = deser.next()
                && v.is_object()
            {
                return Some(v);
            }
        }
        i += 1;
    }
    None
}

/// `opis_liczby_zmian`: polska odmiana liczby zmian.
pub fn opis_liczby_zmian(n: i64, pelna: bool) -> String {
    let rzeczownik = if n == 1 {
        "nowa zmiana"
    } else if (2..=4).contains(&n.rem_euclid(10)) && !(12..=14).contains(&n.rem_euclid(100)) {
        "nowe zmiany"
    } else {
        "nowych zmian"
    };
    format!("{}{n} {rzeczownik}", if pelna { "" } else { "co najmniej " })
}

/// `regresje`: (regresje, nowe bledy) z wynikow doctora.
pub fn regresje(przed: Option<&Value>, po: Option<&Value>) -> (Vec<String>, Vec<String>) {
    fn stany(d: Option<&Value>) -> BTreeMap<String, String> {
        let mut wynik = BTreeMap::new();
        let Some(Value::Object(mapa)) = d else {
            return wynik;
        };
        let Some(Value::Array(lista)) = mapa.get("wyniki") else {
            return wynik;
        };
        for w in lista {
            if let Value::Object(w) = w {
                let nazwa = w.get("nazwa").map(tekst_wartosci).unwrap_or_else(|| "None".to_owned());
                let stan = w.get("stan").map(tekst_wartosci).unwrap_or_else(|| "None".to_owned());
                wynik.insert(nazwa, stan);
            }
        }
        wynik
    }
    let a = stany(przed);
    let b = stany(po);
    let mut reg = Vec::new();
    let mut nowe = Vec::new();
    for (n, s) in &b {
        if s == "blad" {
            match a.get(n) {
                Some(przed_stan) => {
                    if przed_stan != "blad" {
                        reg.push(n.clone());
                    }
                }
                None => nowe.push(n.clone()),
            }
        }
    }
    (reg, nowe)
}

/// `_pisz`: wiersz na ekran; przy zerwanym strumieniu przekierowanie do devnull.
pub fn pisz_bezpiecznie(
    tekst: &str,
    pisze: &mut dyn FnMut(&str) -> Result<(), BladAkt>,
    devnull: &mut dyn FnMut(),
) -> Result<(), BladAkt> {
    match pisze(tekst) {
        Ok(()) => Ok(()),
        Err(BladAkt::Wywolanie(w)) if w.oserror || w.typ == "ValueError" => {
            devnull();
            Ok(())
        }
        Err(BladAkt::Blad(Blad::System { .. }))
        | Err(BladAkt::Blad(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        })) => {
            devnull();
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn domyslny_teraz() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `karty_w_toku`: karty kanbana, tury rozmow panelu i podagenci w tle.
pub fn karty_w_toku(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<Vec<String>, BladAkt> {
    let teraz = ctx.d.teraz()?;
    let db1 = sciezka_join(&u.dane, "kanban.db");
    let db2 = sciezka_wiele(&u.dane, &["jarvo", "state", "rozmowy.db"]);
    let sql2 = format!(
        "SELECT id, agent, 'tura rozmowy w panelu' FROM przebiegi WHERE zaplecze = 'hermes' AND stan IN ({}) \
         AND COALESCE(ostatnie_zdarzenie_at, utworzony_at) > ? ORDER BY id",
        vec!["?"; PRZEBIEGI_W_TOKU.len()].join(",")
    );
    let mut parametry2: Vec<Value> = PRZEBIEGI_W_TOKU
        .iter()
        .map(|x| Value::String((*x).to_owned()))
        .collect();
    parametry2.push(Value::from(teraz - PRZEBIEG_SWIEZY_S));
    let zapytania = vec![
        (
            db1,
            "SELECT id, assignee, title FROM tasks WHERE status = 'running' ORDER BY id".to_owned(),
            Vec::new(),
        ),
        (db2, sql2, parametry2),
    ];
    let mut wynik = Vec::new();
    for (db, sql, parametry) in zapytania {
        match fs::metadata(&db) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(BladAkt::akt(format!(
                    "Nie można sprawdzić pracy agentów: {} ({}).",
                    nazwa_sciezki(&db),
                    Blad::systemu(e, &db)
                )));
            }
        }
        let wiersze = match ctx.d.sqlite(&db, &sql, &parametry) {
            Ok(w) => w,
            Err(BladSqlite::BrakTabeli) => continue,
            Err(BladSqlite::Inny(e)) => {
                return Err(BladAkt::akt(format!(
                    "Nie można sprawdzić pracy agentów: {} ({}).",
                    nazwa_sciezki(&db),
                    e
                )));
            }
        };
        for wiersz in wiersze {
            let i = wiersz.first().map(tekst_wartosci).unwrap_or_default();
            let a = match wiersz.get(1) {
                Some(v) if prawdziwe(v) => tekst_wartosci(v),
                _ => "?".to_owned(),
            };
            let t = match wiersz.get(2) {
                Some(v) if prawdziwe(v) => skroc_znaki(&tekst_wartosci(v), 70),
                _ => String::new(),
            };
            wynik.push(format!("{i} {a}: {t}"));
        }
    }
    wynik.extend(podagenci_w_toku(ctx, u)?);
    wynik.extend(praca_poza_panelem(ctx, u)?);
    Ok(wynik)
}

/// `_klucz_pracy`: staly klucz pracy z wpisu `karty_w_toku`.
pub fn klucz_pracy(wpis: &str) -> String {
    wpis.split(':').next().unwrap_or("").to_owned()
}

/// `praca_poza_panelem`: tury agentow spoza panelu z `praca.json`.
pub fn praca_poza_panelem(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<Vec<String>, BladAkt> {
    let plik = sciezka_wiele(&u.dane, &["jarvo", "state", "praca.json"]);
    let meta = match fs::metadata(&plik) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64());
    if ctx.d.teraz()? - mtime > PRACA_SWIEZA_S {
        return Ok(Vec::new());
    }
    let dane = match fs::read(&plik) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let tekst = match std::str::from_utf8(&dane) {
        Ok(t) => t,
        Err(_) => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let praca: Value = match serde_json::from_str(tekst) {
        Ok(v) => v,
        Err(_) => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let Some(mapa) = praca.as_object() else {
        return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
    };
    let Some(at) = mapa.get("at") else {
        return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
    };
    let at = match at {
        Value::Number(n) => match n.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => {
                return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
            }
        },
        _ => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let Some(Value::Array(opis)) = mapa.get("opis") else {
        return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
    };
    if ctx.d.teraz()? - at > PRACA_SWIEZA_S {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    for x in opis {
        let tekst = tekst_wartosci(x);
        if !tekst.starts_with("s:") {
            wynik.push(format!("praca {tekst}"));
        }
    }
    Ok(wynik)
}

fn koniec_podagenta(tekst: &str) -> bool {
    for linia in tekst.split('\n') {
        let znaki: Vec<char> = linia.chars().collect();
        if znaki.is_empty() || system::py_isspace(znaki[0]) {
            continue;
        }
        let mut i = 0;
        while i < znaki.len() && !system::py_isspace(znaki[i]) {
            i += 1;
        }
        let reszta: String = znaki[i..].iter().collect();
        if !reszta.starts_with(" final") {
            continue;
        }
        let mut j = i + " final".len();
        while j < znaki.len() && system::py_isspace(znaki[j]) {
            j += 1;
        }
        if j >= znaki.len() || znaki[j] != '|' {
            continue;
        }
        j += 1;
        while j < znaki.len() && system::py_isspace(znaki[j]) {
            j += 1;
        }
        let od: String = znaki[j..].iter().collect();
        let od = od.strip_prefix("end ").unwrap_or(&od);
        let Some(dalej) = od.strip_prefix("status=") else {
            continue;
        };
        let mut liczba = 0;
        for z in dalej.chars() {
            if z.is_alphanumeric() || z == '_' {
                liczba += 1;
            } else {
                break;
            }
        }
        if liczba > 0 {
            return true;
        }
    }
    false
}

enum DelegacjaBlad {
    BrakPliku,
    Inny,
}

fn czytaj_delegacje(
    ctx: &mut Kontekst<'_>,
    manifest: &Path,
    start_bramy: f64,
) -> Result<Option<Vec<Value>>, DelegacjaBlad> {
    let mtime = |p: &Path| -> Result<f64, io::Error> {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .map(|t| t.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()))
    };
    let mut ostatni = match mtime(manifest) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(DelegacjaBlad::BrakPliku),
        Err(_) => return Err(DelegacjaBlad::Inny),
    };
    let rodzic = manifest.parent().unwrap_or_else(|| Path::new("."));
    for p in glob_w(rodzic, "task-*.log") {
        match mtime(&p) {
            Ok(t) => {
                if t > ostatni {
                    ostatni = t;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(DelegacjaBlad::BrakPliku),
            Err(_) => return Err(DelegacjaBlad::Inny),
        }
    }
    let teraz = ctx.d.teraz().map_err(|_| DelegacjaBlad::Inny)?;
    if ostatni < start_bramy.max(teraz - PRZEBIEG_SWIEZY_S) {
        return Ok(None);
    }
    let dane = match fs::read(manifest) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(DelegacjaBlad::BrakPliku),
        Err(_) => return Err(DelegacjaBlad::Inny),
    };
    let tekst = match std::str::from_utf8(&dane) {
        Ok(t) => t,
        Err(_) => return Err(DelegacjaBlad::Inny),
    };
    let wartosc: Value = serde_json::from_str(tekst).map_err(|_| DelegacjaBlad::Inny)?;
    let Some(Value::Array(zadania)) = wartosc.as_object().and_then(|m| m.get("tasks")) else {
        return Err(DelegacjaBlad::Inny);
    };
    Ok(Some(zadania.clone()))
}

fn czesci_sciezki(p: &Path) -> Vec<String> {
    let mut wynik = Vec::new();
    #[cfg(unix)]
    {
        use std::path::Component;
        for c in p.components() {
            match c {
                Component::RootDir => wynik.push("/".to_owned()),
                Component::Normal(x) => wynik.push(x.to_string_lossy().into_owned()),
                Component::CurDir => {}
                Component::ParentDir => wynik.push("..".to_owned()),
                Component::Prefix(_) => {}
            }
        }
    }
    #[cfg(windows)]
    {
        use std::path::Component;
        for c in p.components() {
            match c {
                Component::Prefix(x) => {
                    let s = x.as_os_str().to_string_lossy().into_owned();
                    wynik.push(if s.ends_with('\\') || s.ends_with('/') {
                        s
                    } else {
                        format!("{s}\\")
                    });
                }
                Component::RootDir => {
                    if wynik.is_empty() {
                        wynik.push("\\".to_owned());
                    }
                }
                Component::Normal(x) => wynik.push(x.to_string_lossy().into_owned()),
                Component::CurDir => {}
                Component::ParentDir => wynik.push("..".to_owned()),
            }
        }
    }
    wynik
}

/// `podagenci_w_toku`: delegacje Hermesa z zadaniem bez konca w manifeście i dzienniku.
pub fn podagenci_w_toku(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<Vec<String>, BladAkt> {
    let start_bramy = fs::metadata(sciezka_join(&u.dane, "gateway.pid"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64());
    let mut wynik = Vec::new();
    for manifest in glob_w(&u.dane, "profiles/*/cache/delegation/live/*/manifest.json") {
        let mut zadania: Option<Vec<Value>> = None;
        for proba in 1..=2 {
            match czytaj_delegacje(ctx, &manifest, start_bramy) {
                Ok(wynik_zadan) => {
                    zadania = wynik_zadan;
                    break;
                }
                Err(DelegacjaBlad::BrakPliku) => {
                    zadania = None;
                    break;
                }
                Err(DelegacjaBlad::Inny) => {
                    if proba == 2 {
                        let rodzic = manifest.parent().unwrap_or_else(|| Path::new("."));
                        return Err(BladAkt::akt(format!(
                            "Nie można sprawdzić delegacji {}.",
                            nazwa_sciezki(rodzic)
                        )));
                    }
                    ctx.d.sen(0.5, ctx.przerwanie)?;
                }
            }
        }
        let Some(zadania) = zadania else { continue };
        let rodzic = manifest.parent().unwrap_or_else(|| Path::new("."));
        let id = nazwa_sciezki(rodzic);
        let mut trwa = 0usize;
        for (i, t) in zadania.iter().enumerate() {
            let Some(t) = t.as_object() else { continue };
            let status = t.get("status").map(tekst_wartosci).unwrap_or_default();
            if matches!(
                status.as_str(),
                "completed" | "failed" | "error" | "interrupted" | "cancelled" | "timeout" | "stopped"
            ) {
                continue;
            }
            let indeks = match t.get("index") {
                Some(v) => tekst_wartosci(v),
                None => i.to_string(),
            };
            let dziennik = rodzic.join(format!("task-{indeks}.log"));
            let koniec = match fs::read(&dziennik) {
                Ok(dane) => {
                    let start = dane.len().saturating_sub(8192);
                    let tekst = String::from_utf8_lossy(&dane[start..]);
                    koniec_podagenta(&tekst)
                }
                Err(_) => false,
            };
            if !koniec {
                trwa += 1;
            }
        }
        if trwa > 0 {
            let czesci = czesci_sciezki(&manifest);
            let profil = if czesci.len() >= 6 {
                czesci[czesci.len() - 6].clone()
            } else {
                String::new()
            };
            wynik.push(format!("{id} {profil}: podagenci w tle ({trwa} pracuje)"));
        }
    }
    Ok(wynik)
}

/// `opcje_instalacji`: opcje instalatora jak przy instalacji i czy serwis dzialal.
pub fn opcje_instalacji(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    ot: &mut dyn Otoczenie,
) -> Result<(Vec<String>, bool), BladAkt> {
    let wpisy = ctx.d.wpisy_zmian_hosta(u)?;
    let w_path = if cfg!(windows) {
        wpisy
            .iter()
            .any(|w| w.get("rodzaj").and_then(Value::as_str) == Some("path-uzytkownika"))
    } else {
        let dom = system::dom().map_err(BladAkt::Blad)?;
        let cel = sciezka_wiele(&dom, &[".local", "bin", "jarvo"]);
        let cel = system::normcase(cel.as_os_str()).to_string_lossy().into_owned();
        wpisy.iter().any(|w| {
            let rodzaj = w.get("rodzaj").and_then(Value::as_str) == Some("plik");
            if !rodzaj {
                return false;
            }
            let sciezka = w
                .get("szczegoly")
                .and_then(Value::as_object)
                .and_then(|m| m.get("sciezka"))
                .map(tekst_wartosci)
                .unwrap_or_else(|| "None".to_owned());
            let sciezka = system::normcase(std::ffi::OsStr::new(&sciezka))
                .to_string_lossy()
                .into_owned();
            sciezka == cel
        })
    };
    let auto = ctx.d.stan_autostartu(u, ot)?;
    let dzialal = ctx.d.stan_serwisu(u, ot)?.is_some();
    let mut opcje = Vec::new();
    if !w_path {
        opcje.push("--bez-path".to_owned());
    }
    let wlaczony = auto.get("wlaczony").is_some_and(prawdziwe);
    let nasz = auto.get("nasz").is_some_and(prawdziwe);
    if !(wlaczony && nasz) {
        opcje.push("--bez-autostartu".to_owned());
    }
    if !dzialal {
        opcje.push("--bez-startu".to_owned());
    }
    Ok((opcje, dzialal))
}

/// Lokalny czas w formacie `strftime` (tylko znaczniki %Y %m %d %H %M %S).
pub fn strftime_lokalny(format: &str) -> String {
    let teraz = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    #[cfg(unix)]
    {
        use std::ffi::CString;
        // SAFETY: libc::tm wypelnione zerami jest poprawna wartoscia poczatkowa.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let czas = teraz as libc::time_t;
        // SAFETY: tm jest poprawna struktura lokalna, czas wskazuje na zmienna.
        unsafe {
            libc::localtime_r(&czas, &mut tm);
        }
        let cf = match CString::new(format) {
            Ok(c) => c,
            Err(_) => return String::new(),
        };
        let mut bufor = vec![0u8; 128];
        // SAFETY: bufor ma podana dlugosc, cf jest napisem C, tm pochodzi z localtime_r.
        let n = unsafe { libc::strftime(bufor.as_mut_ptr().cast(), bufor.len(), cf.as_ptr(), &tm) };
        bufor.truncate(n);
        String::from_utf8_lossy(&bufor).into_owned()
    }
    #[cfg(windows)]
    {
        // SAFETY: GetLocalTime wypelnia podana strukture.
        let st = unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime() };
        let (rok, mies, dzien, godz, min, sek) = (st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        format!(
            "{}",
            format
                .replace("%Y", &format!("{rok:04}"))
                .replace("%m", &format!("{mies:02}"))
                .replace("%d", &format!("{dzien:02}"))
                .replace("%H", &format!("{godz:02}"))
                .replace("%M", &format!("{min:02}"))
                .replace("%S", &format!("{sek:02}"))
        )
    }
    #[cfg(not(any(unix, windows)))]
    {
        format!("{teraz}")
    }
}

/// Wspolny dziennik przebiegu: ogon dla panelu, plik `<logi>/aktualizacja.log` i klucz do ukrywania.
pub struct WspolneLog {
    pub u: Uklad,
    pub klucz: Arc<Mutex<Option<String>>>,
    pub ogon: Arc<Mutex<Vec<String>>>,
    pub pisz: LogBox,
}

impl fmt::Debug for WspolneLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WspolneLog").field("u", &self.u).finish()
    }
}

pub type WspolneRef = Rc<RefCell<WspolneLog>>;

fn klucz_ze_wspolnego(wsp: &WspolneRef) -> Option<String> {
    wsp.borrow().klucz.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn ogon_ze_wspolnego(wsp: &WspolneRef) -> Vec<String> {
    wsp.borrow().ogon.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn ustaw_klucz_wspolnego(wsp: &WspolneRef, klucz: Option<String>) {
    *wsp.borrow().klucz.lock().unwrap_or_else(|e| e.into_inner()) = klucz;
}

/// Wiersz dziennika przebiegu: ukrycie klucza, wywolanie logu, ogon i plik logu.
pub fn log_przebiegu(wsp: &WspolneRef, tekst: &str) -> Result<(), BladAkt> {
    let klucz = klucz_ze_wspolnego(wsp);
    let tekst = bez_klucza(tekst, klucz.as_deref());
    {
        let mut w = wsp.borrow_mut();
        (w.pisz)(&tekst)?;
        let mut ogon = w.ogon.lock().unwrap_or_else(|e| e.into_inner());
        ogon.push(tekst.clone());
        if ogon.len() > OGON {
            let nadmiar = ogon.len() - OGON;
            ogon.drain(0..nadmiar);
        }
        if w.u.logi.is_dir() {
            let czas = strftime_lokalny("%Y-%m-%d %H:%M:%S");
            let plik = sciezka_join(&w.u.logi, LOG);
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&plik) {
                let _ = f.write_all(format!("{czas} {tekst}\n").as_bytes());
            }
        }
    }
    Ok(())
}

pub fn podlog_przebiegu(wsp: &WspolneRef, tekst: &str) -> Result<(), BladAkt> {
    log_przebiegu(wsp, &format!("    {tekst}"))
}

/// Zapis gotowego sladu (np. z `traceback.format_exc()`) do pliku logu, bez klucza.
pub fn slad_przebiegu_tekst(wsp: &WspolneRef, tekst: &str) {
    let u = wsp.borrow().u.clone();
    if !u.logi.is_dir() {
        return;
    }
    let klucz = klucz_ze_wspolnego(wsp);
    let tresc = bez_klucza(tekst, klucz.as_deref());
    let plik = sciezka_join(&u.logi, LOG);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&plik) {
        let _ = f.write_all(tresc.as_bytes());
    }
}

/// Pelny slad nieprzewidzianego bledu tylko do pliku logu.
pub fn slad_przebiegu(wsp: &WspolneRef, blad: Option<&BladAkt>) {
    let tresc = match blad {
        Some(b) => match b.slad() {
            Some(s) => s.to_owned(),
            None => format!("Traceback (most recent call last):\n{}: {}\n", b.typ(), b.tekst()),
        },
        None => "Traceback (most recent call last):\n".to_owned(),
    };
    slad_przebiegu_tekst(wsp, &tresc);
}

/// Opcje utworzenia przebiegu aktualizacji.
#[derive(Debug, Clone, Default)]
pub struct OpcjePrzebiegu {
    pub ref_jawny: Option<String>,
    pub tylko_sprawdz: bool,
    pub mimo_kart: bool,
    pub po_kartach: bool,
}

/// Stan jednego przebiegu `jarvo update`.
pub struct Przebieg {
    pub u: Uklad,
    pub wynik: Map<String, Value>,
    pub wspolne: WspolneRef,
    pub biez: Value,
    pub dzialal: bool,
    pub opcje: Vec<String>,
    pub migawka: BTreeMap<PathBuf, Option<Vec<u8>>>,
    pub t0: f64,
    pub ref_jawny: Option<String>,
    pub tylko_sprawdz: bool,
    pub mimo_kart: bool,
    pub po_kartach: bool,
    pub dopuszczone: HashSet<String>,
    pub magazyn: Option<MagazynBox>,
    pub puls: Option<PulsHandle>,
}

impl fmt::Debug for Przebieg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Przebieg")
            .field("u", &self.u)
            .field("wynik", &self.wynik)
            .field("dzialal", &self.dzialal)
            .finish()
    }
}

/// Pusty przebieg na czas wywolania metody Pythona, ktora moze wrocic do rdzenia.
pub fn przebieg_zastepczy(p: &Przebieg) -> Przebieg {
    Przebieg {
        u: p.u.clone(),
        wynik: Map::new(),
        wspolne: Rc::new(RefCell::new(WspolneLog {
            u: p.u.clone(),
            klucz: Arc::new(Mutex::new(None)),
            ogon: Arc::new(Mutex::new(Vec::new())),
            pisz: Box::new(|_| Ok(())),
        })),
        biez: Value::Null,
        dzialal: false,
        opcje: Vec::new(),
        migawka: BTreeMap::new(),
        t0: 0.0,
        ref_jawny: None,
        tylko_sprawdz: false,
        mimo_kart: false,
        po_kartach: false,
        dopuszczone: HashSet::new(),
        magazyn: None,
        puls: None,
    }
}

#[derive(Debug)]
pub struct PulsHandle {
    stop: Arc<(Mutex<bool>, Condvar)>,
    watek: Option<JoinHandle<()>>,
}

/// Nowy przebieg z poczatkowym raportem i wspolnym dziennikiem.
pub fn przebieg_nowy(
    d: &mut dyn Zaleznosci,
    u: Uklad,
    log: LogBox,
    magazyn: Option<MagazynBox>,
    opcje: OpcjePrzebiegu,
) -> Result<Przebieg, BladAkt> {
    let t0 = d.mono()?;
    let biez = srodowisko::biezace(&u);
    let wynik = mapa_z_par(vec![
        ("root", Value::String(tekst_sciezki(&u.root))),
        ("wynik", Value::Null),
        ("ref", Value::Null),
        ("wersja_przed", Value::Null),
        ("wersja_po", Value::Null),
        ("zdalna", Value::Null),
        ("behind", Value::from(0)),
        ("zmiany", Value::Array(Vec::new())),
        ("regresje", Value::Array(Vec::new())),
        ("nowe_bledy", Value::Array(Vec::new())),
        ("sprzatanie", Value::Null),
        ("opis", Value::String(String::new())),
        ("czas_s", Value::Null),
    ]);
    let wspolne = Rc::new(RefCell::new(WspolneLog {
        u: u.clone(),
        klucz: Arc::new(Mutex::new(None)),
        ogon: Arc::new(Mutex::new(Vec::new())),
        pisz: log,
    }));
    Ok(Przebieg {
        u,
        wynik,
        wspolne,
        biez,
        dzialal: false,
        opcje: Vec::new(),
        migawka: BTreeMap::new(),
        t0,
        ref_jawny: opcje.ref_jawny,
        tylko_sprawdz: opcje.tylko_sprawdz,
        mimo_kart: opcje.mimo_kart,
        po_kartach: opcje.po_kartach,
        dopuszczone: HashSet::new(),
        magazyn,
        puls: None,
    })
}

fn zapisz_panel_wewnetrzny(u: &Uklad, pola: &Map<String, Value>) {
    if !u.jarvo_dane().is_dir() {
        return;
    }
    let mut dane = match stan_panelu(u) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (k, v) in pola {
        dane.insert(k.clone(), v.clone());
    }
    dane.insert("mode".into(), Value::String("natywny".into()));
    dane.insert("auto".into(), Value::Bool(false));
    let tekst = format!("{}\n", json_dumps(&Value::Object(dane), None, false));
    zapisz_json_bezpiecznie(&plik_panelu(u), &tekst);
}

/// Start watku pulsu panelu.
pub fn przebieg_start_pulsu(p: &mut Przebieg) {
    if p.puls.is_some() {
        przebieg_stop_pulsu(p);
    }
    let stop = Arc::new((Mutex::new(false), Condvar::new()));
    let stop_watku = Arc::clone(&stop);
    let ogon = p.wspolne.borrow().ogon.clone();
    let u = p.u.clone();
    let watek = thread::spawn(move || {
        let (lock, cv) = &*stop_watku;
        loop {
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if *guard {
                break;
            }
            let (guard, _) = cv
                .wait_timeout(guard, Duration::from_secs_f64(CO_ILE_STAN))
                .unwrap_or_else(|e| e.into_inner());
            if *guard {
                break;
            }
            drop(guard);
            let log = ogon.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
            let pola = mapa_z_par(vec![
                ("state", Value::String("updating".into())),
                ("beat", Value::from(domyslny_teraz())),
                ("log", Value::String(log)),
            ]);
            zapisz_panel_wewnetrzny(&u, &pola);
        }
    });
    p.puls = Some(PulsHandle {
        stop,
        watek: Some(watek),
    });
}

/// Stop watku pulsu panelu.
pub fn przebieg_stop_pulsu(p: &mut Przebieg) {
    let Some(mut puls) = p.puls.take() else { return };
    {
        let (lock, cv) = &*puls.stop;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_all();
    }
    if let Some(watek) = puls.watek.take() {
        let _ = watek.join();
    }
}

fn czy_aktualizacja(e: &BladAkt) -> bool {
    match e {
        BladAkt::Blad(Blad::Komunikat {
            rodzaj: Rodzaj::Aktualizacja,
            ..
        }) => true,
        BladAkt::Wywolanie(w) => w.typ == "BladAktualizacji",
        _ => false,
    }
}

fn czy_oserror(e: &BladAkt) -> bool {
    matches!(
        e,
        BladAkt::Blad(Blad::System { .. })
            | BladAkt::Blad(Blad::Komunikat {
                rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            })
            | BladAkt::Wywolanie(Wywolanie { oserror: true, .. })
    )
}

fn wartosc_lub(v: Option<&Value>, domyslna: &str) -> String {
    match v {
        Some(x) if prawdziwe(x) => tekst_wartosci(x),
        _ => domyslna.to_owned(),
    }
}

fn env_float(env: &Map<String, Value>, nazwa: &str, domyslna: f64) -> Result<f64, BladAkt> {
    let Some(v) = env.get(nazwa) else {
        return Ok(domyslna);
    };
    if !prawdziwe(v) {
        return Ok(domyslna);
    }
    let tekst = tekst_wartosci(v);
    let t = system::py_strip(&tekst);
    t.parse::<f64>().map_err(|_| {
        BladAkt::Blad(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(&tekst)),
        ))
    })
}

/// Klucz przebiegu (wspolny z dziennikiem).
pub fn przebieg_klucz(p: &Przebieg) -> Option<String> {
    klucz_ze_wspolnego(&p.wspolne)
}

/// Ogon logu przebiegu.
pub fn przebieg_ogon(p: &Przebieg) -> Vec<String> {
    ogon_ze_wspolnego(&p.wspolne)
}

/// Wpis do dziennika przebiegu.
pub fn przebieg_log(p: &Przebieg, tekst: &str) -> Result<(), BladAkt> {
    log_przebiegu(&p.wspolne, tekst)
}

/// Wpis z wcieciem do dziennika przebiegu.
pub fn przebieg_podlog(p: &Przebieg, tekst: &str) -> Result<(), BladAkt> {
    podlog_przebiegu(&p.wspolne, tekst)
}

/// Pelny slad bledu do pliku logu.
pub fn przebieg_slad(p: &Przebieg, blad: Option<&BladAkt>) {
    slad_przebiegu(&p.wspolne, blad);
}

/// Gotowy slad (np. z Pythona) do pliku logu przebiegu.
pub fn przebieg_slad_tekst(p: &Przebieg, tekst: &str) {
    slad_przebiegu_tekst(&p.wspolne, tekst);
}

/// `_env`: otoczenie podprocesu bez sekretow.
pub fn przebieg_env(
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    p: &mut Przebieg,
) -> Result<Map<String, Value>, BladAkt> {
    let env = ot.env()?;
    let u = p.u.clone();
    z_d(ctx, |d, _| d.env_podprocesu(&u, &env))
}

/// `_argv`: polecenie `jarvo/start.py` tej instalacji.
pub fn przebieg_argv(
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    p: &mut Przebieg,
    app: &Path,
    argumenty: &[String],
) -> Result<Vec<String>, BladAkt> {
    let u = p.u.clone();
    let python = z_d(ctx, |d, _| d.python_jarva(&u))?;
    let env = ot.env()?;
    let korzen = z_d(ctx, |d, _| d.argumenty_korzenia(&u, &env))?;
    let start = sciezka_wiele(app, &["jarvo", "start.py"]);
    let mut argv = vec![
        tekst_sciezki(&python),
        "-I".to_owned(),
        "-u".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(&start),
    ];
    argv.extend(korzen);
    argv.extend(argumenty.iter().cloned());
    Ok(argv)
}

fn klucz_github_przebiegu(
    ctx: &mut Kontekst<'_>,
    p: &mut Przebieg,
    env: &Map<String, Value>,
) -> Result<Option<String>, BladAkt> {
    let u = p.u.clone();
    if let Some(m) = p.magazyn.as_mut() {
        klucz_github(ctx, &u, env, &mut |x| (m)(x))
    } else {
        czytaj_magazyn(ctx, &u)
    }
}

/// `_koniec`: raport koncowy i kod wyjscia.
pub fn przebieg_koniec(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    wynik: &str,
    opis: &str,
    kod: i32,
) -> Result<i32, BladAkt> {
    let klucz = przebieg_klucz(p);
    let opis = bez_klucza(opis, klucz.as_deref());
    let mono = z_d(ctx, |d, _| d.mono())?;
    p.wynik.insert("wynik".into(), Value::String(wynik.to_owned()));
    p.wynik.insert("opis".into(), Value::String(opis.clone()));
    p.wynik.insert("kod".into(), Value::from(kod));
    p.wynik.insert("czas_s".into(), Value::from(zaokraglij(mono - p.t0, 1)));
    przebieg_log(p, &opis)?;
    Ok(kod)
}

/// `_zapisz_wynik`: komplet wyniku w `aktualizacja.json`.
pub fn przebieg_zapisz_wynik(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    wynik: &str,
    opis: &str,
    wersja: &str,
    extra: &Map<String, Value>,
) -> Result<(), BladAkt> {
    let kiedy = z_d(ctx, |d, _| d.strftime("%Y-%m-%dT%H:%M:%S"))?;
    let poprzednia = p.wynik.get("wersja_przed").cloned().unwrap_or(Value::Null);
    let cel = p.wynik.get("zdalna").cloned().unwrap_or(Value::Null);
    let mut pola = Map::new();
    pola.insert("wynik".into(), Value::String(wynik.to_owned()));
    pola.insert("kiedy".into(), Value::String(kiedy));
    pola.insert("opis".into(), Value::String(skroc_znaki(opis, 500)));
    pola.insert("wersja".into(), Value::String(wersja.to_owned()));
    pola.insert("poprzednia".into(), poprzednia);
    pola.insert("cel".into(), cel);
    for (k, v) in extra {
        pola.insert(k.clone(), v.clone());
    }
    zapisz_stan(&p.u, &pola);
    Ok(())
}

/// `_stale_sciezki`: stale sciezki na wersje z current.json po powrocie.
pub fn przebieg_stale_sciezki(p: &mut Przebieg, _ctx: &mut Kontekst<'_>) -> Result<(), BladAkt> {
    let u = p.u.clone();
    let wynik = srodowisko::uzgodnij_stale(&u, None, None);
    let (zmienione, bledy) = match wynik {
        Ok((z, b)) => (z, b),
        Err(e) => (
            Vec::new(),
            vec![format!("{}: {}", "Blad", skroc_znaki(&e.to_string(), 160))],
        ),
    };
    for opis in zmienione {
        przebieg_podlog(p, &format!("stała ścieżka {opis}"))?;
    }
    for blad in bledy {
        przebieg_podlog(p, &format!("uwaga: stała ścieżka {blad}"))?;
    }
    Ok(())
}

/// `_awaryjnie`: current.json i narzedzia.json sprzed aktualizacji oraz start serwisu.
pub fn przebieg_awaryjnie(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    _z: &mut dyn Zaplecze,
    migawka: &BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Result<(), BladAkt> {
    for (sciezka, tresc) in migawka {
        if let Some(tresc) = tresc {
            let _ = przenosne::zapisz_atomowo(sciezka, tresc, None, 20);
        }
    }
    z_d(ctx, |d, pr| d.stale_sciezki(p, pr))?;
    if p.dzialal {
        let u = p.u.clone();
        let stan = z_d(ctx, |d, _| d.stan_serwisu(&u, ot))?;
        if stan.is_none() {
            let wsp = p.wspolne.clone();
            let _ = z_d(ctx, |d, _pr| d.uruchom_serwis(&u, ot, Some(&wsp)));
        }
    }
    Ok(())
}

/// `_sprzatanie`: sprzatanie starych wersji, blad to tylko uwaga.
pub fn przebieg_sprzatanie(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    z: &mut dyn Zaplecze,
    app: Option<&Path>,
) -> Result<(), BladAkt> {
    let u = p.u.clone();
    let wsp = p.wspolne.clone();
    let wynik = z_d(ctx, |d, pr| d.sprzataj_global(&u, z, Some(&wsp), app, None, pr));
    match wynik {
        Ok(wynik) => {
            p.wynik.insert("sprzatanie".into(), wynik);
        }
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) => {
            z_d(ctx, |d, pr| d.slad(p, Some(&e), pr))?;
            let opis = format!("{}: {}", e.typ(), skroc_znaki(&e.tekst(), 160));
            przebieg_podlog(
                p,
                &format!("uwaga: sprzątanie starych wersji nie przeszło ({opis}); zostają do następnej aktualizacji"),
            )?;
            let mut blad = Map::new();
            blad.insert("blad".into(), Value::String(opis));
            p.wynik.insert("sprzatanie".into(), Value::Object(blad));
        }
    }
    Ok(())
}

/// `_nieudana`: komunikat, powrot instalatorem poprzedniej wersji albo awaryjnie.
pub fn przebieg_nieudana(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    dane: &DaneNieudanej,
) -> Result<i32, BladAkt> {
    przebieg_log(p, &format!("BŁĄD: {}", dane.powod))?;
    let mut zmienione = false;
    for (sciezka, tresc) in &dane.migawka {
        let teraz = if sciezka.is_file() {
            Some(fs::read(sciezka).map_err(|e| BladAkt::Blad(Blad::systemu(e, sciezka)))?)
        } else {
            None
        };
        if teraz != *tresc {
            zmienione = true;
            break;
        }
    }
    let wersja_przed = p.wynik.get("wersja_przed").map(tekst_wartosci).unwrap_or_default();
    let mut wynik = "blad".to_owned();
    let mut opis = format!("Aktualizacja się nie udała: {}.", dane.powod);
    if dane.wycofaj && zmienione {
        przebieg_log(p, &format!("[Powrót do wersji {wersja_przed}]"))?;
        let kod = match z_d(ctx, |d, pr| d.instalator(p, ot, z, &dane.stara, &dane.opcje, pr)) {
            Ok(k) => k,
            Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
            Err(e) => {
                z_d(ctx, |d, pr| d.slad(p, Some(&e), pr))?;
                przebieg_podlog(
                    p,
                    &format!(
                        "BŁĄD: instalator poprzedniej wersji: {}: {}",
                        e.typ(),
                        skroc_znaki(&e.tekst(), 200)
                    ),
                )?;
                1
            }
        };
        let biez = srodowisko::biezace(&p.u);
        let app = match biez.get("app") {
            Some(v) if prawdziwe(v) => tekst_wartosci(v),
            _ => String::new(),
        };
        let ten_sam = if kod == 0 {
            z_d(ctx, |d, _| d.ten_sam_katalog(&app, &dane.stara))?
        } else {
            false
        };
        if kod == 0 && ten_sam {
            z_d(ctx, |d, pr| d.stale_sciezki(p, pr))?;
            wynik = "wycofano".to_owned();
            opis = format!(
                "Aktualizacja się nie udała ({}), więc wróciła poprzednia wersja {wersja_przed} \
                 (current.poprzedni.json, jej instalatorem).",
                dane.powod
            );
        } else {
            z_d(ctx, |d, pr| d.awaryjnie(p, ot, z, &dane.migawka, pr))?;
            opis = format!(
                "Aktualizacja się nie udała ({}), a instalator poprzedniej wersji też (kod {kod}). \
                 Wróciłem do current.json sprzed aktualizacji. Sprawdź `jarvo doctor` i uruchom polecenie \
                 instalacji jeszcze raz.",
                dane.powod
            );
        }
    } else if !zmienione {
        opis.push_str(&format!(
            " Działa dalej wersja {wersja_przed} (nic się nie przełączyło)."
        ));
    }
    z_d(ctx, |d, pr| {
        d.zapisz_wynik_przebiegu(p, &wynik, &opis, &wersja_przed, &Map::new(), pr)
    })?;
    ctx.d.stop_pulsu(p)?;
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let log_ogon = przebieg_ogon(p).join("\n");
    let pola = mapa_z_par(vec![
        ("state", Value::String("failed".into())),
        ("finished_at", Value::from(teraz)),
        ("log", Value::String(log_ogon)),
        ("error", Value::String(skroc_znaki(&dane.powod, 300))),
    ]);
    zapisz_panel(&p.u, &pola);
    z_d(ctx, |d, pr| d.koniec(p, &wynik, &opis, 1, pr))
}

/// `_instalator`: instalator nowej wersji z opcjami tej instalacji.
pub fn przebieg_instalator(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    app: &Path,
    opcje: &[String],
) -> Result<i32, BladAkt> {
    let env = ot.env()?;
    let czas = env_float(&env, "JARVO_UPDATE_TIMEOUT", CZAS_INSTALATORA)?;
    let mut argumenty = vec!["instaluj".to_owned()];
    argumenty.extend(opcje.iter().cloned());
    let argv = z_d(ctx, |d, pr| d.argv_przebiegu(p, ot, app, &argumenty, pr))?;
    let env_pod = z_d(ctx, |d, pr| d.env_przebiegu(p, ot, pr))?;
    let wynik = z.strumien(&argv, &env_pod, app, Some(&p.wspolne), czas);
    let kod = match wynik {
        Ok(k) => k,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) if czy_oserror(&e) => {
            podlog_przebiegu(
                &p.wspolne,
                &format!("BŁĄD: instalator się nie uruchomił ({})", e.tekst()),
            )?;
            return Ok(126);
        }
        Err(e) => return Err(e),
    };
    if kod == 124 {
        podlog_przebiegu(
            &p.wspolne,
            &format!("BŁĄD: instalator nie skończył w {} s", czas as i64),
        )?;
    }
    Ok(kod)
}

/// `_rdzen`: `scripts/rdzen.py zapewnij` nowej wersji przed instalatorem.
pub fn przebieg_rdzen(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    app: &Path,
    skrypt: &Path,
) -> Result<i32, BladAkt> {
    let mut env = z_d(ctx, |d, pr| d.env_przebiegu(p, ot, pr))?;
    if let Some(klucz) = przebieg_klucz(p)
        && !klucz.is_empty()
    {
        env.insert("JARVO_TOKEN".into(), Value::String(klucz));
    }
    let u = p.u.clone();
    let python = z_d(ctx, |d, _| d.python_jarva(&u))?;
    let argv = vec![
        tekst_sciezki(&python),
        "-I".to_owned(),
        "-u".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(skrypt),
        "zapewnij".to_owned(),
    ];
    match z.strumien(&argv, &env, app, Some(&p.wspolne), CZAS_RDZENIA) {
        Ok(k) => Ok(k),
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(e) if czy_oserror(&e) => {
            podlog_przebiegu(
                &p.wspolne,
                &format!("BŁĄD: scripts/rdzen.py się nie uruchomił ({})", e.tekst()),
            )?;
            Ok(126)
        }
        Err(e) => Err(e),
    }
}

/// `_doctor`: `jarvo doctor --json` z odczytem wyniku.
pub fn przebieg_doctor(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    app: &Path,
    kiedy: &str,
) -> Result<Option<Value>, BladAkt> {
    let argumenty = vec!["doctor".to_owned(), "--json".to_owned()];
    let argv = z_d(ctx, |d, pr| d.argv_przebiegu(p, ot, app, &argumenty, pr))?;
    let env = z_d(ctx, |d, pr| d.env_przebiegu(p, ot, pr))?;
    let (kod, tekst) = z.przechwyc(&argv, &env, app, CZAS_DOCTORA)?;
    let d = json_z(&tekst);
    let Some(d) = d else {
        podlog_przebiegu(&p.wspolne, &format!("doctor {kiedy}: brak wyniku (kod {kod})"))?;
        return Ok(None);
    };
    let Some(mapa) = d.as_object() else {
        podlog_przebiegu(&p.wspolne, &format!("doctor {kiedy}: brak wyniku (kod {kod})"))?;
        return Ok(None);
    };
    if !mapa.contains_key("wyniki") {
        podlog_przebiegu(&p.wspolne, &format!("doctor {kiedy}: brak wyniku (kod {kod})"))?;
        return Ok(None);
    }
    let mut bledy = Vec::new();
    if let Some(Value::Array(wyniki)) = mapa.get("wyniki") {
        for w in wyniki {
            if let Some(w) = w.as_object()
                && w.get("stan").and_then(Value::as_str) == Some("blad")
            {
                let nazwa = w.get("nazwa").map(tekst_wartosci).unwrap_or_else(|| "None".to_owned());
                bledy.push(nazwa);
            }
        }
    }
    let lista = if bledy.is_empty() {
        String::new()
    } else {
        format!(" ({})", bledy.iter().take(6).cloned().collect::<Vec<_>>().join(", "))
    };
    podlog_przebiegu(&p.wspolne, &format!("doctor {kiedy}: {} błędów{lista}", bledy.len()))?;
    Ok(Some(d))
}

/// `_doctor_po`: doctor nowej wersji z rozgrzewka uslug.
pub fn przebieg_doctor_po(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    app: &Path,
    przed: Option<&Value>,
) -> Result<WynikDoctora, BladAkt> {
    let env = ot.env()?;
    let rozgrzewka = env_float(&env, "JARVO_UPDATE_ROZGRZEWKA", CZAS_ROZGRZEWKI)?;
    let koniec = ot.zegar()? + rozgrzewka;
    loop {
        let po = z_d(ctx, |d, pr| d.doctor(p, ot, z, app, "po aktualizacji", pr))?;
        let (reg, nowe) = if przed.is_some() && po.is_some() {
            regresje(przed, po.as_ref())
        } else {
            (Vec::new(), Vec::new())
        };
        if po.is_some() && reg.is_empty() {
            return Ok((po, reg, nowe));
        }
        if ot.zegar()? >= koniec {
            return Ok((po, reg, nowe));
        }
        let opis = if reg.is_empty() {
            "doctor bez wyniku".to_owned()
        } else {
            reg.join(", ")
        };
        podlog_przebiegu(&p.wspolne, &format!("czekam, aż usługi nowej wersji wstaną ({opis})…"))?;
        ot.czekaj(CO_ILE_ROZGRZEWKA, &mut *ctx.przerwanie)?;
    }
}

/// `_opcje`: opcje instalatora jak przy instalacji.
pub fn przebieg_opcje(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
) -> Result<(Vec<String>, bool), BladAkt> {
    let u = p.u.clone();
    opcje_instalacji(ctx, &u, ot)
}

/// `_kroki`: pobranie, instalator, doctor, sprzatanie.
pub fn przebieg_kroki(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    stara: &Path,
    zdalna: &str,
    r: &str,
) -> Result<i32, BladAkt> {
    let u = p.u.clone();
    let (opcje, dzialal) = z_d(ctx, |d, pr| d.opcje(p, ot, pr))?;
    p.dzialal = dzialal;
    p.opcje = opcje.clone();
    let opis_opcji = if opcje.is_empty() {
        "domyślne".to_owned()
    } else {
        opcje.join(" ")
    };
    let dopisek = if p.dzialal {
        ""
    } else {
        " (serwis nie działał: zostaje zatrzymany)"
    };
    przebieg_podlog(p, &format!("opcje instalacji: {opis_opcji}{dopisek}"))?;
    let przed_doctor = z_d(ctx, |d, pr| d.doctor(p, ot, z, stara, "przed aktualizacją", pr))?;
    let mut migawka = BTreeMap::new();
    for sciezka in [
        sciezka_join(&u.program, "current.json"),
        sciezka_join(&u.stan, "narzedzia.json"),
    ] {
        let tresc = if sciezka.is_file() {
            Some(fs::read(&sciezka).map_err(|e| BladAkt::Blad(Blad::systemu(e, &sciezka)))?)
        } else {
            None
        };
        migawka.insert(sciezka, tresc);
    }
    p.migawka = migawka.clone();
    przebieg_log(p, &format!("[Kod wersji {}]", skroc_znaki(zdalna, 12)))?;
    let env = ot.env()?;
    let klucz = przebieg_klucz(p);
    let wsp = Rc::clone(&p.wspolne);
    let mut podlog = |tekst: &str| podlog_przebiegu(&wsp, tekst);
    let nowa = match pobierz_kod(ctx, &u, zdalna, r, klucz.as_deref(), &env, &mut podlog) {
        Ok(pth) => pth,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e)
            if czy_aktualizacja(&e)
                || czy_oserror(&e)
                || matches!(&e, BladAkt::Wywolanie(Wywolanie { pobierania: true, .. })) =>
        {
            let dane = DaneNieudanej {
                powod: format!("kod nowej wersji: {}", e.tekst()),
                stara: stara.to_path_buf(),
                opcje: opcje.clone(),
                migawka: migawka.clone(),
                wycofaj: false,
            };
            return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
        }
        Err(e) => return Err(e),
    };
    let nowa_praca = (|| -> Result<(), BladAkt> {
        let karty = z_d(ctx, |d, pr| d.karty_w_toku_global(&u, pr))?;
        let mut nowe: Vec<String> = karty
            .into_iter()
            .filter(|k| !p.dopuszczone.contains(&klucz_pracy(k)))
            .collect();
        if !nowe.is_empty() && p.po_kartach {
            przebieg_log(
                p,
                &format!("W trakcie pobierania ruszyło {} kart: czekam na ich koniec", nowe.len()),
            )?;
            while !nowe.is_empty() {
                z_d(ctx, |d, pr| d.spij(CZEKAJ_NA_KARTY_S, pr))?;
                let karty = z_d(ctx, |d, pr| d.karty_w_toku_global(&u, pr))?;
                nowe = karty
                    .into_iter()
                    .filter(|k| !p.dopuszczone.contains(&klucz_pracy(k)))
                    .collect();
            }
        }
        if !nowe.is_empty() {
            return Err(BladAkt::akt(
                "Po sprawdzeniu ruszyła nowa praca. Ponów aktualizację po jej zakończeniu.",
            ));
        }
        Ok(())
    })();
    if let Err(e) = nowa_praca {
        match e {
            BladAkt::Przerwanie => return Err(BladAkt::Przerwanie),
            e if czy_aktualizacja(&e) => {
                let dane = DaneNieudanej {
                    powod: e.tekst(),
                    stara: stara.to_path_buf(),
                    opcje: opcje.clone(),
                    migawka: migawka.clone(),
                    wycofaj: false,
                };
                return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
            }
            e => return Err(e),
        }
    }
    let skrypt_rdzen = sciezka_wiele(&nowa, &["scripts", "rdzen.py"]);
    if skrypt_rdzen.is_file() {
        przebieg_log(p, &format!("[Moduł natywny wersji {}]", skroc_znaki(zdalna, 12)))?;
        let kod = z_d(ctx, |d, pr| d.rdzen(p, ot, z, &nowa, &skrypt_rdzen, pr))?;
        if kod != 0 {
            let dane = DaneNieudanej {
                powod: format!(
                    "moduł natywny jarvo_rdzen nowej wersji (scripts/rdzen.py zapewnij zakończył się kodem {kod}, \
                     opis wyżej)"
                ),
                stara: stara.to_path_buf(),
                opcje: opcje.clone(),
                migawka: migawka.clone(),
                wycofaj: false,
            };
            return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
        }
    }
    przebieg_log(p, &format!("[Instalator wersji {}]", skroc_znaki(zdalna, 12)))?;
    let kod = z_d(ctx, |d, pr| d.instalator(p, ot, z, &nowa, &opcje, pr))?;
    if kod != 0 {
        let log_instalatora = sciezka_join(&u.logi, "instalacja.log");
        let dane = DaneNieudanej {
            powod: format!(
                "instalator nowej wersji zakończył się kodem {kod} (opis wyżej, pełny w {})",
                tekst_sciezki(&log_instalatora)
            ),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
    }
    p.biez = srodowisko::biezace(&u);
    let app_biez = match p.biez.get("app") {
        Some(v) if prawdziwe(v) => tekst_wartosci(v),
        _ => String::new(),
    };
    let ten_sam = z_d(ctx, |d, _| d.ten_sam_katalog(&app_biez, &nowa))?;
    if !ten_sam {
        let current_app = p
            .biez
            .get("app")
            .map(tekst_wartosci)
            .unwrap_or_else(|| "None".to_owned());
        let dane = DaneNieudanej {
            powod: format!("instalator nie przełączył wersji (current.json: {current_app})"),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
    }
    przebieg_log(p, "[Diagnoza nowej wersji]")?;
    let (po, reg, nowe) = z_d(ctx, |d, pr| d.doctor_po(p, ot, z, &nowa, przed_doctor.as_ref(), pr))?;
    if po.is_none() {
        let dane = DaneNieudanej {
            powod: "jarvo doctor nowej wersji nie działa".to_owned(),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
    }
    p.wynik.insert(
        "regresje".into(),
        Value::Array(reg.iter().cloned().map(Value::String).collect()),
    );
    p.wynik.insert(
        "nowe_bledy".into(),
        Value::Array(nowe.iter().cloned().map(Value::String).collect()),
    );
    if !reg.is_empty() {
        let dane = DaneNieudanej {
            powod: format!(
                "po aktualizacji nie przechodzi: {} (wcześniej przechodziło)",
                reg.join(", ")
            ),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr));
    }
    if !nowe.is_empty() {
        przebieg_podlog(
            p,
            &format!(
                "uwaga: nowe sprawdzenia z błędem: {} (zobacz jarvo doctor)",
                nowe.join(", ")
            ),
        )?;
    }
    let po_val = po.unwrap_or(Value::Null);
    let bledy_po = po_val
        .get("bledy")
        .map(tekst_wartosci)
        .unwrap_or_else(|| "?".to_owned());
    let uwagi_po = po_val
        .get("uwagi")
        .map(tekst_wartosci)
        .unwrap_or_else(|| "?".to_owned());
    przebieg_podlog(p, &format!("doctor: {bledy_po} błędów, {uwagi_po} uwag"))?;
    let app_po = match p.biez.get("app") {
        Some(v) if prawdziwe(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_wartosci(v)))),
        _ => None,
    };
    let wersja_po_raw = match wersja_kodu(ctx, app_po.as_deref())? {
        Some(w) => w,
        None => wartosc_lub(p.biez.get("wersja"), "?"),
    };
    let wersja_po = skroc_znaki(&wersja_po_raw, 12);
    p.wynik.insert("wersja_po".into(), Value::String(wersja_po.clone()));
    let wersja_przed = p.wynik.get("wersja_przed").map(tekst_wartosci).unwrap_or_default();
    let opis = format!("Gotowe: Jarvo {wersja_po} (było {wersja_przed}).");
    let mut extra = Map::new();
    extra.insert(
        "opcje".into(),
        Value::Array(opcje.iter().cloned().map(Value::String).collect()),
    );
    z_d(ctx, |d, pr| {
        d.zapisz_wynik_przebiegu(p, "zaktualizowano", &opis, &wersja_po, &extra, pr)
    })?;
    przebieg_log(p, "[Sprzątanie starych wersji]")?;
    z_d(ctx, |d, pr| d.sprzatanie_przebiegu(p, z, Some(&nowa), pr))?;
    ctx.d.stop_pulsu(p)?;
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let log_ogon = przebieg_ogon(p).join("\n");
    let pola = mapa_z_par(vec![
        ("state", Value::String("done".into())),
        ("finished_at", Value::from(teraz)),
        ("current", Value::String(skroc_znaki(&wersja_po, 7))),
        ("behind", Value::from(0)),
        ("commits", Value::Array(Vec::new())),
        ("latest", Value::String(skroc_znaki(zdalna, 7))),
        ("log", Value::String(log_ogon)),
        ("error", Value::Null),
    ]);
    zapisz_panel(&p.u, &pola);
    z_d(ctx, |d, pr| d.koniec(p, "zaktualizowano", &opis, 0, pr))
}

/// `_aktualizuj`: przebieg pod pulsem panelu i z obsluga przerwania.
pub fn przebieg_aktualizuj(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    stara: &Path,
    zdalna: &str,
    r: &str,
) -> Result<i32, BladAkt> {
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let pid = z_d(ctx, |d, _| d.getpid())?;
    let log_ogon = przebieg_ogon(p).join("\n");
    let pola = mapa_z_par(vec![
        ("state", Value::String("updating".into())),
        ("started_at", Value::from(teraz)),
        ("beat", Value::from(teraz)),
        ("finished_at", Value::Null),
        ("updater_pid", Value::from(pid)),
        ("log", Value::String(log_ogon)),
        ("error", Value::Null),
    ]);
    zapisz_panel(&p.u, &pola);
    ctx.d.start_pulsu(p)?;
    let wynik = z_d(ctx, |d, pr| d.kroki(p, ot, z, stara, zdalna, r, pr));
    match wynik {
        Ok(kod) => {
            ctx.d.stop_pulsu(p)?;
            Ok(kod)
        }
        Err(BladAkt::Przerwanie) => {
            ctx.d.stop_pulsu(p)?;
            let teraz = z_d(ctx, |d, _| d.teraz())?;
            let log_ogon = przebieg_ogon(p).join("\n");
            let pola = mapa_z_par(vec![
                ("state", Value::String("failed".into())),
                ("finished_at", Value::from(teraz)),
                ("log", Value::String(log_ogon)),
                ("error", Value::String("aktualizację przerwano (Ctrl+C)".into())),
            ]);
            zapisz_panel(&p.u, &pola);
            Err(BladAkt::Przerwanie)
        }
        Err(e) => {
            ctx.d.stop_pulsu(p)?;
            z_d(ctx, |d, pr| d.slad(p, Some(&e), pr))?;
            let klucz = przebieg_klucz(p);
            let opis_bledu = bez_klucza(&e.tekst(), klucz.as_deref());
            let powod = format!(
                "nieprzewidziany błąd ({}: {}; pełny opis w {})",
                e.typ(),
                skroc_znaki(&opis_bledu, 200),
                tekst_sciezki(&sciezka_join(&p.u.logi, LOG))
            );
            let dane = DaneNieudanej {
                powod,
                stara: stara.to_path_buf(),
                opcje: p.opcje.clone(),
                migawka: p.migawka.clone(),
                wycofaj: true,
            };
            z_d(ctx, |d, pr| d.nieudana(p, ot, z, &dane, pr))
        }
    }
}

/// `uruchom`: sprawdzenie wersji, decyzja o aktualizacji i przebieg krokow.
pub fn przebieg_uruchom(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
) -> Result<i32, BladAkt> {
    let u = p.u.clone();
    let env = ot.env()?;
    let app_val = match p.biez.get("app") {
        Some(v) if prawdziwe(v) => Some(tekst_wartosci(v)),
        _ => None,
    };
    let Some(app_str) = app_val else {
        let rada = z_d(ctx, |d, _| d.rada_instalacji())?;
        let opis = format!("Jarvo nie jest zainstalowane w {}. {rada}", tekst_sciezki(&u.root));
        return z_d(ctx, |d, pr| d.koniec(p, "brak instalacji", &opis, 1, pr));
    };
    let app = system::pathlib(std::ffi::OsStr::new(&app_str));
    let start = (|| -> Result<(String, Option<String>, Option<String>, String), BladAkt> {
        let r = ustal_ref(ctx, &u, &env, p.ref_jawny.as_deref())?;
        p.wynik.insert("ref".into(), Value::String(r.clone()));
        let klucz = klucz_github_przebiegu(ctx, p, &env)?;
        ustaw_klucz_wspolnego(&p.wspolne, klucz.clone());
        let przed = wersja_kodu(ctx, Some(&app))?;
        let wersja_przed = skroc_znaki(
            &przed
                .clone()
                .unwrap_or_else(|| wartosc_lub(p.biez.get("wersja"), "dev")),
            12,
        );
        p.wynik
            .insert("wersja_przed".into(), Value::String(wersja_przed.clone()));
        przebieg_log(p, &format!("Jarvo update: {}", tekst_sciezki(&u.root)))?;
        let dopisek = if klucz.is_some() {
            ", klucz do prywatnej kopii: jest"
        } else {
            ""
        };
        przebieg_podlog(p, &format!("wersja {wersja_przed} (ref {r}){dopisek}"))?;
        let zdalna = z_d(ctx, |d, pr| d.zdalna_wersja_global(&r, klucz.as_deref(), &env, pr))?;
        Ok((r, klucz, przed, zdalna))
    })();
    let (r, klucz, przed, zdalna) = match start {
        Ok(x) => x,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) if czy_aktualizacja(&e) => {
            let teraz = z_d(ctx, |d, _| d.teraz())?;
            let stan_p = stan_po_sprawdzeniu(&u, false);
            let pola = mapa_z_par(vec![
                ("error", Value::String(skroc_znaki(&e.tekst(), 300))),
                ("checked_at", Value::from(teraz)),
                ("state", Value::String(stan_p)),
            ]);
            zapisz_panel(&u, &pola);
            return z_d(ctx, |d, pr| d.koniec(p, "blad", &format!("BŁĄD: {}", e.tekst()), 1, pr));
        }
        Err(e) => return Err(e),
    };
    if p.ref_jawny.as_deref().is_some_and(|x| !x.is_empty()) {
        zapamietaj_ref(ctx, &u, &r)?;
    }
    p.wynik.insert("zdalna".into(), Value::String(skroc_znaki(&zdalna, 12)));
    let wersja_przed = p.wynik.get("wersja_przed").map(tekst_wartosci).unwrap_or_default();
    let wersja_biez = wartosc_lub(p.biez.get("wersja"), "");
    let mut aktualne =
        przed.as_deref() == Some(zdalna.as_str()) || (przed.is_none() && wersja_biez == skroc_znaki(&zdalna, 12));
    let nowsza = if !aktualne && r == REF_DOMYSLNY {
        wyprzedza(ctx, przed.as_deref(), &zdalna, klucz.as_deref(), &env)?
    } else {
        false
    };
    aktualne = aktualne || nowsza;
    let (behind, zmiany, pelna) = if aktualne {
        (0i64, Vec::new(), true)
    } else {
        z_d(ctx, |d, pr| {
            d.nowe_zmiany_global(przed.as_deref(), &zdalna, klucz.as_deref(), &env, pr)
        })?
    };
    p.wynik.insert("behind".into(), Value::from(behind));
    p.wynik.insert("zmiany".into(), Value::Array(zmiany.clone()));
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let stan_p = stan_po_sprawdzeniu(&u, aktualne);
    let pola = mapa_z_par(vec![
        ("branch", Value::String(r.clone())),
        ("current", Value::String(skroc_znaki(&wersja_przed, 7))),
        ("latest", Value::String(skroc_znaki(&zdalna, 7))),
        ("behind", Value::from(behind)),
        ("commits", Value::Array(zmiany.clone())),
        ("checked_at", Value::from(teraz)),
        ("error", Value::Null),
        ("state", Value::String(stan_p)),
    ]);
    zapisz_panel(&u, &pola);
    let sprawdzono = z_d(ctx, |d, _| d.strftime("%Y-%m-%dT%H:%M:%S"))?;
    let mut stan_pola = Map::new();
    stan_pola.insert("ref".into(), Value::String(r.clone()));
    stan_pola.insert("repo".into(), Value::String(REPO_GH.to_owned()));
    stan_pola.insert("sprawdzono".into(), Value::String(sprawdzono));
    stan_pola.insert("zdalna".into(), Value::String(zdalna.clone()));
    zapisz_stan(&u, &stan_pola);
    if aktualne {
        uzgodnij_wynik(ctx, &u, &wersja_przed, &r)?;
    }
    let zrodlo = if prawda_wartosci(wartosc_env(&env, FAKE)) {
        format!("{FAKE} (próba)")
    } else {
        "GitHub".to_owned()
    };
    if aktualne {
        let stan_opis = if nowsza {
            "zainstalowana wersja jest nowsza"
        } else {
            "to ta sama wersja"
        };
        przebieg_podlog(p, &format!("{zrodlo}: {r} = {}, {stan_opis}", skroc_znaki(&zdalna, 12)))?;
        if !p.tylko_sprawdz {
            z_d(ctx, |d, pr| d.sprzatanie_przebiegu(p, z, None, pr))?;
        }
        if nowsza {
            let opis = format!(
                "Jarvo ma wersję {wersja_przed}, nowszą niż stabilna ({}): nic do zrobienia.",
                skroc_znaki(&zdalna, 12)
            );
            return z_d(ctx, |d, pr| d.koniec(p, "aktualne", &opis, 0, pr));
        }
        let opis = format!(
            "Jarvo jest aktualne ({}, ref {r}): nic do zrobienia.",
            skroc_znaki(&zdalna, 12)
        );
        return z_d(ctx, |d, pr| d.koniec(p, "aktualne", &opis, 0, pr));
    }
    let opis_zmian = if przed.is_some() {
        opis_liczby_zmian(behind, pelna)
    } else {
        "inna wersja".to_owned()
    };
    przebieg_podlog(
        p,
        &format!("{zrodlo}: {r} = {} ({opis_zmian})", skroc_znaki(&zdalna, 12)),
    )?;
    for c in zmiany.iter().take(10) {
        let sha = c.get("sha").map(tekst_wartosci).unwrap_or_default();
        let subject = c.get("subject").map(tekst_wartosci).unwrap_or_default();
        przebieg_podlog(p, &format!("  {sha} {subject}"))?;
    }
    if p.tylko_sprawdz {
        let opis = format!(
            "Jest nowa wersja {} ({opis_zmian}). Aktualizacja: jarvo update",
            skroc_znaki(&zdalna, 12)
        );
        return z_d(ctx, |d, pr| d.koniec(p, "dostepna", &opis, 0, pr));
    }
    let karty_wynik = (|| -> Result<Vec<String>, BladAkt> {
        let mut karty = z_d(ctx, |d, pr| d.karty_w_toku_global(&u, pr))?;
        if p.mimo_kart {
            p.dopuszczone = karty.iter().map(|k| klucz_pracy(k)).collect();
            karty.clear();
        } else {
            p.dopuszczone.clear();
        }
        if !karty.is_empty() && p.po_kartach {
            przebieg_log(
                p,
                &format!(
                    "Czekam na koniec {} kart (tablica lokalnie co {CZEKAJ_NA_KARTY_S} s, bez zapytań do GitHuba)",
                    karty.len()
                ),
            )?;
            while !karty.is_empty() {
                z_d(ctx, |d, pr| d.spij(CZEKAJ_NA_KARTY_S, pr))?;
                karty = z_d(ctx, |d, pr| d.karty_w_toku_global(&u, pr))?;
            }
        }
        Ok(karty)
    })();
    let karty = match karty_wynik {
        Ok(k) => k,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) if czy_aktualizacja(&e) => {
            let pola = mapa_z_par(vec![("error", Value::String(skroc_znaki(&e.tekst(), 300)))]);
            zapisz_panel(&u, &pola);
            return z_d(ctx, |d, pr| d.koniec(p, "blad", &format!("BŁĄD: {}", e.tekst()), 1, pr));
        }
        Err(e) => return Err(e),
    };
    if !karty.is_empty() {
        for k in karty.iter().take(5) {
            przebieg_podlog(p, &format!("  w toku: {k}"))?;
        }
        let odmowa = format!(
            "Aktualizacja nie ruszyła, bo na tablicy pracuje agent ({}). Restart przerwałby jego kartę. \
             Wybierz „Zaktualizuj, gdy skończą”, a Jarvo zaktualizuje się sam po końcu pracy.",
            karty.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        );
        let pola = mapa_z_par(vec![("error", Value::String(skroc_znaki(&odmowa, 300)))]);
        zapisz_panel(&u, &pola);
        let opis = format!(
            "Na tablicy pracuje agent ({} kart): aktualizuję po ich końcu, bo restart bramy przerywa kartę. \
             Poczekaj na koniec: jarvo update --po-kartach; teraz mimo to: jarvo update --mimo-kart.",
            karty.len()
        );
        return z_d(ctx, |d, pr| d.koniec(p, "karty", &opis, 1, pr));
    }
    z_d(ctx, |d, pr| d.aktualizuj_przebieg(p, ot, z, &app, &zdalna, &r, pr))
}

/// `instalator_rada`: zdanie z poleceniem instalacji.
pub fn instalator_rada(ctx: &mut Kontekst<'_>) -> Result<String, BladAkt> {
    z_d(ctx, |d, _| d.rada_instalacji())
}

/// Opcje `jarvo update`.
#[derive(Debug, Clone, Default)]
pub struct OpcjeAktualizacji<'a> {
    pub r#ref: Option<&'a str>,
    pub tylko_sprawdz: bool,
    pub mimo_kart: bool,
    pub po_kartach: bool,
}

fn zajety(blad: &Blad) -> bool {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        } => true,
        Blad::System { zrodlo, .. } => {
            #[cfg(unix)]
            {
                matches!(
                    zrodlo.raw_os_error(),
                    Some(k) if k == libc::EWOULDBLOCK || k == libc::EAGAIN
                )
            }
            #[cfg(not(unix))]
            {
                let _ = zrodlo;
                false
            }
        }
        _ => false,
    }
}

fn wersja_z_biez(ctx: &mut Kontekst<'_>, biez: &Value) -> Result<String, BladAkt> {
    let app = match biez.get("app") {
        Some(v) if prawdziwe(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_wartosci(v)))),
        _ => None,
    };
    let w = match wersja_kodu(ctx, app.as_deref())? {
        Some(w) => w,
        None => wartosc_lub(biez.get("wersja"), "?"),
    };
    Ok(skroc_znaki(&w, 12))
}

/// `_bezpiecznie`: przebieg bez surowego sladu stosu na ekranie.
pub fn bezpiecznie(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
) -> Result<i32, BladAkt> {
    match z_d(ctx, |d, pr| d.uruchom(p, ot, z, pr)) {
        Ok(kod) => Ok(kod),
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(e) => {
            z_d(ctx, |d, pr| d.slad(p, Some(&e), pr))?;
            let klucz = przebieg_klucz(p);
            let tekst = format!(
                "{}: {}",
                e.typ(),
                skroc_znaki(&bez_klucza(&e.tekst(), klucz.as_deref()), 200)
            );
            let blad = skroc_znaki(&format!("nieprzewidziany błąd ({tekst})"), 300);
            let stan_p = stan_panelu(&p.u);
            let stan_ok = stan_p.as_object().and_then(|m| m.get("state")).and_then(Value::as_str) == Some("updating");
            if stan_ok {
                let teraz = z_d(ctx, |d, _| d.teraz())?;
                let log_ogon = przebieg_ogon(p).join("\n");
                let pola = mapa_z_par(vec![
                    ("state", Value::String("failed".into())),
                    ("finished_at", Value::from(teraz)),
                    ("error", Value::String(blad.clone())),
                    ("log", Value::String(log_ogon)),
                ]);
                zapisz_panel(&p.u, &pola);
                let teraz_biez = srodowisko::biezace(&p.u);
                let dziala = wersja_z_biez(ctx, &teraz_biez)?;
                let opis = format!("Aktualizacja przerwana: {blad}. Działa wersja {dziala}.");
                z_d(ctx, |d, pr| {
                    d.zapisz_wynik_przebiegu(p, "blad", &opis, &dziala, &Map::new(), pr)
                })?;
            } else {
                let teraz = z_d(ctx, |d, _| d.teraz())?;
                let stan_po = stan_po_sprawdzeniu(&p.u, false);
                let pola = mapa_z_par(vec![
                    ("error", Value::String(blad.clone())),
                    ("checked_at", Value::from(teraz)),
                    ("state", Value::String(stan_po)),
                ]);
                zapisz_panel(&p.u, &pola);
            }
            let opis = format!(
                "BŁĄD: nieprzewidziany błąd aktualizacji ({tekst}). Pełny opis: {}.",
                tekst_sciezki(&sciezka_join(&p.u.logi, LOG))
            );
            z_d(ctx, |d, pr| d.koniec(p, "blad", &opis, 1, pr))
        }
    }
}

/// Uklad instalacji po `odinstalowanie.uklad_instalacji` i `instalator.bezwzgledny`.
pub fn przygotuj_uklad(ctx: &mut Kontekst<'_>, u: &Uklad, ot: &mut dyn Otoczenie) -> Result<Uklad, BladAkt> {
    let env = ot.env()?;
    let u1 = z_d(ctx, |d, _| d.uklad_instalacji(u, &env))?;
    z_d(ctx, |d, _| d.bezwzgledny(&u1))
}

/// Przebieg `jarvo update` z blokada, katalogiem biezacym i raportem.
pub fn aktualizuj_stan(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
) -> Result<(i32, Value), BladAkt> {
    let u = p.u.clone();
    if !u.stan.is_dir() {
        let kod = z_d(ctx, |d, pr| d.bezpiecznie_global(p, ot, z, pr))?;
        return Ok((kod, Value::Object(p.wynik.clone())));
    }
    let zamek = Zamek::new(&zamek_sciezka(&u), false);
    let mut blokada = None;
    for proba in 0..6 {
        let wynik = {
            let pr = &mut *ctx.przerwanie;
            zamek.zajmij(&mut || pr())
        };
        match wynik {
            Ok(b) => {
                blokada = Some(b);
                break;
            }
            Err(e) if zajety(&e) => {
                if proba == 5 {
                    let kod = z_d(ctx, |d, pr| {
                        d.koniec(
                            p,
                            "trwa",
                            "Aktualizacja już trwa (z panelu albo z innego okna): poczekaj na jej koniec \
                             (jarvo logs aktualizacja).",
                            1,
                            pr,
                        )
                    })?;
                    return Ok((kod, Value::Object(p.wynik.clone())));
                }
                let d = &mut *ctx.d;
                let pr = &mut *ctx.przerwanie;
                d.sen(0.2, pr)?;
            }
            Err(e) => return Err(BladAkt::Blad(e)),
        }
    }
    let stary_katalog = std::env::current_dir().ok();
    let zmieniony = std::env::set_current_dir(&u.root).is_ok();
    let wynik = z_d(ctx, |d, pr| d.bezpiecznie_global(p, ot, z, pr));
    if zmieniony && let Some(stary) = stary_katalog {
        let _ = std::env::set_current_dir(stary);
    }
    if let Some(b) = blokada {
        let _ = b.zwolnij();
    }
    let kod = wynik?;
    Ok((kod, Value::Object(p.wynik.clone())))
}

/// `aktualizuj`: `jarvo update` z blokada i raportem.
pub fn aktualizuj(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    opcje: &OpcjeAktualizacji<'_>,
    log: LogBox,
    magazyn: Option<MagazynBox>,
) -> Result<(i32, Value), BladAkt> {
    let u = przygotuj_uklad(ctx, u, ot)?;
    let p_opcje = OpcjePrzebiegu {
        ref_jawny: opcje.r#ref.map(str::to_owned),
        tylko_sprawdz: opcje.tylko_sprawdz,
        mimo_kart: opcje.mimo_kart,
        po_kartach: opcje.po_kartach,
    };
    let mut p = przebieg_nowy(ctx.d, u, log, magazyn, p_opcje)?;
    aktualizuj_stan(&mut p, ctx, ot, z)
}

/// `trwa`: czy dziala aktualizacja tej instalacji (blokada zajeta).
pub fn trwa(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<bool, BladAkt> {
    if !u.stan.is_dir() {
        return Ok(false);
    }
    let zamek = Zamek::new(&zamek_sciezka(u), false);
    let wynik = {
        let pr = &mut *ctx.przerwanie;
        zamek.zajmij(&mut || pr())
    };
    match wynik {
        Ok(b) => {
            let _ = b.zwolnij();
            Ok(false)
        }
        Err(e) if zajety(&e) => Ok(true),
        Err(e) => Err(BladAkt::Blad(e)),
    }
}

/// `_wez_prosbe`: tresc prosby panelu „check” albo „update”.
pub fn wez_prosbe(u: &Uklad) -> Option<String> {
    let p = prosba_sciezka(u);
    let dane = match fs::read(&p) {
        Ok(d) => d,
        Err(_) => return None,
    };
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst);
    let czesci: Vec<&str> = system::py_split(&tekst).collect();
    let slowo = czesci.first().copied().unwrap_or("");
    if !matches!(slowo, "check" | "update") {
        let _ = fs::remove_file(&p);
        return None;
    }
    Some(slowo.to_owned())
}

/// `_usun_prosbe`: usuniecie prosby panelu.
pub fn usun_prosbe(u: &Uklad) {
    let _ = fs::remove_file(prosba_sciezka(u));
}

/// `sprawdz_dla_panelu`: sprawdzenie wersji dla panelu (bez aktualizacji).
pub fn sprawdz_dla_panelu(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    magazyn: &mut MagazynFn<'_>,
) -> Result<Value, BladAkt> {
    let env = ot.env()?;
    let biez = srodowisko::biezace(u);
    let app = match biez.get("app") {
        Some(v) if prawdziwe(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_wartosci(v)))),
        _ => None,
    };
    let przed = wersja_kodu(ctx, app.as_deref())?;
    let obecna = skroc_znaki_12(&przed.clone().unwrap_or_else(|| wartosc_lub(biez.get("wersja"), "dev")));
    let start = (|| -> Result<(String, Option<String>, String), BladAkt> {
        let r = ustal_ref(ctx, u, &env, None)?;
        let klucz = klucz_github(ctx, u, &env, magazyn)?;
        let zdalna = z_d(ctx, |d, pr| d.zdalna_wersja_global(&r, klucz.as_deref(), &env, pr))?;
        Ok((r, klucz, zdalna))
    })();
    let (r, klucz, zdalna) = match start {
        Ok(x) => x,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) if czy_aktualizacja(&e) => {
            let teraz = z_d(ctx, |d, _| d.teraz())?;
            let pid = z_d(ctx, |d, _| d.getpid())?;
            let stan_p = stan_po_sprawdzeniu(u, false);
            let pola = mapa_z_par(vec![
                ("error", Value::String(skroc_znaki(&e.tekst(), 300))),
                ("checked_at", Value::from(teraz)),
                ("state", Value::String(stan_p)),
                ("updater_pid", Value::from(pid)),
            ]);
            zapisz_panel(u, &pola);
            return Ok(stan_panelu(u));
        }
        Err(e) => return Err(e),
    };
    let wersja_biez = wartosc_lub(biez.get("wersja"), "");
    let mut aktualne =
        przed.as_deref() == Some(zdalna.as_str()) || (przed.is_none() && wersja_biez == skroc_znaki(&zdalna, 12));
    aktualne = aktualne || (r == REF_DOMYSLNY && wyprzedza(ctx, przed.as_deref(), &zdalna, klucz.as_deref(), &env)?);
    let (behind, zmiany, _) = if aktualne {
        (0i64, Vec::new(), true)
    } else {
        z_d(ctx, |d, pr| {
            d.nowe_zmiany_global(przed.as_deref(), &zdalna, klucz.as_deref(), &env, pr)
        })?
    };
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let pid = z_d(ctx, |d, _| d.getpid())?;
    let stan_p = stan_po_sprawdzeniu(u, aktualne);
    let pola = mapa_z_par(vec![
        ("branch", Value::String(r.clone())),
        ("current", Value::String(skroc_znaki(&obecna, 7))),
        ("latest", Value::String(skroc_znaki(&zdalna, 7))),
        ("behind", Value::from(behind)),
        ("commits", Value::Array(zmiany)),
        ("checked_at", Value::from(teraz)),
        ("error", Value::Null),
        ("state", Value::String(stan_p)),
        ("updater_pid", Value::from(pid)),
    ]);
    zapisz_panel(u, &pola);
    let sprawdzono = z_d(ctx, |d, _| d.strftime("%Y-%m-%dT%H:%M:%S"))?;
    let mut stan_pola = Map::new();
    stan_pola.insert("ref".into(), Value::String(r.clone()));
    stan_pola.insert("repo".into(), Value::String(REPO_GH.to_owned()));
    stan_pola.insert("sprawdzono".into(), Value::String(sprawdzono));
    stan_pola.insert("zdalna".into(), Value::String(zdalna));
    zapisz_stan(u, &stan_pola);
    if aktualne {
        uzgodnij_wynik(ctx, u, &obecna, &r)?;
    }
    Ok(stan_panelu(u))
}

fn skroc_znaki_12(s: &str) -> String {
    skroc_znaki(s, 12)
}

fn w_jednostce_tekst(cgroup: &str) -> bool {
    for linia in cgroup.split('\n') {
        let mut od = 0;
        while let Some(i) = linia[od..].find("/user@") {
            let i = od + i;
            let mut j = i + "/user@".len();
            let cyfry = &linia[j..];
            let mut k = 0;
            for z in cyfry.chars() {
                if z.is_ascii_digit() {
                    k += z.len_utf8();
                } else {
                    break;
                }
            }
            if k == 0 {
                od = i + 1;
                continue;
            }
            j += k;
            let dalej = &linia[j..];
            if !dalej.starts_with(".service/") {
                od = i + 1;
                continue;
            }
            let reszta = &dalej[".service/".len()..];
            let pasuje = |sufiks: &str| -> bool {
                if reszta == sufiks {
                    return true;
                }
                if let Some(przed) = reszta.strip_suffix(sufiks) {
                    return przed.ends_with('/');
                }
                false
            };
            if pasuje("jarvo.service") {
                return true;
            }
            if let Some(przed) = reszta.strip_suffix(".service") {
                let nazwa = przed.rsplit('/').next().unwrap_or("");
                if let Some(hex) = nazwa.strip_prefix("jarvo-")
                    && hex.len() == 8
                    && hex.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
                    && (reszta == format!("{nazwa}.service") || reszta.ends_with(&format!("/{nazwa}.service")))
                {
                    return true;
                }
            }
            od = i + 1;
        }
    }
    false
}

/// `w_jednostce_jarva`: czy proces dziala w jednostce systemd --user Jarva.
pub fn w_jednostce_jarva(cgroup: Option<&str>) -> bool {
    let tekst;
    let cgroup = match cgroup {
        Some(c) => c,
        None => {
            tekst = match fs::read("/proc/self/cgroup") {
                Ok(d) => String::from_utf8_lossy(&d).into_owned(),
                Err(_) => return false,
            };
            &tekst
        }
    };
    w_jednostce_tekst(cgroup)
}

/// `argv_aktualizacji`: polecenie `jarvo update` tej instalacji do tla.
pub fn argv_aktualizacji(ctx: &mut Kontekst<'_>, u: &Uklad, env: &Map<String, Value>) -> Result<Vec<String>, BladAkt> {
    argv_w_tle(ctx, u, env, &["update".to_owned()])
}

/// `argv_w_tle`: polecenie jarvo tej instalacji, w jednostce systemd przez systemd-run --scope.
pub fn argv_w_tle(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    env: &Map<String, Value>,
    argumenty: &[String],
) -> Result<Vec<String>, BladAkt> {
    let mut argv = z_d(ctx, |d, _| d.polecenie_jarva(u, argumenty, env))?;
    let linux = z_d(ctx, |d, _| d.linux())?;
    if linux {
        let w_jednostce = z_d(ctx, |d, pr| d.w_jednostce_global(None, pr))?;
        if w_jednostce {
            let systemd_run = z_d(ctx, |d, _| d.ktory("systemd-run", Some("/usr/bin:/bin")))?;
            if let Some(systemd_run) = systemd_run {
                let mut nowy = vec![
                    systemd_run,
                    "--user".to_owned(),
                    "--scope".to_owned(),
                    "--quiet".to_owned(),
                    "--collect".to_owned(),
                    "--".to_owned(),
                ];
                nowy.extend(argv);
                argv = nowy;
            }
        }
    }
    Ok(argv)
}

/// `zlec_aktualizacje`: prosba „update” z panelu i start `jarvo update` w tle.
pub fn zlec_aktualizacje(ctx: &mut Kontekst<'_>, u: &Uklad, ot: &mut dyn Otoczenie) -> Result<Option<i32>, BladAkt> {
    if trwa(ctx, u)? {
        usun_prosbe(u);
        return Ok(None);
    }
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let pid = z_d(ctx, |d, _| d.getpid())?;
    let pola = mapa_z_par(vec![
        ("state", Value::String("updating".into())),
        ("started_at", Value::from(teraz)),
        ("beat", Value::from(teraz)),
        ("finished_at", Value::Null),
        ("error", Value::Null),
        ("log", Value::String("Uruchamiam jarvo update…".into())),
        ("updater_pid", Value::from(pid)),
    ]);
    zapisz_panel(u, &pola);
    usun_prosbe(u);
    let env_ot = ot.env()?;
    let env_floty = z_d(ctx, |d, _| d.env_floty(&env_ot))?;
    let env = z_d(ctx, |d, _| d.env_podprocesu(u, &env_floty))?;
    let argv = argv_aktualizacji(ctx, u, &env_ot)?;
    let log_panel = sciezka_join(&u.logi, LOG_PANELU);
    let wynik = ot.uruchom_w_tle(&argv, &env, &log_panel);
    let pid_nowy = match wynik {
        Ok(p) => p,
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(e) if czy_oserror(&e) => {
            let teraz = z_d(ctx, |d, _| d.teraz())?;
            let blad = skroc_znaki(&format!("jarvo update nie wystartował ({})", e.tekst()), 300);
            let pola = mapa_z_par(vec![
                ("state", Value::String("failed".into())),
                ("finished_at", Value::from(teraz)),
                ("error", Value::String(blad)),
            ]);
            zapisz_panel(u, &pola);
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if !trwa(ctx, u)? {
        let pola = mapa_z_par(vec![("updater_pid", pid_nowy.map_or(Value::Null, Value::from))]);
        zapisz_panel(u, &pola);
    }
    Ok(pid_nowy)
}

/// `_liczba`: wartosc jako liczba zmiennoprzecinkowa (blad = 0.0).
pub fn liczba_pub(wartosc: &Value) -> f64 {
    liczba(wartosc)
}

/// `przerwana_aktualizacja`: „updating” bez blokady po CZAS_STARTU s = „failed”.
pub fn przerwana_aktualizacja(ctx: &mut Kontekst<'_>, u: &Uklad, teraz: Option<f64>) -> Result<bool, BladAkt> {
    if trwa(ctx, u)? {
        return Ok(false);
    }
    let s = stan_panelu(u);
    let teraz = match teraz {
        Some(t) => t,
        None => z_d(ctx, |d, _| d.teraz())?,
    };
    let stan_str = s.get("state").and_then(Value::as_str).unwrap_or("");
    let start = s.get("started_at").map(liczba).unwrap_or(0.0);
    if stan_str != "updating" || teraz - start < CZAS_STARTU {
        return Ok(false);
    }
    let pola = mapa_z_par(vec![
        ("state", Value::String("failed".into())),
        ("finished_at", Value::from(teraz)),
        (
            "error",
            Value::String(
                "aktualizacja przerwana: proces jarvo update skończył się bez wyniku (zobacz jarvo logs aktualizacja \
                 i jarvo logs aktualizacja-panel); poprzednia wersja działa dalej albo wróci przy następnej \
                 aktualizacji"
                    .into(),
            ),
        ),
    ]);
    zapisz_panel(u, &pola);
    Ok(true)
}

/// `pierwsze_sprawdzenie`: za ile sekund pierwsze sprawdzenie pomocnika.
pub fn pierwsze_sprawdzenie(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    co_ile: f64,
    teraz_wall: Option<f64>,
) -> Result<f64, BladAkt> {
    let s = stan_panelu(u);
    let teraz_wall = match teraz_wall {
        Some(t) => t,
        None => z_d(ctx, |d, _| d.teraz())?,
    };
    let checked = s.get("checked_at").map(liczba).unwrap_or(0.0);
    let minelo = teraz_wall - checked;
    let biez = srodowisko::biezace(u);
    let app = match biez.get("app") {
        Some(v) if prawdziwe(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_wartosci(v)))),
        _ => None,
    };
    let w = match wersja_kodu(ctx, app.as_deref())? {
        Some(w) => w,
        None => wartosc_lub(biez.get("wersja"), "dev"),
    };
    let obecna = skroc_znaki(&w, 7);
    let blad = s.get("error").is_some_and(prawdziwe);
    let current_rowne = matches!(s.get("current"), Some(Value::String(x)) if x == &obecna);
    if blad || !current_rowne || !(0.0..co_ile).contains(&minelo) {
        return Ok(0.0);
    }
    Ok(co_ile - minelo)
}

/// `pomocnik`: petla pomocnika aktualizacji dla panelu.
pub fn pomocnik(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    raz: bool,
    log: &mut LogFn<'_>,
    magazyn: &mut MagazynFn<'_>,
) -> Result<i32, BladAkt> {
    let env = ot.env()?;
    let u1 = z_d(ctx, |d, _| d.uklad_instalacji(u, &env))?;
    let u = z_d(ctx, |d, _| d.bezwzgledny(&u1))?;
    let v = env.get("JARVO_UPDATE_CHECK").map(liczba).unwrap_or(0.0);
    let dom = if v == 0.0 { CO_ILE_SPRAWDZAC } else { v };
    let co_ile = 60.0f64.max(dom);
    let za = pierwsze_sprawdzenie(ctx, &u, co_ile, None)?;
    let mut nastepne = ot.zegar()? + za;
    let mut puls = -1e9f64;
    let pierwsze = if za != 0.0 {
        format!("za {} s: ostatnie było niedawno)", za as i64)
    } else {
        "od razu)".to_owned()
    };
    log(&format!(
        "pomocnik aktualizacji: {} (sprawdzenie co {} s, pierwsze {pierwsze}",
        tekst_sciezki(&u.root),
        co_ile as i64
    ))?;
    loop {
        let teraz = ot.zegar()?;
        let obieg = (|| -> Result<(), BladAkt> {
            let prosba = wez_prosbe(&u);
            if prosba.as_deref() == Some("update") {
                nastepne = teraz + co_ile;
                let pid = zlec_aktualizacje(ctx, &u, ot)?;
                let opis = match pid {
                    Some(p) if p != 0 => format!("jarvo update w tle (PID {p})"),
                    _ => "już trwa albo nie wystartowała".to_owned(),
                };
                log(&format!("aktualizacja z panelu: {opis}"))?;
            } else if (prosba.as_deref() == Some("check") || teraz >= nastepne) && !trwa(ctx, &u)? {
                nastepne = teraz + co_ile;
                if prosba.is_some() {
                    usun_prosbe(&u);
                }
                let s = z_d(ctx, |d, pr| d.sprawdz_dla_panelu_global(&u, ot, magazyn, pr))?;
                let current = s
                    .get("current")
                    .map(tekst_wartosci)
                    .unwrap_or_else(|| "None".to_owned());
                let latest = s.get("latest").map(tekst_wartosci).unwrap_or_else(|| "None".to_owned());
                let behind = s.get("behind").map(tekst_wartosci).unwrap_or_else(|| "None".to_owned());
                let blad = if s.get("error").is_some_and(prawdziwe) {
                    format!(", błąd: {}", s.get("error").map(tekst_wartosci).unwrap_or_default())
                } else {
                    String::new()
                };
                log(&format!("sprawdzenie: {current} → {latest}, brakuje {behind}{blad}"))?;
                puls = teraz;
            }
            if przerwana_aktualizacja(ctx, &u, None)? {
                log("aktualizacja przerwana: jarvo update skończył się bez wyniku (stan „failed” dla panelu)")?;
            }
            if z_d(ctx, |d, _| d.agenci_prosba(&u))? && !trwa(ctx, &u)? && z_d(ctx, |d, _| d.agenci_wez_prosbe(&u))? {
                let pid = z_d(ctx, |d, _| d.agenci_uruchom_w_tle(&u, ot))?;
                let opis = match pid {
                    Some(p) if p != 0 => format!("jarvo agent wdroz w tle (PID {p})"),
                    _ => "start się nie udał".to_owned(),
                };
                log(&format!("nowi agenci z panelu: {opis}"))?;
            }
            if teraz - puls >= CO_ILE_PULS && !trwa(ctx, &u)? {
                let teraz_wall = z_d(ctx, |d, _| d.teraz())?;
                let pid = z_d(ctx, |d, _| d.getpid())?;
                let pola = mapa_z_par(vec![
                    ("beat", Value::from(teraz_wall)),
                    ("updater_pid", Value::from(pid)),
                ]);
                zapisz_panel(&u, &pola);
                puls = teraz;
            }
            Ok(())
        })();
        match obieg {
            Ok(()) => {}
            Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
            Err(e) => {
                let opis = format!("{}: {}", e.typ(), skroc_znaki(&e.tekst(), 200));
                log(&format!("pomocnik: błąd obiegu ({opis})"))?;
                if let (Ok(tw), Ok(pid)) = (z_d(ctx, |d, _| d.teraz()), z_d(ctx, |d, _| d.getpid())) {
                    let pola = mapa_z_par(vec![
                        (
                            "error",
                            Value::String(skroc_znaki(&format!("pomocnik aktualizacji: {opis}"), 300)),
                        ),
                        ("beat", Value::from(tw)),
                        ("updater_pid", Value::from(pid)),
                    ]);
                    zapisz_panel(&u, &pola);
                }
                puls = teraz;
            }
        }
        if raz {
            return Ok(0);
        }
        ot.czekaj(CO_ILE_PROSBA, &mut *ctx.przerwanie)?;
    }
}

/// Opcje polecenia `jarvo update`.
#[derive(Debug, Clone, Default)]
pub struct OpcjePolecenia {
    pub pomocnik: bool,
    pub raz: bool,
    pub json: bool,
    pub r#ref: Option<String>,
    pub sprawdz: bool,
    pub mimo_kart: bool,
    pub po_kartach: bool,
}

/// Wyjscie polecenia `jarvo update`.
pub struct WyjsciePolecenia<'a> {
    pub log: LogBox,
    pub magazyn: MagazynBox,
    pub wypisz: &'a mut (dyn FnMut(&str) -> Result<(), BladAkt> + 'a),
}

impl fmt::Debug for WyjsciePolecenia<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WyjsciePolecenia")
    }
}

/// `polecenie`: `jarvo update [--sprawdz] [--ref REF] [--json] | --pomocnik [--raz]`.
pub fn polecenie(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    opcje: &OpcjePolecenia,
    wyjscie: WyjsciePolecenia<'_>,
) -> Result<i32, BladAkt> {
    let WyjsciePolecenia { log, magazyn, wypisz } = wyjscie;
    if opcje.pomocnik {
        let mut log = log;
        let mut magazyn = magazyn;
        return match pomocnik(ctx, u, ot, opcje.raz, &mut *log, &mut *magazyn) {
            Ok(k) => Ok(k),
            Err(BladAkt::Przerwanie) => Ok(0),
            Err(e) => Err(e),
        };
    }
    let opcje_akt = OpcjeAktualizacji {
        r#ref: opcje.r#ref.as_deref(),
        tylko_sprawdz: opcje.sprawdz,
        mimo_kart: opcje.mimo_kart,
        po_kartach: opcje.po_kartach,
    };
    let (kod, raport) = aktualizuj(ctx, u, ot, z, &opcje_akt, log, Some(magazyn))?;
    if opcje.json {
        let tekst = json_dumps(&raport, Some(2), false);
        (wypisz)(&tekst)?;
    }
    Ok(kod)
}

/// Plan instalacji obslugi SIGTERM/SIGBREAK w `_sygnaly_konca`.
pub fn sygnaly_konca_plan(wlacz: bool, w_glownym: bool, dostepne: &[(String, Option<i32>)]) -> Vec<i32> {
    if !wlacz || !w_glownym {
        return Vec::new();
    }
    let mut wynik = Vec::new();
    for nazwa in ["SIGTERM", "SIGBREAK"] {
        if let Some((_, Some(numer))) = dostepne.iter().find(|(n, _)| n == nazwa) {
            wynik.push(*numer);
        }
    }
    wynik
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;
    use std::collections::{HashMap, VecDeque};

    struct TestO {
        env: Map<String, Value>,
        zegar: f64,
        czekaj: Vec<f64>,
        uruchomienia: Vec<(Vec<String>, Map<String, Value>, PathBuf)>,
        pid: Option<i32>,
        przerwij_czekaj: bool,
    }

    impl TestO {
        fn nowe() -> Self {
            TestO {
                env: Map::new(),
                zegar: 0.0,
                czekaj: Vec::new(),
                uruchomienia: Vec::new(),
                pid: Some(4242),
                przerwij_czekaj: false,
            }
        }
    }

    impl Otoczenie for TestO {
        fn env(&self) -> Result<Map<String, Value>, BladAkt> {
            Ok(self.env.clone())
        }
        fn zegar(&mut self) -> Result<f64, BladAkt> {
            Ok(self.zegar)
        }
        fn czekaj(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
            self.czekaj.push(sekundy);
            if self.przerwij_czekaj {
                return Err(BladAkt::Przerwanie);
            }
            przerwanie().map_err(|_| BladAkt::Przerwanie)?;
            Ok(())
        }
        fn uruchom_w_tle(
            &mut self,
            argv: &[String],
            env: &Map<String, Value>,
            log: &Path,
        ) -> Result<Option<i32>, BladAkt> {
            self.uruchomienia.push((argv.to_vec(), env.clone(), log.to_path_buf()));
            Ok(self.pid)
        }
        fn jako_any(&self) -> &dyn Any {
            self
        }
    }

    struct TestZ {
        procesy: Vec<Proces>,
        wykonaj: (i32, String),
        strumien: VecDeque<Result<i32, BladAkt>>,
        strumien_wywolania: Vec<Vec<String>>,
        przechwyc: VecDeque<Result<(i32, String), BladAkt>>,
        przechwyc_wywolania: Vec<Vec<String>>,
        sesja: Option<i64>,
        pid: i32,
        przelacz: Option<(PathBuf, PathBuf)>,
    }

    impl TestZ {
        fn nowe() -> Self {
            TestZ {
                procesy: Vec::new(),
                wykonaj: (1, String::new()),
                strumien: VecDeque::new(),
                strumien_wywolania: Vec::new(),
                przechwyc: VecDeque::new(),
                przechwyc_wywolania: Vec::new(),
                sesja: None,
                pid: 100,
                przelacz: None,
            }
        }
    }

    impl Zaplecze for TestZ {
        fn procesy(&mut self) -> Result<Vec<Proces>, BladAkt> {
            Ok(self.procesy.clone())
        }
        fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladAkt> {
            self.przechwyc_wywolania.push(argv.to_vec());
            Ok(self.wykonaj.clone())
        }
        fn strumien(
            &mut self,
            argv: &[String],
            _env: &Map<String, Value>,
            _cwd: &Path,
            _log: Option<&WspolneRef>,
            _czas: f64,
        ) -> Result<i32, BladAkt> {
            self.strumien_wywolania.push(argv.to_vec());
            if let Some((current, nowa)) = self.przelacz.take() {
                let mut dane = srodowisko::wczytaj_json(&current);
                if let Value::Object(mapa) = &mut dane {
                    mapa.insert("app".into(), Value::String(tekst_sciezki(&nowa)));
                    mapa.insert(
                        "wersja".into(),
                        Value::String(
                            nowa.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ),
                    );
                }
                let tekst = format!("{}\n", json_dumps(&dane, None, false));
                let _ = fs::write(&current, tekst);
            }
            self.strumien.pop_front().unwrap_or(Ok(0))
        }
        fn przechwyc(
            &mut self,
            argv: &[String],
            _env: &Map<String, Value>,
            _cwd: &Path,
            _czas: f64,
        ) -> Result<(i32, String), BladAkt> {
            self.przechwyc_wywolania.push(argv.to_vec());
            self.przechwyc.pop_front().unwrap_or_else(|| Ok((0, String::new())))
        }
        fn sesja(&mut self, _pid: i32) -> Result<Option<i64>, BladAkt> {
            Ok(self.sesja)
        }
        fn pid(&mut self) -> Result<i32, BladAkt> {
            Ok(self.pid)
        }
        fn jako_any(&self) -> &dyn Any {
            self
        }
    }

    struct TestD {
        teraz: f64,
        mono: f64,
        sen: Vec<f64>,
        spij: Vec<f64>,
        ktory: HashMap<String, Option<String>>,
        http: VecDeque<Result<Vec<u8>, BladHttp>>,
        pliki_odczytane: Vec<PathBuf>,
        sqlite: VecDeque<Result<Vec<Vec<Value>>, BladSqlite>>,
        api: String,
        kod: String,
        linux: bool,
        w_jednostce: bool,
        head_gita: Option<String>,
        uklad_instalacji: Option<Uklad>,
        bezwzgledny: Option<Uklad>,
        env_podprocesu: Option<Map<String, Value>>,
        env_floty: Option<Map<String, Value>>,
        stan_autostartu: Map<String, Value>,
        stan_serwisu: Option<Value>,
        wpisy: Vec<Value>,
        rada: String,
        agenci_prosba: bool,
        agenci_wez: bool,
        agenci_pid: Option<i32>,
        rozpakuj: VecDeque<Result<(), BladAkt>>,
        venvy_zmienne: HashMap<String, String>,
        usun_wynik: bool,
        przechwyc_proces: VecDeque<Result<(i32, Vec<u8>), BladAkt>>,
        pid: i32,
        katalog_aplikacji: Option<PathBuf>,
        python: PathBuf,
        argumenty_korzenia: Vec<String>,
        polecenie_prefix: Vec<String>,
        ten_sam: bool,
    }

    impl TestD {
        fn nowy() -> Self {
            TestD {
                teraz: 1_000.0,
                mono: 10.0,
                sen: Vec::new(),
                spij: Vec::new(),
                ktory: HashMap::new(),
                http: VecDeque::new(),
                pliki_odczytane: Vec::new(),
                sqlite: VecDeque::new(),
                api: API.to_owned(),
                kod: KOD.to_owned(),
                linux: cfg!(target_os = "linux"),
                w_jednostce: false,
                head_gita: None,
                uklad_instalacji: None,
                bezwzgledny: None,
                env_podprocesu: None,
                env_floty: None,
                stan_autostartu: Map::new(),
                stan_serwisu: None,
                wpisy: Vec::new(),
                rada: "zainstaluj Jarva".to_owned(),
                agenci_prosba: false,
                agenci_wez: false,
                agenci_pid: None,
                rozpakuj: VecDeque::new(),
                venvy_zmienne: HashMap::new(),
                usun_wynik: true,
                przechwyc_proces: VecDeque::new(),
                pid: 100,
                katalog_aplikacji: None,
                python: PathBuf::from("/usr/bin/python3"),
                argumenty_korzenia: Vec::new(),
                polecenie_prefix: Vec::new(),
                ten_sam: false,
            }
        }
    }

    impl Zaleznosci for TestD {
        fn jako_dyn(&mut self) -> &mut dyn Zaleznosci {
            self
        }

        fn teraz(&mut self) -> Result<f64, BladAkt> {
            Ok(self.teraz)
        }
        fn mono(&mut self) -> Result<f64, BladAkt> {
            Ok(self.mono)
        }
        fn strftime(&mut self, _format: &str) -> Result<String, BladAkt> {
            Ok("2026-01-01T00:00:00".to_owned())
        }
        fn sen(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
            self.sen.push(sekundy);
            przerwanie().map_err(|_| BladAkt::Przerwanie)?;
            Ok(())
        }
        fn spij(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
            self.spij.push(sekundy);
            przerwanie().map_err(|_| BladAkt::Przerwanie)?;
            Ok(())
        }
        fn ktory(&mut self, nazwa: &str, _path: Option<&str>) -> Result<Option<String>, BladAkt> {
            Ok(self.ktory.get(nazwa).cloned().flatten())
        }
        fn getpid(&mut self) -> Result<i32, BladAkt> {
            Ok(self.pid)
        }
        fn zmienna_os(&mut self, nazwa: &str) -> Option<String> {
            self.env_podprocesu
                .as_ref()
                .and_then(|m| m.get(nazwa))
                .filter(|v| prawdziwe(v))
                .map(tekst_wartosci)
        }
        fn czytaj_plik(&mut self, p: &Path, limit: usize) -> Result<Vec<u8>, BladAkt> {
            self.pliki_odczytane.push(p.to_path_buf());
            let dane = fs::read(p).map_err(|e| {
                BladAkt::Wywolanie(Wywolanie {
                    typ: "OSError".into(),
                    tekst: e.to_string(),
                    pobierania: false,
                    oserror: true,
                    archivum: false,
                    slad: None,
                })
            })?;
            Ok(dane[..dane.len().min(limit)].to_vec())
        }
        fn http(
            &mut self,
            _zadanie: &ZadanieHttp,
            limit: Option<usize>,
            odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
        ) -> Result<(), BladHttp> {
            let wynik = self.http.pop_front().unwrap_or_else(|| {
                Err(BladHttp::Http {
                    kod: 404,
                    naglowki: Vec::new(),
                })
            });
            match wynik {
                Ok(dane) => {
                    let max = limit.unwrap_or(usize::MAX);
                    for kawalek in dane.chunks(64.min(max.max(1))) {
                        odbiornik(&kawalek[..kawalek.len().min(max)]).map_err(BladHttp::Odbior)?;
                    }
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
        fn proces_przechwyc(
            &mut self,
            _argv: &[String],
            _czas: f64,
            _przerwanie: &mut Przerwanie<'_>,
        ) -> Result<(i32, Vec<u8>), BladAkt> {
            self.przechwyc_proces.pop_front().unwrap_or_else(|| Ok((1, Vec::new())))
        }
        fn head_gita(&mut self, _app: &Path) -> Result<Option<String>, BladAkt> {
            Ok(self.head_gita.clone())
        }
        fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt> {
            Ok(self.katalog_aplikacji.clone().unwrap_or_else(|| u.program.join("app")))
        }
        fn python_jarva(&mut self, _u: &Uklad) -> Result<PathBuf, BladAkt> {
            Ok(self.python.clone())
        }
        fn argumenty_korzenia(&mut self, _u: &Uklad, _env: &Map<String, Value>) -> Result<Vec<String>, BladAkt> {
            Ok(self.argumenty_korzenia.clone())
        }
        fn polecenie_jarva(
            &mut self,
            _u: &Uklad,
            argumenty: &[String],
            _env: &Map<String, Value>,
        ) -> Result<Vec<String>, BladAkt> {
            let mut argv = if self.polecenie_prefix.is_empty() {
                vec![
                    tekst_sciezki(&self.python),
                    "-I".to_owned(),
                    "-X".to_owned(),
                    "utf8".to_owned(),
                    "start.py".to_owned(),
                ]
            } else {
                self.polecenie_prefix.clone()
            };
            argv.extend_from_slice(argumenty);
            Ok(argv)
        }
        fn ten_sam_katalog(&mut self, _a: &str, _b: &Path) -> Result<bool, BladAkt> {
            Ok(self.ten_sam)
        }
        fn bezwzgledny(&mut self, u: &Uklad) -> Result<Uklad, BladAkt> {
            Ok(self.bezwzgledny.clone().unwrap_or_else(|| u.clone()))
        }
        fn uklad_instalacji(&mut self, u: &Uklad, _env: &Map<String, Value>) -> Result<Uklad, BladAkt> {
            Ok(self.uklad_instalacji.clone().unwrap_or_else(|| u.clone()))
        }
        fn env_podprocesu(&mut self, _u: &Uklad, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
            Ok(self.env_podprocesu.clone().unwrap_or_else(|| env.clone()))
        }
        fn env_floty(&mut self, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
            Ok(self.env_floty.clone().unwrap_or_else(|| env.clone()))
        }
        fn stan_autostartu(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Map<String, Value>, BladAkt> {
            Ok(self.stan_autostartu.clone())
        }
        fn stan_serwisu(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Option<Value>, BladAkt> {
            Ok(self.stan_serwisu.clone())
        }
        fn uruchom_serwis(
            &mut self,
            _u: &Uklad,
            _ot: &dyn Otoczenie,
            _log: Option<&WspolneRef>,
        ) -> Result<(), BladAkt> {
            Ok(())
        }
        fn wpisy_zmian_hosta(&mut self, _u: &Uklad) -> Result<Vec<Value>, BladAkt> {
            Ok(self.wpisy.clone())
        }
        fn rada_instalacji(&mut self) -> Result<String, BladAkt> {
            Ok(self.rada.clone())
        }
        fn agenci_prosba(&mut self, _u: &Uklad) -> Result<bool, BladAkt> {
            Ok(self.agenci_prosba)
        }
        fn agenci_wez_prosbe(&mut self, _u: &Uklad) -> Result<bool, BladAkt> {
            if self.agenci_wez {
                self.agenci_wez = false;
                Ok(true)
            } else {
                Ok(false)
            }
        }
        fn agenci_uruchom_w_tle(&mut self, _u: &Uklad, _ot: &dyn Otoczenie) -> Result<Option<i32>, BladAkt> {
            Ok(self.agenci_pid)
        }
        fn rozpakuj(&mut self, _archiwum: &Path, cel: &Path) -> Result<(), BladAkt> {
            if let Some(wynik) = self.rozpakuj.pop_front() {
                wynik?;
            }
            let start = cel.join("jarvo").join("start.py");
            fs::create_dir_all(start.parent().unwrap()).unwrap();
            fs::write(start, "# start\n").unwrap();
            Ok(())
        }
        fn venvy_katalog(&mut self) -> Result<String, BladAkt> {
            Ok("venvs".to_owned())
        }
        fn venvy_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAkt> {
            Ok(self.venvy_zmienne.get(nazwa).cloned())
        }
        fn usun_drzewo(&mut self, p: &Path, bledy: &mut Vec<String>) -> bool {
            if !self.usun_wynik {
                return false;
            }
            let Ok(meta) = fs::symlink_metadata(p) else {
                return true;
            };
            let wynik = if meta.is_dir() {
                fs::remove_dir_all(p)
            } else {
                fs::remove_file(p)
            };
            match wynik {
                Ok(()) => true,
                Err(e) => {
                    bledy.push(e.to_string());
                    false
                }
            }
        }
        fn rozmiar(&mut self, p: &Path) -> i64 {
            fn suma(p: &Path) -> i64 {
                let Ok(meta) = fs::symlink_metadata(p) else {
                    return 0;
                };
                if meta.is_dir() {
                    fs::read_dir(p)
                        .map(|it| it.flatten().map(|w| suma(&w.path())).sum())
                        .unwrap_or(0)
                } else {
                    meta.len() as i64
                }
            }
            suma(p)
        }
        fn uzywaja(&mut self, katalog: &Path, lista: &[Proces], pomin: &HashSet<i32>) -> Vec<Proces> {
            let k = tekst_sciezki(katalog);
            lista
                .iter()
                .filter(|p| !pomin.contains(&p.pid) && (p.program.contains(&k) || p.polecenie.contains(&k)))
                .cloned()
                .collect()
        }
        fn zawiera_sciezke(&mut self, tekst: &str, katalog: &Path) -> bool {
            tekst.contains(&tekst_sciezki(katalog))
        }
        fn sqlite(&mut self, _db: &Path, _sql: &str, _parametry: &[Value]) -> Result<Vec<Vec<Value>>, BladSqlite> {
            self.sqlite.pop_front().unwrap_or_else(|| Ok(Vec::new()))
        }
        fn api(&mut self) -> Result<String, BladAkt> {
            Ok(self.api.clone())
        }
        fn kod_url(&mut self) -> Result<String, BladAkt> {
            Ok(self.kod.clone())
        }
        fn linux(&mut self) -> Result<bool, BladAkt> {
            Ok(self.linux)
        }
        fn karty_w_toku_global(&mut self, u: &Uklad, przerwanie: &mut Przerwanie<'_>) -> Result<Vec<String>, BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            karty_w_toku(&mut k, u)
        }
        fn zdalna_wersja_global(
            &mut self,
            r: &str,
            klucz: Option<&str>,
            env: &Map<String, Value>,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<String, BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            zdalna_wersja(&mut k, r, klucz, env)
        }
        fn nowe_zmiany_global(
            &mut self,
            baza: Option<&str>,
            cel: &str,
            klucz: Option<&str>,
            env: &Map<String, Value>,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<(i64, Vec<Value>, bool), BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            nowe_zmiany(&mut k, baza, cel, klucz, env)
        }
        fn sprzataj_global(
            &mut self,
            u: &Uklad,
            z: &mut dyn Zaplecze,
            log: Option<&WspolneRef>,
            app: Option<&Path>,
            dom: Option<&Path>,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<Value, BladAkt> {
            let mut log_fn = |tekst: &str| match log {
                Some(w) => log_przebiegu(w, tekst),
                None => Ok(()),
            };
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            sprzataj(&mut k, u, z, &mut log_fn, app, dom)
        }
        fn w_jednostce_global(
            &mut self,
            cgroup: Option<&str>,
            _przerwanie: &mut Przerwanie<'_>,
        ) -> Result<bool, BladAkt> {
            Ok(match cgroup {
                Some(c) => w_jednostce_jarva(Some(c)),
                None => self.w_jednostce,
            })
        }
        fn sprawdz_dla_panelu_global(
            &mut self,
            u: &Uklad,
            ot: &mut dyn Otoczenie,
            magazyn: &mut MagazynFn<'_>,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<Value, BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            sprawdz_dla_panelu(&mut k, u, ot, magazyn)
        }
        fn doctor_po(
            &mut self,
            p: &mut Przebieg,
            ot: &mut dyn Otoczenie,
            z: &mut dyn Zaplecze,
            app: &Path,
            przed: Option<&Value>,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<WynikDoctora, BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            przebieg_doctor_po(p, &mut k, ot, z, app, przed)
        }
        fn nieudana(
            &mut self,
            p: &mut Przebieg,
            ot: &mut dyn Otoczenie,
            z: &mut dyn Zaplecze,
            dane: &DaneNieudanej,
            przerwanie: &mut Przerwanie<'_>,
        ) -> Result<i32, BladAkt> {
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            przebieg_nieudana(p, &mut k, ot, z, dane)
        }
    }

    fn sha(znak: char) -> String {
        std::iter::repeat_n(znak, 40).collect()
    }

    fn zapisz(p: &Path, tekst: &str) {
        if let Some(r) = p.parent() {
            fs::create_dir_all(r).unwrap();
        }
        fs::write(p, tekst).unwrap();
    }

    fn mapa(par: &[(&str, Value)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in par {
            m.insert((*k).to_owned(), v.clone());
        }
        m
    }

    fn nowy_uklad() -> (Katalog, Uklad) {
        let k = Katalog::nowy();
        let root = k.sciezka().to_path_buf();
        let u = Uklad::z_pol([
            root.clone(),
            root.join("program"),
            root.join("dane"),
            root.join("stan"),
            root.join("logi"),
            root.join("cache"),
            root.join("build"),
        ]);
        for p in u.katalogi() {
            fs::create_dir_all(p).unwrap();
        }
        fs::create_dir_all(u.program.join("app")).unwrap();
        (k, u)
    }

    fn app_z_wersja(u: &Uklad, nazwa: &str, wersja: &str) -> PathBuf {
        let app = u.program.join("app").join(nazwa);
        zapisz(&app.join(PLIK_WERSJI), &format!("{wersja}\n"));
        zapisz(&app.join("jarvo").join("start.py"), "# start\n");
        app
    }

    #[test]
    fn test_wersja_kodu_ref_stan() {
        let (_k, u) = nowy_uklad();
        let app = app_z_wersja(&u, "a", &sha('a'));
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        assert_eq!(wersja_kodu(&mut ctx, Some(&app)).unwrap(), Some(sha('a')));
        assert_eq!(wersja_kodu(&mut ctx, None).unwrap(), None);
        assert_eq!(ref_kodu(Some(&app)), None);
        zapisz(&app.join(PLIK_REFU), "claude/epic\n");
        assert_eq!(ref_kodu(Some(&app)), Some("claude/epic".to_owned()));
        zapisz(&app.join(PLIK_REFU), "zly ref\n");
        assert_eq!(ref_kodu(Some(&app)), None);
        assert!(dobry_ref_pub("stabilna"));
        assert!(dobry_ref_pub("claude/epic"));
        assert!(!dobry_ref_pub("zly ref"));
        assert!(klucz_dobry_pub(Some("ghp_1234567890abcdef")).is_some());
        assert!(klucz_dobry_pub(Some("krotki")).is_none());
        assert!(klucz_dobry_pub(Some("zle znaki w kluczu")).is_none());
        assert_eq!(bez_klucza_pub("token abc", Some("abc")), "token <ukryty>");
        assert_eq!(liczba_pub(&json!("12.5")), 12.5);
        assert_eq!(liczba_pub(&json!(3)), 3.0);
        assert_eq!(liczba_pub(&json!(null)), 0.0);
        assert_eq!(klucz_pracy("karta-1: tytul"), "karta-1");
    }

    #[test]
    fn test_stan_zapisz_i_ustal_ref() {
        let (_k, u) = nowy_uklad();
        let mut d = TestD::nowy();
        let pola = mapa(&[("wynik", json!("ok")), ("wersja", json!("abc"))]);
        zapisz_stan(&u, &pola);
        assert_eq!(stan(&u)["wynik"], json!("ok"));
        let pola2 = mapa(&[("cel", json!("def"))]);
        zapisz_stan(&u, &pola2);
        assert_eq!(stan(&u)["wynik"], json!("ok"));
        assert_eq!(stan(&u)["cel"], json!("def"));
        let env = Map::new();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        assert_eq!(ustal_ref(&mut ctx, &u, &env, None).unwrap(), REF_DOMYSLNY);
        assert_eq!(ustal_ref(&mut ctx, &u, &env, Some("claude/x")).unwrap(), "claude/x");
        let blad = ustal_ref(&mut ctx, &u, &env, Some("zly ref")).unwrap_err();
        assert_eq!(blad.typ(), "BladAktualizacji");
        let env2 = mapa(&[("JARVO_REF", json!("main"))]);
        assert_eq!(ustal_ref(&mut ctx, &u, &env2, None).unwrap(), "main");
        zapamietaj_ref(&mut ctx, &u, "stabilna").unwrap();
        assert_eq!(stan(&u)["ref_jawny"], json!("stabilna"));
        assert_eq!(stan(&u)["ref_kiedy"], json!(1000.0));
        assert_eq!(ustal_ref(&mut ctx, &u, &env, None).unwrap(), "stabilna");
    }

    #[test]
    fn test_magazyn_klucza_i_github() {
        let (_k, u) = nowy_uklad();
        assert_eq!(magazyn_windows(), None);
        let plik = u.root.join("program-bezpieczen");
        zapisz(&plik, "x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plik, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut d = TestD::nowy();
        d.przechwyc_proces
            .push_back(Ok((0, b"ghp_1234567890abcdef\n".to_vec())));
        d.ktory.insert("secret-tool".into(), None);
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let argv = vec![tekst_sciezki(&plik), "lookup".to_owned()];
        assert_eq!(
            magazyn_polecenie(&mut ctx, &argv).unwrap(),
            Some("ghp_1234567890abcdef".to_owned())
        );
        assert_eq!(
            magazyn_polecenie(&mut ctx, &["/nie/ma/takiego".to_owned()]).unwrap(),
            None
        );
        let klucz_plik = u.jarvo_dane().join("konfig").join("github-token");
        zapisz(&klucz_plik, "ghp_abcdef1234567890\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&klucz_plik, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        assert_eq!(
            czytaj_magazyn(&mut ctx, &u).unwrap(),
            Some("ghp_abcdef1234567890".to_owned())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&klucz_plik, fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(czytaj_magazyn(&mut ctx, &u).unwrap(), None);
        let env = mapa(&[("JARVO_TOKEN", json!("ghp_env1234567890"))]);
        assert_eq!(
            klucz_github(&mut ctx, &u, &env, &mut magazyn).unwrap(),
            Some("ghp_env1234567890".to_owned())
        );
        let env_fake = mapa(&[
            ("JARVO_TOKEN", json!("ghp_env1234567890")),
            (FAKE, json!("/tmp/nieczytane")),
        ]);
        assert_eq!(klucz_github(&mut ctx, &u, &env_fake, &mut magazyn).unwrap(), None);
    }

    #[test]
    fn test_http_zdalna_wyprzedza_nowe() {
        let (_k, u) = nowy_uklad();
        let zly = otworz_zadanie("http://example.com/x", None, "*/*", 1.0, API).unwrap_err();
        assert!(zly.tekst().contains("tylko adresy https"));
        let z = otworz_zadanie(
            &format!("{API}/repos/{REPO_GH}/commits/main"),
            Some("ghp_1234567890abcdef"),
            "application/vnd.github.sha",
            30.0,
            API,
        )
        .unwrap();
        assert!(z.klucz_api.is_some());
        assert!(
            z.naglowki
                .iter()
                .any(|(k, v)| k == "X-GitHub-Api-Version" && v == "2022-11-28")
        );
        let b = blad_http_pub(
            &BladHttp::Http {
                kod: 403,
                naglowki: vec![("X-RateLimit-Remaining".into(), "0".into())],
            },
            "sprawdzenie",
            None,
        );
        assert!(b.tekst().contains("limit zapytań"));
        let b = blad_http_pub(
            &BladHttp::Http {
                kod: 401,
                naglowki: Vec::new(),
            },
            "x",
            None,
        );
        assert!(b.tekst().contains("odrzucił klucz"));
        let b = blad_http_pub(
            &BladHttp::Http {
                kod: 404,
                naglowki: Vec::new(),
            },
            "x",
            None,
        );
        assert!(b.tekst().contains("HTTP 404"));
        let b = blad_http_pub(&BladHttp::Przerwanie, "x", None);
        assert_eq!(b.typ(), "KeyboardInterrupt");

        let source = app_z_wersja(&u, "source", &sha('b'));
        let env = mapa(&[(FAKE, json!(tekst_sciezki(&source)))]);
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        assert_eq!(zdalna_wersja(&mut ctx, "stabilna", None, &env).unwrap(), sha('b'));
        assert!(!wyprzedza(&mut ctx, Some(&sha('a')), &sha('b'), None, &env).unwrap());
        let (ile, zmiany, pelna) = nowe_zmiany(&mut ctx, Some(&sha('a')), &sha('b'), None, &env).unwrap();
        assert_eq!(ile, 1);
        assert_eq!(zmiany.len(), 1);
        assert!(pelna);

        let mut d = TestD::nowy();
        d.http.push_back(Ok(sha('c').into_bytes()));
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let puste = Map::new();
        assert_eq!(zdalna_wersja(&mut ctx, "stabilna", None, &puste).unwrap(), sha('c'));
    }

    #[test]
    fn test_pobierz_kod_i_plik() {
        let (_k, u) = nowy_uklad();
        let source = app_z_wersja(&u, "zrodlo", &sha('d'));
        zapisz(&source.join(".git").join("config"), "x");
        zapisz(&source.join("__pycache__").join("x.pyc"), "x");
        let env = mapa(&[(FAKE, json!(tekst_sciezki(&source)))]);
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let logi = Rc::new(RefCell::new(Vec::new()));
        let logi2 = Rc::clone(&logi);
        let mut log = move |t: &str| -> Result<(), BladAkt> {
            logi2.borrow_mut().push(t.to_owned());
            Ok(())
        };
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let cel = pobierz_kod(&mut ctx, &u, &sha('d'), "stabilna", None, &env, &mut log).unwrap();
        assert!(cel.join("jarvo").join("start.py").is_file());
        assert!(!cel.join(".git").exists());
        let logi_przed = logi.borrow().len();
        let cel2 = pobierz_kod(&mut ctx, &u, &sha('d'), "stabilna", None, &env, &mut log).unwrap();
        assert_eq!(cel, cel2);
        assert!(logi.borrow().len() > logi_przed);
        assert!(logi.borrow().iter().any(|l| l.contains("już jest")));

        let puste = u.program.join("puste");
        fs::create_dir_all(&puste).unwrap();
        let env_puste = mapa(&[(FAKE, json!(tekst_sciezki(&puste)))]);
        let blad = pobierz_kod(&mut ctx, &u, &sha('e'), "stabilna", None, &env_puste, &mut log).unwrap_err();
        assert!(blad.tekst().contains("nie ma jarvo/start.py"));

        let cel_plik = u.cache.join("pobrane").join("test.bin");
        let mut d = TestD::nowy();
        d.http.push_back(Ok(b"abc".to_vec()));
        let mut pr = || Ok(());
        let mut log = |_t: &str| Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        pobierz_plik(&mut ctx, "https://example.com/plik.bin", &cel_plik, None, &mut log).unwrap();
        assert_eq!(fs::read(&cel_plik).unwrap(), b"abc");
        assert!(!cel_plik.with_file_name("test.bin.czesc").exists());

        let mut d = TestD::nowy();
        d.http.push_back(Ok(b"tar".to_vec()));
        d.http.push_back(Ok(b"tar".to_vec()));
        d.rozpakuj.push_back(Err(BladAkt::Wywolanie(Wywolanie {
            typ: "tarfile.ReadError".into(),
            tekst: "uszkodzone".into(),
            pobierania: false,
            oserror: false,
            archivum: true,
            slad: None,
        })));
        d.rozpakuj.push_back(Ok(()));
        let mut pr = || Ok(());
        let mut logi2 = Vec::new();
        let mut log2 = |t: &str| -> Result<(), BladAkt> {
            logi2.push(t.to_owned());
            Ok(())
        };
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let puste_env = Map::new();
        let cel_arch = pobierz_kod(&mut ctx, &u, &sha('f'), "stabilna", None, &puste_env, &mut log2).unwrap();
        assert_eq!(cel_arch, u.program.join("app").join(&sha('f')[..12]));
        assert!(logi2.iter().any(|l| l.contains("uszkodzone")));
    }

    #[test]
    fn test_panel_stan_uzgodnij() {
        let (_k, u) = nowy_uklad();
        let app = app_z_wersja(&u, "a", &sha('1'));
        zapisz(
            &u.program.join("current.json"),
            &format!("{{\"app\": \"{}\", \"wersja\": \"a\"}}\n", tekst_sciezki(&app)),
        );
        assert_eq!(stan_panelu(&u), json!({}));
        zapisz_panel(&u, &mapa(&[("state", json!("updating"))]));
        assert_eq!(stan_panelu(&u)["state"], json!("updating"));
        assert_eq!(stan_panelu(&u)["mode"], json!("natywny"));
        assert_eq!(stan_panelu(&u)["auto"], json!(false));
        assert_eq!(stan_po_sprawdzeniu(&u, true), "idle");
        zapisz_panel(&u, &mapa(&[("state", json!("done"))]));
        assert_eq!(stan_po_sprawdzeniu(&u, false), "done");
        zapisz_panel(&u, &mapa(&[("state", json!("failed"))]));
        assert_eq!(stan_po_sprawdzeniu(&u, false), "failed");
        assert_eq!(stan_po_sprawdzeniu(&u, true), "idle");
        zapisz_stan(&u, &mapa(&[("wynik", json!("aktualne")), ("wersja", json!("x"))]));
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        uzgodnij_wynik(&mut ctx, &u, &sha('1')[..12], "stabilna").unwrap();
        assert_eq!(stan(&u)["wynik"], json!("aktualne"));
        assert_eq!(stan(&u)["wersja"], json!(&sha('1')[..12]));
    }

    #[test]
    fn test_sprzatanie_i_wersje() {
        let (_k, u) = nowy_uklad();
        let stara = app_z_wersja(&u, "stara", &sha('2'));
        let nowa = app_z_wersja(&u, "nowa", &sha('3'));
        zapisz(
            &u.program.join("current.json"),
            &format!("{{\"app\": \"{}\"}}\n", tekst_sciezki(&nowa)),
        );
        let zostaja = sciezki_w(&srodowisko::biezace(&u));
        assert!(w_uzyciu(&nowa, &zostaja));
        assert!(!w_uzyciu(&stara, &zostaja));
        assert!(do_sprzatniecia(&u).iter().any(|p| p == &stara));
        assert!(!do_sprzatniecia(&u).iter().any(|p| p == &nowa));
        assert_eq!(katalogi_w(&u.program.join("app")).len(), 2);
        let plik = nowa.join("jarvo").join("start.py");
        let proces = Proces {
            pid: 7,
            rodzic: 1,
            program: tekst_sciezki(&plik),
            polecenie: String::new(),
            start: None,
        };
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let pomin = HashSet::new();
        assert_eq!(
            przez_stala(&mut ctx, &plik, std::slice::from_ref(&proces), &pomin)
                .unwrap()
                .len(),
            1
        );
        assert!(
            przez_stala(&mut ctx, &plik, &[proces], &HashSet::from([7]))
                .unwrap()
                .is_empty()
        );

        let node = u.program.join("node-floty");
        let n1 = node.join("0123456789ab");
        let n2 = node.join("abcdef012345");
        fs::create_dir_all(&n1).unwrap();
        fs::create_dir_all(&n2).unwrap();
        let l1 = n1.join(".jarvo-lock");
        let l2 = n2.join(".jarvo-lock");
        zapisz(&l1, "1");
        zapisz(&l2, "2");
        let stary_czas = UNIX_EPOCH + Duration::from_secs(100);
        let nowy_czas = UNIX_EPOCH + Duration::from_secs(200);
        let _ = File::open(&l1)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stary_czas));
        let _ = File::open(&l2)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(nowy_czas));
        let resztka = node.join("stara.new");
        fs::create_dir_all(&resztka).unwrap();
        let stare = stare_node_floty(&u, &HashSet::new());
        assert!(stare.contains(&resztka));
        assert!(stare.contains(&n1));
        assert!(!stare.contains(&n2));

        let lock = nowa.join("vendor").join("natywne.lock.json");
        let h = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        zapisz(&lock, &format!("{{\"x\": {{\"sha256\": \"{h}\"}}}}"));
        let pobrane = u.cache.join("pobrane");
        let znany = pobrane.join(format!("{}-narzedzie.zip", &h[..16]));
        let nieznany = pobrane.join("ffffffffffffffff-inne.zip");
        let arch = pobrane.join(format!("jarvo-{}.tar.gz", &h[..40]));
        let czesc = pobrane.join("x.czesc");
        for p in [&znany, &nieznany, &arch, &czesc] {
            zapisz(p, "x");
        }
        let stare_arch = stare_archiwa(&u, &nowa);
        assert!(!stare_arch.contains(&znany));
        assert!(stare_arch.contains(&nieznany));
        assert!(stare_arch.contains(&arch));
        assert!(stare_arch.contains(&czesc));

        let bin = u.program.join("bin-test");
        zapisz(&bin.join("narzedzie.exe"), "x");
        zapisz(
            &u.stan.join("narzedzia.json"),
            &format!("{{\"x\": {{\"bin\": [\"{}\"]}}}}", tekst_sciezki(&bin)),
        );
        let prog = programy_wersji(&u);
        assert!(prog.contains("python.exe"));
        assert!(prog.contains("narzedzie.exe"));
        let mut z = TestZ::nowe();
        assert!(niewidoczne(&u, &[], &mut z).unwrap().is_empty());
        assert!(!wolno_czytac(Path::new(".env")));
        assert!(!wolno_czytac(Path::new("auth.json")));
        assert!(!wolno_czytac(Path::new("moj-token.txt")));
        assert!(wolno_czytac(Path::new("konfig.json")));

        let logi = Rc::new(RefCell::new(Vec::new()));
        let logi2 = Rc::clone(&logi);
        let mut log = move |t: &str| -> Result<(), BladAkt> {
            logi2.borrow_mut().push(t.to_owned());
            Ok(())
        };
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let mut z = TestZ::nowe();
        let wynik = sprzataj(&mut ctx, &u, &mut z, &mut log, Some(&nowa), None).unwrap();
        let usuniete = wynik["usuniete"].as_array().unwrap();
        assert!(usuniete.iter().any(|x| tekst_wartosci(x).contains("stara")));
        assert!(
            usuniete
                .iter()
                .any(|x| tekst_wartosci(x).contains("nieznany") || tekst_wartosci(x).contains("ffffffffffffffff"))
        );
        assert!(
            logi.borrow()
                .iter()
                .any(|l| l.contains("sprzątanie") || l.contains("usunięto") || !l.is_empty())
        );
    }

    #[test]
    fn test_odwolania_i_rada() {
        let (_k, u) = nowy_uklad();
        let konfig = u.jarvo_dane().join("konfig");
        let stara = u.program.join("app").join("stara-wersja");
        zapisz(
            &konfig.join("settings.json"),
            &format!("{{\"sciezka\": \"{}\"}}\n", tekst_sciezki(&stara)),
        );
        let dom = u.root.join("dom");
        let skrypt = dom.join(".local").join("bin").join("jarvo");
        zapisz(&skrypt, &format!("#!/bin/sh\n{}\n", tekst_sciezki(&stara)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let miejsca = miejsca_odwolan(&u, &dom);
        assert!(miejsca.iter().any(|(p, _)| p == &skrypt));
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut z = TestZ::nowe();
        z.wykonaj = (0, format!("* * * * * {}\n", tekst_sciezki(&stara)));
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let linie = odwolania(&mut ctx, &u, &mut z, Some(&dom)).unwrap();
        assert!(
            linie
                .iter()
                .any(|(zrodlo, _, l)| zrodlo == "crontab" && l.contains("stara-wersja"))
        );
        let odw = odwolanie_do(&mut ctx, &stara, &linie).unwrap().unwrap();
        assert!(odw.2.contains("stara-wersja"));
        let rada = rada_odwolania(&mut ctx, &u, &stara).unwrap();
        assert!(rada.contains("current.json") || rada.contains("stałą"));
        let venv = u.program.join("venvs").join(format!("foo-{}", &sha('a')[..12]));
        let mut d = TestD::nowy();
        d.venvy_zmienne.insert("foo".into(), "JARVO_VENV_FOO".into());
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let rada2 = rada_odwolania(&mut ctx, &u, &venv).unwrap();
        assert!(rada2.contains("$JARVO_VENV_FOO"));
    }

    #[test]
    fn test_karty_praca_podagenci_opcje() {
        let (_k, u) = nowy_uklad();
        let db1 = u.dane.join("kanban.db");
        let db2 = u.jarvo_dane().join("state").join("rozmowy.db");
        zapisz(&db1, "x");
        zapisz(&db2, "x");
        zapisz(
            &u.jarvo_dane().join("state").join("praca.json"),
            "{\"at\": 990, \"opis\": [\"zadanie\", \"s:ukryte\"]}\n",
        );
        let manifest = u
            .dane
            .join("profiles")
            .join("jarvo")
            .join("cache")
            .join("delegation")
            .join("live")
            .join("d1")
            .join("manifest.json");
        zapisz(&manifest, "{\"tasks\": [{\"status\": \"running\", \"index\": 0}]}\n");
        zapisz(&manifest.parent().unwrap().join("task-0.log"), "praca w toku\n");
        let mut d = TestD::nowy();
        d.sqlite
            .push_back(Ok(vec![vec![json!("t1"), json!("jarvo"), json!("tytul")]]));
        d.sqlite.push_back(Ok(Vec::new()));
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let karty = karty_w_toku(&mut ctx, &u).unwrap();
        assert!(karty.iter().any(|k| k == "t1 jarvo: tytul"));
        assert!(karty.iter().any(|k| k.contains("praca zadanie")));
        assert!(!karty.iter().any(|k| k.contains("s:ukryte")));
        assert!(
            karty
                .iter()
                .any(|k| k.contains("d1 jarvo: podagenci w tle (1 pracuje)"))
        );
        let praca = praca_poza_panelem(&mut ctx, &u).unwrap();
        assert_eq!(praca, vec!["praca zadanie".to_owned()]);
        let pod = podagenci_w_toku(&mut ctx, &u).unwrap();
        assert_eq!(pod.len(), 1);

        let mut d = TestD::nowy();
        d.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d.stan_serwisu = Some(json!({"active": true}));
        let mut pr = || Ok(());
        let mut ot = TestO::nowe();
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let (opcje, dzialal) = opcje_instalacji(&mut ctx, &u, &mut ot).unwrap();
        assert!(dzialal);
        assert!(!opcje.contains(&"--bez-autostartu".to_owned()));
        assert!(!opcje.contains(&"--bez-startu".to_owned()));
        let rada = instalator_rada(&mut ctx).unwrap();
        assert_eq!(rada, "zainstaluj Jarva");
    }

    #[test]
    fn test_aktualizuj_i_pomocnik() {
        let (_k, u) = nowy_uklad();
        let stara = app_z_wersja(&u, "stara", &sha('4'));
        zapisz(
            &u.program.join("current.json"),
            &format!("{{\"app\": \"{}\", \"wersja\": \"stara\"}}\n", tekst_sciezki(&stara)),
        );
        let source = app_z_wersja(&u, "zrodlo", &sha('5'));
        let env = mapa(&[(FAKE, json!(tekst_sciezki(&source)))]);
        let mut d = TestD::nowy();
        d.ten_sam = true;
        d.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d.stan_serwisu = Some(json!({"active": true}));
        d.teraz = 1000.0;
        let mut ot = TestO::nowe();
        ot.env = env.clone();
        let mut z = TestZ::nowe();
        let nowa = u.program.join("app").join(&sha('5')[..12]);
        let current = u.program.join("current.json");
        z.przelacz = Some((current, nowa.clone()));
        let doctor_ok = json!({"wyniki": [{"nazwa": "python", "stan": "ok"}]}).to_string();
        z.przechwyc.push_back(Ok((0, doctor_ok.clone())));
        z.przechwyc.push_back(Ok((0, doctor_ok)));
        let logi = Rc::new(RefCell::new(Vec::new()));
        let logi2 = Rc::clone(&logi);
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let opcje = OpcjeAktualizacji {
            r#ref: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let log = Box::new(move |t: &str| -> Result<(), BladAkt> {
            logi2.borrow_mut().push(t.to_owned());
            Ok(())
        });
        let magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let mag_box: MagazynBox = Box::new(move |u| magazyn(u));
        let (kod, raport) = aktualizuj(&mut ctx, &u, &mut ot, &mut z, &opcje, log, Some(mag_box)).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(raport["wynik"], json!("zaktualizowano"));
        assert_eq!(raport["wersja_po"], json!(&sha('5')[..12]));
        assert!(nowa.join("jarvo").join("start.py").is_file());
        assert!(!logi.borrow().is_empty());

        let (_k2, u2) = nowy_uklad();
        let stara2 = app_z_wersja(&u2, "stara", &sha('6'));
        zapisz(
            &u2.program.join("current.json"),
            &format!("{{\"app\": \"{}\", \"wersja\": \"stara\"}}\n", tekst_sciezki(&stara2)),
        );
        let source2 = app_z_wersja(&u2, "zrodlo", &sha('7'));
        let mut d = TestD::nowy();
        d.teraz = 1000.0;
        d.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d.stan_serwisu = Some(json!({"active": true}));
        let mut ot = TestO::nowe();
        ot.env = mapa(&[(FAKE, json!(tekst_sciezki(&source2)))]);
        let prosba = u2.jarvo_dane().join("state").join("update-request");
        zapisz(&prosba, "check\n");
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), BladAkt> {
            logi.push(t.to_owned());
            Ok(())
        };
        let mut magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let kod = pomocnik(&mut ctx, &u2, &mut ot, true, &mut log, &mut magazyn).unwrap();
        assert_eq!(kod, 0);
        assert!(!prosba.exists());
        let panel = stan_panelu(&u2);
        assert_eq!(panel["behind"], json!(1));
        assert_eq!(panel["latest"], json!(&sha('7')[..7]));
        assert!(logi.iter().any(|l| l.contains("sprawdzenie:")));
        let za = pierwsze_sprawdzenie(&mut ctx, &u2, 3600.0, Some(1000.0)).unwrap();
        assert!(za > 0.0);
        assert!(!trwa(&mut ctx, &u2).unwrap());
        assert_eq!(wez_prosbe(&u2), None);
        assert!(!przerwana_aktualizacja(&mut ctx, &u2, Some(1000.0)).unwrap());
    }

    #[test]
    fn test_argv_zlec_przerwana_i_bezpiecznie() {
        let (_k, u) = nowy_uklad();
        let mut d = TestD::nowy();
        d.w_jednostce = true;
        d.ktory
            .insert("systemd-run".into(), Some("/usr/bin/systemd-run".into()));
        d.polecenie_prefix = vec!["/usr/bin/python3".into(), "start.py".into()];
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let env = Map::new();
        let argv = argv_aktualizacji(&mut ctx, &u, &env).unwrap();
        assert_eq!(argv[0], "/usr/bin/systemd-run");
        assert!(argv.iter().any(|x| x == "update"));
        let argv2 = argv_w_tle(&mut ctx, &u, &env, &["--raz".to_owned()]).unwrap();
        assert!(argv2.iter().any(|x| x == "--raz"));
        assert!(w_jednostce_jarva(Some(
            "/user.slice/user@1000.service/app.slice/jarvo.service"
        )));
        assert!(w_jednostce_jarva(Some(
            "/user.slice/user@1000.service/app.slice/jarvo-0123abcd.service"
        )));
        assert!(!w_jednostce_jarva(Some(
            "/user.slice/user@1000.service/app.slice/inny.service"
        )));
        assert_eq!(
            sygnaly_konca_plan(true, true, &[("SIGTERM".into(), Some(15)), ("SIGBREAK".into(), None)]),
            vec![15]
        );
        assert!(sygnaly_konca_plan(false, true, &[("SIGTERM".into(), Some(15))]).is_empty());

        let mut ot = TestO::nowe();
        ot.pid = Some(777);
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let pid = zlec_aktualizacje(&mut ctx, &u, &mut ot).unwrap();
        assert_eq!(pid, Some(777));
        assert_eq!(stan_panelu(&u)["state"], json!("updating"));
        zapisz_panel(&u, &mapa(&[("state", json!("updating")), ("started_at", json!(100.0))]));
        assert!(przerwana_aktualizacja(&mut ctx, &u, Some(300.0)).unwrap());
        assert_eq!(stan_panelu(&u)["state"], json!("failed"));
        assert!(!przerwana_aktualizacja(&mut ctx, &u, Some(301.0)).unwrap());

        let mut d2 = TestD::nowy();
        let mut ot = TestO::nowe();
        let opcje = OpcjePrzebiegu {
            ref_jawny: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let mut p = przebieg_nowy(&mut d2, u.clone(), Box::new(|_t: &str| Ok(())), None, opcje).unwrap();
        let mut pr2 = || Ok(());
        let mut ctx2 = Kontekst {
            d: &mut d2,
            przerwanie: &mut pr2,
        };
        let mut zz = TestZ::nowe();
        zz.przechwyc.push_back(Ok((0, "{\"wyniki\": []}".to_owned())));
        let kod = bezpiecznie(&mut p, &mut ctx2, &mut ot, &mut zz).unwrap();
        assert_eq!(kod, 1);
    }

    #[test]
    fn test_bezpieczenstwo_pomocnicze() {
        let (_k, u) = nowy_uklad();
        let mut d = TestD::nowy();
        let mut p = przebieg_nowy(
            &mut d,
            u.clone(),
            Box::new(|_t: &str| Ok(())),
            None,
            OpcjePrzebiegu {
                ref_jawny: None,
                tylko_sprawdz: false,
                mimo_kart: true,
                po_kartach: false,
            },
        )
        .unwrap();
        assert_eq!(json_z("abc {\"x\": 1}").unwrap()["x"], json!(1));
        assert_eq!(json_z("brak"), None);
        assert_eq!(opis_liczby_zmian(1, true), "1 nowa zmiana");
        assert_eq!(opis_liczby_zmian(2, true), "2 nowe zmiany");
        assert_eq!(opis_liczby_zmian(5, false), "co najmniej 5 nowych zmian");
        assert_eq!(opis_liczby_zmian(12, true), "12 nowych zmian");
        let przed = json!({"wyniki": [{"nazwa": "a", "stan": "ok"}, {"nazwa": "b", "stan": "blad"}]});
        let po = json!({"wyniki": [{"nazwa": "a", "stan": "blad"}, {"nazwa": "c", "stan": "blad"}]});
        let (reg, nowe) = regresje(Some(&przed), Some(&po));
        assert_eq!(reg, vec!["a"]);
        assert_eq!(nowe, vec!["c"]);
        let mut wywolane = 0;
        let mut pisze = |_t: &str| -> Result<(), BladAkt> {
            Err(BladAkt::Wywolanie(Wywolanie {
                typ: "OSError".into(),
                tekst: "zamkniety".into(),
                pobierania: false,
                oserror: true,
                archivum: false,
                slad: None,
            }))
        };
        let mut devnull = || wywolane += 1;
        pisz_bezpiecznie("x", &mut pisze, &mut devnull).unwrap();
        assert_eq!(wywolane, 1);
        let mut z2 = TestZ::nowe();
        let _ = (&mut p, &mut z2);
        let mut p2 = przebieg_nowy(
            &mut d,
            u.clone(),
            Box::new(|_t: &str| Ok(())),
            None,
            OpcjePrzebiegu::default(),
        )
        .unwrap();
        let _ = (&mut p2, &mut z2);
        assert!(p2.wynik.contains_key("root"));
    }

    #[test]
    fn test_linie_pliku() {
        let (_k, u) = nowy_uklad();
        let plik = u.root.join("plik.txt");
        zapisz(&plik, "pierwsza\n\ndruga\r\n");
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        assert_eq!(
            linie_pliku(&mut ctx, &plik, false).unwrap(),
            vec!["pierwsza".to_owned(), String::new(), "druga".to_owned()]
        );
        let zly = u.root.join("zly.bin");
        zapisz(&zly, "abc\0def");
        assert!(linie_pliku(&mut ctx, &zly, false).unwrap().is_empty());
        let ukryty = u.root.join(".env");
        zapisz(&ukryty, "SECRET=1\n");
        assert!(linie_pliku(&mut ctx, &ukryty, false).unwrap().is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = u.root.join("link.txt");
            symlink(&plik, &link).unwrap();
            assert_eq!(linie_pliku(&mut ctx, &link, false).unwrap(), vec![tekst_sciezki(&plik)]);
            use std::os::unix::fs::PermissionsExt;
            let prywatny = u.root.join("prywatny.txt");
            zapisz(&prywatny, "sekret\n");
            fs::set_permissions(&prywatny, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(linie_pliku(&mut ctx, &prywatny, true).unwrap().is_empty());
            assert_eq!(
                linie_pliku(&mut ctx, &prywatny, false).unwrap(),
                vec!["sekret".to_owned()]
            );
        }
    }

    #[test]
    fn test_plik_panelu_i_json() {
        let (_k, u) = nowy_uklad();
        assert_eq!(plik_panelu(&u), u.jarvo_dane().join("state").join("update.json"));
        zapisz_panel(
            &u,
            &mapa(&[
                ("state", json!("updating")),
                ("beat", json!(1000.0)),
                ("opis", json!("żółć\n\"x\"")),
                ("lista", json!([1, 2.5, 1e16])),
            ]),
        );
        let tekst = fs::read_to_string(plik_panelu(&u)).unwrap();
        assert_eq!(
            tekst,
            "{\"state\": \"updating\", \"beat\": 1000.0, \"opis\": \"żółć\\n\\\"x\\\"\", \
             \"lista\": [1, 2.5, 1e+16], \"mode\": \"natywny\", \"auto\": false}\n"
        );
        zapisz_panel(&u, &mapa(&[("error", json!(null)), ("state", json!("done"))]));
        let tekst = fs::read_to_string(plik_panelu(&u)).unwrap();
        assert!(tekst.starts_with("{\"state\": \"done\", \"beat\": 1000.0, "));
        assert!(tekst.ends_with("\"mode\": \"natywny\", \"auto\": false, \"error\": null}\n"));
        assert!(tekst.contains("\"mode\": \"natywny\""));
        assert_eq!(stan_panelu(&u)["state"], json!("done"));
    }

    #[test]
    fn test_zapisz_stan_json_posortowany() {
        let (_k, u) = nowy_uklad();
        zapisz_stan(
            &u,
            &mapa(&[("wynik", json!("ok")), ("liczba", json!(2.0)), ("opis", json!("żółć"))]),
        );
        let tekst = fs::read_to_string(u.stan.join(STAN)).unwrap();
        assert_eq!(
            tekst,
            "{\n  \"liczba\": 2.0,\n  \"opis\": \"żółć\",\n  \"wynik\": \"ok\"\n}\n"
        );
    }

    #[test]
    fn test_slad_pelny_traceback() {
        let (_k, u) = nowy_uklad();
        let mut d = TestD::nowy();
        let p = przebieg_nowy(
            &mut d,
            u.clone(),
            Box::new(|_t: &str| Ok(())),
            None,
            OpcjePrzebiegu::default(),
        )
        .unwrap();
        *p.wspolne.borrow().klucz.lock().unwrap() = Some("sekret123".to_owned());
        let slad = "Traceback (most recent call last):\n  File \"x.py\", line 1, in <module>\n\
                    ValueError: zly sekret123\n";
        let e = BladAkt::Wywolanie(Wywolanie {
            typ: "ValueError".into(),
            tekst: "zly sekret123".into(),
            pobierania: false,
            oserror: false,
            archivum: false,
            slad: Some(slad.to_owned()),
        });
        przebieg_slad(&p, Some(&e));
        let tekst = fs::read_to_string(u.logi.join(LOG)).unwrap();
        assert!(tekst.contains("Traceback (most recent call last):"));
        assert!(tekst.contains("File \"x.py\", line 1, in <module>"));
        assert!(tekst.contains("ValueError: zly <ukryty>"));
        assert!(!tekst.contains("sekret123"));
        przebieg_slad_tekst(&p, "Traceback (most recent call last):\nKeyError: x\n");
        let tekst = fs::read_to_string(u.logi.join(LOG)).unwrap();
        assert!(tekst.ends_with("Traceback (most recent call last):\nKeyError: x\n"));
    }

    #[test]
    fn test_strftime_lokalny_i_tekst_sciezki() {
        let f = strftime_lokalny("%Y-%m-%d %H:%M:%S");
        assert_eq!(f.len(), 19);
        assert_eq!(f.chars().nth(4), Some('-'));
        assert_eq!(f.chars().nth(7), Some('-'));
        assert_eq!(tekst_sciezki_pub(Path::new("abc")), "abc");
    }

    #[test]
    fn test_usun_prosbe_i_podlog_przebiegu() {
        let (_k, u) = nowy_uklad();
        let p = u.jarvo_dane().join("state").join("update-request");
        zapisz(&p, "check\n");
        assert_eq!(wez_prosbe(&u), Some("check".to_owned()));
        usun_prosbe(&u);
        assert_eq!(wez_prosbe(&u), None);
        let mut d = TestD::nowy();
        let pp = przebieg_nowy(
            &mut d,
            u.clone(),
            Box::new(|_t: &str| Ok(())),
            None,
            OpcjePrzebiegu::default(),
        )
        .unwrap();
        podlog_przebiegu(&pp.wspolne, "x").unwrap();
        assert_eq!(przebieg_ogon(&pp), vec!["    x".to_owned()]);
    }

    #[test]
    fn test_zapamietaj_ref_i_przygotuj_uklad() {
        let (_k, u) = nowy_uklad();
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        zapamietaj_ref(&mut ctx, &u, "main").unwrap();
        assert_eq!(stan(&u)["ref_jawny"], json!("main"));
        let mut ot = TestO::nowe();
        let gotowy = przygotuj_uklad(&mut ctx, &u, &mut ot).unwrap();
        assert_eq!(gotowy.root, u.root);
    }
}
