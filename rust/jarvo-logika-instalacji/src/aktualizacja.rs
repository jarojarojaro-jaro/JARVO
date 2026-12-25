//! Aktualizacja Jarva natywnie: `jarvo update` i pomocnik aktualizacji dla panelu (docs/NATYWNIE.md: N09, c4
//! „jarvo update”, S09, H16, D07, N15, I30, I40 „wersje obok siebie”). Logika bez Pythona; moduły sąsiadów
//! (agenci, cli, instalator, odinstalowanie, pobieracz, venvy, zmiany_hosta) woła wiązanie przez interfejs
//! zwrotny `Zaleznosci`, a czas, sieć, sqlite i strumienie przez `Otoczenie`/`Zaplecze` i `Zaleznosci`.

pub use crate::odinstalowanie::Przerwanie;
use jarvo_fundament::wspolne::wartosc_lub;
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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::RegexBuilder;
use rusqlite::types::ValueRef;
use serde_json::{Map, Number, Value, json};

use crate::instalator::SWIEZE_S;
use crate::pobieracz;
use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, prawdziwa, tekst_pythona, wczytaj_json, zaokraglij};
use jarvo_fundament::przenosne::{self, Zamek};
use jarvo_fundament::sciezka::{nazwa_path, tekst_sciezki, zlacz as sciezka_join, zlacz_wiele as sciezka_wiele};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as linie_pythona;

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
pub const PROGRAMY_JARVA: [&str; 10] = [
    "python.exe",
    "pythonw.exe",
    "hermes.exe",
    "jarvo-panel.exe",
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
    fn ktory(&mut self, nazwa: &str, path: Option<&str>) -> Result<Option<String>, BladAkt>;
    fn getpid(&mut self) -> Result<i32, BladAkt>;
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

    /// Polecenie `jarvo` wersji z katalogu `app` (doctor, instalator): domyślnie interpreter i `app/jarvo/start.py`,
    /// natywnie binarka `jarvo` wersji obok.
    fn polecenie_wersji(
        &mut self,
        u: &Uklad,
        app: &Path,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        let python = self.python_jarva(u)?;
        let korzen = self.argumenty_korzenia(u, env)?;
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

    /// Wykonanie instalatora wersji `app` natywnie; `None` = uruchom polecenie z `polecenie_wersji`. `klucz` GitHuba
    /// (JARVO_TOKEN albo magazyn systemu) jest dla prywatnej kopii repo.
    fn zainstaluj_wersje(
        &mut self,
        _u: &Uklad,
        _app: &Path,
        _opcje: &[String],
        _klucz: Option<&str>,
    ) -> Result<Option<i32>, BladAkt> {
        Ok(None)
    }

    /// Czy przed instalatorem uruchomić `scripts/rdzen.py zapewnij` (PyO3 tak, natywnie bez Pythona).
    fn rdzen_python(&mut self) -> bool {
        true
    }

    /// Czy katalog kodu wersji ma komplet plików (domyślnie `jarvo/start.py`).
    fn kod_wersji_ok(&mut self, katalog: &Path) -> bool {
        katalog.join("jarvo").join("start.py").is_file()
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

pub fn klucz_dobry(k: Option<&str>) -> Option<String> {
    let k = system::py_strip(k.unwrap_or(""));
    let dlugosc = k.chars().count();
    if (8..=512).contains(&dlugosc) && k.is_ascii() && k.chars().all(|z| !z.is_control()) && !k.contains(' ') {
        Some(k.to_owned())
    } else {
        None
    }
}

fn env_tekst(env: &Map<String, Value>, nazwa: &str) -> Option<String> {
    match env.get(nazwa) {
        Some(v) if prawdziwa(v) => Some(tekst_pythona(v)),
        _ => None,
    }
}

fn zapisz_json_bezpiecznie(p: &Path, tekst: &str) {
    let _ = przenosne::zapisz_atomowo(p, tekst.as_bytes(), None, 20);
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
                    && system::isabs(std::ffi::OsStr::new(t))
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

/// `wersja_kodu`: pelny SHA kodu z `.jarvo-wersja` albo HEAD gita.
pub fn wersja_kodu(ctx: &mut Kontekst<'_>, app: Option<&Path>) -> Result<Option<String>, BladAkt> {
    let Some(app) = app else { return Ok(None) };
    let plik = sciezka_join(app, PLIK_WERSJI);
    let mut sha: Option<String> = None;
    match przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8, 10) {
        Ok(tekst) => {
            let czesci: Vec<&str> = system::py_split(&tekst).collect();
            if let Some(pierwszy) = czesci.first() {
                sha = Some(pierwszy.to_lowercase());
            }
        }
        Err(e @ Blad::Utf8 { .. }) => return Err(BladAkt::Blad(e)),
        Err(_) => {}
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
    let tekst = przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8, 10).ok()?;
    let ref_ = system::py_strip(&tekst).to_owned();
    if dobry_ref(&ref_) { Some(ref_) } else { None }
}

/// `<stan>/aktualizacja.json`.
pub fn stan(u: &Uklad) -> Value {
    wczytaj_json(&stan_sciezka(u))
}

/// Zapis stanu z polaczeniem starych pol i zapisem atomowym.
pub fn zapisz_stan(u: &Uklad, pola: &Map<String, Value>) {
    // jak w `zapisz_panel`: sprawdzanie wersji i aktualizacja to osobne procesy; `ZAMEK` trzyma cała aktualizacja,
    // więc zapis ma własny
    let zamek = Zamek::new(&sciezka_join(&u.stan, "aktualizacja-stan.lock"), true);
    let _blokada = zamek.zajmij(&mut || Ok(())).ok();
    let mut dane = match stan(u) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (k, v) in pola {
        dane.insert(k.clone(), v.clone());
    }
    let tekst = format!("{}\n", dumps(&Value::Object(dane), false, true, Some(2)));
    zapisz_json_bezpiecznie(&stan_sciezka(u), &tekst);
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
        .map(tekst_pythona)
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
    let kiedy_jawnego = mapa
        .and_then(|m| m.get("ref_kiedy"))
        .map(|v| float_json(v).unwrap_or(0.0));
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

/// `czytaj_magazyn`: klucz GitHuba z magazynu systemu albo pliku 0600.
pub fn czytaj_magazyn(ctx: &mut Kontekst<'_>, u: &Uklad) -> Result<Option<String>, BladAkt> {
    czytaj_magazyn_z(ctx, u, magazyn_windows)
}

fn czytaj_magazyn_z(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    odczyt_windows: impl FnOnce() -> Option<String>,
) -> Result<Option<String>, BladAkt> {
    let wynik = (|| -> Result<Option<String>, BladAkt> {
        if cfg!(windows) {
            return Ok(klucz_dobry(odczyt_windows().as_deref()));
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
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !fs::metadata(&plik).is_ok_and(|m| m.permissions().mode() & 0o077 == 0) {
                    return Ok(None);
                }
            }
            let tekst = przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8, 10)?;
            let pierwsza = linie_pythona(&tekst).first().copied().unwrap_or("");
            return Ok(klucz_dobry(Some(pierwsza)));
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
    if !system::isabs(std::ffi::OsStr::new(pierwszy)) || !Path::new(pierwszy).exists() {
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
        use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredFree, CredReadW};
        let cel: Vec<u16> = MAGAZYN.encode_utf16().chain(Some(0)).collect();
        let mut wsk = std::ptr::null_mut();
        // SAFETY: cel jest zakończony zerem, wsk to lokalny wskaźnik wyniku.
        if unsafe { CredReadW(cel.as_ptr(), CRED_TYPE_GENERIC, 0, &mut wsk) } == 0 {
            return None;
        }
        // SAFETY: po sukcesie CredReadW struktura i jej bufor są ważne do CredFree.
        let c = unsafe { &*wsk };
        let dane = if c.CredentialBlob.is_null() {
            &[][..]
        } else {
            // SAFETY: rozmiar bufora w bajtach pochodzi z tej samej struktury.
            unsafe { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) }
        };
        let tekst = if dane.len().is_multiple_of(2) && dane.contains(&0) {
            char::decode_utf16(dane.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes))
                .collect::<Result<String, _>>()
                .ok()
        } else {
            None
        }
        .unwrap_or_else(|| String::from_utf8_lossy(dane).into_owned());
        // SAFETY: wskaźnik zwrócony przez CredReadW zwalniamy raz po odczycie.
        unsafe { CredFree(wsk.cast()) };
        Some(tekst)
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
    if env.get(FAKE).is_some_and(prawdziwa) {
        return Ok(None);
    }
    let z_env = env
        .get("JARVO_TOKEN")
        .and_then(|v| if prawdziwa(v) { Some(tekst_pythona(v)) } else { None });
    if let Some(k) = klucz_dobry(z_env.as_deref()) {
        return Ok(Some(k));
    }
    magazyn(u)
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
fn blad_http(blad: &BladHttp, co: &str, klucz: Option<&str>) -> BladAkt {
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
    przerwanie: &mut Przerwanie<'_>,
) -> Result<Vec<u8>, BladHttp> {
    let mut dane = Vec::new();
    let wynik = d.http(zadanie, limit, &mut |kawalek| {
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        dane.extend_from_slice(kawalek);
        Ok(())
    });
    match wynik {
        Ok(()) => Ok(dane),
        Err(BladHttp::Odbior(BladAkt::Przerwanie)) => Err(BladHttp::Przerwanie),
        Err(e) => Err(e),
    }
}

fn urzadzenie_http_blad(e: BladHttp, co: &str, klucz: Option<&str>) -> BladAkt {
    if matches!(e, BladHttp::Przerwanie) {
        return BladAkt::Przerwanie;
    }
    blad_http(&e, co, klucz)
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
        let ma_kod = ctx.d.kod_wersji_ok(&fake_path);
        if sha.is_none() || !ma_kod {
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
    if env.get(FAKE).is_some_and(prawdziwa) || obecna.is_none() || obecna == Some(cel) {
        return Ok(false);
    }
    let api = ctx.d.api()?;
    let adres = format!("{api}/repos/{REPO_GH}/compare/{cel}...{}", obecna.unwrap_or_default());
    let zadanie = otworz_zadanie(&adres, klucz, "application/vnd.github+json", 30.0, &api)?;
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
    if env.get(FAKE).is_some_and(prawdziwa) {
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
    let zadanie = otworz_zadanie(&adres, klucz, "application/vnd.github+json", 30.0, &api)?;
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
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            if sha == baza {
                return Ok((zmiany.len() as i64, zmiany[..zmiany.len().min(20)].to_vec(), true));
            }
            let temat = mapa
                .and_then(|m| m.get("commit"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("message"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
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

fn zamien_z_przerwaniem(z: &Path, na: &Path, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
    match pobieracz::zamien(z, na, 1, przerwanie) {
        Ok(()) => Ok(()),
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => Err(BladAkt::Przerwanie),
        Err(e) => Err(BladAkt::Blad(e)),
    }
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
                if let Err(e) = ctx.d.sen(pauza, ctx.przerwanie) {
                    if matches!(e, BladAkt::Przerwanie) {
                        usun_plik_cicho(&czesc);
                    }
                    return Err(e);
                }
                continue;
            }
        };
        let mut razem = 0usize;
        let mut nastepny = 10usize << 20;
        let wynik = {
            let pr = &mut *ctx.przerwanie;
            let d = &mut *ctx.d;
            d.http(&zadanie, None, &mut |kawalek| {
                pr().map_err(|_| BladAkt::Przerwanie)?;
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
            Ok(()) => match zamien_z_przerwaniem(&czesc, cel, &mut *ctx.przerwanie) {
                Ok(()) => return Ok(()),
                Err(BladAkt::Przerwanie) => {
                    usun_plik_cicho(&czesc);
                    return Err(BladAkt::Przerwanie);
                }
                Err(e) => {
                    ostatni = Some(BladHttp::Siec {
                        nazwa: "OSError".to_owned(),
                        powod: e.tekst(),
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
        if let Err(e) = ctx.d.sen(pauza, ctx.przerwanie) {
            if matches!(e, BladAkt::Przerwanie) {
                usun_plik_cicho(&czesc);
            }
            return Err(e);
        }
    }
    usun_plik_cicho(&czesc);
    let blad = ostatni.unwrap_or(BladHttp::Siec {
        nazwa: "OSError".to_owned(),
        powod: "?".to_owned(),
    });
    Err(blad_http(&blad, "pobranie kodu Jarva", klucz))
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
    let ma_kod = ctx.d.kod_wersji_ok(&cel);
    if ma_kod && wersja_kodu(ctx, Some(&cel))?.as_deref() == Some(sha) {
        log(&format!(
            "kod {}: już jest ({})",
            skroc_znaki(sha, 12),
            tekst_sciezki(&cel)
        ))?;
        return Ok(cel);
    }
    let nazwa_cel = nazwa_path(&cel);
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
        if !ctx.d.kod_wersji_ok(&nowy) {
            return Err(BladAkt::akt(format!(
                "w kodzie wersji {} nie ma jarvo/start.py (zły ref?).",
                skroc_znaki(sha, 12)
            )));
        }
        przenosne::zapisz_platformowo(&sciezka_join(&nowy, PLIK_WERSJI), &format!("{sha}\n")).map_err(BladAkt::Blad)?;
        przenosne::zapisz_platformowo(&sciezka_join(&nowy, PLIK_REFU), &format!("{r}\n")).map_err(BladAkt::Blad)?;
        if fs::symlink_metadata(&cel).is_ok() {
            let mut bledy = Vec::new();
            ctx.d.usun_drzewo(&cel, &mut bledy);
        }
        zamien_z_przerwaniem(&nowy, &cel, &mut *ctx.przerwanie)?;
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
    wczytaj_json(&plik_panelu(u))
}

/// `zapisz_panel`: scalenie i zapis update.json dla panelu.
pub fn zapisz_panel(u: &Uklad, pola: &Map<String, Value>) {
    if !u.jarvo_dane().is_dir() {
        return;
    }
    // odczyt i zapis razem: sprawdzanie wersji i aktualizacja to osobne procesy
    let zamek = Zamek::new(&plik_panelu(u).with_extension("lock"), true);
    let _blokada = zamek.zajmij(&mut || Ok(())).ok();
    let mut dane = match stan_panelu(u) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (k, v) in pola {
        dane.insert(k.clone(), v.clone());
    }
    dane.insert("mode".into(), Value::String("natywny".into()));
    dane.insert("auto".into(), Value::Bool(false));
    let tekst = format!("{}\n", dumps(&Value::Object(dane), false, false, None));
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

/// Nazwa wpisu w `<program>/hermes`, który jest checkoutem Hermesa albo resztką po nim:
/// `<sha12>`, `<sha12>.new`, `<sha12>.stary-<czas>` albo `<sha12>.usun-<czas>`.
fn checkout_hermesa(nazwa: &str) -> bool {
    if hex12(nazwa) {
        return true;
    }
    if !resztka(nazwa) {
        return false;
    }
    if let Some(baza) = nazwa.strip_suffix(".new") {
        return hex12(baza);
    }
    [".stary-", ".usun-"]
        .into_iter()
        .filter_map(|p| nazwa.rfind(p))
        .max()
        .is_some_and(|i| hex12(&nazwa[..i]))
}

fn hex8(s: &str) -> bool {
    s.len() == 8 && s.chars().all(|z| z.is_ascii_digit() || ('a'..='f').contains(&z))
}

/// `do_sprzatniecia`: katalogi wersji, ktorych nie uzywa biezaca instalacja. Z `<program>/hermes` tylko
/// checkouty Hermesa i resztki po nich (`checkout_hermesa`), nie katalogi menedżera pm ani obce wpisy.
pub fn do_sprzatniecia(u: &Uklad) -> Vec<PathBuf> {
    let mut zostaja = sciezki_w(&srodowisko::biezace(u));
    if let Value::Object(mapa) = srodowisko::narzedzia(u) {
        for wpis in mapa.values() {
            if wpis.is_object() {
                zostaja.extend(sciezki_w(wpis));
            }
        }
    }
    let llama = wczytaj_json(&sciezka_join(&u.stan, "llama-server.json"));
    if llama.is_object() {
        zostaja.extend(sciezki_w(&llama));
    }
    let mut kandydaci = Vec::new();
    let hermes = sciezka_join(&u.program, "hermes");
    let mut poziomy = vec![
        sciezka_join(&u.program, "app"),
        hermes.clone(),
        sciezka_join(&u.program, "venvs"),
        sciezka_join(&u.program, "web-dist"),
    ];
    poziomy.extend(katalogi_w(&sciezka_join(&u.program, "narzedzia")));
    for poziom in poziomy {
        let tylko_checkouty = nazwa_path(&poziom) == "hermes";
        for k in katalogi_w(&poziom) {
            if (!tylko_checkouty || checkout_hermesa(&nazwa_path(&k))) && !w_uzyciu(&k, &zostaja) {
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
        let nazwa = nazwa_path(&k);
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

/// `stare_archiwa`: pliki w `<cache>/pobrane` nieznane manifestowi i resztki pobran, poza swiezymi (`SWIEZE_S`), ktore
/// moze wlasnie pobierac inny proces.
pub fn stare_archiwa(u: &Uklad, app: &Path, teraz: f64) -> Vec<PathBuf> {
    let lock_path = crate::manifest::sciezka_locka(app);
    let dane = match przenosne::czytaj_tekst(&lock_path, przenosne::Kodowanie::Utf8, 10) {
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
        let stary = wpis
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|t| teraz - t.as_secs_f64() >= SWIEZE_S);
        if stary && ((szesnastka && !znany) || archiwum || nazwa.ends_with(".czesc")) {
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
            if let Some(k) = wpis.get("katalog").filter(|v| prawdziwa(v)) {
                katalogi.push(tekst_pythona(k));
            }
            if let Some(Value::Array(bin)) = wpis.get("bin") {
                for k in bin {
                    if prawdziwa(k) {
                        katalogi.push(tekst_pythona(k));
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
        if p.pid == pid
            || system::isabs(std::ffi::OsStr::new(&p.program))
            || !p.polecenie.is_empty()
            || !nazwy.contains(&p.program.to_lowercase())
        {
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
    let n = nazwa_path(p).to_lowercase();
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
    let dane = ctx.d.czytaj_plik(p, MAX_PLIKU)?;
    let poczatek = &dane[..dane.len().min(8192)];
    if poczatek.contains(&0) {
        return Ok(Vec::new());
    }
    let tekst = String::from_utf8_lossy(&dane);
    Ok(linie_pythona(&tekst).into_iter().map(str::to_owned).collect())
}

/// `odwolania`: (zrodlo, numer linii, linia) z plikow i harmonogramow; nieczytelny plik pomija i mówi o tym w logu.
pub fn odwolania(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    z: &mut dyn Zaplecze,
    log: &mut LogFn<'_>,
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
        let linie = match linie_pliku(ctx, &p, publiczne) {
            Ok(linie) => linie,
            Err(e) if czy_oserror(&e) => {
                log(&format!(
                    "pomijam {} przy szukaniu odwołań do starych wersji: {}",
                    tekst_sciezki(&p),
                    e.tekst()
                ))?;
                continue;
            }
            Err(e) => return Err(e),
        };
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
            for (nr, linia) in linie_pythona(&tekst).into_iter().enumerate() {
                wynik.push((opis.to_owned(), nr + 1, linia.to_owned()));
            }
        }
        Ok(_) => {}
        Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
        Err(_) => {}
    }
    Ok(wynik)
}

/// `odwolanie_do`: pierwsze odwolanie do katalogu `k` (lub czegos w nim).
pub fn odwolanie_do(
    ctx: &mut Kontekst<'_>,
    k: &Path,
    linie: &[(String, usize, String)],
) -> Result<Option<(String, usize, String)>, BladAkt> {
    let nazwa = RegexBuilder::new(&regex::escape(&nazwa_path(k)))
        .case_insensitive(true)
        .build()
        .expect("nazwa katalogu jako wzorzec");
    for (zrodlo, nr, linia) in linie {
        let Some(trafienie) = nazwa.find(linia) else {
            continue;
        };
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
        // znaki GRANICA mają po jednym bajcie
        let a = linia[..trafienie.start()].rfind(znak_w_granicy).map_or(0, |i| i + 1);
        let b = linia[trafienie.end()..]
            .find(znak_w_granicy)
            .map_or(linia.len(), |i| trafienie.end() + i);
        return Ok(Some((zrodlo.clone(), *nr, linia[a..b].to_owned())));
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
    let nazwa = nazwa_path(k);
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
        odwolania(ctx, u, z, log, dom)?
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
        let nazwa_k = nazwa_path(&k);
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
                let opis = k.with_file_name(format!("{}.json", nazwa_path(&k)));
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
    let teraz = ctx.d.teraz()?;
    let zamek = Zamek::new(&sciezka_join(&u.stan, crate::przy_uzyciu::ZAMEK), false);
    let blokada = {
        let pr = &mut *ctx.przerwanie;
        zamek.zajmij(&mut || pr())
    };
    match blokada {
        Ok(_blokada) => {
            for p in stare_archiwa(u, &app_path, teraz) {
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
        }
        Err(e) if przenosne::zajety(&e) => log(
            "archiwa w <cache>/pobrane zostają do następnej aktualizacji: trwa instalacja narzędzia przy pierwszym \
             użyciu",
        )?,
        Err(e) => return Err(BladAkt::Blad(e)),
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
    let nazwa = nazwa_path(link);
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
                let nazwa = w.get("nazwa").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let stan = w.get("stan").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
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

enum BladSqlite {
    BrakTabeli,
    Inny(String),
    Przerwanie(BladAkt),
}

fn wartosc_sqlite(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) | ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
    }
}

fn parametr_sqlite(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as Sql;
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Sql::Integer(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_or(Sql::Real(u as f64), Sql::Integer)
            } else {
                Sql::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Sql::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => Sql::Text(tekst_pythona(v)),
    }
}

fn tekst_bledu_sqlite(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(_, Some(msg)) => msg.clone(),
        _ => e.to_string(),
    }
}

fn sqlite_wiersze(
    ctx: &mut Kontekst<'_>,
    db: &Path,
    sql: &str,
    parametry: &[Value],
) -> Result<Vec<Vec<Value>>, BladSqlite> {
    let start = Instant::now();
    let limit = Duration::from_secs(3);
    loop {
        let conn = match sqlite::otworz_ro(db, (jarvo_fundament::KROK_PRZERWANIA / 2).min(limit)) {
            Ok(c) => c,
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                let pozostalo = limit.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(BladSqlite::Inny(tekst_bledu_sqlite(&e)));
                }
                let sen = pozostalo.min(Duration::from_millis(100)).as_secs_f64();
                if let Err(b) = z_d(ctx, |d, pr| d.sen(sen, pr)) {
                    return Err(BladSqlite::Przerwanie(b));
                }
                continue;
            }
            Err(e) => return Err(BladSqlite::Inny(tekst_bledu_sqlite(&e))),
        };
        let wynik = (|| -> Result<Vec<Vec<Value>>, rusqlite::Error> {
            let mut stmt = conn.prepare(sql)?;
            let kolumny = stmt.column_count();
            let params: Vec<rusqlite::types::Value> = parametry.iter().map(parametr_sqlite).collect();
            let mut wiersze = stmt.query(rusqlite::params_from_iter(params))?;
            let mut wynik = Vec::new();
            loop {
                let Some(row) = wiersze.next()? else { break };
                let mut wartosci = Vec::with_capacity(kolumny);
                for i in 0..kolumny {
                    wartosci.push(wartosc_sqlite(row.get_ref(i)?));
                }
                wynik.push(wartosci);
            }
            Ok(wynik)
        })();
        match wynik {
            Ok(w) => return Ok(w),
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                let pozostalo = limit.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(BladSqlite::Inny(tekst_bledu_sqlite(&e)));
                }
                let sen = pozostalo.min(Duration::from_millis(100)).as_secs_f64();
                if let Err(b) = z_d(ctx, |d, pr| d.sen(sen, pr)) {
                    return Err(BladSqlite::Przerwanie(b));
                }
            }
            Err(e) => {
                let tekst = tekst_bledu_sqlite(&e);
                return Err(if tekst.contains("no such table") {
                    BladSqlite::BrakTabeli
                } else {
                    BladSqlite::Inny(tekst)
                });
            }
        }
    }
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
                    nazwa_path(&db),
                    Blad::systemu(e, &db)
                )));
            }
        }
        let wiersze = match sqlite_wiersze(ctx, &db, &sql, &parametry) {
            Ok(w) => w,
            Err(BladSqlite::BrakTabeli) => continue,
            Err(BladSqlite::Inny(e)) => {
                return Err(BladAkt::akt(format!(
                    "Nie można sprawdzić pracy agentów: {} ({}).",
                    nazwa_path(&db),
                    e
                )));
            }
            Err(BladSqlite::Przerwanie(e)) => return Err(e),
        };
        for wiersz in wiersze {
            let i = wiersz.first().map(tekst_pythona).unwrap_or_default();
            let a = match wiersz.get(1) {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "?".to_owned(),
            };
            let t = match wiersz.get(2) {
                Some(v) if prawdziwa(v) => skroc_znaki(&tekst_pythona(v), 70),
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
    let tekst = match przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => {
            return Err(BladAkt::akt("Nie można sprawdzić pracy agentów: praca.json."));
        }
    };
    let praca: Value = match serde_json::from_str(&tekst) {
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
        let tekst = tekst_pythona(x);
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
    let tekst = match przenosne::czytaj_tekst(manifest, przenosne::Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::NotFound => {
            return Err(DelegacjaBlad::BrakPliku);
        }
        Err(_) => return Err(DelegacjaBlad::Inny),
    };
    let wartosc: Value = serde_json::from_str(&tekst).map_err(|_| DelegacjaBlad::Inny)?;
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
                            nazwa_path(rodzic)
                        )));
                    }
                    ctx.d.sen(0.5, ctx.przerwanie)?;
                }
            }
        }
        let Some(zadania) = zadania else { continue };
        let rodzic = manifest.parent().unwrap_or_else(|| Path::new("."));
        let id = nazwa_path(rodzic);
        let mut trwa = 0usize;
        for (i, t) in zadania.iter().enumerate() {
            let Some(t) = t.as_object() else { continue };
            let status = t.get("status").map(tekst_pythona).unwrap_or_default();
            if matches!(
                status.as_str(),
                "completed" | "failed" | "error" | "interrupted" | "cancelled" | "timeout" | "stopped"
            ) {
                continue;
            }
            let indeks = match t.get("index") {
                Some(v) => tekst_pythona(v),
                None => i.to_string(),
            };
            let dziennik = rodzic.join(format!("task-{indeks}.log"));
            let koniec = match przenosne::czytaj(&dziennik, 10) {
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
                .map(tekst_pythona)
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
    let wlaczony = auto.get("wlaczony").is_some_and(prawdziwa);
    let nasz = auto.get("nasz").is_some_and(prawdziwa);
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
    #[cfg(not(windows))]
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
        let mut st = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        // SAFETY: GetLocalTime wypelnia podana strukture.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
        format
            .replace("%Y", &format!("{:04}", st.wYear))
            .replace("%m", &format!("{:02}", st.wMonth))
            .replace("%d", &format!("{:02}", st.wDay))
            .replace("%H", &format!("{:02}", st.wHour))
            .replace("%M", &format!("{:02}", st.wMinute))
            .replace("%S", &format!("{:02}", st.wSecond))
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

/// Ślad wywołania Pythona lub stos obsługi błędu rdzenia trafia wyłącznie do dziennika.
fn przebieg_slad(p: &Przebieg, blad: &BladAkt) {
    if let Some(slad) = blad.slad() {
        slad_przebiegu_tekst(&p.wspolne, slad);
    } else {
        let stos = std::backtrace::Backtrace::force_capture();
        let typ = blad.typ();
        let tekst = blad.tekst();
        let opis = format!("Traceback (most recent call last):\n{stos}\n{typ}: {tekst}\n");
        slad_przebiegu_tekst(&p.wspolne, &opis);
    }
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
            zapisz_panel(&u, &pola);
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

fn env_float(env: &Map<String, Value>, nazwa: &str, domyslna: f64) -> Result<f64, BladAkt> {
    let Some(v) = env.get(nazwa) else {
        return Ok(domyslna);
    };
    if !prawdziwa(v) {
        return Ok(domyslna);
    }
    let tekst = tekst_pythona(v);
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
    let env = ot.env()?;
    let d = &mut *ctx.d;
    d.polecenie_wersji(&u, app, argumenty, &env)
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
    przebieg_stale_sciezki(p, ctx)?;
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
            przebieg_slad(p, &e);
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
            Some(przenosne::czytaj(sciezka, 10).map_err(BladAkt::Blad)?)
        } else {
            None
        };
        if teraz != *tresc {
            zmienione = true;
            break;
        }
    }
    let wersja_przed = p.wynik.get("wersja_przed").map(tekst_pythona).unwrap_or_default();
    let mut wynik = "blad".to_owned();
    let mut opis = format!("Aktualizacja się nie udała: {}.", dane.powod);
    if dane.wycofaj && zmienione {
        przebieg_log(p, &format!("[Powrót do wersji {wersja_przed}]"))?;
        let kod = match przebieg_instalator(p, ctx, ot, z, &dane.stara, &dane.opcje) {
            Ok(k) => k,
            Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
            Err(e) => {
                przebieg_slad(p, &e);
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
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let ten_sam = if kod == 0 {
            z_d(ctx, |d, _| d.ten_sam_katalog(&app, &dane.stara))?
        } else {
            false
        };
        if kod == 0 && ten_sam {
            przebieg_stale_sciezki(p, ctx)?;
            wynik = "wycofano".to_owned();
            opis = format!(
                "Aktualizacja się nie udała ({}), więc wróciła poprzednia wersja {wersja_przed} \
                 (current.poprzedni.json, jej instalatorem).",
                dane.powod
            );
        } else {
            przebieg_awaryjnie(p, ctx, ot, z, &dane.migawka)?;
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
    przebieg_zapisz_wynik(p, ctx, &wynik, &opis, &wersja_przed, &Map::new())?;
    przebieg_stop_pulsu(p);
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let log_ogon = przebieg_ogon(p).join("\n");
    let pola = mapa_z_par(vec![
        ("state", Value::String("failed".into())),
        ("finished_at", Value::from(teraz)),
        ("log", Value::String(log_ogon)),
        ("error", Value::String(skroc_znaki(&dane.powod, 300))),
    ]);
    zapisz_panel(&p.u, &pola);
    przebieg_koniec(p, ctx, &wynik, &opis, 1)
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
    match ctx.d.zainstaluj_wersje(&p.u, app, opcje, przebieg_klucz(p).as_deref()) {
        Ok(Some(kod)) => return Ok(kod),
        Ok(None) => {}
        Err(e) if czy_oserror(&e) => {
            podlog_przebiegu(
                &p.wspolne,
                &format!("BŁĄD: instalator się nie uruchomił ({})", e.tekst()),
            )?;
            return Ok(126);
        }
        Err(e) => return Err(e),
    }
    let czas = env_float(&env, "JARVO_UPDATE_TIMEOUT", CZAS_INSTALATORA)?;
    let mut argumenty = vec!["instaluj".to_owned()];
    argumenty.extend(opcje.iter().cloned());
    let argv = przebieg_argv(ctx, ot, p, app, &argumenty)?;
    let env_pod = przebieg_env(ctx, ot, p)?;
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
    let mut env = przebieg_env(ctx, ot, p)?;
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
    let argv = przebieg_argv(ctx, ot, p, app, &argumenty)?;
    let env = przebieg_env(ctx, ot, p)?;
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
                let nazwa = w.get("nazwa").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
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
        let po = przebieg_doctor(p, ctx, ot, z, app, "po aktualizacji")?;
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
    let (opcje, dzialal) = przebieg_opcje(p, ctx, ot)?;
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
    let przed_doctor = przebieg_doctor(p, ctx, ot, z, stara, "przed aktualizacją")?;
    let mut migawka = BTreeMap::new();
    for sciezka in [
        sciezka_join(&u.program, "current.json"),
        sciezka_join(&u.stan, "narzedzia.json"),
    ] {
        let tresc = if sciezka.is_file() {
            Some(przenosne::czytaj(&sciezka, 10).map_err(BladAkt::Blad)?)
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
            return przebieg_nieudana(p, ctx, ot, z, &dane);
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
                ot.czekaj(CZEKAJ_NA_KARTY_S, &mut *ctx.przerwanie)?;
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
                return przebieg_nieudana(p, ctx, ot, z, &dane);
            }
            e => return Err(e),
        }
    }
    let skrypt_rdzen = sciezka_wiele(&nowa, &["scripts", "rdzen.py"]);
    if skrypt_rdzen.is_file() && ctx.d.rdzen_python() {
        przebieg_log(p, &format!("[Moduł natywny wersji {}]", skroc_znaki(zdalna, 12)))?;
        let kod = przebieg_rdzen(p, ctx, ot, z, &nowa, &skrypt_rdzen)?;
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
            return przebieg_nieudana(p, ctx, ot, z, &dane);
        }
    }
    przebieg_log(p, &format!("[Instalator wersji {}]", skroc_znaki(zdalna, 12)))?;
    let kod = match przebieg_instalator(p, ctx, ot, z, &nowa, &opcje) {
        Ok(kod) => kod,
        // Wersja jeszcze bez programów w wydaniu: rada w całości na ekranie i w panelu, nic się nie przełączyło.
        Err(e) if czy_aktualizacja(&e) => {
            let dane = DaneNieudanej {
                powod: e.tekst().trim_end_matches('.').to_owned(),
                stara: stara.to_path_buf(),
                opcje: opcje.clone(),
                migawka: migawka.clone(),
                wycofaj: false,
            };
            return przebieg_nieudana(p, ctx, ot, z, &dane);
        }
        Err(e) => return Err(e),
    };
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
        return przebieg_nieudana(p, ctx, ot, z, &dane);
    }
    p.biez = srodowisko::biezace(&u);
    let app_biez = match p.biez.get("app") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let ten_sam = z_d(ctx, |d, _| d.ten_sam_katalog(&app_biez, &nowa))?;
    if !ten_sam {
        let current_app = p
            .biez
            .get("app")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let dane = DaneNieudanej {
            powod: format!("instalator nie przełączył wersji (current.json: {current_app})"),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return przebieg_nieudana(p, ctx, ot, z, &dane);
    }
    przebieg_log(p, "[Diagnoza nowej wersji]")?;
    let (po, reg, nowe) = przebieg_doctor_po(p, ctx, ot, z, &nowa, przed_doctor.as_ref())?;
    if po.is_none() {
        let dane = DaneNieudanej {
            powod: "jarvo doctor nowej wersji nie działa".to_owned(),
            stara: stara.to_path_buf(),
            opcje: opcje.clone(),
            migawka: migawka.clone(),
            wycofaj: true,
        };
        return przebieg_nieudana(p, ctx, ot, z, &dane);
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
        return przebieg_nieudana(p, ctx, ot, z, &dane);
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
    let bledy_po = po_val.get("bledy").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
    let uwagi_po = po_val.get("uwagi").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
    przebieg_podlog(p, &format!("doctor: {bledy_po} błędów, {uwagi_po} uwag"))?;
    let app_po = match p.biez.get("app") {
        Some(v) if prawdziwa(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_pythona(v)))),
        _ => None,
    };
    let wersja_po_raw = match wersja_kodu(ctx, app_po.as_deref())? {
        Some(w) => w,
        None => wartosc_lub(p.biez.get("wersja"), "?"),
    };
    let wersja_po = skroc_znaki(&wersja_po_raw, 12);
    p.wynik.insert("wersja_po".into(), Value::String(wersja_po.clone()));
    let wersja_przed = p.wynik.get("wersja_przed").map(tekst_pythona).unwrap_or_default();
    let opis = if wersja_po == wersja_przed {
        format!("Gotowe: Jarvo {wersja_po} z nową prywatną nakładką.")
    } else {
        format!("Gotowe: Jarvo {wersja_po} (było {wersja_przed}).")
    };
    let mut extra = Map::new();
    extra.insert(
        "opcje".into(),
        Value::Array(opcje.iter().cloned().map(Value::String).collect()),
    );
    przebieg_zapisz_wynik(p, ctx, "zaktualizowano", &opis, &wersja_po, &extra)?;
    przebieg_log(p, "[Sprzątanie starych wersji]")?;
    przebieg_sprzatanie(p, ctx, z, Some(&nowa))?;
    przebieg_stop_pulsu(p);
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
    przebieg_koniec(p, ctx, "zaktualizowano", &opis, 0)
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
    przebieg_start_pulsu(p);
    let wynik = przebieg_kroki(p, ctx, ot, z, stara, zdalna, r);
    match wynik {
        Ok(kod) => {
            przebieg_stop_pulsu(p);
            Ok(kod)
        }
        Err(BladAkt::Przerwanie) => {
            przebieg_stop_pulsu(p);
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
            przebieg_slad(p, &e);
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
            let wynik = przebieg_nieudana(p, ctx, ot, z, &dane);
            przebieg_stop_pulsu(p);
            wynik
        }
    }
}

/// Błąd wspólnego sprawdzenia wersji: z pierwszego sprawdzenia albo z dalszych kroków.
enum BladSprawdzenia {
    Poczatek(BladAkt),
    Dalszy(BladAkt),
}

/// Wynik wspólnego sprawdzenia wersji dla CLI i panelu.
struct WynikSprawdzenia {
    zdalna: String,
    aktualne: bool,
    /// Kod jest aktualny, zmieniła się tylko prywatna nakładka.
    sama_nakladka: bool,
    nowsza: bool,
    behind: i64,
    zmiany: Vec<Value>,
    pelna: bool,
}

/// Nowe commity prywatnej nakładki w kształcie zmian z GitHuba.
fn zmiany_nakladki(ctx: &mut Kontekst<'_>, u: &Uklad, env: &Map<String, Value>) -> Result<Vec<Value>, BladAkt> {
    let pary: Vec<(String, String)> = env
        .iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.clone(), tekst_pythona(v)))
        .collect();
    let zmiany = match crate::flota::zmiany_nakladki(u, &pary, &mut *ctx.przerwanie) {
        Ok(z) => z,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => {
            return Err(BladAkt::Przerwanie);
        }
        Err(e) => return Err(BladAkt::Blad(e)),
    };
    Ok(zmiany
        .into_iter()
        .map(|(sha, temat)| json!({"sha": sha, "subject": temat}))
        .collect())
}

#[allow(clippy::too_many_arguments)]
fn sprawdz_wersje(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    env: &Map<String, Value>,
    biez: &Value,
    przed: Option<&str>,
    wersja_przed: &str,
    r: &str,
    klucz: Option<&str>,
    ref_jawny: Option<&str>,
    updater_pid: Option<i32>,
    mut wynik: Option<&mut Map<String, Value>>,
) -> Result<WynikSprawdzenia, BladSprawdzenia> {
    let zdalna = z_d(ctx, |d, pr| d.zdalna_wersja_global(r, klucz, env, pr)).map_err(BladSprawdzenia::Poczatek)?;
    if ref_jawny.is_some_and(|x| !x.is_empty()) {
        zapamietaj_ref(ctx, u, r).map_err(BladSprawdzenia::Dalszy)?;
    }
    if let Some(w) = wynik.as_deref_mut() {
        w.insert("zdalna".into(), Value::String(skroc_znaki(&zdalna, 12)));
    }
    let wersja_biez = wartosc_lub(biez.get("wersja"), "");
    let mut aktualne = przed == Some(zdalna.as_str()) || (przed.is_none() && wersja_biez == skroc_znaki(&zdalna, 12));
    let nowsza = if !aktualne && r == REF_DOMYSLNY {
        wyprzedza(ctx, przed, &zdalna, klucz, env).map_err(BladSprawdzenia::Dalszy)?
    } else {
        false
    };
    aktualne = aktualne || nowsza;
    // ta sama wersja kodu, ale nowa prywatna nakładka: instalacja od nowa z tym samym kodem
    let nakladka = if aktualne {
        zmiany_nakladki(ctx, u, env).map_err(BladSprawdzenia::Dalszy)?
    } else {
        Vec::new()
    };
    let sama_nakladka = !nakladka.is_empty();
    aktualne = aktualne && !sama_nakladka;
    let (behind, zmiany, pelna) = if aktualne || sama_nakladka {
        (nakladka.len() as i64, nakladka, true)
    } else {
        z_d(ctx, |d, pr| d.nowe_zmiany_global(przed, &zdalna, klucz, env, pr)).map_err(BladSprawdzenia::Dalszy)?
    };
    if let Some(w) = wynik {
        w.insert("behind".into(), Value::from(behind));
        w.insert("zmiany".into(), Value::Array(zmiany.clone()));
    }
    let teraz = z_d(ctx, |d, _| d.teraz()).map_err(BladSprawdzenia::Dalszy)?;
    let stan_p = stan_po_sprawdzeniu(u, aktualne);
    let mut pola = Map::new();
    pola.insert("branch".into(), Value::String(r.to_owned()));
    pola.insert("current".into(), Value::String(skroc_znaki(wersja_przed, 7)));
    pola.insert("latest".into(), Value::String(skroc_znaki(&zdalna, 7)));
    pola.insert("behind".into(), Value::from(behind));
    pola.insert("commits".into(), Value::Array(zmiany.clone()));
    pola.insert("checked_at".into(), Value::from(teraz));
    pola.insert("error".into(), Value::Null);
    pola.insert("state".into(), Value::String(stan_p));
    if let Some(pid) = updater_pid {
        pola.insert("updater_pid".into(), Value::from(pid));
    }
    zapisz_panel(u, &pola);
    let sprawdzono = z_d(ctx, |d, _| d.strftime("%Y-%m-%dT%H:%M:%S")).map_err(BladSprawdzenia::Dalszy)?;
    let mut stan_pola = Map::new();
    stan_pola.insert("ref".into(), Value::String(r.to_owned()));
    stan_pola.insert("repo".into(), Value::String(REPO_GH.to_owned()));
    stan_pola.insert("sprawdzono".into(), Value::String(sprawdzono));
    stan_pola.insert("zdalna".into(), Value::String(zdalna.clone()));
    zapisz_stan(u, &stan_pola);
    if aktualne {
        uzgodnij_wynik(ctx, u, wersja_przed, r).map_err(BladSprawdzenia::Dalszy)?;
    }
    Ok(WynikSprawdzenia {
        zdalna,
        aktualne,
        sama_nakladka,
        nowsza,
        behind,
        zmiany,
        pelna,
    })
}

fn zapisz_blad_sprawdzenia(
    ctx: &mut Kontekst<'_>,
    u: &Uklad,
    e: &BladAkt,
    updater_pid: Option<i32>,
) -> Result<(), BladAkt> {
    let teraz = z_d(ctx, |d, _| d.teraz())?;
    let mut pola = Map::new();
    pola.insert("error".into(), Value::String(skroc_znaki(&e.tekst(), 300)));
    pola.insert("checked_at".into(), Value::from(teraz));
    pola.insert("state".into(), Value::String(stan_po_sprawdzeniu(u, false)));
    if let Some(pid) = updater_pid {
        pola.insert("updater_pid".into(), Value::from(pid));
    }
    zapisz_panel(u, &pola);
    Ok(())
}

/// Wynik pierwszego etapu `uruchom`: sprawdzenie wersji i dane potrzebne dalej.
struct StanStartu {
    r: String,
    przed: Option<String>,
    wersja_przed: String,
    sprawdzenie: WynikSprawdzenia,
    env: Map<String, Value>,
}

/// `uruchom`: sprawdzenie wersji, decyzja o aktualizacji i przebieg krokow.
pub fn przebieg_uruchom(
    p: &mut Przebieg,
    ctx: &mut Kontekst<'_>,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
) -> Result<i32, BladAkt> {
    let u = p.u.clone();
    let app_val = match p.biez.get("app") {
        Some(v) if prawdziwa(v) => Some(tekst_pythona(v)),
        _ => None,
    };
    let Some(app_str) = app_val else {
        let rada = z_d(ctx, |d, _| d.rada_instalacji())?;
        let opis = format!("Jarvo nie jest zainstalowane w {}. {rada}", tekst_sciezki(&u.root));
        return przebieg_koniec(p, ctx, "brak instalacji", &opis, 1);
    };
    let app = system::pathlib(std::ffi::OsStr::new(&app_str));
    let start = (|| -> Result<StanStartu, BladSprawdzenia> {
        let env = ot.env().map_err(BladSprawdzenia::Poczatek)?;
        let r = ustal_ref(ctx, &u, &env, p.ref_jawny.as_deref()).map_err(BladSprawdzenia::Poczatek)?;
        p.wynik.insert("ref".into(), Value::String(r.clone()));
        let klucz = klucz_github_przebiegu(ctx, p, &env).map_err(BladSprawdzenia::Poczatek)?;
        ustaw_klucz_wspolnego(&p.wspolne, klucz.clone());
        let przed = wersja_kodu(ctx, Some(&app)).map_err(BladSprawdzenia::Poczatek)?;
        let wersja_przed = skroc_znaki(
            &przed
                .clone()
                .unwrap_or_else(|| wartosc_lub(p.biez.get("wersja"), "dev")),
            12,
        );
        p.wynik
            .insert("wersja_przed".into(), Value::String(wersja_przed.clone()));
        przebieg_log(p, &format!("Jarvo update: {}", tekst_sciezki(&u.root))).map_err(BladSprawdzenia::Poczatek)?;
        let dopisek = if klucz.is_some() {
            ", klucz do prywatnej kopii: jest"
        } else {
            ""
        };
        przebieg_podlog(p, &format!("wersja {wersja_przed} (ref {r}){dopisek}")).map_err(BladSprawdzenia::Poczatek)?;
        let biez = p.biez.clone();
        let sprawdzenie = sprawdz_wersje(
            ctx,
            &u,
            &env,
            &biez,
            przed.as_deref(),
            &wersja_przed,
            &r,
            klucz.as_deref(),
            p.ref_jawny.as_deref(),
            None,
            Some(&mut p.wynik),
        )?;
        Ok(StanStartu {
            r,
            przed,
            wersja_przed,
            sprawdzenie,
            env,
        })
    })();
    let StanStartu {
        r,
        przed,
        wersja_przed,
        sprawdzenie,
        env,
    } = match start {
        Ok(x) => x,
        Err(BladSprawdzenia::Poczatek(e)) if czy_aktualizacja(&e) => {
            zapisz_blad_sprawdzenia(ctx, &u, &e, None)?;
            return przebieg_koniec(p, ctx, "blad", &format!("BŁĄD: {}", e.tekst()), 1);
        }
        Err(BladSprawdzenia::Poczatek(e)) | Err(BladSprawdzenia::Dalszy(e)) => return Err(e),
    };
    let WynikSprawdzenia {
        zdalna,
        aktualne,
        sama_nakladka,
        nowsza,
        behind,
        zmiany,
        pelna,
    } = sprawdzenie;
    p.wynik.insert("zdalna".into(), Value::String(skroc_znaki(&zdalna, 12)));
    p.wynik.insert("behind".into(), Value::from(behind));
    p.wynik.insert("zmiany".into(), Value::Array(zmiany.clone()));
    let zrodlo = if env.get(FAKE).is_some_and(prawdziwa) {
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
            przebieg_sprzatanie(p, ctx, z, None)?;
        }
        if nowsza {
            let opis = format!(
                "Jarvo ma wersję {wersja_przed}, nowszą niż stabilna ({}): nic do zrobienia.",
                skroc_znaki(&zdalna, 12)
            );
            return przebieg_koniec(p, ctx, "aktualne", &opis, 0);
        }
        let opis = format!(
            "Jarvo jest aktualne ({}, ref {r}): nic do zrobienia.",
            skroc_znaki(&zdalna, 12)
        );
        return przebieg_koniec(p, ctx, "aktualne", &opis, 0);
    }
    let opis_zmian = if sama_nakladka {
        format!("bez zmian; prywatna nakładka: {}", opis_liczby_zmian(behind, pelna))
    } else if przed.is_some() {
        opis_liczby_zmian(behind, pelna)
    } else {
        "inna wersja".to_owned()
    };
    przebieg_podlog(
        p,
        &format!("{zrodlo}: {r} = {} ({opis_zmian})", skroc_znaki(&zdalna, 12)),
    )?;
    for c in zmiany.iter().take(10) {
        let sha = c.get("sha").map(tekst_pythona).unwrap_or_default();
        let subject = c.get("subject").map(tekst_pythona).unwrap_or_default();
        przebieg_podlog(p, &format!("  {sha} {subject}"))?;
    }
    if p.tylko_sprawdz {
        let co = if sama_nakladka { "zmiana, wersja" } else { "nowa wersja" };
        let opis = format!(
            "Jest {co} {} ({opis_zmian}). Aktualizacja: jarvo update",
            skroc_znaki(&zdalna, 12)
        );
        return przebieg_koniec(p, ctx, "dostepna", &opis, 0);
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
                ot.czekaj(CZEKAJ_NA_KARTY_S, &mut *ctx.przerwanie)?;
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
            return przebieg_koniec(p, ctx, "blad", &format!("BŁĄD: {}", e.tekst()), 1);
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
        return przebieg_koniec(p, ctx, "karty", &opis, 1);
    }
    // kod nowszy niż wydany zostaje, gdy zmieniła się sama nakładka
    let cel = przed.filter(|_| sama_nakladka).unwrap_or(zdalna);
    przebieg_aktualizuj(p, ctx, ot, z, &app, &cel, &r)
}

/// Opcje `jarvo update`.
#[derive(Debug, Clone, Default)]
pub struct OpcjeAktualizacji<'a> {
    pub r#ref: Option<&'a str>,
    pub tylko_sprawdz: bool,
    pub mimo_kart: bool,
    pub po_kartach: bool,
}

fn wersja_z_biez(ctx: &mut Kontekst<'_>, biez: &Value) -> Result<String, BladAkt> {
    let app = match biez.get("app") {
        Some(v) if prawdziwa(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_pythona(v)))),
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
    match przebieg_uruchom(p, ctx, ot, z) {
        Ok(kod) => Ok(kod),
        Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
        Err(e) => {
            przebieg_slad(p, &e);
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
                przebieg_zapisz_wynik(p, ctx, "blad", &opis, &dziala, &Map::new())?;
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
            przebieg_koniec(p, ctx, "blad", &opis, 1)
        }
    }
}

/// Uklad instalacji po `odinstalowanie.uklad_instalacji` i `instalator.bezwzgledny`.
pub fn przygotuj_uklad(ctx: &mut Kontekst<'_>, u: &Uklad, ot: &mut dyn Otoczenie) -> Result<Uklad, BladAkt> {
    let env = ot.env()?;
    let u1 = z_d(ctx, |d, _| d.uklad_instalacji(u, &env))?;
    z_d(ctx, |d, _| d.bezwzgledny(&u1))
}

/// Katalog bieżący na czas aktualizacji, przywracany także przy panice.
struct KatalogBiezacy(PathBuf);

impl Drop for KatalogBiezacy {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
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
        let kod = bezpiecznie(p, ctx, ot, z)?;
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
            Err(e) if przenosne::zajety(&e) => {
                if proba == 5 {
                    let kod = przebieg_koniec(
                        p,
                        ctx,
                        "trwa",
                        "Aktualizacja już trwa (z panelu albo z innego okna): poczekaj na jej koniec \
                         (jarvo logs aktualizacja).",
                        1,
                    )?;
                    return Ok((kod, Value::Object(p.wynik.clone())));
                }
                let d = &mut *ctx.d;
                let pr = &mut *ctx.przerwanie;
                d.sen(0.2, pr)?;
            }
            Err(e) => return Err(BladAkt::Blad(e)),
        }
    }
    let katalog_biezacy = match std::env::current_dir() {
        Ok(stary) if std::env::set_current_dir(&u.root).is_ok() => Some(KatalogBiezacy(stary)),
        _ => None,
    };
    let wynik = bezpiecznie(p, ctx, ot, z);
    drop(katalog_biezacy);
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
        Err(e) if przenosne::zajety(&e) => Ok(true),
        Err(e) => Err(BladAkt::Blad(e)),
    }
}

/// `_wez_prosbe`: tresc prosby panelu „check” albo „update”.
pub fn wez_prosbe(u: &Uklad) -> Option<String> {
    let p = prosba_sciezka(u);
    let dane = match przenosne::czytaj(&p, 10) {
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
    let biez = srodowisko::biezace(u);
    let app = match biez.get("app") {
        Some(v) if prawdziwa(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_pythona(v)))),
        _ => None,
    };
    let przed = wersja_kodu(ctx, app.as_deref())?;
    let obecna = skroc_znaki_12(&przed.clone().unwrap_or_else(|| wartosc_lub(biez.get("wersja"), "dev")));
    let pid = z_d(ctx, |d, _| d.getpid())?;
    let start = (|| -> Result<(), BladSprawdzenia> {
        let env = ot.env().map_err(BladSprawdzenia::Poczatek)?;
        let r = ustal_ref(ctx, u, &env, None).map_err(BladSprawdzenia::Poczatek)?;
        let klucz = klucz_github(ctx, u, &env, magazyn).map_err(BladSprawdzenia::Poczatek)?;
        sprawdz_wersje(
            ctx,
            u,
            &env,
            &biez,
            przed.as_deref(),
            &obecna,
            &r,
            klucz.as_deref(),
            None,
            Some(pid),
            None,
        )?;
        Ok(())
    })();
    match start {
        Ok(()) => Ok(stan_panelu(u)),
        Err(BladSprawdzenia::Poczatek(e)) if czy_aktualizacja(&e) => {
            zapisz_blad_sprawdzenia(ctx, u, &e, Some(pid))?;
            Ok(stan_panelu(u))
        }
        Err(BladSprawdzenia::Poczatek(e)) | Err(BladSprawdzenia::Dalszy(e)) => Err(e),
    }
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
            tekst = match przenosne::czytaj(Path::new("/proc/self/cgroup"), 10) {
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
    let start = s.get("started_at").map(|v| float_json(v).unwrap_or(0.0)).unwrap_or(0.0);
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
    let checked = s.get("checked_at").map(|v| float_json(v).unwrap_or(0.0)).unwrap_or(0.0);
    let minelo = teraz_wall - checked;
    let biez = srodowisko::biezace(u);
    let app = match biez.get("app") {
        Some(v) if prawdziwa(v) => Some(system::pathlib(std::ffi::OsStr::new(&tekst_pythona(v)))),
        _ => None,
    };
    let w = match wersja_kodu(ctx, app.as_deref())? {
        Some(w) => w,
        None => wartosc_lub(biez.get("wersja"), "dev"),
    };
    let obecna = skroc_znaki(&w, 7);
    let blad = s.get("error").is_some_and(prawdziwa);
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
    let v = env
        .get("JARVO_UPDATE_CHECK")
        .map(|v| float_json(v).unwrap_or(0.0))
        .unwrap_or(0.0);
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
                let current = s.get("current").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let latest = s.get("latest").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let behind = s.get("behind").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let blad = if s.get("error").is_some_and(prawdziwa) {
                    format!(", błąd: {}", s.get("error").map(tekst_pythona).unwrap_or_default())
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
        let tekst = dumps(&raport, false, false, Some(2));
        (wypisz)(&tekst)?;
    }
    Ok(kod)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use rusqlite::Connection;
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
                let mut dane = wczytaj_json(&current);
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
                let tekst = format!("{}\n", dumps(&dane, false, false, None));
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
        ktory: HashMap<String, Option<String>>,
        http: VecDeque<Result<Vec<u8>, BladHttp>>,
        pliki_odczytane: Vec<PathBuf>,
        nieczytelny: Option<PathBuf>,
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
                ktory: HashMap::new(),
                http: VecDeque::new(),
                pliki_odczytane: Vec::new(),
                nieczytelny: None,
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
        fn ktory(&mut self, nazwa: &str, _path: Option<&str>) -> Result<Option<String>, BladAkt> {
            Ok(self.ktory.get(nazwa).cloned().flatten())
        }
        fn getpid(&mut self) -> Result<i32, BladAkt> {
            Ok(self.pid)
        }
        fn czytaj_plik(&mut self, p: &Path, limit: usize) -> Result<Vec<u8>, BladAkt> {
            self.pliki_odczytane.push(p.to_path_buf());
            if self.nieczytelny.as_deref() == Some(p) {
                return Err(BladAkt::Blad(Blad::systemu(io::ErrorKind::PermissionDenied.into(), p)));
            }
            let dane = fs::read(p).map_err(|e| BladAkt::Blad(Blad::systemu(e, p)))?;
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
            crate::odinstalowanie::zawiera_sciezke(tekst, katalog)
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

    fn teraz_epoch() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }

    /// Sprawdzanie wersji i aktualizacja piszą naraz, każde swoje pola.
    #[test]
    fn rownoczesne_zapisy_stanu_nic_nie_gubia() {
        const ILE: usize = 8;
        let (_k, u) = nowy_uklad();
        let start = std::sync::Barrier::new(ILE);
        std::thread::scope(|s| {
            for i in 0..ILE {
                let (u, start) = (&u, &start);
                s.spawn(move || {
                    for runda in 0..5 {
                        start.wait();
                        zapisz_stan(u, &mapa(&[(&format!("pole{i}_{runda}"), json!(i))]));
                    }
                });
            }
        });
        assert_eq!(stan(&u).as_object().unwrap().len(), ILE * 5);
    }

    #[test]
    fn test_json_stan_panel_i_stany() {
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
        assert_eq!(stan_po_sprawdzeniu(&u, true), "idle");
        zapisz_panel(&u, &mapa(&[("state", json!("done"))]));
        assert_eq!(stan_po_sprawdzeniu(&u, false), "done");
        zapisz_panel(&u, &mapa(&[("state", json!("failed"))]));
        assert_eq!(stan_po_sprawdzeniu(&u, false), "failed");
        assert_eq!(stan_po_sprawdzeniu(&u, true), "idle");
        zapisz_stan(
            &u,
            &mapa(&[("wynik", json!("zaktualizowano")), ("wersja", json!("stara"))]),
        );
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        uzgodnij_wynik(&mut ctx, &u, "nowa", "stabilna").unwrap();
        let s = stan(&u);
        assert_eq!(s["wynik"], json!("aktualne"));
        assert_eq!(s["wersja"], json!("nowa"));
        assert_eq!(s["poprzednia"], json!("stara"));
        assert_eq!(s["cel"], Value::Null);
        assert_eq!(s["opis"], json!("Działa wersja nowa, najnowsza na stabilna."));
    }

    #[test]
    fn test_ref_wersja_kodu_i_klucz() {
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
        let env = Map::new();
        assert_eq!(ustal_ref(&mut ctx, &u, &env, None).unwrap(), REF_DOMYSLNY);
        assert_eq!(ustal_ref(&mut ctx, &u, &env, Some("claude/x")).unwrap(), "claude/x");
        assert_eq!(
            ustal_ref(&mut ctx, &u, &mapa(&[("JARVO_REF", json!("main"))]), None).unwrap(),
            "main"
        );
        let blad = ustal_ref(&mut ctx, &u, &env, Some("zly ref")).unwrap_err();
        assert_eq!(blad.typ(), "BladAktualizacji");
        zapamietaj_ref(&mut ctx, &u, "v1.2").unwrap();
        assert_eq!(ustal_ref(&mut ctx, &u, &env, None).unwrap(), "v1.2");
        assert_eq!(stan(&u)["ref_kiedy"], json!(1000.0));
        let mut magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        assert_eq!(
            klucz_github(
                &mut ctx,
                &u,
                &mapa(&[("JARVO_TOKEN", json!("ghp_env1234567890"))]),
                &mut magazyn
            )
            .unwrap(),
            Some("ghp_env1234567890".to_owned())
        );
        assert_eq!(
            klucz_github(&mut ctx, &u, &mapa(&[("JARVO_TOKEN", json!("krotki"))]), &mut magazyn).unwrap(),
            None
        );
        assert_eq!(
            klucz_github(
                &mut ctx,
                &u,
                &mapa(&[("JARVO_TOKEN", json!("ghp_env1234567890")), (FAKE, json!("/tmp/x"))]),
                &mut magazyn
            )
            .unwrap(),
            None
        );
        assert_eq!(bez_klucza("token abc", Some("abc")), "token <ukryty>");
    }

    #[test]
    fn magazyn_systemowy_i_prawa_pliku() {
        let (_k, u) = nowy_uklad();
        let klucz_plik = klucz_sciezka(&u);
        zapisz(&klucz_plik, "ghp_abcdef1234567890\n");
        let mut d = TestD::nowy();
        #[cfg(target_os = "macos")]
        d.przechwyc_proces
            .push_back(Ok((0, b"ghp_z_systemu1234567890\n".to_vec())));
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut || Ok(()),
        };
        #[cfg(any(windows, target_os = "macos"))]
        assert_eq!(
            czytaj_magazyn_z(&mut ctx, &u, || Some("ghp_z_systemu1234567890".into()))
                .unwrap()
                .as_deref(),
            Some("ghp_z_systemu1234567890")
        );
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&klucz_plik, fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(
                czytaj_magazyn(&mut ctx, &u).unwrap().as_deref(),
                Some("ghp_abcdef1234567890")
            );
            fs::set_permissions(&klucz_plik, fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(czytaj_magazyn_z(&mut ctx, &u, || None).unwrap(), None);
    }

    #[test]
    fn test_http_wersja_zmiany() {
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
        let b = blad_http(
            &BladHttp::Http {
                kod: 403,
                naglowki: vec![("X-RateLimit-Remaining".into(), "0".into())],
            },
            "sprawdzenie",
            None,
        );
        assert!(b.tekst().contains("limit zapytań"));
        assert!(
            blad_http(
                &BladHttp::Http {
                    kod: 401,
                    naglowki: Vec::new()
                },
                "x",
                None
            )
            .tekst()
            .contains("odrzucił klucz")
        );
        assert!(
            blad_http(
                &BladHttp::Http {
                    kod: 404,
                    naglowki: Vec::new()
                },
                "x",
                None
            )
            .tekst()
            .contains("HTTP 404")
        );
        assert_eq!(blad_http(&BladHttp::Przerwanie, "x", None).typ(), "KeyboardInterrupt");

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
        assert_eq!((ile, zmiany.len(), pelna), (1, 1, true));
        let mut d = TestD::nowy();
        d.http.push_back(Ok(sha('c').into_bytes()));
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        assert_eq!(
            zdalna_wersja(&mut ctx, "stabilna", None, &Map::new()).unwrap(),
            sha('c')
        );
        assert_eq!(json_z("abc {\"x\": 1}").unwrap()["x"], json!(1));
        assert_eq!(json_z("brak"), None);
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
        assert_eq!(
            pobierz_kod(&mut ctx, &u, &sha('d'), "stabilna", None, &env, &mut log).unwrap(),
            cel
        );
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
        let cel_arch = pobierz_kod(&mut ctx, &u, &sha('f'), "stabilna", None, &Map::new(), &mut log2).unwrap();
        assert_eq!(cel_arch, u.program.join("app").join(&sha('f')[..12]));
        assert!(logi2.iter().any(|l| l.contains("uszkodzone")));

        let cel_przerwany = u.cache.join("pobrane").join("przerwany.bin");
        let mut d = TestD::nowy();
        d.http.push_back(Err(BladHttp::Urwane {
            nazwa: "IncompleteRead".into(),
        }));
        let mut pr = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
        let mut log = |_t: &str| Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = pobierz_plik(&mut ctx, "https://example.com/p.bin", &cel_przerwany, None, &mut log);
        assert!(matches!(wynik, Err(BladAkt::Przerwanie)));
        assert!(!cel_przerwany.with_file_name("przerwany.bin.czesc").exists());
    }

    #[test]
    fn test_karty_w_toku_sqlite_i_praca() {
        let (_k, u) = nowy_uklad();
        let teraz = teraz_epoch();
        let db1 = u.dane.join("kanban.db");
        {
            let c = Connection::open(&db1).unwrap();
            c.execute(
                "CREATE TABLE tasks (id TEXT, assignee TEXT, title TEXT, status TEXT)",
                [],
            )
            .unwrap();
            c.execute("INSERT INTO tasks VALUES ('t1', 'jarvo', 'tytul', 'running')", [])
                .unwrap();
        }
        let db2 = u.jarvo_dane().join("state").join("rozmowy.db");
        {
            fs::create_dir_all(db2.parent().unwrap()).unwrap();
            let c = Connection::open(&db2).unwrap();
            c.execute(
                "CREATE TABLE przebiegi (id TEXT, agent TEXT, zaplecze TEXT, stan TEXT, \
                 utworzony_at REAL, ostatnie_zdarzenie_at REAL)",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO przebiegi VALUES ('p_1', 'jarvo', 'hermes', 'pracuje', ?, ?)",
                rusqlite::params![teraz - 60.0, teraz - 5.0],
            )
            .unwrap();
        }
        zapisz(
            &u.jarvo_dane().join("state").join("praca.json"),
            &format!("{{\"at\": {}, \"opis\": [\"zadanie\", \"s:ukryte\"]}}\n", teraz - 10.0),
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
        let gateway = u.dane.join("gateway.pid");
        zapisz(&gateway, "1\n");
        let _ = fs::File::open(&gateway)
            .and_then(|f| f.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(600))));
        zapisz(&manifest, "{\"tasks\": [{\"status\": \"running\", \"index\": 0}]}\n");
        zapisz(&manifest.parent().unwrap().join("task-0.log"), "praca w toku\n");
        let mut d = TestD::nowy();
        d.teraz = teraz;
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let karty = karty_w_toku(&mut ctx, &u).unwrap();
        assert!(karty.iter().any(|k| k == "t1 jarvo: tytul"), "{karty:?}");
        assert!(
            karty.iter().any(|k| k == "p_1 jarvo: tura rozmowy w panelu"),
            "{karty:?}"
        );
        assert!(karty.iter().any(|k| k.contains("praca zadanie")), "{karty:?}");
        assert!(!karty.iter().any(|k| k.contains("s:ukryte")));
        assert!(
            karty
                .iter()
                .any(|k| k.contains("d1 jarvo: podagenci w tle (1 pracuje)")),
            "{karty:?}"
        );

        let zly = u.dane.join("zla.db");
        zapisz(&zly, "urwany zapis");
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let _ = fs::remove_file(u.dane.join("kanban.db"));
        let _ = fs::remove_file(u.jarvo_dane().join("state").join("praca.json"));
        let _ = fs::remove_dir_all(u.dane.join("profiles"));
        fs::copy(&zly, u.dane.join("kanban.db")).unwrap();
        let blad = karty_w_toku(&mut ctx, &u).unwrap_err();
        assert!(
            blad.tekst().contains("Nie można sprawdzić pracy agentów: kanban.db"),
            "{}",
            blad.tekst()
        );
    }

    #[test]
    fn test_sprzatanie_i_bezpieczenstwo() {
        let (_k, u) = nowy_uklad();
        let stara = app_z_wersja(&u, "stara", &sha('2'));
        let nowa = app_z_wersja(&u, "nowa", &sha('3'));
        zapisz(&u.program.join("current.json"), &json!({"app": nowa}).to_string());
        let proces = Proces {
            pid: 7,
            rodzic: 1,
            program: tekst_sciezki(&stara.join("jarvo").join("start.py")),
            polecenie: String::new(),
            start: None,
        };
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut log = |_t: &str| -> Result<(), BladAkt> { Ok(()) };
        let mut z = TestZ::nowe();
        z.procesy = vec![proces];
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = sprzataj(&mut ctx, &u, &mut z, &mut log, Some(&nowa), None).unwrap();
        assert!(stara.is_dir());
        assert!(wynik["w_uzyciu"][0]["procesy"][0].as_str().unwrap().contains("PID 7"));

        let konfig = u.jarvo_dane().join("konfig");
        zapisz(&konfig.join(".env"), &format!("X={}\n", tekst_sciezki(&stara)));
        zapisz(
            &konfig.join("api-key.yaml"),
            &format!("klucz: {}\n", tekst_sciezki(&stara)),
        );
        zapisz(&konfig.join("sesje.json"), &json!({"sciezka": stara}).to_string());
        let dom = u.root.join("dom");
        fs::create_dir_all(&dom).unwrap();
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), BladAkt> {
            logi.push(t.to_owned());
            Ok(())
        };
        let mut z = TestZ::nowe();
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = sprzataj(&mut ctx, &u, &mut z, &mut log, Some(&nowa), Some(&dom)).unwrap();
        assert!(stara.is_dir(), "odwołanie w konfigu chroni wersję");
        assert!(
            d.pliki_odczytane.iter().any(|p| p.ends_with("sesje.json")),
            "skaner czyta konfig"
        );
        assert!(
            !d.pliki_odczytane.iter().any(|p| p.ends_with(".env")),
            "skaner nie otwiera .env"
        );
        assert!(
            !d.pliki_odczytane.iter().any(|p| p.ends_with("api-key.yaml")),
            "skaner nie otwiera pliku o nazwie sekretu"
        );
        assert!(
            wynik["w_uzyciu"][0]["odwolanie"]
                .as_str()
                .unwrap()
                .contains("sesje.json")
        );
        assert!(logi.iter().any(|l| l.contains("stałą ścieżkę")));
        assert!(!wolno_czytac(Path::new(".env")));
        assert!(!wolno_czytac(Path::new("moj-token.txt")));
        assert!(wolno_czytac(Path::new("konfig.json")));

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
    }

    #[test]
    fn nieczytelny_plik_nie_wstrzymuje_sprzatania() {
        let (_k, u) = nowy_uklad();
        let stara = app_z_wersja(&u, "stara", &sha('2'));
        let nowa = app_z_wersja(&u, "nowa", &sha('3'));
        zapisz(&u.program.join("current.json"), &json!({"app": nowa}).to_string());
        let nieczytelny = u.jarvo_dane().join("konfig").join("cudzy.json");
        zapisz(&nieczytelny, "{}");
        let dom = u.root.join("dom");
        let mut d = TestD::nowy();
        d.nieczytelny = Some(nieczytelny.clone());
        let mut pr = || Ok(());
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), BladAkt> {
            logi.push(t.to_owned());
            Ok(())
        };
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = sprzataj(&mut ctx, &u, &mut TestZ::nowe(), &mut log, Some(&nowa), Some(&dom));
        assert!(wynik.is_ok(), "{:?}", wynik.err().map(|e| e.tekst()));
        assert!(!stara.exists());
        assert!(
            logi.iter().any(|l| l.contains(&tekst_sciezki(&nieczytelny))),
            "{logi:?}"
        );
    }

    #[test]
    fn sprzatanie_archiwow_omija_trwajace_pobieranie() {
        let (_k, u) = nowy_uklad();
        let app = app_z_wersja(&u, "nowa", &sha('3'));
        zapisz(&u.program.join("current.json"), &json!({"app": app}).to_string());
        zapisz(&crate::manifest::sciezka_locka(&app), "{}");
        let pobrane = u.cache.join("pobrane");
        let swieze = [
            pobrane.join("0123456789abcdef-a.zip.czesc"),
            pobrane.join(format!("jarvo-{}.tar.gz", sha('4'))),
        ];
        let stary = pobrane.join("0123456789abcdef-b.zip.czesc");
        let odloz_stary = || {
            zapisz(&stary, "x");
            let dawno = SystemTime::now() - Duration::from_secs(7200);
            let plik = File::options().write(true).open(&stary).unwrap();
            plik.set_modified(dawno).unwrap();
        };
        let sprzatnij = || {
            let mut d = TestD::nowy();
            d.teraz = teraz_epoch();
            let mut pr = || Ok(());
            let mut ctx = Kontekst {
                d: &mut d,
                przerwanie: &mut pr,
            };
            let mut log = |_t: &str| -> Result<(), BladAkt> { Ok(()) };
            sprzataj(&mut ctx, &u, &mut TestZ::nowe(), &mut log, Some(&app), None).unwrap();
        };
        for p in &swieze {
            zapisz(p, "x");
        }
        odloz_stary();
        sprzatnij();
        assert!(!stary.exists());
        for p in &swieze {
            assert!(p.exists(), "świeży plik usunięty: {}", p.display());
        }
        odloz_stary();
        let zamek = Zamek::new(&u.stan.join(crate::przy_uzyciu::ZAMEK), false);
        let _blokada = zamek.zajmij(&mut || Ok(())).unwrap();
        sprzatnij();
        assert!(stary.exists(), "inny proces właśnie instaluje narzędzie");
    }

    #[test]
    fn odwolanie_w_linii_ze_znakiem_rosnacym_po_zmianie_wielkosci() {
        let k = if cfg!(windows) {
            "C:/p/app/0123456789ab"
        } else {
            "/p/app/0123456789ab"
        };
        let linia = format!("{} \"{k}/bin\"", "İ".repeat(60));
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = odwolanie_do(&mut ctx, Path::new(k), &[("plik".to_owned(), 1, linia)]).unwrap();
        assert_eq!(wynik.unwrap().2, format!("{k}/bin"));
    }

    #[test]
    fn rownolegle_zapisy_dla_panelu_nie_gubia_pol() {
        let (_k, u) = nowy_uklad();
        fs::create_dir_all(u.jarvo_dane()).unwrap();
        thread::scope(|s| {
            for watek in 0..4 {
                let u = &u;
                s.spawn(move || {
                    for i in 0..10 {
                        zapisz_panel(u, &mapa(&[(&format!("p{watek}_{i}"), json!(i))]));
                    }
                });
            }
        });
        let stan = stan_panelu(&u);
        let pola = stan.as_object().unwrap().keys().filter(|k| k.starts_with('p')).count();
        assert_eq!(pola, 40);
    }

    #[test]
    fn test_sprzatanie_hermes_filtruje_checkouty() {
        let (_k, u) = nowy_uklad();
        let app = u.program.join("app");
        let hermes = u.program.join("hermes");
        let biezacy = hermes.join(&sha('4')[..12]);
        let stary = hermes.join(&sha('3')[..12]);
        let resztki = [
            hermes.join(format!("{}.new", &sha('3')[..12])),
            hermes.join(format!("{}.stary-1700000000", &sha('3')[..12])),
            hermes.join(format!("{}.usun-1700000000", &sha('3')[..12])),
        ];
        zapisz(&biezacy.join("plik"), "biezacy");
        for k in [&stary, &resztki[0], &resztki[1], &resztki[2]] {
            zapisz(&k.join("plik"), "stary");
        }
        let venv = hermes
            .join("installs")
            .join("klucz")
            .join("environments")
            .join("00000000-0000-0000-0000-000000000001")
            .join("venv");
        zapisz(&venv.join("bin").join("python"), "");
        zapisz(&hermes.join("cache").join("pobrane").join("a.bin"), "cache");
        zapisz(&hermes.join("logs").join("pm.log"), "log");
        let obce = [
            hermes.join("installs"),
            hermes.join("cache"),
            hermes.join("logs"),
            hermes.join("stary0000000"),
            hermes.join("cudzy.new"),
            hermes.join("cache.stary-1700000000"),
            hermes.join("abc.usun-1700000000"),
        ];
        for k in &obce {
            zapisz(&k.join("plik"), "obcy");
        }
        zapisz(
            &u.program.join("current.json"),
            &json!({"app": tekst_sciezki(&app), "hermes": tekst_sciezki(&biezacy)}).to_string(),
        );

        let kandydaci = do_sprzatniecia(&u);
        let mut nazwy: Vec<String> = kandydaci.iter().map(|k| nazwa_path(k)).collect();
        nazwy.sort();
        let mut oczekiwane = vec![
            sha('3')[..12].to_owned(),
            format!("{}.new", &sha('3')[..12]),
            format!("{}.stary-1700000000", &sha('3')[..12]),
            format!("{}.usun-1700000000", &sha('3')[..12]),
        ];
        oczekiwane.sort();
        assert_eq!(nazwy, oczekiwane, "{kandydaci:?}");

        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut log = |_t: &str| -> Result<(), BladAkt> { Ok(()) };
        let mut z = TestZ::nowe();
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = sprzataj(&mut ctx, &u, &mut z, &mut log, Some(&app), None).unwrap();
        assert!(!stary.exists(), "stary checkout nie został usunięty");
        for k in &resztki {
            assert!(!k.exists(), "resztka nie została usunięta: {}", tekst_sciezki(k));
        }
        assert!(biezacy.join("plik").is_file(), "usunięto bieżący checkout");
        assert!(
            venv.join("bin").join("python").is_file(),
            "usunięto aktywne środowisko pm"
        );
        for k in &obce {
            assert!(k.join("plik").is_file(), "usunięto obcy {}", tekst_sciezki(k));
        }
        assert_eq!(wynik["bledy"], json!([]));
        assert_eq!(wynik["usuniete"].as_array().unwrap().len(), 4, "{wynik}");
    }

    #[test]
    fn test_sprzatanie_hermes_stary_uklad_chroni_pm() {
        let (_k, u) = nowy_uklad();
        let app = u.program.join("app");
        let hermes = u.program.join("hermes");
        let biezacy = hermes.join(&sha('a')[..12]);
        let stary = hermes.join(&sha('b')[..12]);
        zapisz(&biezacy.join("plik"), "biezacy");
        zapisz(&stary.join("plik"), "stary");
        let pm = hermes.join("installs").join("klucz");
        let venv = pm
            .join("environments")
            .join("00000000-0000-0000-0000-000000000001")
            .join("venv");
        let python = venv.join("bin").join("python");
        zapisz(&python, "");
        zapisz(&hermes.join("cache").join("pobrane").join("a.bin"), "cache");
        zapisz(&hermes.join("logs").join("pm.log"), "log");
        // Stary układ current.json: jest checkout Hermesa, bez pól hermes_python i hermes_pm.
        zapisz(
            &u.program.join("current.json"),
            &json!({"app": tekst_sciezki(&app), "hermes": tekst_sciezki(&biezacy)}).to_string(),
        );
        let current = wczytaj_json(&u.program.join("current.json"));
        assert!(current.get("hermes_python").is_none());
        assert!(current.get("hermes_pm").is_none());
        let kandydaci = do_sprzatniecia(&u);
        assert_eq!(
            kandydaci,
            vec![stary.clone()],
            "do sprzątania trafiło coś poza starym checkoutem: {kandydaci:?}"
        );
        let mut d = TestD::nowy();
        let mut pr = || Ok(());
        let mut log = |_t: &str| -> Result<(), BladAkt> { Ok(()) };
        let mut z = TestZ::nowe();
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let wynik = sprzataj(&mut ctx, &u, &mut z, &mut log, Some(&app), None).unwrap();
        assert!(!stary.exists(), "stary checkout nie został usunięty");
        assert!(biezacy.join("plik").is_file(), "bieżący checkout zniknął");
        assert!(python.is_file(), "aktywne środowisko pm zniknęło");
        assert!(hermes.join("cache").join("pobrane").join("a.bin").is_file());
        assert!(hermes.join("logs").join("pm.log").is_file());
        assert_eq!(wynik["bledy"], json!([]));
        assert_eq!(wynik["usuniete"], json!([tekst_sciezki(&stary)]));
    }

    #[test]
    fn test_aktualizacja_pelna_i_panel() {
        let (_k, u) = nowy_uklad();
        let stara = app_z_wersja(&u, "stara", &sha('4'));
        zapisz(
            &u.program.join("current.json"),
            &json!({"app": stara, "wersja": "stara"}).to_string(),
        );
        let source = app_z_wersja(&u, "zrodlo", &sha('5'));
        let env = mapa(&[(FAKE, json!(tekst_sciezki(&source)))]);
        let mut d = TestD::nowy();
        d.ten_sam = true;
        d.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d.stan_serwisu = Some(json!({"active": true}));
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
        let log = Box::new(move |t: &str| -> Result<(), BladAkt> {
            logi2.borrow_mut().push(t.to_owned());
            Ok(())
        });
        let magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let mag_box: MagazynBox = Box::new(move |u| magazyn(u));
        let opcje = OpcjePrzebiegu {
            ref_jawny: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let mut p = przebieg_nowy(&mut d, u.clone(), log, Some(mag_box), opcje).unwrap();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let kod = bezpiecznie(&mut p, &mut ctx, &mut ot, &mut z).unwrap();
        let raport = Value::Object(p.wynik.clone());
        assert_eq!(kod, 0, "{raport}");
        assert_eq!(raport["wynik"], json!("zaktualizowano"));
        assert_eq!(raport["wersja_po"], json!(&sha('5')[..12]));
        assert!(nowa.join("jarvo").join("start.py").is_file());
        assert_eq!(stan_panelu(&u)["state"], json!("done"));
        let log = logi.borrow().join("\n");
        assert!(log.contains("[Instalator wersji"));
        assert!(log.contains("[Diagnoza nowej wersji]"));
        assert!(log.contains("Gotowe: Jarvo"));
        let s = stan(&u);
        assert_eq!(s["wynik"], json!("zaktualizowano"));
        assert_eq!(s["wersja"], json!(&sha('5')[..12]));
        assert_eq!(s["poprzednia"], json!(&sha('4')[..12]));

        let (_k2, u2) = nowy_uklad();
        let nowa2 = app_z_wersja(&u2, "nowa", &sha('6'));
        zapisz(
            &u2.program.join("current.json"),
            &json!({"app": nowa2, "wersja": &sha('6')[..12]}).to_string(),
        );
        zapisz_panel(
            &u2,
            &mapa(&[("state", json!("failed")), ("error", json!("stary błąd"))]),
        );
        zapisz(
            &u2.stan.join(STAN),
            &format!(
                "{{\"wynik\": \"blad\", \"wersja\": \"{}\", \"opis\": \"stara\"}}\n",
                &sha('4')[..12]
            ),
        );
        let source2 = app_z_wersja(&u2, "zrodlo", &sha('6'));
        let mut ot2 = {
            let mut o = TestO::nowe();
            o.env = mapa(&[(FAKE, json!(tekst_sciezki(&source2)))]);
            o
        };
        let mut d2 = TestD::nowy();
        let mut pr2 = || Ok(());
        let mut ctx2 = Kontekst {
            d: &mut d2,
            przerwanie: &mut pr2,
        };
        let mut mag = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let panel = sprawdz_dla_panelu(&mut ctx2, &u2, &mut ot2, &mut mag).unwrap();
        assert_eq!(panel["state"], json!("idle"));
        assert_eq!(panel["behind"], json!(0));
        assert_eq!(panel["error"], Value::Null);
        let s2 = stan(&u2);
        assert_eq!(s2["wynik"], json!("aktualne"));
        assert_eq!(s2["wersja"], json!(&sha('6')[..12]));
        assert_eq!(s2["poprzednia"], json!(&sha('4')[..12]));

        let (_k3, u3) = nowy_uklad();
        let stara3 = app_z_wersja(&u3, "stara", &sha('7'));
        zapisz(
            &u3.program.join("current.json"),
            &json!({"app": stara3, "wersja": "stara"}).to_string(),
        );
        zapisz_panel(&u3, &mapa(&[("state", json!("failed"))]));
        let source3 = app_z_wersja(&u3, "zrodlo", &sha('8'));
        let mut ot3 = TestO::nowe();
        ot3.env = mapa(&[(FAKE, json!(tekst_sciezki(&source3)))]);
        let mut d3 = TestD::nowy();
        let mut pr3 = || Ok(());
        let mut ctx3 = Kontekst {
            d: &mut d3,
            przerwanie: &mut pr3,
        };
        let mut mag3 = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let panel3 = sprawdz_dla_panelu(&mut ctx3, &u3, &mut ot3, &mut mag3).unwrap();
        assert_eq!(panel3["state"], json!("failed"));
        assert_eq!(panel3["behind"], json!(1));
    }

    /// 24.12 17:04: `jarvo update` mówiło „nic do zrobienia”, gdy zmieniła się tylko prywatna nakładka.
    #[test]
    fn sama_nowa_nakladka_tez_sie_instaluje() {
        let (_k, u) = nowy_uklad();
        let kod = u.program.join("app").join(&sha('6')[..12]);
        zapisz(&kod.join("jarvo").join("start.py"), "# start\n");
        zapisz(&kod.join(PLIK_WERSJI), &sha('6'));
        let current = u.program.join("current.json");
        zapisz(&current, &json!({"app": kod, "wersja": &sha('6')[..12]}).to_string());
        let zrodlo = app_z_wersja(&u, "zrodlo", &sha('6'));
        let n = u.nakladka_domyslna();
        fs::create_dir_all(&n).unwrap();
        for argumenty in [
            &["init", "-q"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "Nowy dostawca",
            ],
        ] {
            let mut git = std::process::Command::new("git");
            assert!(git.arg("-C").arg(&n).args(argumenty).status().unwrap().success());
        }
        zapisz(
            &u.build.join("BUILD.json"),
            &json!({"nakladka": {"sciezka": n, "commit": ""}}).to_string(),
        );
        let env = mapa(&[
            (FAKE, json!(tekst_sciezki(&zrodlo))),
            ("PATH", json!(std::env::var("PATH").unwrap())),
        ]);
        let mut d = TestD::nowy();
        d.ten_sam = true;
        d.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d.stan_serwisu = Some(json!({"active": true}));
        let mut ot = TestO::nowe();
        ot.env = env;
        let mut z = TestZ::nowe();
        z.przelacz = Some((current, kod));
        let doctor_ok = json!({"wyniki": [{"nazwa": "python", "stan": "ok"}]}).to_string();
        z.przechwyc.push_back(Ok((0, doctor_ok.clone())));
        z.przechwyc.push_back(Ok((0, doctor_ok)));
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d,
            przerwanie: &mut pr,
        };
        let mut mag = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let panel = sprawdz_dla_panelu(&mut ctx, &u, &mut ot, &mut mag).unwrap();
        assert_eq!(
            (&panel["behind"], &panel["commits"][0]["subject"]),
            (&json!(1), &json!("Nowy dostawca"))
        );
        let opcje = OpcjePrzebiegu {
            ref_jawny: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let mag_box: MagazynBox = Box::new(|_u| Ok(None));
        let mut p = przebieg_nowy(ctx.d, u.clone(), Box::new(|_| Ok(())), Some(mag_box), opcje).unwrap();
        let kod = bezpiecznie(&mut p, &mut ctx, &mut ot, &mut z).unwrap();
        assert_eq!(kod, 0, "{}", Value::Object(p.wynik.clone()));
        assert_eq!(p.wynik["wynik"], json!("zaktualizowano"));
        assert_eq!(
            stan(&u)["opis"],
            json!(format!("Gotowe: Jarvo {} z nową prywatną nakładką.", &sha('6')[..12]))
        );
        assert!(z.strumien_wywolania.iter().any(|w| w.contains(&"instaluj".to_owned())));
    }

    #[test]
    fn test_przerwanie_i_slad() {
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
        przebieg_slad(&p, &e);
        let tekst = fs::read_to_string(u.logi.join(LOG)).unwrap();
        assert!(tekst.contains("Traceback (most recent call last):"));
        assert!(tekst.contains("ValueError: zly <ukryty>"));
        assert!(!tekst.contains("sekret123"));
        przebieg_slad(&p, &BladAkt::akt("zly blad"));
        let tekst = fs::read_to_string(u.logi.join(LOG)).unwrap();
        assert!(tekst.contains("BladAktualizacji: zly blad"));

        let (_k2, u2) = nowy_uklad();
        let stara = app_z_wersja(&u2, "stara", &sha('9'));
        zapisz(
            &u2.program.join("current.json"),
            &json!({"app": stara, "wersja": "stara"}).to_string(),
        );
        let source = app_z_wersja(&u2, "zrodlo", &sha('a'));
        let mut d2 = TestD::nowy();
        d2.ten_sam = true;
        d2.stan_autostartu = mapa(&[("wlaczony", json!(true)), ("nasz", json!(true))]);
        d2.stan_serwisu = Some(json!({"active": true}));
        let mut ot = TestO::nowe();
        ot.env = mapa(&[(FAKE, json!(tekst_sciezki(&source)))]);
        let mut z = TestZ::nowe();
        z.przechwyc.push_back(Ok((
            0,
            json!({"wyniki": [{"nazwa": "python", "stan": "ok"}]}).to_string(),
        )));
        z.strumien.push_back(Err(BladAkt::Przerwanie));
        let magazyn = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let mag_box: MagazynBox = Box::new(move |u| magazyn(u));
        let opcje = OpcjePrzebiegu {
            ref_jawny: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let mut p2 = przebieg_nowy(&mut d2, u2.clone(), Box::new(|_t: &str| Ok(())), Some(mag_box), opcje).unwrap();
        let mut pr = || Ok(());
        let mut ctx = Kontekst {
            d: &mut d2,
            przerwanie: &mut pr,
        };
        let wynik = bezpiecznie(&mut p2, &mut ctx, &mut ot, &mut z);
        assert!(matches!(wynik, Err(BladAkt::Przerwanie)));
        assert_eq!(stan_panelu(&u2)["state"], json!("failed"));
        assert_eq!(stan_panelu(&u2)["error"], json!("aktualizację przerwano (Ctrl+C)"));

        let (_k3, u3) = nowy_uklad();
        let stara3 = app_z_wersja(&u3, "stara", &sha('b'));
        zapisz(&u3.program.join("current.json"), &json!({"app": stara3}).to_string());
        let source3 = app_z_wersja(&u3, "zrodlo", &sha('c'));
        let _blokada = Zamek::new(&zamek_sciezka(&u3), false).zajmij(&mut || Ok(())).unwrap();
        let mut d3 = TestD::nowy();
        d3.ten_sam = true;
        let mut ot3 = TestO::nowe();
        ot3.env = mapa(&[(FAKE, json!(tekst_sciezki(&source3)))]);
        let mut z3 = TestZ::nowe();
        let mut pr3 = || Ok(());
        let mut ctx3 = Kontekst {
            d: &mut d3,
            przerwanie: &mut pr3,
        };
        let opcje3 = OpcjeAktualizacji {
            r#ref: None,
            tylko_sprawdz: false,
            mimo_kart: true,
            po_kartach: false,
        };
        let magazyn3 = |_u: &Uklad| -> Result<Option<String>, BladAkt> { Ok(None) };
        let mag_box3: MagazynBox = Box::new(move |u| magazyn3(u));
        let (kod, raport) = aktualizuj(
            &mut ctx3,
            &u3,
            &mut ot3,
            &mut z3,
            &opcje3,
            Box::new(|_t: &str| Ok(())),
            Some(mag_box3),
        )
        .unwrap();
        assert_eq!(kod, 1);
        assert_eq!(raport["wynik"], json!("trwa"));
    }
}
