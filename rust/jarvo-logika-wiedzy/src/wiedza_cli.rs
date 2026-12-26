//! Skarbiec i rutyny natywnie: `jarvo wiedza`, `jarvo rutyny` (docs/NATYWNIE.md, etap E7: K02, K03, K07, K08, H06,
//! decyzja I36). Logika bez Pythona: ścieżki skarbca i profilu, kompilacja i klucze osobnym procesem, lint, indeks,
//! status, sprawdzenia K08 (skarbiec, FTS5, git, długie ścieżki, kompilacja, lint, wektory, brama, rutyny), przełącznik
//! rutyn przez cron Hermesa i wdrożenie floty. Wywołania modułów `jarvo.instalator`, `jarvo.flota`, `jarvo.nadzorca`
//! oraz `wiedza/wiedza.py` i `jarvo skrypt briefy` idą przez trait `Operacje`; wiązanie PyO3 woła prawdziwych sąsiadów, a testy
//! rdzenia podstawiają prostą implementację.

use jarvo_fundament::wspolne::czas_epoch;
pub use jarvo_logika_instalacji::hermes::Wynik;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json,
};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::{LINUX, Uklad, WINDOWS};
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::wzor_py;

pub const PROFIL: &str = "jarvo";
pub(crate) const RUTYNY: [&str; 4] = [
    "jarvo-patrol",
    "jarvo-daily-brief",
    "jarvo-weekly-review",
    "jarvo-knowledge-freshness",
];
pub const POWOD_MOZGU: &str = "mózg podłączony";
pub(crate) const SKRYPT_MOZGU: &str = "import importlib.util, json, sys\n\
s = importlib.util.spec_from_file_location('jarvo_hq_aplikacja', sys.argv[1])\n\
m = importlib.util.module_from_spec(s)\n\
s.loader.exec_module(m)\n\
print(json.dumps(m.stan_modelu(sys.argv[2])))\n";
pub(crate) const WZOR_ID_RUTYNY: &str = r#"^\s*-\s*id:\s*["']?([A-Za-z0-9_.-]+)"#;
pub(crate) const WZOR_SEKRETU_W_TEKSCIE: &str = r"\d{5,16}:[A-Za-z0-9_-]{30,64}";
pub(crate) const KOMPILACJA_STARA_S: i64 = 26 * 3600;
pub(crate) const SCIEZKA_KORZENIA_MAKS: usize = 100;
pub(crate) const CZAS_HERMESA: f64 = 120.0;

/// Wywołanie programu zwracające samo stdout.
pub(crate) type UruchomProsty<'a, E> = dyn Fn(&[String]) -> Result<String, E> + 'a;
/// Wywołanie programu zwracające kod wyjścia.
pub(crate) type UruchomKod<'a, E> = dyn Fn(&[String], &Value, Option<&Path>) -> Result<i32, E> + 'a;
/// Wywołanie programu zwracające pełny wynik.
pub(crate) type UruchomWynik<'a, E> = dyn Fn(&[String], &Value, Option<&Path>) -> Result<Wynik, E> + Sync + 'a;
/// Odczyt wartości z rejestru długich ścieżek.
pub(crate) type RejestrDlugi<'a, E> = dyn Fn() -> Result<Option<i64>, E> + 'a;
/// Sprawdzenie przerwania (sygnał użytkownika).
pub(crate) type Przerwanie<'a, E> = dyn Fn() -> Result<(), E> + Sync + 'a;

/// Zmiana stanu rutyn zlecona przez `jarvo rutyny on|off`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZmianaRutyn<'a> {
    pub wlacz: bool,
    pub powod: &'a str,
    pub reczne: bool,
}

/// Argumenty polecenia `jarvo wiedza kompiluj`.
#[derive(Debug, Clone)]
pub struct ArgumentyKompiluj {
    pub na_sucho: bool,
    pub limit: i64,
    pub json: bool,
    pub skarbiec: String,
}

/// Argumenty polecenia `jarvo wiedza klucze`.
#[derive(Debug, Clone)]
pub struct ArgumentyKlucze {
    pub limit: i64,
    pub watki: i64,
}

/// Argumenty polecenia `jarvo wiedza lint`.
#[derive(Debug, Clone)]
pub struct ArgumentyLint {
    pub json: bool,
    pub strict: bool,
}

/// Argumenty polecenia `jarvo wiedza indeksuj`.
#[derive(Debug, Clone)]
pub struct ArgumentyIndeksuj {
    pub pelny: bool,
}

/// Argumenty polecenia `jarvo wiedza status` i `doctor`.
#[derive(Debug, Clone)]
pub struct ArgumentyStatus {
    pub json: bool,
}

/// Argumenty poleceń `jarvo wiedza archiwizuj|przenies|streszczenie|napraw-huby|pamiec`.
#[derive(Debug, Clone)]
pub struct ArgumentyPorzadki {
    pub polecenie: String,
    pub sciezki: Vec<String>,
    pub powod: String,
    pub zastapiona_przez: String,
    pub sciezka: String,
    pub folder: String,
    pub hub: String,
    pub plik: Option<String>,
    pub tekst: Option<String>,
}

/// Argumenty polecenia `jarvo rutyny`.
#[derive(Debug, Clone)]
pub struct ArgumentyRutyny {
    pub akcja: String,
    pub json: bool,
}

/// Błąd wywołania zwrotnego albo błąd rdzenia.
pub trait BladOperacji: From<Blad> + Send {
    /// `str(e)`, gdy to `OSError` albo `subprocess.SubprocessError`.
    fn oserror(&self) -> Option<String>;
    /// Komunikat, gdy to `RuntimeError`.
    fn runtime(&self) -> Option<String>;
    /// Błąd połykany w `mozg_podlaczony` (`OSError`, `SubprocessError`, `ValueError`, `IndexError`, `AttributeError`).
    fn ignorowany_mozgu(&self) -> bool;
    /// `subprocess.TimeoutExpired` z danymi jak `subprocess.run`: polecenie, limit i częściowe wyjście.
    fn timeout(argv: &[String], czas: f64, stdout: Option<&[u8]>, stderr: Option<&[u8]>) -> Self;
}

impl BladOperacji for Blad {
    fn oserror(&self) -> Option<String> {
        match self {
            Blad::System { .. } => Some(self.to_string()),
            Blad::Komunikat {
                rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            } => Some(self.to_string()),
            _ => None,
        }
    }

    fn runtime(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakDomu,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }

    fn ignorowany_mozgu(&self) -> bool {
        self.oserror().is_some()
            || matches!(
                self,
                Blad::Komunikat {
                    rodzaj: Rodzaj::ZlaWartosc | Rodzaj::ZlyTyp | Rodzaj::BrakAtrybutu | Rodzaj::BrakKlucza,
                    ..
                }
            )
    }

    fn timeout(argv: &[String], czas: f64, _stdout: Option<&[u8]>, _stderr: Option<&[u8]>) -> Self {
        let lista = format!(
            "[{}]",
            argv.iter()
                .map(|x| system::repr_napisu(x))
                .collect::<Vec<_>>()
                .join(", ")
        );
        Blad::komunikat(
            Rodzaj::System,
            format!("Command '{lista}' timed out after {} seconds", repr_float(czas)),
        )
    }
}

/// Zależności zewnętrzne modułu: instalator, flota, nadzorca, biblioteka wiedzy, procesy i wypisywanie.
pub trait Operacje<E: BladOperacji> {
    type Otoczenie;
    type KlientNadzorcy;
    type Skarbiec;
    type Indeks;
    type Klient;
    type Blokada;

    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), E>;
    fn python_wykonywalny(&mut self) -> Result<String, E>;
    fn stdout_isatty(&mut self) -> Result<bool, E>;
    fn uzytkownik_systemu(&mut self) -> Result<String, E>;
    fn env_otoczenia(&mut self, ot: &Self::Otoczenie) -> Result<Value, E>;
    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, E>;
    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, E>;
    fn stan_serwisu(&mut self, u: &Uklad, ot: &Self::Otoczenie) -> Result<(Option<Value>, String), E>;
    fn usluga_nadzorcy(&mut self, stan: Option<&Value>, nazwa: &str) -> Result<Value, E>;
    fn jest_lekka(&mut self, u: &Uklad) -> Result<bool, E>;
    fn program_bezwzgledny(&mut self, ot: &Self::Otoczenie, nazwa: &str) -> Result<Option<String>, E>;
    fn systemowy(&mut self, nazwa: &str) -> Result<Option<String>, E>;
    fn uruchom_instalatora(&mut self, argv: &[String]) -> Result<Wynik, E>;
    fn flota_zainstaluj(&mut self, u: &Uklad, ot: &Self::Otoczenie, env: &Value) -> Result<Value, E>;
    fn flota_uslugi_do_restartu(&mut self, ot: &Self::Otoczenie, wynik: &Value) -> Result<Vec<String>, E>;
    fn flota_potwierdz_restart_panelu(&mut self, ot: &Self::Otoczenie, u: &Uklad, odcisk: &str) -> Result<bool, E>;
    fn nadzorca_klient(&mut self, ot: &Self::Otoczenie, u: &Uklad) -> Result<Self::KlientNadzorcy, E>;
    fn nadzorca_restart(&mut self, klient: &mut Self::KlientNadzorcy, nazwa: &str) -> Result<(), E>;

    fn wczytaj_wiedze(&mut self, app: &Path) -> Result<(), E>;
    fn pora_kompilacji(&mut self, skarbiec: &Path, stan: &Path, teraz: f64) -> Result<bool, E>;
    fn znacznik_blokady(&mut self, stan: &Path) -> Result<Option<Value>, E>;
    fn max_sciezki(&mut self) -> Result<usize, E>;
    fn poza_wyszukiwaniem(&mut self) -> Result<Vec<String>, E>;
    fn nowy_skarbiec(&mut self, katalog: &Path, stan: &Path) -> Result<Self::Skarbiec, E>;
    fn nowy_indeks(&mut self, sk: &Self::Skarbiec) -> Result<Self::Indeks, E>;
    fn zamknij_indeks(&mut self, ix: &mut Self::Indeks) -> Result<(), E>;
    fn odswiez(&mut self, ix: &mut Self::Indeks) -> Result<Value, E>;
    fn odswiez_pelny(&mut self, ix: &mut Self::Indeks, pelny: bool) -> Result<Value, E>;
    fn porzadkuj_fts(&mut self, ix: &mut Self::Indeks) -> Result<(), E>;
    fn lint(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, E>;
    fn zbuduj_index(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, E>;
    fn odswiez_listy_hubow(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, E>;
    fn status(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, E>;
    fn blokada(&mut self, stan: &Path, czekaj_s: f64) -> Result<Self::Blokada, E>;
    fn blokada_wez(&mut self, b: &mut Self::Blokada) -> Result<bool, E>;
    fn blokada_powod(&mut self, b: &Self::Blokada) -> Result<String, E>;
    fn blokada_zwolnij(&mut self, b: &mut Self::Blokada) -> Result<(), E>;
    fn nowy_klient(&mut self, stan: &Path, czas_s: Option<f64>) -> Result<Self::Klient, E>;
    fn klient_dostepny(&mut self, k: &Self::Klient) -> Result<bool, E>;
    fn klient_zdrowie(&mut self, k: &Self::Klient) -> Result<Option<Value>, E>;
    fn klient_blad(&mut self, k: &Self::Klient) -> Result<String, E>;
    fn klient_model(&mut self, k: &Self::Klient) -> Result<String, E>;
    fn odswiez_wektory(&mut self, ix: &mut Self::Indeks, stan: &Path) -> Result<Value, E>;
    fn opis_wektorow(&mut self, w: &Value) -> Result<String, E>;
    fn wiedza_main(&mut self, argv: &[String]) -> Result<i32, E>;
    fn skarbiec_root(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, E>;
    fn skarbiec_stan(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, E>;
    fn synchronizuj_briefy(
        &mut self,
        plik: &Path,
        znacznik: &(String, i64),
        skarbiec: &Path,
        output: &Path,
    ) -> Result<Vec<String>, E>;
}

/// Wspólny wynik sprawdzenia: nazwa, stan (ok|uwaga|blad), opis i rada.
pub(crate) fn wynik(nazwa: &str, stan: &str, opis: impl Into<String>, rada: impl Into<String>) -> Value {
    let mut m = Map::new();
    m.insert("nazwa".into(), Value::String(nazwa.to_owned()));
    m.insert("stan".into(), Value::String(stan.to_owned()));
    m.insert("opis".into(), Value::String(opis.into()));
    m.insert("rada".into(), Value::String(rada.into()));
    Value::Object(m)
}

fn pobierz<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole_str(v: &Value, klucz: &str) -> Result<String, Blad> {
    Ok(tekst_pythona(pole(v, klucz)?))
}

fn lista<'a>(v: &'a Value, klucz: &str) -> Result<&'a Vec<Value>, Blad> {
    match pole(v, klucz)? {
        Value::Array(a) => Ok(a),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn get_prawda<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(klucz).filter(|x| prawdziwa(x)),
        _ => None,
    }
}

fn get_or_empty(v: &Value, klucz: &str) -> String {
    match v {
        Value::Object(m) => {
            m.get(klucz).map_or_else(
                String::new,
                |x| if prawdziwa(x) { tekst_pythona(x) } else { String::new() },
            )
        }
        _ => String::new(),
    }
}

fn get_lub<'a>(v: &'a Value, klucz: &str, domyslna: &'a Value) -> &'a Value {
    match v {
        Value::Object(m) => m.get(klucz).unwrap_or(domyslna),
        _ => domyslna,
    }
}

fn usun_z_env(env: &mut Value, klucz: &str) {
    if let Value::Object(mapa) = env {
        mapa.remove(klucz);
    }
}

fn ustaw_w_env(env: &mut Value, klucz: &str, wartosc: &str) {
    if let Value::Object(mapa) = env {
        mapa.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
    }
}

pub fn skarbiec(u: &Uklad) -> PathBuf {
    zlacz(&u.jarvo_dane(), "knowledge")
}

pub fn stan_skarbca(u: &Uklad) -> PathBuf {
    zlacz(&u.jarvo_dane(), "state")
}

pub(crate) fn konfig(u: &Uklad) -> PathBuf {
    zlacz(&u.jarvo_dane(), "konfig")
}

pub fn profil(u: &Uklad) -> PathBuf {
    zlacz_wiele(&u.dane, &["profiles", PROFIL])
}

pub(crate) fn instalator_rada() -> &'static str {
    "Zainstaluj Jarvo jednym poleceniem (README, „Instalacja”); w kopii repo: python3 jarvo/start.py instaluj. Inny katalog: ustaw JARVO_ROOT."
}

pub fn checkout(u: &Uklad) -> Option<PathBuf> {
    let biez = jarvo_logika_instalacji::srodowisko::biezace(u);
    match biez.get("hermes") {
        Some(Value::String(s)) if !s.is_empty() => Some(system::pathlib(OsStr::new(s))),
        Some(v) if prawdziwa(v) => Some(system::pathlib(OsStr::new(&tekst_pythona(v)))),
        _ => None,
    }
}

pub(crate) fn python_hermesa<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<Option<PathBuf>, E> {
    let Some(c) = checkout(u) else {
        return Ok(None);
    };
    let p = op.hermes_python(&c)?;
    Ok(p.is_file().then_some(p))
}

fn srodowisko_env(u: &Uklad, env: &Value) -> Result<Value, Blad> {
    jarvo_logika_instalacji::srodowisko::srodowisko(u, env, None, None, None)
}

/// Środowisko procesu wiedzy z modelem (kompilacja i klucze): środowisko Jarva bez
/// `HERMES_YOLO_MODE`, z `HERMES_HOME` profilu, `HERMES_SRC`, UTF-8 i profilem zadania.
pub fn srodowisko_z_modelem(u: &Uklad, env: &Value) -> Result<Value, Blad> {
    let mut e = srodowisko_env(u, env)?;
    usun_z_env(&mut e, "HERMES_YOLO_MODE");
    if profil(u).is_dir() {
        ustaw_w_env(&mut e, "HERMES_HOME", &tekst_sciezki(&profil(u)));
    }
    if let Some(c) = checkout(u) {
        ustaw_w_env(&mut e, "HERMES_SRC", &tekst_sciezki(&c));
    }
    ustaw_w_env(&mut e, "PYTHONUTF8", "1");
    ustaw_w_env(&mut e, "PYTHONIOENCODING", "utf-8");
    ustaw_w_env(&mut e, "JARVO_WIEDZA_PROFIL", PROFIL);
    Ok(e)
}

pub(crate) fn archiwizuj_briefy<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<Vec<String>, E> {
    let plik = zlacz_wiele(&profil(u), &["scripts", "briefy.py"]);
    if !(plik.is_file() && skarbiec(u).is_dir()) {
        return Ok(Vec::new());
    }
    let resolved = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.clone());
    let meta = fs::metadata(&plik).map_err(|e| Blad::systemu(e, &plik))?;
    let zmodyfikowany = meta.modified().map_err(|e| Blad::systemu(e, &plik))?;
    let mtime_ns = match zmodyfikowany.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
    };
    let znacznik = (tekst_sciezki(&resolved), mtime_ns);
    let output = zlacz_wiele(&profil(u), &["cron", "output"]);
    op.synchronizuj_briefy(&plik, &znacznik, &skarbiec(u), &output)
}

pub(crate) fn szkice(u: &Uklad) -> usize {
    let kat = zlacz(&skarbiec(u), "skrzynka");
    let Ok(wpisy) = fs::read_dir(&kat) else {
        return 0;
    };
    wpisy
        .flatten()
        .filter(|w| w.file_type().is_ok_and(|t| t.is_file()) && w.file_name().to_string_lossy().ends_with(".md"))
        .count()
}

pub(crate) fn zainstalowane(u: &Uklad) -> bool {
    jarvo_logika_instalacji::srodowisko::biezace(u)
        .get("app")
        .is_some_and(prawdziwa)
}

pub(crate) fn brak_instalacji<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<i32, E> {
    op.wypisz(
        &format!(
            "Jarvo nie jest zainstalowane w {}.\n{}",
            tekst_sciezki(&u.root),
            instalator_rada()
        ),
        true,
        false,
    )?;
    Ok(1)
}

pub(crate) fn proces_z_modelem<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    zadanie: &str,
    argumenty: &[String],
    op: &mut O,
) -> Result<(Vec<String>, Value, Option<PathBuf>), E> {
    let app = op.katalog_aplikacji(u)?;
    let python = match python_hermesa(u, op)? {
        Some(p) => p,
        None => PathBuf::from(op.python_wykonywalny()?),
    };
    let argv = jarvo_logika_instalacji::wywolania::wiedza_z_modelem(
        &python,
        &app,
        zadanie,
        &skarbiec(u),
        &stan_skarbca(u),
        argumenty,
    );
    let e = srodowisko_z_modelem(u, env)?;
    let cwd = checkout(u).filter(|c| c.is_dir());
    Ok((argv, e, cwd))
}

pub(crate) fn polecenie_kompilacji<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    argumenty: &[String],
    op: &mut O,
) -> Result<(Vec<String>, Value, Option<PathBuf>), E> {
    let mut wszystkie = vec!["--profil".to_owned(), PROFIL.to_owned()];
    wszystkie.extend(argumenty.iter().cloned());
    proces_z_modelem(u, env, "kompilacja", &wszystkie, op)
}

pub(crate) fn pora_kompilacji<E: BladOperacji, O: Operacje<E>>(u: &Uklad, teraz: Option<f64>, op: &mut O) -> Result<bool, E> {
    if !(skarbiec(u).is_dir() && profil(u).is_dir() && zainstalowane(u) && python_hermesa(u, op)?.is_some()) {
        return Ok(false);
    }
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    op.pora_kompilacji(&skarbiec(u), &stan_skarbca(u), teraz.unwrap_or_else(czas_epoch))
}

pub fn opis_kompilacji(u: &Uklad, kod: i64) -> String {
    if kod == 1 {
        return "skarbiec zajęty (inny przebieg albo zasiew), następna próba za minutę".to_owned();
    }
    if kod != 0 {
        return format!("nieudana (kod {kod}); szczegóły: jarvo wiedza kompiluj");
    }
    let dane = wczytaj_json(&zlacz(&stan_skarbca(u), "wiedza-kompilacja.json"));
    let raport = match dane.get("raport") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let raport = if raport.is_object() {
        raport
    } else {
        Value::Object(Map::new())
    };
    let zero = Value::Number(0.into());
    let mut tekst = format!(
        "{} szkiców → {} nowych, {} aktualizacji, {} sprzecznych, {} odrzuconych, {} błędów",
        tekst_pythona(get_lub(&raport, "szkice", &zero)),
        tekst_pythona(get_lub(&raport, "nowe", &zero)),
        tekst_pythona(get_lub(&raport, "aktualizacje", &zero)),
        tekst_pythona(get_lub(&raport, "sprzeczne", &zero)),
        tekst_pythona(get_lub(&raport, "odrzucone", &zero)),
        tekst_pythona(get_lub(&raport, "bledy", &zero)),
    );
    if let Some(przerwana) = get_prawda(&raport, "przerwana") {
        tekst.push_str(&format!("; przerwana: {}", tekst_pythona(przerwana)));
    }
    tekst
}

fn command_z_env(argv: &[String], env: &Value, cwd: Option<&Path>) -> Result<Command, Blad> {
    let program = argv
        .first()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"))?;
    let mut cmd = Command::new(program);
    cmd.args(&argv[1..]);
    cmd.env_clear();
    match env {
        Value::Object(mapa) => {
            for (k, v) in mapa {
                cmd.env(k, tekst_pythona(v));
            }
        }
        Value::Null => {}
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    }
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    Ok(cmd)
}

pub(crate) fn uruchom_na_pierwszym_planie<E: BladOperacji>(
    argv: &[String],
    env: &Value,
    cwd: Option<&Path>,
    _ma_tty: bool,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<i32, E> {
    let mut cmd = command_z_env(argv, env, cwd)?;
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let flagi = if _ma_tty { 0 } else { 0x0800_0000 };
        cmd.creation_flags(flagi);
    }
    let program = argv
        .first()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"))?;
    let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(program)))?;
    loop {
        if let Err(e) = przerwanie() {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Err(e);
        }
        match dziecko.try_wait() {
            Ok(Some(status)) => return Ok(proces::kod(status)),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Err(Blad::systemu(e, Path::new(program)).into());
            }
        }
    }
}

struct ProcesHermesa {
    dziecko: std::process::Child,
    #[cfg(windows)]
    zadanie: std::os::windows::io::OwnedHandle,
}

impl ProcesHermesa {
    fn zatrzymaj(&mut self) {
        #[cfg(unix)]
        {
            // SAFETY: proces uruchomiony z process_group(0) jest liderem własnej grupy.
            unsafe {
                libc::killpg(self.dziecko.id() as libc::pid_t, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: posiadamy otwarty uchwyt zadania naszego procesu.
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(self.zadanie.as_raw_handle(), 1);
            }
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
    }
}

#[cfg(unix)]
fn przygotuj_drzewo(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(windows)]
fn przygotuj_drzewo(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
}

#[cfg(unix)]
fn nowy_proces(dziecko: std::process::Child, _program: &str) -> Result<ProcesHermesa, Blad> {
    Ok(ProcesHermesa { dziecko })
}

#[cfg(windows)]
fn nowy_proces(dziecko: std::process::Child, program: &str) -> Result<ProcesHermesa, Blad> {
    match jarvo_fundament::system::windows::uruchom_w_zadaniu(&dziecko) {
        Ok(zadanie) => Ok(ProcesHermesa { dziecko, zadanie }),
        Err(e) => {
            let mut dziecko = dziecko;
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            Err(Blad::systemu(e, Path::new(program)))
        }
    }
}

fn czytaj_potok(mut strumien: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut dane = Vec::new();
        let _ = strumien.read_to_end(&mut dane);
        dane
    })
}

fn uruchom_hermesa_z_limitem<E: BladOperacji>(
    argv: &[String],
    env: &Value,
    cwd: Option<&Path>,
    limit: Duration,
    czas: f64,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Wynik, E> {
    let mut cmd = command_z_env(argv, env, cwd)?;
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    przygotuj_drzewo(&mut cmd);
    let program = argv.first().map(String::as_str).unwrap_or("");
    let dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(program)))?;
    let mut proces = nowy_proces(dziecko, program)?;
    let stdout = proces.dziecko.stdout.take().unwrap();
    let stderr = proces.dziecko.stderr.take().unwrap();
    let wyjscie = czytaj_potok(stdout);
    let bledy = czytaj_potok(stderr);
    let start = std::time::Instant::now();
    loop {
        if let Err(e) = przerwanie() {
            proces.zatrzymaj();
            let _ = wyjscie.join();
            let _ = bledy.join();
            return Err(e);
        }
        match proces.dziecko.try_wait() {
            Ok(Some(status)) => {
                if wyjscie.is_finished() && bledy.is_finished() {
                    let o = wyjscie.join().unwrap_or_default();
                    let e = bledy.join().unwrap_or_default();
                    return Ok(Wynik {
                        returncode: proces::kod(status),
                        stdout: proces::tekst(&o),
                        stderr: proces::tekst(&e),
                    });
                }
            }
            Ok(None) => {}
            Err(e) => {
                proces.zatrzymaj();
                let _ = wyjscie.join();
                let _ = bledy.join();
                return Err(Blad::systemu(e, Path::new(program)).into());
            }
        }
        if start.elapsed() >= limit {
            proces.zatrzymaj();
            let o = wyjscie.join().unwrap_or_default();
            let e = bledy.join().unwrap_or_default();
            let stdout = (!o.is_empty()).then_some(o.as_slice());
            let stderr = (!e.is_empty()).then_some(e.as_slice());
            return Err(E::timeout(argv, czas, stdout, stderr));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn uruchom_hermesa<E: BladOperacji>(
    argv: &[String],
    env: &Value,
    cwd: Option<&Path>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Wynik, E> {
    uruchom_hermesa_z_limitem(
        argv,
        env,
        cwd,
        jarvo_fundament::limit_czasu(CZAS_HERMESA),
        CZAS_HERMESA,
        przerwanie,
    )
}

pub fn polecenie_wiedza_kompiluj<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyKompiluj,
    ot: &O::Otoczenie,
    op: &mut O,
    uruchom: Option<&UruchomKod<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<i32, E> {
    if !zainstalowane(u) {
        return brak_instalacji(u, op);
    }
    if !args.skarbiec.is_empty() {
        let obcy = system::pathlib(OsStr::new(&args.skarbiec));
        let obcy = system::realpath(obcy.as_os_str()).unwrap_or(obcy);
        let moj = skarbiec(u);
        let moj = system::realpath(moj.as_os_str()).unwrap_or(moj);
        let ten_sam = system::normcase(obcy.as_os_str()) == system::normcase(moj.as_os_str());
        if !ten_sam {
            op.wypisz(
                &format!(
                    "`jarvo wiedza kompiluj` kompiluje tylko skarbiec Jarva ({}), a nie {}. Inny skarbiec tylko z --na-sucho. Nic nie zmieniłem.",
                    tekst_sciezki(&skarbiec(u)),
                    args.skarbiec
                ),
                true,
                false,
            )?;
            return Ok(2);
        }
    }
    if !skarbiec(u).is_dir() {
        op.wypisz(
            &format!(
                "Skarbiec {} jeszcze nie istnieje: zakłada go instalacja floty (zasiew). Uruchom instalację ponownie.",
                tekst_sciezki(&skarbiec(u))
            ),
            true,
            false,
        )?;
        return Ok(1);
    }
    if !args.na_sucho && python_hermesa(u, op)?.is_none() {
        op.wypisz(
            "Brak środowiska Hermesa (model kompilacji): uruchom instalację ponownie.",
            true,
            false,
        )?;
        return Ok(1);
    }
    if !args.na_sucho && !profil(u).is_dir() {
        op.wypisz(
            &format!(
                "Profil {PROFIL} nie jest zainstalowany ({}): kompilacja nie ma modelu (zadanie jarvo_wiedza). Najpierw instalacja floty; podgląd bez modelu: jarvo wiedza kompiluj --na-sucho",
                tekst_sciezki(&profil(u))
            ),
            true,
            false,
        )?;
        return Ok(1);
    }
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    if let Some(z) = op.znacznik_blokady(&stan_skarbca(u))? {
        let aktualny = pobierz(&z, "aktualny")?.is_some_and(prawdziwa);
        if aktualny && !args.na_sucho {
            let pid = pole_str(&z, "pid")?;
            let wiek = float_json(pole(&z, "wiek_s")?)?;
            op.wypisz(
                &format!(
                    "Skarbiec jest zajęty: kompilacja albo zasiew trwa (proces {pid}, od {} min). Spróbuj za chwilę; stan: jarvo wiedza status",
                    (wiek / 60.0).floor() as i64
                ),
                true,
                false,
            )?;
            return Ok(1);
        }
    }
    let mut argumenty = Vec::new();
    if args.na_sucho {
        argumenty.push("--na-sucho".to_owned());
    }
    if args.limit != 0 {
        argumenty.push("--limit".to_owned());
        argumenty.push(args.limit.to_string());
    }
    if args.json {
        argumenty.push("--json".to_owned());
    }
    let env_ot = op.env_otoczenia(ot)?;
    let (argv, env, cwd) = polecenie_kompilacji(u, &env_ot, &argumenty, op)?;
    if !args.json {
        let jak = if args.na_sucho {
            "na sucho (bez modelu i bez zapisu)".to_owned()
        } else {
            format!("modelem profilu {PROFIL}")
        };
        op.wypisz(
            &format!("Skrzynka: {} szkiców. Kompilacja {jak}…", szkice(u)),
            false,
            true,
        )?;
    }
    match uruchom {
        Some(f) => f(&argv, &env, cwd.as_deref()),
        None => {
            let ma_tty = op.stdout_isatty()?;
            uruchom_na_pierwszym_planie(&argv, &env, cwd.as_deref(), ma_tty, przerwanie)
        }
    }
}

pub fn polecenie_wiedza_klucze<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyKlucze,
    ot: &O::Otoczenie,
    op: &mut O,
    uruchom: Option<&UruchomKod<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<i32, E> {
    if !zainstalowane(u) {
        return brak_instalacji(u, op);
    }
    if !skarbiec(u).is_dir() {
        op.wypisz(
            &format!(
                "Brak skarbca {} (zasiew robi instalacja floty).",
                tekst_sciezki(&skarbiec(u))
            ),
            true,
            false,
        )?;
        return Ok(1);
    }
    if python_hermesa(u, op)?.is_none() {
        op.wypisz(
            "Brak środowiska Hermesa (model kluczy): uruchom instalację ponownie.",
            true,
            false,
        )?;
        return Ok(1);
    }
    if !profil(u).is_dir() {
        op.wypisz(
            &format!(
                "Profil {PROFIL} nie jest zainstalowany ({}): klucze nie mają modelu (zadanie jarvo_wiedza). Najpierw instalacja floty.",
                tekst_sciezki(&profil(u))
            ),
            true,
            false,
        )?;
        return Ok(1);
    }
    let mut argumenty = vec!["klucze".to_owned(), "--profil".to_owned(), PROFIL.to_owned()];
    if args.limit != 0 {
        argumenty.push("--limit".to_owned());
        argumenty.push(args.limit.to_string());
    }
    if args.watki != 0 {
        argumenty.push("--watki".to_owned());
        argumenty.push(args.watki.to_string());
    }
    let env_ot = op.env_otoczenia(ot)?;
    let (argv, env, cwd) = proces_z_modelem(u, &env_ot, "wiedza", &argumenty, op)?;
    match uruchom {
        Some(f) => f(&argv, &env, cwd.as_deref()),
        None => {
            let ma_tty = op.stdout_isatty()?;
            uruchom_na_pierwszym_planie(&argv, &env, cwd.as_deref(), ma_tty, przerwanie)
        }
    }
}

fn skarbiec_albo_blad<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<bool, E> {
    let k = skarbiec(u);
    if k.is_dir() {
        return Ok(true);
    }
    op.wypisz(
        &format!("Brak skarbca {} (zasiew robi instalacja floty).", tekst_sciezki(&k)),
        true,
        false,
    )?;
    Ok(false)
}

fn skarbiec_wiedzy<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<O::Skarbiec, E> {
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    op.nowy_skarbiec(&skarbiec(u), &stan_skarbca(u))
}

pub fn polecenie_wiedza_lint<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyLint,
    op: &mut O,
) -> Result<i32, E> {
    if !skarbiec_albo_blad(u, op)? {
        return Ok(1);
    }
    let sk = skarbiec_wiedzy(u, op)?;
    let mut ix = op.nowy_indeks(&sk)?;
    let r = op.lint(&sk, &mut ix);
    let zam = op.zamknij_indeks(&mut ix);
    let r = match (r, zam) {
        (Err(e), _) => return Err(e),
        (Ok(_), Err(e)) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    if args.json {
        op.wypisz(&dumps(&r, false, false, Some(1)), false, false)?;
    } else {
        let n_bledy = lista(&r, "bledy")?.len();
        let n_ostrz = lista(&r, "ostrzezenia")?.len();
        let n_info = lista(&r, "informacje")?.len();
        let root = op.skarbiec_root(&sk)?;
        op.wypisz(
            &format!(
                "Lint skarbca: {} notatek · błędy: {n_bledy} · ostrzeżenia: {n_ostrz} · informacje: {n_info} → {}",
                tekst_pythona(pole(&r, "notatek")?),
                tekst_sciezki(&zlacz(&root, "LINT.md"))
            ),
            false,
            false,
        )?;
        for b in lista(&r, "bledy")?.iter().take(20) {
            op.wypisz(&format!("  ✗ {}", tekst_pythona(b)), false, false)?;
        }
        let wybrane: Vec<&Value> = lista(&r, "ostrzezenia")?
            .iter()
            .filter(|o| {
                o.as_str().is_some_and(|s| {
                    s.starts_with("nazwa nieprzenośna")
                        || s.starts_with("ścieżka dłuższa")
                        || s.starts_with("nazwy różnią")
                })
            })
            .take(10)
            .collect();
        for o in wybrane {
            op.wypisz(&format!("  ! {}", tekst_pythona(o)), false, false)?;
        }
    }
    let ma_bledy = !lista(&r, "bledy")?.is_empty();
    Ok(if args.strict && ma_bledy { 1 } else { 0 })
}

pub fn polecenie_wiedza_porzadki<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyPorzadki,
    op: &mut O,
) -> Result<i32, E> {
    if !skarbiec_albo_blad(u, op)? {
        return Ok(1);
    }
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    let mut argv = vec![
        "--skarbiec".to_owned(),
        tekst_sciezki(&skarbiec(u)),
        "--stan".to_owned(),
        tekst_sciezki(&stan_skarbca(u)),
        args.polecenie.clone(),
    ];
    match args.polecenie.as_str() {
        "archiwizuj" => {
            argv.extend(args.sciezki.iter().cloned());
            argv.push("--powod".to_owned());
            argv.push(args.powod.clone());
            if !args.zastapiona_przez.is_empty() {
                argv.push("--zastapiona-przez".to_owned());
                argv.push(args.zastapiona_przez.clone());
            }
        }
        "przenies" => {
            argv.push(args.sciezka.clone());
            argv.push(args.folder.clone());
        }
        "streszczenie" => {
            argv.push(args.hub.clone());
            match args.plik.as_deref().filter(|s| !s.is_empty()) {
                Some(p) => {
                    argv.push("--plik".to_owned());
                    argv.push(p.to_owned());
                }
                None => {
                    argv.push("--tekst".to_owned());
                    argv.push(args.tekst.clone().unwrap_or_default());
                }
            }
        }
        "pamiec" => {
            argv.push("--profil".to_owned());
            argv.push(tekst_sciezki(&profil(u)));
        }
        _ => {}
    }
    op.wiedza_main(&argv)
}

pub fn polecenie_wiedza_indeksuj<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyIndeksuj,
    op: &mut O,
) -> Result<i32, E> {
    if !skarbiec_albo_blad(u, op)? {
        return Ok(1);
    }
    let sk = skarbiec_wiedzy(u, op)?;
    let stan = op.skarbiec_stan(&sk)?;
    let mut blokada = op.blokada(&stan, 30.0)?;
    if !op.blokada_wez(&mut blokada)? {
        let powod = op.blokada_powod(&blokada)?;
        op.wypisz(&format!("Skarbiec zajęty ({powod}): spróbuj za chwilę."), true, false)?;
        return Ok(1);
    }
    let pierwszy = (|| -> Result<(Value, i64, i64), E> {
        let mut ix = op.nowy_indeks(&sk)?;
        let r = (|| -> Result<(Value, i64, i64), E> {
            let r = op.odswiez_pelny(&mut ix, args.pelny)?;
            let n = op.zbuduj_index(&sk, &mut ix)?;
            let h = op.odswiez_listy_hubow(&sk, &mut ix)?;
            op.odswiez(&mut ix)?;
            op.porzadkuj_fts(&mut ix)?;
            Ok((r, n, h))
        })();
        let zam = op.zamknij_indeks(&mut ix);
        match (r, zam) {
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(e),
            (Ok(v), Ok(())) => Ok(v),
        }
    })();
    let zwolnienie = op.blokada_zwolnij(&mut blokada);
    let (r, n, h) = match (pierwszy, zwolnienie) {
        (Err(e), _) => return Err(e),
        (Ok(_), Err(e)) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    op.wypisz(
        &format!(
            "Indeks: {} plików ({} nowych, {} zmienionych, {} usuniętych), INDEX.md: {n} notatek, huby odświeżone: {h}",
            tekst_pythona(pole(&r, "pliki")?),
            tekst_pythona(pole(&r, "nowe")?),
            tekst_pythona(pole(&r, "zmienione")?),
            tekst_pythona(pole(&r, "usuniete")?),
        ),
        false,
        true,
    )?;
    let mut ix = op.nowy_indeks(&sk)?;
    let w = op.odswiez_wektory(&mut ix, &stan);
    let opis = match w {
        Ok(w) => op.opis_wektorow(&w),
        Err(e) => Err(e),
    };
    let zam = op.zamknij_indeks(&mut ix);
    let opis = match (opis, zam) {
        (Err(e), _) => return Err(e),
        (Ok(_), Err(e)) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    op.wypisz(&opis, false, false)?;
    Ok(0)
}

struct CzasLokalny {
    rok: i32,
    miesiac: u32,
    dzien: u32,
    godzina: u32,
    minuta: u32,
    sekunda: u32,
}

#[cfg(unix)]
fn czas_lokalny() -> CzasLokalny {
    // SAFETY: wskaźniki na lokalne struktury, `time` i `localtime_r` są bezpieczne dla wskaźnika null i lokalnego bufora.
    unsafe {
        let teraz = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&teraz, &mut tm).is_null() {
            return CzasLokalny {
                rok: 1970,
                miesiac: 1,
                dzien: 1,
                godzina: 0,
                minuta: 0,
                sekunda: 0,
            };
        }
        CzasLokalny {
            rok: tm.tm_year + 1900,
            miesiac: (tm.tm_mon + 1) as u32,
            dzien: tm.tm_mday as u32,
            godzina: tm.tm_hour as u32,
            minuta: tm.tm_min as u32,
            sekunda: tm.tm_sec as u32,
        }
    }
}

#[cfg(windows)]
fn czas_lokalny() -> CzasLokalny {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
    unsafe { GetLocalTime(&mut st) };
    CzasLokalny {
        rok: i32::from(st.wYear),
        miesiac: u32::from(st.wMonth),
        dzien: u32::from(st.wDay),
        godzina: u32::from(st.wHour),
        minuta: u32::from(st.wMinute),
        sekunda: u32::from(st.wSecond),
    }
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny() -> CzasLokalny {
    let sek = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    czas_z_sekund_utc(sek)
}

fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = if m <= 2 { y + 1 } else { y };
    (rok as i32, m as u32, d as u32)
}

fn czas_z_sekund_utc(sek: i64) -> CzasLokalny {
    let dni = sek.div_euclid(86_400);
    let reszta = sek.rem_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    CzasLokalny {
        rok,
        miesiac,
        dzien,
        godzina: (reszta / 3600) as u32,
        minuta: ((reszta % 3600) / 60) as u32,
        sekunda: (reszta % 60) as u32,
    }
}

#[cfg(unix)]
fn czas_lokalny_z_epoch(sek: i64) -> CzasLokalny {
    // SAFETY: wskaźnik na lokalny `time_t` i lokalną strukturę `tm`.
    unsafe {
        let t = sek as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return czas_z_sekund_utc(sek);
        }
        CzasLokalny {
            rok: tm.tm_year + 1900,
            miesiac: (tm.tm_mon + 1) as u32,
            dzien: tm.tm_mday as u32,
            godzina: tm.tm_hour as u32,
            minuta: tm.tm_min as u32,
            sekunda: tm.tm_sec as u32,
        }
    }
}

#[cfg(windows)]
fn czas_lokalny_z_epoch(sek: i64) -> CzasLokalny {
    let teraz = czas_lokalny();
    let utc = {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetSystemTime;
        // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
        unsafe { GetSystemTime(&mut st) };
        CzasLokalny {
            rok: i32::from(st.wYear),
            miesiac: u32::from(st.wMonth),
            dzien: u32::from(st.wDay),
            godzina: u32::from(st.wHour),
            minuta: u32::from(st.wMinute),
            sekunda: u32::from(st.wSecond),
        }
    };
    let do_sekund = |c: &CzasLokalny| -> i64 {
        let dni = dni_z_cywilu(c.rok, c.miesiac, c.dzien);
        dni * 86_400 + i64::from(c.godzina) * 3600 + i64::from(c.minuta) * 60 + i64::from(c.sekunda)
    };
    let roznica = do_sekund(&teraz) - do_sekund(&utc);
    let zaokraglona = ((roznica as f64 / 60.0).round() as i64) * 60;
    czas_z_sekund_utc(sek + zaokraglona)
}

#[cfg(windows)]
fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - if miesiac <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if miesiac > 2 {
        i64::from(miesiac) - 3
    } else {
        i64::from(miesiac) + 9
    };
    let doy = (153 * mp + 2) / 5 + i64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny_z_epoch(sek: i64) -> CzasLokalny {
    czas_z_sekund_utc(sek)
}

pub(crate) fn kiedy(t: f64) -> String {
    if t == 0.0 {
        return "nigdy".to_owned();
    }
    let c = czas_lokalny_z_epoch(t.floor() as i64);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        c.rok, c.miesiac, c.dzien, c.godzina, c.minuta
    )
}

fn format_teraz_iso() -> String {
    let c = czas_lokalny();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        c.rok, c.miesiac, c.dzien, c.godzina, c.minuta, c.sekunda
    )
}

pub fn polecenie_wiedza_status<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyStatus,
    op: &mut O,
) -> Result<i32, E> {
    if !skarbiec_albo_blad(u, op)? {
        return Ok(1);
    }
    let sk = skarbiec_wiedzy(u, op)?;
    let mut ix = op.nowy_indeks(&sk)?;
    let r = op.status(&sk, &mut ix);
    let zam = op.zamknij_indeks(&mut ix);
    let r = match (r, zam) {
        (Err(e), _) => return Err(e),
        (Ok(_), Err(e)) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    if args.json {
        op.wypisz(&dumps(&r, false, false, Some(1)), false, false)?;
        return Ok(0);
    }
    let pusty = Value::Object(Map::new());
    let komp = match pobierz(&r, "kompilacja")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pusty.clone(),
    };
    let lint = match pobierz(&r, "lint")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pusty.clone(),
    };
    let blok = pobierz(&r, "blokada")?.filter(|v| prawdziwa(v));
    let git = pobierz(&r, "git")?.is_some_and(prawdziwa);
    let suma = suma_mapy(pole(&r, "wg_folderu")?)?;
    op.wypisz(
        &format!(
            "Skarbiec: {} · notatek: {} · linków: {} · szkiców: {} · odrzuconych: {} · git: {}",
            tekst_pythona(pole(&r, "skarbiec")?),
            tekst_pythona(&suma),
            tekst_pythona(pole(&r, "linki")?),
            tekst_pythona(pole(&r, "szkice")?),
            tekst_pythona(get_lub(&r, "odrzucone", &Value::Number(0.into()))),
            if git { "tak" } else { "nie" }
        ),
        false,
        false,
    )?;
    let raport = match pobierz(&komp, "raport")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pusty.clone(),
    };
    let ostatnia = match pobierz(&komp, "ostatnia")? {
        Some(v) if prawdziwa(v) => float_json(v)?,
        _ => 0.0,
    };
    let mut linia_komp = format!("Ostatnia kompilacja: {}", kiedy(ostatnia));
    if prawdziwa(&raport) {
        linia_komp.push_str(&format!(
            " (nowe: {}, aktualizacje: {}, błędy: {})",
            tekst_pythona(get_lub(&raport, "nowe", &Value::Number(0.into()))),
            tekst_pythona(get_lub(&raport, "aktualizacje", &Value::Number(0.into()))),
            tekst_pythona(get_lub(&raport, "bledy", &Value::Number(0.into()))),
        ));
    }
    op.wypisz(&linia_komp, false, false)?;
    let data_lint = get_prawda(&lint, "data")
        .map(tekst_pythona)
        .unwrap_or_else(|| "nigdy".to_owned());
    let mut linia_lint = format!("Ostatni lint: {data_lint}");
    if prawdziwa(&lint) {
        linia_lint.push_str(&format!(
            " (błędy: {}, ostrzeżenia: {})",
            tekst_pythona(get_lub(&lint, "bledy", &Value::Number(0.into()))),
            tekst_pythona(get_lub(&lint, "ostrzezenia", &Value::Number(0.into()))),
        ));
    }
    op.wypisz(&linia_lint, false, false)?;
    if let Some(blok) = blok {
        let aktualny = pobierz(blok, "aktualny")?.is_some_and(prawdziwa);
        if aktualny {
            let pid = pole_str(blok, "pid")?;
            let wiek = float_json(pole(blok, "wiek_s")?)?;
            op.wypisz(
                &format!(
                    "Teraz: kompilacja albo zasiew trwa (proces {pid}, od {} min)",
                    (wiek / 60.0).floor() as i64
                ),
                false,
                false,
            )?;
        }
    }
    let wek = match pobierz(&r, "wektory")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pusty.clone(),
    };
    let usluga = if pobierz(&wek, "usluga")?.is_some_and(prawdziwa) {
        format!("działa ({})", tekst_pythona(get_lub(&wek, "model", &Value::Null)))
    } else {
        "nie działa (przypomnienia słowami)".to_owned()
    };
    op.wypisz(
        &format!(
            "Wektory: {}/{} notatek · usługa: {usluga}",
            tekst_pythona(get_lub(&wek, "wektorow", &Value::Number(0.into()))),
            tekst_pythona(get_lub(&wek, "notatek", &Value::Number(0.into()))),
        ),
        false,
        false,
    )?;
    let kl = match pobierz(&r, "klucze")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pusty,
    };
    let zero = Value::Number(0.into());
    let z_kluczami = get_lub(&kl, "z_kluczami", &zero);
    let notatek = get_lub(&kl, "notatek", &zero);
    let brak_kluczy = float_json(z_kluczami)? < float_json(notatek)?;
    op.wypisz(
        &format!(
            "Klucze: {}/{} notatek{}",
            tekst_pythona(z_kluczami),
            tekst_pythona(notatek),
            if brak_kluczy {
                " (brakujące dopisze: jarvo wiedza klucze)"
            } else {
                ""
            }
        ),
        false,
        false,
    )?;
    if let Some(t) = pobierz(&r, "tematy")?.filter(|v| prawdziwa(v)) {
        let n = |k: &str| tekst_pythona(get_lub(t, k, &zero));
        let stoja: Vec<String> = match pobierz(t, "stoja")? {
            Some(Value::Array(a)) => a
                .iter()
                .map(|s| {
                    format!(
                        "{} ({})",
                        s["temat"].as_str().unwrap_or(""),
                        tekst_pythona(&s["rozmow_bez_wpisu"])
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut linia = format!(
            "Główne tematy: {} · doba: wpisów {}, notatek luzem {}, nowych tematów {}",
            n("ile"),
            n("wpisy_doba"),
            n("luzem_doba"),
            n("nowe_doba")
        );
        if !stoja.is_empty() {
            linia.push_str(&format!(" · stoją mimo rozmów: {}", stoja.join(", ")));
        }
        op.wypisz(&linia, false, false)?;
    }
    Ok(0)
}

fn suma_mapy(v: &Value) -> Result<Value, Blad> {
    let mapa = match v {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'values'", typ_pythona(inne)),
            ));
        }
    };
    let mut suma_int = 0i64;
    let mut suma_f = 0.0f64;
    let mut wszystkie_int = true;
    for x in mapa.values() {
        match x {
            Value::Bool(b) => {
                let i = if *b { 1 } else { 0 };
                suma_int = suma_int.saturating_add(i);
                suma_f += i as f64;
            }
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    suma_int = suma_int.saturating_add(i);
                    suma_f += i as f64;
                } else if let Some(u) = n.as_u64() {
                    let i = i64::try_from(u).unwrap_or(i64::MAX);
                    suma_int = suma_int.saturating_add(i);
                    suma_f += u as f64;
                } else {
                    wszystkie_int = false;
                    suma_f += n.as_f64().unwrap_or(0.0);
                }
            }
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("unsupported operand type(s) for +: 'int' and '{}'", typ_pythona(inne)),
                ));
            }
        }
    }
    if wszystkie_int {
        Ok(Value::Number(suma_int.into()))
    } else {
        Ok(Value::Number(
            serde_json::Number::from_f64(suma_f).unwrap_or_else(|| 0.into()),
        ))
    }
}

pub fn polecenie_wiedza_doctor<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyStatus,
    ot: &O::Otoczenie,
    op: &mut O,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<i32, E> {
    let wyniki = sprawdzenia(u, ot, op, przerwanie)?;
    if args.json {
        let mut m = Map::new();
        m.insert("root".into(), Value::String(tekst_sciezki(&u.root)));
        m.insert("wyniki".into(), Value::Array(wyniki.clone()));
        op.wypisz(&dumps(&Value::Object(m), false, false, Some(2)), false, false)?;
    } else {
        op.wypisz(&format!("Skarbiec i rutyny: {}", tekst_sciezki(&u.root)), false, false)?;
        for r in &wyniki {
            let stan = pole_str(r, "stan")?;
            let znak = match stan.as_str() {
                "ok" => "[ok]   ",
                "uwaga" => "[uwaga]",
                "blad" => "[błąd] ",
                _ => return Err(Blad::komunikat(Rodzaj::BrakKlucza, stan).into()),
            };
            op.wypisz(
                &format!("  {znak} {}: {}", pole_str(r, "nazwa")?, pole_str(r, "opis")?),
                false,
                false,
            )?;
            let rada = pole_str(r, "rada")?;
            if !rada.is_empty() && stan != "ok" {
                op.wypisz(&format!("          rada: {rada}"), false, false)?;
            }
        }
    }
    let ma_blad = wyniki.iter().any(|r| pole_str(r, "stan").is_ok_and(|s| s == "blad"));
    Ok(if ma_blad { 1 } else { 0 })
}

pub(crate) fn synchronizowany(p: &Path, env: &Value) -> Result<Option<String>, Blad> {
    let tekst = tekst_sciezki(p).replace('\\', "/").to_lowercase();
    for zmienna in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        let katalog = match pobierz(env, zmienna)? {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let katalog = katalog.replace('\\', "/").to_lowercase();
        let katalog = katalog.trim_end_matches('/');
        if !katalog.is_empty() && (tekst == katalog || tekst.starts_with(&format!("{katalog}/"))) {
            return Ok(Some("OneDrive".to_owned()));
        }
    }
    let czesci: Vec<&str> = tekst.split('/').collect();
    for (wzor, nazwa) in [
        ("onedrive", "OneDrive"),
        ("dropbox", "Dropbox"),
        ("google drive", "Dysk Google"),
        ("googledrive", "Dysk Google"),
        ("my drive", "Dysk Google"),
        ("mobile documents", "iCloud"),
        ("icloud", "iCloud"),
        ("cloudstorage", "folder chmury (CloudStorage)"),
    ] {
        if czesci.iter().any(|c| c.starts_with(wzor)) {
            return Ok(Some(nazwa.to_owned()));
        }
    }
    Ok(None)
}

#[cfg(windows)]
pub(crate) fn dysk_sieciowy(p: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let s = tekst_sciezki(p);
    if s.starts_with("\\\\") && !s.starts_with("\\\\?\\") {
        return true;
    }
    let Ok(abspath) = system::abspath(p.as_os_str()) else {
        return false;
    };
    let abs = tekst_sciezki(&abspath);
    let bajty: Vec<char> = abs.chars().collect();
    let korzen = if bajty.len() >= 2 && bajty[1] == ':' {
        format!("{}\\", &abs[..2])
    } else {
        "\\".to_owned()
    };
    let szeroki: Vec<u16> = OsStr::new(&korzen).encode_wide().chain(Some(0)).collect();
    // SAFETY: wskaźnik na napis zakończony zerem.
    let typ = unsafe { GetDriveTypeW(szeroki.as_ptr()) };
    typ == 4
}

#[cfg(not(windows))]
pub(crate) fn dysk_sieciowy(_p: &Path) -> bool {
    false
}

fn liczba_notatek(k: &Path) -> usize {
    fn zbierz(katalog: &Path, wzgledne: &[String], out: &mut usize) {
        let Ok(wpisy) = fs::read_dir(katalog) else {
            return;
        };
        for w in wpisy.flatten() {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            let Ok(ft) = w.file_type() else {
                continue;
            };
            if ft.is_dir() {
                let mut nowe = wzgledne.to_vec();
                nowe.push(nazwa);
                zbierz(&w.path(), &nowe, out);
            } else if nazwa.ends_with(".md") {
                let mut czesci = wzgledne.to_vec();
                czesci.push(nazwa);
                if czesci.iter().any(|c| c.starts_with('.')) {
                    continue;
                }
                if matches!(czesci.first().map(String::as_str), Some("zrodla" | "skrzynka")) {
                    continue;
                }
                *out += 1;
            }
        }
    }
    let mut out = 0;
    zbierz(k, &[], &mut out);
    out
}

pub(crate) fn sprawdz_skarbiec(u: &Uklad, env: &Value) -> Result<Value, Blad> {
    let k = skarbiec(u);
    if !k.is_dir() {
        return Ok(wynik(
            "skarbiec",
            "uwaga",
            format!("{} nie istnieje (zasiew robi instalacja floty)", tekst_sciezki(&k)),
            "Uruchom instalację ponownie; skarbiec powstanie przy wdrożeniu floty.",
        ));
    }
    if let Some(sync) = synchronizowany(&k, env)? {
        return Ok(wynik(
            "skarbiec",
            "blad",
            format!("{} leży w folderze {sync}", tekst_sciezki(&k)),
            "Synchronizacja chmury psuje bazę indeksu i historię git skarbca: przenieś Jarvo poza ten folder (JARVO_ROOT na lokalny dysk) i zainstaluj ponownie.",
        ));
    }
    if dysk_sieciowy(&k) {
        return Ok(wynik(
            "skarbiec",
            "uwaga",
            format!("{} leży na dysku sieciowym", tekst_sciezki(&k)),
            "SQLite (indeks skarbca) potrzebuje lokalnego dysku: przenieś Jarvo na dysk lokalny.",
        ));
    }
    if !zlacz(&k, "SCHEMA.md").is_file() {
        return Ok(wynik(
            "skarbiec",
            "uwaga",
            format!("{}: brak SCHEMA.md (zasiew niepełny)", tekst_sciezki(&k)),
            "Uruchom instalację ponownie (zasiew skarbca w kroku floty).",
        ));
    }
    let notatek = liczba_notatek(&k);
    Ok(wynik(
        "skarbiec",
        "ok",
        format!("{} ({notatek} notatek)", tekst_sciezki(&k)),
        "",
    ))
}

pub(crate) fn sprawdz_fts5_hermesa<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    op: &mut O,
    uruchom: Option<&UruchomProsty<'_, E>>,
) -> Result<Value, E> {
    let python = python_hermesa(u, op)?;
    let Some(python) = python else {
        return Ok(wynik(
            "FTS5 w Pythonie Hermesa",
            "uwaga",
            "nie sprawdzone (brak środowiska Hermesa)",
            "Uruchom instalację ponownie.",
        ));
    };
    let kod = "import sqlite3;c=sqlite3.connect(':memory:');c.execute(\"CREATE VIRTUAL TABLE t USING fts5(x, tokenize='unicode61 remove_diacritics 2')\");c.execute(\"INSERT INTO t VALUES ('Gęś')\");print('ok' if c.execute(\"SELECT count(*) FROM t WHERE t MATCH 'ges'\").fetchone()[0]==1 else 'zle')";
    let argv = vec![
        tekst_sciezki(&python),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        "-c".to_owned(),
        kod.to_owned(),
    ];
    let wyjscie = match uruchom {
        Some(f) => match f(&argv) {
            Ok(s) => s,
            Err(e) => match e.oserror() {
                Some(msg) => format!("błąd: {msg}"),
                None => return Err(e),
            },
        },
        None => match op.uruchom_instalatora(&argv) {
            Ok(r) => r.stdout,
            Err(e) => match e.oserror() {
                Some(msg) => format!("błąd: {msg}"),
                None => return Err(e),
            },
        },
    };
    let wyjscie = system::py_strip(&wyjscie);
    if wyjscie == "ok" {
        Ok(wynik(
            "FTS5 w Pythonie Hermesa",
            "ok",
            "remove_diacritics działa („ges” znajduje „Gęś”)",
            "",
        ))
    } else {
        let opis = if wyjscie.is_empty() {
            format!("{}: brak odpowiedzi", tekst_sciezki(&python))
        } else {
            format!("{}: {wyjscie}", tekst_sciezki(&python))
        };
        Ok(wynik(
            "FTS5 w Pythonie Hermesa",
            "blad",
            opis,
            "Wyszukiwanie w skarbcu bez polskich znaków nie zadziała: zainstaluj ponownie (Python z instalacji).",
        ))
    }
}

pub(crate) fn git_skarbca<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    ot: &O::Otoczenie,
    op: &mut O,
) -> Result<Option<String>, E> {
    let env = op.env_otoczenia(ot)?;
    let srod = srodowisko_env(u, &env)?;
    let sciezka = match srod.get("PATH") {
        Some(Value::String(s)) => Some(s.clone()),
        None => None,
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("sequence item expected str instance, {} found", typ_pythona(inne)),
            )
            .into());
        }
    };
    if let Some(k) = system::ktory(OsStr::new("git"), sciezka.as_deref().map(OsStr::new)) {
        let s = k.to_string_lossy().into_owned();
        if system::isabs(OsStr::new(&s)) {
            return Ok(Some(s));
        }
    }
    let kandydat = op.program_bezwzgledny(ot, "git")?;
    if let Some(k) = kandydat
        && system::isabs(OsStr::new(&k))
    {
        return Ok(Some(k));
    }
    Ok(None)
}

pub(crate) fn sprawdz_git_skarbca<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    ot: &O::Otoczenie,
    op: &mut O,
) -> Result<Value, E> {
    let Some(git) = git_skarbca(u, ot, op)? else {
        return Ok(wynik(
            "git skarbca",
            "uwaga",
            "brak gita: punkty zapisu i `cofnij` nie działają",
            "Zainstaluj Git (Windows: Git for Windows, macOS: xcode-select --install, Linux: pakiet git); PortableGit Jarva przyjdzie z manifestem (I05).",
        ));
    };
    let k = skarbiec(u);
    let ma_git = zlacz(&k, ".git").is_dir();
    if k.is_dir() && !ma_git {
        return Ok(wynik(
            "git skarbca",
            "uwaga",
            format!("{git}; skarbiec bez historii (brak .git)"),
            "Zasiew zakłada repozytorium git: uruchom instalację ponownie.",
        ));
    }
    Ok(wynik(
        "git skarbca",
        "ok",
        format!("{git}{}", if ma_git { "; historia notatek: tak" } else { "" }),
        "",
    ))
}

pub(crate) fn long_paths<E: BladOperacji>(rejestr: Option<&RejestrDlugi<'_, E>>) -> Result<Option<i64>, E> {
    if let Some(f) = rejestr {
        return f();
    }
    Ok(czytaj_long_paths_windows())
}

#[cfg(windows)]
fn czytaj_long_paths_windows() -> Option<i64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    fn szeroki(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }
    let klucz = szeroki(r"SYSTEM\CurrentControlSet\Control\FileSystem");
    let nazwa = szeroki("LongPathsEnabled");
    let mut wartosc: u32 = 0;
    let mut rozmiar: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: napisy zakończone zerem, wskaźnik na u32 i jego rozmiar.
    let kod = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            klucz.as_ptr(),
            nazwa.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut wartosc as *mut u32).cast(),
            &mut rozmiar,
        )
    };
    if kod == ERROR_SUCCESS {
        Some(i64::from(wartosc))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn czytaj_long_paths_windows() -> Option<i64> {
    None
}

pub(crate) fn najdluzsza_sciezka(k: &Path) -> usize {
    fn zbierz(katalog: &Path, dl: &mut usize) {
        let Ok(wpisy) = fs::read_dir(katalog) else {
            return;
        };
        let mut podkatalogi = Vec::new();
        for w in wpisy.flatten() {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            let Ok(ft) = w.file_type() else {
                continue;
            };
            let sciezka = w.path();
            let jest_symlink = ft.is_symlink();
            let katalogowy = if jest_symlink {
                fs::metadata(&sciezka).is_ok_and(|m| m.is_dir())
            } else {
                ft.is_dir()
            };
            if katalogowy {
                if !jest_symlink && !nazwa.starts_with('.') {
                    podkatalogi.push(sciezka);
                }
            } else {
                let s = tekst_sciezki(&sciezka);
                *dl = (*dl).max(s.chars().count());
            }
        }
        for p in podkatalogi {
            zbierz(&p, dl);
        }
    }
    let mut dl = 0;
    zbierz(k, &mut dl);
    dl
}

pub(crate) fn sprawdz_dlugie_sciezki<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    rejestr: Option<&RejestrDlugi<'_, E>>,
    op: &mut O,
) -> Result<Option<Value>, E> {
    if !WINDOWS && rejestr.is_none() {
        return Ok(None);
    }
    let wartosc = long_paths(rejestr)?;
    let k = skarbiec(u);
    if wartosc == Some(1) {
        return Ok(Some(wynik(
            "długie ścieżki",
            "ok",
            "LongPathsEnabled = 1 (ścieżki ponad 260 znaków działają)",
            "",
        )));
    }
    let dl = if k.is_dir() { najdluzsza_sciezka(&k) } else { 0 };
    let korzen = tekst_sciezki(&u.root).chars().count();
    let opis = format!(
        "LongPathsEnabled = {}; korzeń {korzen} znaków, najdłuższa ścieżka w skarbcu {dl}",
        wartosc.map_or_else(|| "brak wpisu".to_owned(), |w| w.to_string())
    );
    let rada = "Włącz długie ścieżki (raz, jako administrator: Edytor zasad grupy → Włącz długie ścieżki Win32, albo LongPathsEnabled=1 w rejestrze) albo przenieś Jarvo do krótszego katalogu (JARVO_ROOT, np. D:\\Jarvo).";
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    let max = op.max_sciezki()?;
    if dl > max || korzen > SCIEZKA_KORZENIA_MAKS {
        Ok(Some(wynik("długie ścieżki", "uwaga", opis, rada)))
    } else {
        Ok(Some(wynik(
            "długie ścieżki",
            "ok",
            format!("{opis} (w limicie 260)"),
            "",
        )))
    }
}

pub(crate) fn sprawdz_kompilacje<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    teraz: Option<f64>,
    op: &mut O,
) -> Result<Value, E> {
    let teraz = teraz.unwrap_or_else(czas_epoch);
    if !skarbiec(u).is_dir() {
        return Ok(wynik(
            "kompilacja skarbca",
            "uwaga",
            "nie sprawdzona (brak skarbca)",
            "",
        ));
    }
    let komp = wczytaj_json(&zlacz(&stan_skarbca(u), "wiedza-kompilacja.json"));
    let ostatnia = match komp.get("ostatnia") {
        Some(v) if prawdziwa(v) => float_json(v)?,
        _ => 0.0,
    };
    let raport = match komp.get("raport") {
        Some(v) if v.is_object() => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let liczba_szkicow = szkice(u);
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    let z = op.znacznik_blokady(&stan_skarbca(u))?;
    if let Some(z) = &z {
        let aktualny = pobierz(z, "aktualny")?.is_some_and(prawdziwa);
        if aktualny {
            let pid = pole_str(z, "pid")?;
            let wiek = float_json(pole(z, "wiek_s")?)?;
            return Ok(wynik(
                "kompilacja skarbca",
                "ok",
                format!(
                    "trwa teraz (proces {pid}, od {} min); szkiców: {liczba_szkicow}",
                    (wiek / 60.0).floor() as i64
                ),
                "",
            ));
        }
    }
    let kiedy_tekst = kiedy(ostatnia);
    if liczba_szkicow > 0 && (ostatnia == 0.0 || teraz - ostatnia > KOMPILACJA_STARA_S as f64) {
        return Ok(wynik(
            "kompilacja skarbca",
            "uwaga",
            format!("{liczba_szkicow} szkiców czeka, ostatnia kompilacja: {kiedy_tekst}"),
            "Kompilację odpala brama (przy szkicach odstanych 5 min albo najstarszym 15 min i co noc o 03:10, po uśpieniu nadrabia): sprawdź `jarvo status` i model profilu jarvo; ręcznie: jarvo wiedza kompiluj.",
        ));
    }
    if let Some(bledy) = get_prawda(&raport, "bledy") {
        return Ok(wynik(
            "kompilacja skarbca",
            "uwaga",
            format!("ostatnia ({kiedy_tekst}) z błędami: {}", tekst_pythona(bledy)),
            "Szczegóły w LOG.md skarbca (zakładka Wiedza → Dziennik); szkic po 3 nieudanych próbach odpada.",
        ));
    }
    Ok(wynik(
        "kompilacja skarbca",
        "ok",
        format!("ostatnia: {kiedy_tekst}; szkiców w skrzynce: {liczba_szkicow}"),
        "",
    ))
}

pub(crate) fn sprawdz_lint(u: &Uklad) -> Value {
    if !skarbiec(u).is_dir() {
        return wynik("lint skarbca", "uwaga", "nie sprawdzony (brak skarbca)", "");
    }
    let mut lint = wczytaj_json(&zlacz(&stan_skarbca(u), "wiedza-lint.json"));
    if !prawdziwa(&lint) {
        static WZOR: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"Notatek: (\d+) · błędy: (\d+) · ostrzeżenia: (\d+)").unwrap());
        static WZOR_DATY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?m)^# Lint skarbca \((\d{4}-\d{2}-\d{2})\)").unwrap());
        let naglowek = match fs::read(zlacz(&skarbiec(u), "LINT.md")) {
            Ok(dane) => {
                let tekst = String::from_utf8_lossy(&dane);
                let tekst = przenosne::nowe_linie(&tekst);
                tekst.chars().take(600).collect::<String>()
            }
            Err(_) => String::new(),
        };
        let Some(m) = WZOR.captures(&naglowek) else {
            return wynik(
                "lint skarbca",
                "uwaga",
                "jeszcze nie biegł",
                "jarvo wiedza lint (robi go też każda kompilacja i wdrożenie)",
            );
        };
        let data = WZOR_DATY
            .captures(&naglowek)
            .and_then(|m| m.get(1))
            .map_or_else(|| "?".to_owned(), |m| m.as_str().to_owned());
        let liczba = |i: usize| m.get(i).and_then(|x| parsuj::<i64>(x.as_str())).unwrap_or(0);
        let mut mapa = Map::new();
        mapa.insert("notatek".into(), Value::from(liczba(1)));
        mapa.insert("bledy".into(), Value::from(liczba(2)));
        mapa.insert("ostrzezenia".into(), Value::from(liczba(3)));
        mapa.insert("data".into(), Value::String(data));
        lint = Value::Object(mapa);
    }
    let mapa = match &lint {
        Value::Object(m) => m,
        _ => {
            return wynik(
                "lint skarbca",
                "uwaga",
                "jeszcze nie biegł",
                "jarvo wiedza lint (robi go też każda kompilacja i wdrożenie)",
            );
        }
    };
    let data = mapa.get("data").map_or_else(|| "?".to_owned(), tekst_pythona);
    let notatek = mapa.get("notatek").map_or_else(|| "0".to_owned(), tekst_pythona);
    let bledy_n = mapa.get("bledy").map_or_else(|| "0".to_owned(), tekst_pythona);
    let ostrz = mapa.get("ostrzezenia").map_or_else(|| "0".to_owned(), tekst_pythona);
    let opis = format!("{data}: {notatek} notatek, błędy: {bledy_n}, ostrzeżenia: {ostrz}");
    if mapa.get("bledy").is_some_and(prawdziwa) {
        let pierwszy = match mapa.get("pierwsze_bledy") {
            Some(Value::Array(a)) if !a.is_empty() => tekst_pythona(&a[0]),
            _ => String::new(),
        };
        let pierwszy: String = pierwszy.chars().take(120).collect();
        let opis = if pierwszy.is_empty() {
            opis
        } else {
            format!("{opis} (np. {pierwszy})")
        };
        wynik(
            "lint skarbca",
            "uwaga",
            opis,
            "Zakładka Wiedza → Lint albo `jarvo wiedza lint`; część naprawi kompilacja, resztę orzeczenie.",
        )
    } else {
        wynik("lint skarbca", "ok", opis, "")
    }
}

pub(crate) fn sprawdz_brame<E: BladOperacji, O: Operacje<E>>(u: &Uklad, ot: &O::Otoczenie, op: &mut O) -> Result<Value, E> {
    let (stan, powod) = op.stan_serwisu(u, ot)?;
    let Some(stan) = stan else {
        let p = if powod.is_empty() {
            "brak nadzorcy".to_owned()
        } else {
            powod
        };
        return Ok(wynik(
            "brama",
            "uwaga",
            format!("serwis nie działa ({p}): rutyny i kompilacja skarbca stoją"),
            "jarvo up",
        ));
    };
    let b = op.usluga_nadzorcy(Some(&stan), "brama")?;
    let b_stan = get_or_empty(&b, "stan");
    if b_stan == "dziala" {
        let brak = Value::Null;
        let pid = get_lub(&b, "pid", &brak);
        let domyslna = Value::Bool(true);
        let gotowa = get_lub(&b, "gotowa", &domyslna).clone();
        return Ok(wynik(
            "brama",
            "ok",
            format!(
                "działa (PID {}){}",
                tekst_pythona(pid),
                if prawdziwa(&gotowa) { "" } else { ", wstaje" }
            ),
            "",
        ));
    }
    if b_stan == "postoj" {
        let powod = get_prawda(&b, "powod")
            .map(tekst_pythona)
            .unwrap_or_else(|| "kod 78".to_owned());
        return Ok(wynik(
            "brama",
            "blad",
            format!("postój: {powod}"),
            "jarvo logs brama; potem jarvo up",
        ));
    }
    let stan_txt = get_prawda(&b, "stan")
        .map(tekst_pythona)
        .unwrap_or_else(|| "brak".to_owned());
    let powod_sufiks = get_prawda(&b, "powod")
        .map(|v| format!(" ({})", tekst_pythona(v)))
        .unwrap_or_default();
    Ok(wynik(
        "brama",
        "uwaga",
        format!("{stan_txt}{powod_sufiks}"),
        "jarvo status; jarvo logs brama",
    ))
}

fn pokrycie_wektorow<E: BladOperacji>(
    baza: &Path,
    model: &str,
    poza: &[String],
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Option<(i64, i64)>, E> {
    let mut czekanie = |_sen: Option<f64>| przerwanie();
    sqlite::odczyt(baza, Duration::from_secs(2), &mut czekanie, |db| {
        let mut stmt = db.prepare(
            "SELECT w.sciezka, v.sciezka IS NOT NULL FROM wpisy w LEFT JOIN wektory v \
                 ON v.sciezka=w.sciezka AND v.mtime=w.mtime AND v.rozmiar=w.rozmiar \
                 AND (?1='' OR v.model=?2) AND length(v.wektor)>0",
        )?;
        let mut wiersze = stmt.query((model, model))?;
        let mut aktualne = 0i64;
        let mut razem = 0i64;
        while let Some(wiersz) = wiersze.next()? {
            let sciezka: String = wiersz.get(0)?;
            let pasuje: i64 = wiersz.get(1)?;
            if !poza.iter().any(|p| sciezka.starts_with(p.as_str())) {
                razem += 1;
                if pasuje != 0 {
                    aktualne += 1;
                }
            }
        }
        Ok((aktualne, razem))
    })
}

pub(crate) fn sprawdz_wektory<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    ot: &O::Otoczenie,
    op: &mut O,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Value, E> {
    let nazwa = "wektory skarbca";
    let narz = jarvo_logika_instalacji::srodowisko::narzedzia(u);
    let pusty = Value::Object(Map::new());
    let model = match pobierz(&narz, "model-e5-small")? {
        Some(v) if prawdziwa(v) => v,
        _ => &pusty,
    };
    let venv_obj = match pobierz(&narz, "venv-narzedzia")? {
        Some(v) if prawdziwa(v) => v,
        _ => &pusty,
    };
    let venv = pobierz(venv_obj, "python")?;
    let katalog = pobierz(model, "katalog")?;
    let ma_katalog = katalog.is_some_and(prawdziwa);
    let ma_venv = venv.is_some_and(prawdziwa);
    if op.jest_lekka(u)? && !(ma_katalog && ma_venv) {
        return Ok(wynik(
            nazwa,
            "ok",
            "lekka instalacja bez wektorów: przypomnienia skarbca szukają słowami (po znaczeniu po `jarvo dodatki narzedzia`)",
            "",
        ));
    }
    if !ma_katalog || !system::pathlib(OsStr::new(&tekst_pythona(katalog.unwrap()))).is_dir() {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "model e5-small nie jest zainstalowany: przypomnienia skarbca szukają słowami",
            "Uruchom instalację jeszcze raz (polecenie z README) albo jarvo update.",
        ));
    }
    if !ma_venv {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "brak venvu narzędzi: usługa wektorów nie ma czym działać",
            "Uruchom instalację jeszcze raz (polecenie z README).",
        ));
    }
    let (stan, powod) = op.stan_serwisu(u, ot)?;
    let usluga = op.usluga_nadzorcy(stan.as_ref(), "wektory")?;
    if stan.is_none() {
        let p = if powod.is_empty() {
            "brak nadzorcy".to_owned()
        } else {
            powod
        };
        return Ok(wynik(
            nazwa,
            "uwaga",
            format!("serwis nie działa ({p}): przypomnienia szukają słowami"),
            "jarvo up",
        ));
    }
    if !prawdziwa(&usluga) {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "nadzorca nie prowadzi usługi wektorów (serwis sprzed tej wersji)",
            "jarvo down, potem jarvo up",
        ));
    }
    let app = op.katalog_aplikacji(u)?;
    op.wczytaj_wiedze(&app)?;
    let klient = op.nowy_klient(&stan_skarbca(u), Some(2.0))?;
    let zdrowie = if op.klient_dostepny(&klient)? {
        op.klient_zdrowie(&klient)?
    } else {
        None
    };
    let usluga_stan = get_or_empty(&usluga, "stan");
    if usluga_stan != "dziala" || zdrowie.is_none() {
        let opis_uslugi = format!(
            "usługa {}{}",
            if usluga_stan.is_empty() {
                "nie działa".to_owned()
            } else {
                usluga_stan
            },
            get_prawda(&usluga, "powod")
                .map(|v| format!(" ({})", tekst_pythona(v)))
                .unwrap_or_default()
        );
        let blad = op.klient_blad(&klient)?;
        let blad = if blad.is_empty() {
            "brak odpowiedzi".to_owned()
        } else {
            blad
        };
        return Ok(wynik(
            nazwa,
            "uwaga",
            format!("{opis_uslugi}; {blad}: przypomnienia szukają słowami"),
            "jarvo logs wektory; jarvo status",
        ));
    }
    let model_klienta = op.klient_model(&klient)?;
    let poza = op.poza_wyszukiwaniem()?;
    let pokrycie = pokrycie_wektorow(&zlacz(&stan_skarbca(u), "wiedza.db"), &model_klienta, &poza, przerwanie)?;
    let Some((wektorow, notatek)) = pokrycie else {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "nie można odczytać indeksu wektorów",
            "jarvo wiedza indeksuj",
        ));
    };
    if notatek == 0 || model_klienta.is_empty() {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "pusty indeks lub nieznany model wektorów",
            "jarvo wiedza indeksuj",
        ));
    }
    let zdrowie = zdrowie.unwrap_or(Value::Null);
    let brak = Value::Null;
    let pid = get_lub(&zdrowie, "pid", &brak);
    let opis = format!(
        "{model_klienta}, usługa działa (PID {}), wektory: {wektorow}/{notatek} wpisów z sekcjami",
        tekst_pythona(pid)
    );
    if wektorow < notatek {
        return Ok(wynik(
            nazwa,
            "uwaga",
            format!("{opis} (część notatek szukana tylko słowami)"),
            "jarvo wiedza indeksuj (osadza brakujące; robi to też każda kompilacja i start usługi)",
        ));
    }
    Ok(wynik(nazwa, "ok", opis, ""))
}

pub(crate) fn linger<E: BladOperacji, O: Operacje<E>>(
    op: &mut O,
    uzytkownik: Option<String>,
    uruchom: Option<&UruchomProsty<'_, E>>,
) -> Result<Option<bool>, E> {
    let Some(loginctl) = op.systemowy("loginctl")? else {
        return Ok(None);
    };
    let uzytkownik = match uzytkownik {
        Some(u) if !u.is_empty() => u,
        _ => op.uzytkownik_systemu()?,
    };
    let argv = vec![
        loginctl,
        "show-user".to_owned(),
        uzytkownik,
        "--property=Linger".to_owned(),
    ];
    let stdout = match uruchom {
        Some(f) => match f(&argv) {
            Ok(s) => s,
            Err(e) => {
                if e.oserror().is_some() {
                    return Ok(None);
                }
                return Err(e);
            }
        },
        None => match op.uruchom_instalatora(&argv) {
            Ok(r) => r.stdout,
            Err(e) => {
                if e.oserror().is_some() {
                    return Ok(None);
                }
                return Err(e);
            }
        },
    };
    static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Linger=(yes|no)").unwrap());
    Ok(WZOR
        .captures(&stdout)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str() == "yes"))
}

pub(crate) fn sprawdz_rutyny<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    linux: bool,
    op: &mut O,
    uruchom: Option<&UruchomProsty<'_, E>>,
) -> Result<Vec<Value>, E> {
    let mut wyniki = Vec::new();
    let rutyny = stan_rutyn(u, op)?;
    if !prawdziwa(get_lub(&rutyny, "zainstalowane", &Value::Bool(false))) {
        wyniki.push(wynik(
            "rutyny",
            "uwaga",
            "brak rutyn Jarva (flota nie zainstalowana)",
            "Uruchom instalację ponownie (krok floty instaluje profil jarvo z rutynami).",
        ));
    } else {
        let lista_rutyn = lista(&rutyny, "lista")?;
        let wlaczone: Vec<&Value> = lista_rutyn
            .iter()
            .filter(|r| pobierz(r, "wlaczona").ok().flatten().is_some_and(prawdziwa))
            .collect();
        let brak: Vec<String> = lista_rutyn
            .iter()
            .filter(|r| !pobierz(r, "jest").ok().flatten().is_some_and(prawdziwa))
            .filter_map(|r| pole_str(r, "id").ok())
            .collect();
        let reczne = wczytaj_json(&zlacz(&stan_skarbca(u), "rutyny.json"));
        if !brak.is_empty() {
            wyniki.push(wynik(
                "rutyny",
                "uwaga",
                format!("brak {}", brak.join(", ")),
                "Uruchom instalację ponownie.",
            ));
        } else if wlaczone.is_empty() {
            let reczne_flag = pobierz(&reczne, "reczne")?.is_some_and(prawdziwa);
            let wylaczone = pobierz(&reczne, "wlaczone")? == Some(&Value::Bool(false));
            if reczne_flag && wylaczone {
                wyniki.push(wynik("rutyny", "ok", "wyłączone przez Ciebie (jarvo rutyny off)", ""));
            } else if rutyny_czekaja(u, op)? {
                wyniki.push(wynik(
                    "rutyny",
                    "uwaga",
                    "czekają na mózg",
                    "Włączą się same, gdy podłączysz mózg (jarvo panel); serwis sprawdza to co 5 minut. Od razu: jarvo rutyny on.",
                ));
            } else {
                wyniki.push(wynik("rutyny", "uwaga", "wstrzymane", "Włącz je: jarvo rutyny on."));
            }
        } else {
            let opis = format!("włączone {}/{}", wlaczone.len(), lista_rutyn.len());
            let telegramem: Vec<String> = wlaczone
                .iter()
                .copied()
                .filter(|r| get_or_empty(r, "deliver").starts_with("telegram"))
                .filter_map(|r| pole_str(r, "id").ok())
                .collect();
            if !telegramem.is_empty() {
                wyniki.push(wynik(
                    "rutyny",
                    "uwaga",
                    format!("{opis}; stary cel Telegram: {}", telegramem.join(", ")),
                    "Cel `local` wchodzi przy wdrożeniu floty: jarvo instaluj.",
                ));
            } else {
                wyniki.push(wynik("rutyny", "ok", format!("{opis}; raporty: panel"), ""));
            }
        }
        if catch_up_wylaczony(u) {
            wyniki.push(wynik(
                "rutyny po uśpieniu",
                "uwaga",
                "cron.catch_up_missed: false w configu",
                "Bez tego komputer uśpiony w porze rutyny nie nadrobi jej po wybudzeniu: usuń tę linię.",
            ));
        }
    }
    let linger_wynik = if linux { linger(op, None, uruchom)? } else { None };
    if let Some(jest) = linger_wynik {
        let co = "rutyny działają";
        let opis = if jest {
            format!("linger włączony: {co} też bez zalogowania")
        } else {
            format!("linger wyłączony: {co} po zalogowaniu (praca 24/7: loginctl enable-linger, za Twoją zgodą)")
        };
        wyniki.push(wynik("praca bez logowania", "ok", opis, ""));
    }
    Ok(wyniki)
}

pub(crate) fn catch_up_wylaczony(u: &Uklad) -> bool {
    static WZOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?mi)^\s+catch_up_missed:\s*(false|no|off)\b").unwrap());
    for p in [zlacz(&u.dane, "config.yaml"), zlacz(&profil(u), "config.yaml")] {
        let Ok(dane) = przenosne::czytaj(&p, 10) else {
            continue;
        };
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst);
        if WZOR.is_match(&tekst) {
            return true;
        }
    }
    false
}

pub fn sprawdzenia<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    ot: &O::Otoczenie,
    op: &mut O,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Vec<Value>, E> {
    let env = op.env_otoczenia(ot)?;
    let mut wyniki = Vec::new();
    wyniki.push(sprawdz_skarbiec(u, &env)?);
    wyniki.push(sprawdz_fts5_hermesa(u, op, None)?);
    wyniki.push(sprawdz_git_skarbca(u, ot, op)?);
    if let Some(d) = sprawdz_dlugie_sciezki(u, None, op)? {
        wyniki.push(d);
    }
    wyniki.push(sprawdz_kompilacje(u, None, op)?);
    wyniki.push(sprawdz_lint(u));
    wyniki.push(sprawdz_wektory(u, ot, op, przerwanie)?);
    wyniki.push(sprawdz_brame(u, ot, op)?);
    wyniki.extend(sprawdz_rutyny(u, LINUX, op, None)?);
    Ok(wyniki)
}

pub fn rutyny_ids(app: &Path) -> Result<Vec<String>, Blad> {
    let plik = zlacz_wiele(app, &["profiles", PROFIL, "cron", "jobs.yaml"]);
    let ids = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => {
            static WZOR: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(&format!("(?m){}", wzor_py(WZOR_ID_RUTYNY))).unwrap());
            let mut out = Vec::new();
            for cap in WZOR.captures_iter(&tekst) {
                if let Some(m) = cap.get(1) {
                    out.push(m.as_str().to_owned());
                }
            }
            out
        }
        Err(Blad::System { .. }) => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut wynik = Vec::new();
    for i in ids {
        if !wynik.contains(&i) {
            wynik.push(i);
        }
    }
    if wynik.is_empty() {
        Ok(RUTYNY.iter().map(|s| (*s).to_owned()).collect())
    } else {
        Ok(wynik)
    }
}

pub(crate) fn uruchamialna(job: &Value) -> Result<bool, Blad> {
    let wlaczona = match pobierz(job, "enabled")? {
        None => true,
        Some(v) => prawdziwa(v),
    };
    if !wlaczona {
        return Ok(false);
    }
    let stan = get_or_empty(job, "state");
    if system::py_strip(&stan) == "paused" {
        return Ok(false);
    }
    let wstrzymana = pobierz(job, "paused_at")?.is_some_and(prawdziwa);
    Ok(!wstrzymana)
}

pub fn stan_rutyn_z_danych(plik: &Path, ids: &[String]) -> Result<Value, Blad> {
    let dane = wczytaj_json(plik);
    let mut zadania: HashMap<String, Value> = HashMap::new();
    let jobs = pobierz(&dane, "jobs")?;
    if let Some(jobs) = jobs
        && prawdziwa(jobs)
    {
        let Value::Array(lista_jobs) = jobs else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(jobs)),
            ));
        };
        for j in lista_jobs {
            if j.is_object() {
                let id = pobierz(j, "id")?
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                zadania.insert(id, j.clone());
            }
        }
    }
    let mut lista_wynikow = Vec::new();
    for i in ids {
        let Some(j) = zadania.get(i) else {
            let mut m = Map::new();
            m.insert("id".into(), Value::String(i.clone()));
            m.insert("jest".into(), Value::Bool(false));
            lista_wynikow.push(Value::Object(m));
            continue;
        };
        let sched = pobierz(j, "schedule")?;
        let harm_val = match pobierz(j, "schedule_display")? {
            Some(v) if prawdziwa(v) => Some(v.clone()),
            _ => match sched {
                Some(Value::Object(m)) => match m.get("expr") {
                    Some(v) if prawdziwa(v) => Some(v.clone()),
                    _ => m.get("display").cloned(),
                },
                Some(v) => Some(v.clone()),
                None => None,
            },
        };
        let harm = harm_val
            .as_ref()
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let nazwa = match pobierz(j, "name")? {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => i.clone(),
        };
        let mut m = Map::new();
        m.insert("id".into(), Value::String(i.clone()));
        m.insert("jest".into(), Value::Bool(true));
        m.insert("nazwa".into(), Value::String(nazwa));
        m.insert("wlaczona".into(), Value::Bool(uruchamialna(j)?));
        m.insert("stan".into(), Value::String(get_or_empty(j, "state")));
        m.insert("powod".into(), Value::String(get_or_empty(j, "paused_reason")));
        m.insert(
            "biegla".into(),
            Value::Bool(pobierz(j, "last_run_at")?.is_some_and(prawdziwa)),
        );
        m.insert("deliver".into(), Value::String(get_or_empty(j, "deliver")));
        m.insert("harmonogram".into(), Value::String(harm));
        m.insert("nastepny".into(), Value::String(get_or_empty(j, "next_run_at")));
        lista_wynikow.push(Value::Object(m));
    }
    let mut m = Map::new();
    m.insert("zainstalowane".into(), Value::Bool(plik.is_file()));
    m.insert("plik".into(), Value::String(tekst_sciezki(plik)));
    m.insert("lista".into(), Value::Array(lista_wynikow));
    Ok(Value::Object(m))
}

pub(crate) fn stan_rutyn<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<Value, E> {
    let plik = zlacz_wiele(&profil(u), &["cron", "jobs.json"]);
    let app = op.katalog_aplikacji(u)?;
    let ids = rutyny_ids(&app)?;
    Ok(stan_rutyn_z_danych(&plik, &ids)?)
}

pub(crate) fn bez_tokenu(tekst: &str) -> String {
    static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SEKRETU_W_TEKSCIE).unwrap());
    WZOR.replace_all(tekst, "***").into_owned()
}

fn ostatnie_znaki(s: &str, n: usize) -> String {
    let ile = s.chars().count();
    if ile <= n {
        s.to_owned()
    } else {
        s.chars().skip(ile - n).collect()
    }
}

pub(crate) fn hermes_cron<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    akcja: &str,
    ident: &str,
    op: &mut O,
    uruchom: Option<&UruchomWynik<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<(i32, String), E> {
    let checkout = checkout(u);
    let Some(checkout) = checkout else {
        return Err(Blad::komunikat(Rodzaj::BrakDomu, "brak środowiska Hermesa: uruchom instalację ponownie").into());
    };
    let python = op.hermes_python(&checkout)?;
    let argumenty = vec![
        "-p".to_owned(),
        PROFIL.to_owned(),
        "cron".to_owned(),
        akcja.to_owned(),
        ident.to_owned(),
    ];
    let argv = jarvo_logika_instalacji::hermes::argv_hermesa_z_python(&python, &argumenty);
    let wynik = match uruchom {
        Some(f) => f(&argv, env, Some(checkout.as_path())),
        None => uruchom_hermesa(&argv, env, Some(checkout.as_path()), przerwanie),
    };
    match wynik {
        Ok(r) => Ok((
            r.returncode,
            system::py_strip(&format!("{}{}", r.stdout, r.stderr)).to_owned(),
        )),
        Err(e) => match e.oserror() {
            Some(tekst) => Ok((1, tekst)),
            None => Err(e),
        },
    }
}

pub(crate) fn przelacz_rutyny<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    zmiana: &ZmianaRutyn<'_>,
    op: &mut O,
    uruchom: Option<&UruchomWynik<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Value, E> {
    let wlacz = zmiana.wlacz;
    let powod = zmiana.powod;
    let reczne = zmiana.reczne;
    let Some(checkout) = checkout(u) else {
        return Err(Blad::komunikat(Rodzaj::BrakDomu, "brak środowiska Hermesa: uruchom instalację ponownie").into());
    };
    if python_hermesa(u, op)?.is_none() {
        return Err(Blad::komunikat(Rodzaj::BrakDomu, "brak środowiska Hermesa: uruchom instalację ponownie").into());
    }
    let stan_przed = stan_rutyn(u, op)?;
    let rutyny: Vec<String> = lista(&stan_przed, "lista")?
        .iter()
        .filter(|r| pobierz(r, "jest").ok().flatten().is_some_and(prawdziwa))
        .filter_map(|r| pole_str(r, "id").ok())
        .collect();
    if rutyny.is_empty() {
        return Err(Blad::komunikat(Rodzaj::BrakDomu, "brak rutyn Jarva (flota nie zainstalowana)").into());
    }
    let mut e = srodowisko_env(u, env)?;
    usun_z_env(&mut e, "HERMES_YOLO_MODE");
    let akcja = if wlacz { "resume" } else { "pause" };
    let python = op.hermes_python(&checkout)?;
    let mut argv_lista = Vec::with_capacity(rutyny.len());
    for ident in &rutyny {
        let argumenty = vec![
            "-p".to_owned(),
            PROFIL.to_owned(),
            "cron".to_owned(),
            akcja.to_owned(),
            ident.clone(),
        ];
        argv_lista.push(jarvo_logika_instalacji::hermes::argv_hermesa_z_python(
            &python, &argumenty,
        ));
    }
    let anuluj = AtomicBool::new(false);
    let (nadawca, odbiorca) = mpsc::channel::<(usize, Result<(i32, String), E>)>();
    let przerwanie_watku = || -> Result<(), E> {
        if anuluj.load(Ordering::Relaxed) {
            return Err(Blad::komunikat(Rodzaj::System, "przerwano").into());
        }
        przerwanie()
    };
    let wyniki_watkow: Vec<Result<(i32, String), E>> = std::thread::scope(|s| {
        let mut uchwyty = Vec::with_capacity(argv_lista.len());
        for (i, argv) in argv_lista.iter().enumerate() {
            let e_ref = &e;
            let checkout_ref = &checkout;
            let uruchom_ref = uruchom;
            let przerwanie_ref = &przerwanie_watku;
            let nadawca = nadawca.clone();
            uchwyty.push(s.spawn(move || {
                let wynik = match uruchom_ref {
                    Some(f) => f(argv, e_ref, Some(checkout_ref.as_path())),
                    None => uruchom_hermesa(argv, e_ref, Some(checkout_ref.as_path()), przerwanie_ref),
                };
                let wynik = match wynik {
                    Ok(r) => Ok((
                        r.returncode,
                        system::py_strip(&format!("{}{}", r.stdout, r.stderr)).to_owned(),
                    )),
                    Err(blad) => match blad.oserror() {
                        Some(tekst) => Ok((1, tekst)),
                        None => Err(blad),
                    },
                };
                let _ = nadawca.send((i, wynik));
            }));
        }
        drop(nadawca);
        let mut wyniki: Vec<Option<Result<(i32, String), E>>> = (0..argv_lista.len()).map(|_| None).collect();
        let mut odebrane = 0usize;
        let mut blad_przerwania: Option<E> = None;
        while odebrane < argv_lista.len() {
            if blad_przerwania.is_none()
                && let Err(e) = przerwanie()
            {
                anuluj.store(true, Ordering::Relaxed);
                blad_przerwania = Some(e);
            }
            match odbiorca.recv_timeout(Duration::from_millis(50)) {
                Ok((i, wynik)) => {
                    wyniki[i] = Some(wynik);
                    odebrane += 1;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        for h in uchwyty {
            let _ = h.join();
        }
        if let Some(e) = blad_przerwania {
            return Err(e);
        }
        Ok(wyniki
            .into_iter()
            .map(|w| {
                w.unwrap_or_else(|| Err(Blad::komunikat(Rodzaj::System, "brak wyniku wątku przełączania rutyn").into()))
            })
            .collect())
    })?;
    let mut wyniki = Map::new();
    for (ident, wynik) in rutyny.iter().zip(wyniki_watkow) {
        let (kod, tekst) = wynik?;
        let wartosc = if kod == 0 {
            "ok".to_owned()
        } else {
            format!("błąd (kod {kod}): {}", ostatnie_znaki(&bez_tokenu(&tekst), 160))
        };
        wyniki.insert(ident.clone(), Value::String(wartosc));
    }
    let mut stan = Map::new();
    stan.insert("wlaczone".into(), Value::Bool(wlacz));
    stan.insert("kiedy".into(), Value::String(format_teraz_iso()));
    stan.insert("powod".into(), Value::String(powod.to_owned()));
    stan.insert("reczne".into(), Value::Bool(reczne));
    stan.insert("wyniki".into(), Value::Object(wyniki.clone()));
    let ma_ok = wyniki.values().any(|v| v.as_str() == Some("ok"));
    if reczne || ma_ok {
        let tresc = format!("{}\n", dumps(&Value::Object(stan.clone()), false, false, Some(1)));
        przenosne::zapisz_atomowo(&zlacz(&stan_skarbca(u), "rutyny.json"), tresc.as_bytes(), None, 20)?;
    }
    Ok(Value::Object(stan))
}

pub(crate) fn rutyny_dzialaja<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<bool, E> {
    let r = stan_rutyn(u, op)?;
    Ok(lista(&r, "lista")?
        .iter()
        .any(|x| pobierz(x, "wlaczona").ok().flatten().is_some_and(prawdziwa)))
}

pub(crate) fn rutyny_czekaja<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<bool, E> {
    let r = stan_rutyn(u, op)?;
    let mut jest = Vec::new();
    for x in lista(&r, "lista")? {
        if pobierz(x, "jest")?.is_some_and(prawdziwa) {
            let wlaczona = pobierz(x, "wlaczona")?.is_some_and(prawdziwa);
            let biegla = pobierz(x, "biegla")?.is_some_and(prawdziwa);
            if wlaczona || biegla {
                return Ok(false);
            }
            jest.push(x);
        }
    }
    if jest.is_empty() {
        return Ok(false);
    }
    let zapis = wczytaj_json(&zlacz(&stan_skarbca(u), "rutyny.json"));
    Ok(match &zapis {
        Value::Object(m) => !m.contains_key("wlaczone"),
        _ => true,
    })
}

pub(crate) fn mozg_podlaczony<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    op: &mut O,
    uruchom: Option<&UruchomWynik<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<bool, E> {
    let python = python_hermesa(u, op)?;
    let app = op.katalog_aplikacji(u)?;
    let plik = zlacz_wiele(&app, &["hq", "plugin", "aplikacja.py"]);
    let Some(python) = python else {
        return Ok(false);
    };
    if !plik.is_file() || !profil(u).is_dir() {
        return Ok(false);
    }
    let mut e = srodowisko_env(u, env)?;
    usun_z_env(&mut e, "HERMES_YOLO_MODE");
    let argv = vec![
        tekst_sciezki(&python),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        "-c".to_owned(),
        SKRYPT_MOZGU.to_owned(),
        tekst_sciezki(&plik),
        tekst_sciezki(&profil(u)),
    ];
    let cwd = checkout(u);
    let wynik = match uruchom {
        Some(f) => match f(&argv, &e, cwd.as_deref()) {
            Ok(r) => r,
            Err(err) => {
                if err.ignorowany_mozgu() {
                    return Ok(false);
                }
                return Err(err);
            }
        },
        None => match uruchom_hermesa(&argv, &e, cwd.as_deref(), przerwanie) {
            Ok(r) => r,
            Err(err) => {
                if err.ignorowany_mozgu() {
                    return Ok(false);
                }
                return Err(err);
            }
        },
    };
    if wynik.returncode != 0 {
        return Ok(false);
    }
    let stdout = system::py_strip(&wynik.stdout);
    if stdout.is_empty() {
        return Ok(false);
    }
    let linie = jarvo_fundament::tekst::linie(stdout);
    let Some(ostatnia) = linie.last() else {
        return Ok(false);
    };
    let Ok(parsed) = jarvo_fundament::json::loads(ostatnia) else {
        return Ok(false);
    };
    let Value::Object(mapa) = parsed else {
        return Ok(false);
    };
    Ok(mapa.get("polaczony").is_some_and(prawdziwa))
}

pub(crate) fn wlacz_po_mozgu<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    env: &Value,
    mozg: Option<bool>,
    op: &mut O,
    uruchom: Option<&UruchomWynik<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<Option<Value>, E> {
    if !rutyny_czekaja(u, op)? {
        return Ok(None);
    }
    let jest = match mozg {
        Some(m) => m,
        None => mozg_podlaczony(u, env, op, uruchom, przerwanie)?,
    };
    if !jest {
        return Ok(None);
    }
    przelacz_rutyny(
        u,
        env,
        &ZmianaRutyn {
            wlacz: true,
            powod: POWOD_MOZGU,
            reczne: false,
        },
        op,
        uruchom,
        przerwanie,
    )
    .map(Some)
}

pub(crate) fn opis_rutyn<E: BladOperacji, O: Operacje<E>>(u: &Uklad, op: &mut O) -> Result<Vec<String>, E> {
    let r = stan_rutyn(u, op)?;
    if !prawdziwa(get_lub(&r, "zainstalowane", &Value::Bool(false))) {
        return Ok(vec![format!(
            "Rutyn jeszcze nie ma ({}): instaluje je krok floty.",
            get_or_empty(&r, "plik")
        )]);
    }
    let mut w = Vec::new();
    for x in lista(&r, "lista")? {
        if !pobierz(x, "jest")?.is_some_and(prawdziwa) {
            w.push(format!("  {}: brak", pole_str(x, "id")?));
            continue;
        }
        let deliver = get_or_empty(x, "deliver");
        let dokad = if deliver.starts_with("telegram") {
            "Telegram".to_owned()
        } else {
            let d = if deliver.is_empty() {
                "local".to_owned()
            } else {
                deliver.clone()
            };
            if d == "local" { "panel".to_owned() } else { deliver }
        };
        let wlaczona = pobierz(x, "wlaczona")?.is_some_and(prawdziwa);
        let nastepny = get_or_empty(x, "nastepny");
        let mut linia = format!(
            "  {} ({}): {} · {} · dostarczanie: {dokad}",
            get_or_empty(x, "nazwa"),
            pole_str(x, "id")?,
            if wlaczona { "włączona" } else { "wstrzymana" },
            get_or_empty(x, "harmonogram")
        );
        if wlaczona && !nastepny.is_empty() {
            linia.push_str(&format!(" · następnie {nastepny}"));
        }
        w.push(linia);
    }
    Ok(w)
}

pub fn polecenie_rutyny<E: BladOperacji, O: Operacje<E>>(
    u: &Uklad,
    args: &ArgumentyRutyny,
    ot: &O::Otoczenie,
    op: &mut O,
    uruchom: Option<&UruchomWynik<'_, E>>,
    przerwanie: &Przerwanie<'_, E>,
) -> Result<i32, E> {
    if !zainstalowane(u) {
        return brak_instalacji(u, op);
    }
    if args.akcja == "status" {
        if args.json {
            let mut stan = stan_rutyn(u, op)?;
            let zapis = wczytaj_json(&zlacz(&stan_skarbca(u), "rutyny.json"));
            if let Value::Object(m) = &mut stan {
                m.insert("zapis".into(), zapis);
            }
            op.wypisz(&dumps(&stan, false, false, Some(1)), false, false)?;
            return Ok(0);
        }
        op.wypisz(
            "Rutyny Jarva (cron w bramie; działają, gdy działa serwis):",
            false,
            false,
        )?;
        for linia in opis_rutyn(u, op)? {
            op.wypisz(&linia, false, false)?;
        }
        if rutyny_czekaja(u, op)? {
            op.wypisz(
                "Rutyny czekają na mózg: włączą się same, gdy go podłączysz.",
                false,
                false,
            )?;
        }
        let b = sprawdz_brame(u, ot, op)?;
        if get_or_empty(&b, "stan") != "ok" {
            op.wypisz(&format!("Uwaga: brama {}.", get_or_empty(&b, "opis")), false, false)?;
        }
        return Ok(0);
    }
    let wlacz = args.akcja == "on";
    op.wypisz(
        &format!("{} rutyny Jarva…", if wlacz { "Włączam" } else { "Wstrzymuję" }),
        false,
        true,
    )?;
    let powod = format!("jarvo rutyny {}", args.akcja);
    let env = op.env_otoczenia(ot)?;
    let zmiana = ZmianaRutyn {
        wlacz,
        powod: &powod,
        reczne: true,
    };
    let stan = match przelacz_rutyny(u, &env, &zmiana, op, uruchom, przerwanie) {
        Ok(s) => s,
        Err(e) => {
            if let Some(msg) = e.runtime() {
                op.wypisz(&format!("BŁĄD: {msg}"), true, false)?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    let wyniki = pole(&stan, "wyniki")?;
    if let Value::Object(mapa) = wyniki {
        for (i, w) in mapa {
            op.wypisz(&format!("  {i}: {}", tekst_pythona(w)), false, false)?;
        }
    }
    if wlacz {
        op.wypisz(
            "Raporty rutyn zobaczysz w panelu: w rozmowie z Jarvem i w „Aktualizacjach”.",
            false,
            false,
        )?;
    }
    let wszystkie_ok = match wyniki {
        Value::Object(m) => m.values().all(|v| v.as_str() == Some("ok")),
        _ => false,
    };
    Ok(if wszystkie_ok { 0 } else { 1 })
}

pub(crate) fn wdroz_flote<E: BladOperacji, O: Operacje<E>>(u: &Uklad, ot: &O::Otoczenie, op: &mut O) -> Result<Value, E> {
    let env = op.env_otoczenia(ot)?;
    let srod = srodowisko_env(u, &env)?;
    let mut wynik = op.flota_zainstaluj(u, ot, &srod)?;
    let (stan, _powod) = op.stan_serwisu(u, ot)?;
    {
        let mapa = match &mut wynik {
            Value::Object(m) => m,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object does not support item assignment", typ_pythona(inne)),
                )
                .into());
            }
        };
        mapa.insert("zrestartowane".into(), Value::Array(Vec::new()));
        mapa.insert("serwis_dziala".into(), Value::Bool(stan.is_some()));
    }
    if stan.is_some() {
        let mut klient = op.nadzorca_klient(ot, u)?;
        let biezacy = wynik.clone();
        let nazwy = op.flota_uslugi_do_restartu(ot, &biezacy)?;
        let mut zrestartowane = Vec::new();
        for nazwa in nazwy {
            op.nadzorca_restart(&mut klient, &nazwa)?;
            zrestartowane.push(Value::String(nazwa));
        }
        let panel = zrestartowane.iter().any(|v| v.as_str() == Some("panel"));
        if let Value::Object(mapa) = &mut wynik {
            mapa.insert("zrestartowane".into(), Value::Array(zrestartowane));
        }
        if panel {
            let odcisk = get_or_empty(&wynik, "odcisk_panelu");
            op.flota_potwierdz_restart_panelu(ot, u, &odcisk)?;
        }
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;
    use std::fs;

    fn uklad_w(katalog: &Path) -> Uklad {
        Uklad::z_pol([
            katalog.to_path_buf(),
            katalog.join("program"),
            katalog.join("dane"),
            katalog.join("stan"),
            katalog.join("logi"),
            katalog.join("cache"),
            katalog.join("build"),
        ])
    }

    #[test]
    fn synchronizowany_rozpoznaje_chmury() {
        let env = json!({"OneDrive": r"C:\Users\Michał\OneDrive"});
        assert_eq!(
            synchronizowany(Path::new(r"C:\Users\Michał\OneDrive\Jarvo\dane"), &env).unwrap(),
            Some("OneDrive".to_owned())
        );
        assert_eq!(
            synchronizowany(Path::new(r"C:\Users\Michał\OneDrive - Firma\x"), &json!({})).unwrap(),
            Some("OneDrive".to_owned())
        );
        assert_eq!(
            synchronizowany(
                Path::new("/Users/m/Library/Mobile Documents/com~apple~CloudDocs/Jarvo"),
                &json!({})
            )
            .unwrap(),
            Some("iCloud".to_owned())
        );
        assert_eq!(synchronizowany(Path::new(r"D:\JarvoTest\dane"), &env).unwrap(), None);
        assert_eq!(
            synchronizowany(Path::new("/home/m/.local/share/jarvo"), &json!({})).unwrap(),
            None
        );
    }

    #[test]
    fn rutyny_ids_z_jobs_yaml_albo_zapas() {
        let t = Katalog::nowy();
        assert_eq!(
            rutyny_ids(t.sciezka()).unwrap(),
            RUTYNY.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()
        );
        let plik = t.sciezka().join("profiles").join(PROFIL).join("cron").join("jobs.yaml");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(
            &plik,
            "- id: jarvo-patrol\n- id: \"jarvo-daily-brief\"\n- id: jarvo-patrol\n",
        )
        .unwrap();
        assert_eq!(
            rutyny_ids(t.sciezka()).unwrap(),
            vec!["jarvo-patrol".to_owned(), "jarvo-daily-brief".to_owned()]
        );
    }

    #[test]
    fn uruchamialna_i_stan_rutyn() {
        assert!(uruchamialna(&json!({})).unwrap());
        assert!(!uruchamialna(&json!({"enabled": false})).unwrap());
        assert!(!uruchamialna(&json!({"state": " paused "})).unwrap());
        assert!(!uruchamialna(&json!({"paused_at": "2026-10-25T02:00:00"})).unwrap());
        assert!(uruchamialna(&json!({"enabled": true, "state": "scheduled"})).unwrap());

        let t = Katalog::nowy();
        let plik = t.sciezka().join("jobs.json");
        fs::write(
            &plik,
            r#"{"jobs": [{"id": "jarvo-patrol", "name": "Patrol", "enabled": true,
                "state": "scheduled", "deliver": "local", "schedule": {"expr": "every 30m"}}]}"#,
        )
        .unwrap();
        let stan = stan_rutyn_z_danych(&plik, &["jarvo-patrol".to_owned(), "brak".to_owned()]).unwrap();
        assert_eq!(stan["zainstalowane"], Value::Bool(true));
        let lista_rutyn = stan["lista"].as_array().unwrap();
        assert_eq!(lista_rutyn[0]["wlaczona"], Value::Bool(true));
        assert_eq!(lista_rutyn[0]["harmonogram"], Value::String("every 30m".to_owned()));
        assert_eq!(lista_rutyn[1], json!({"id": "brak", "jest": false}));
    }

    #[test]
    fn bez_tokenu_maskuje_sekret() {
        let tekst = "Failed: token 123456:abcdefghijklmnopqrstuvwxyz0123456789 koniec";
        assert_eq!(bez_tokenu(tekst), "Failed: token *** koniec");
        assert_eq!(bez_tokenu("brak sekretu"), "brak sekretu");
    }

    #[test]
    fn opis_kompilacji_kody_i_raport() {
        let t = Katalog::nowy();
        let u = uklad_w(t.sciezka());
        assert_eq!(
            opis_kompilacji(&u, 1),
            "skarbiec zajęty (inny przebieg albo zasiew), następna próba za minutę"
        );
        assert_eq!(
            opis_kompilacji(&u, 2),
            "nieudana (kod 2); szczegóły: jarvo wiedza kompiluj"
        );
        let stan = stan_skarbca(&u);
        fs::create_dir_all(&stan).unwrap();
        fs::write(
            stan.join("wiedza-kompilacja.json"),
            r#"{"raport": {"szkice": 3, "nowe": 2, "aktualizacje": 1, "sprzeczne": 0, "odrzucone": 1, "bledy": 0, "przerwana": true}}"#,
        )
        .unwrap();
        assert_eq!(
            opis_kompilacji(&u, 0),
            "3 szkiców → 2 nowych, 1 aktualizacji, 0 sprzecznych, 1 odrzuconych, 0 błędów; przerwana: True"
        );
    }

    #[test]
    fn najdluzsza_sciezka_pomija_katalogi_z_kropka() {
        let t = Katalog::nowy();
        let widoczny = t.sciezka().join("a");
        let ukryty = t.sciezka().join(".ukryty").join("bardzo-dluga-nazwa");
        fs::create_dir_all(&widoczny).unwrap();
        fs::create_dir_all(&ukryty).unwrap();
        fs::write(widoczny.join("plik.md"), "x").unwrap();
        fs::write(ukryty.join("plik.md"), "x").unwrap();
        let dl = najdluzsza_sciezka(t.sciezka());
        assert!(dl >= tekst_sciezki(&widoczny.join("plik.md")).chars().count());
        assert!(dl < tekst_sciezki(&ukryty.join("plik.md")).chars().count());
    }

    #[cfg(unix)]
    #[test]
    fn najdluzsza_sciezka_liczy_zerwane_dowiazanie() {
        let t = Katalog::nowy();
        let link = t.sciezka().join("zerwany-link");
        std::os::unix::fs::symlink(t.sciezka().join("nie-ma"), &link).unwrap();
        assert_eq!(najdluzsza_sciezka(t.sciezka()), tekst_sciezki(&link).chars().count());
    }

    #[test]
    fn sprawdz_skarbiec_liczy_notatki_i_ostrzega_o_chmurze() {
        let t = Katalog::nowy();
        let u = uklad_w(t.sciezka());
        let k = skarbiec(&u);
        fs::create_dir_all(k.join("pojecia")).unwrap();
        fs::create_dir_all(k.join("zrodla")).unwrap();
        fs::create_dir_all(k.join(".ukryty")).unwrap();
        fs::write(k.join("SCHEMA.md"), "x").unwrap();
        fs::write(k.join("pojecia").join("fakt.md"), "x").unwrap();
        fs::write(k.join("zrodla").join("zrodlo.md"), "x").unwrap();
        fs::write(k.join(".ukryty").join("x.md"), "x").unwrap();
        let r = sprawdz_skarbiec(&u, &json!({})).unwrap();
        assert_eq!(r["stan"], "ok");
        assert!(r["opis"].as_str().unwrap().contains("(2 notatek)"));
        let env = json!({"OneDrive": t.sciezka().to_string_lossy()});
        let r = sprawdz_skarbiec(&u, &env).unwrap();
        assert_eq!(r["stan"], "blad");
    }

    #[test]
    fn sprawdz_lint_bez_jsonu_i_z_bledami() {
        let t = Katalog::nowy();
        let u = uklad_w(t.sciezka());
        let k = skarbiec(&u);
        fs::create_dir_all(&k).unwrap();
        assert_eq!(sprawdz_lint(&u)["opis"], "jeszcze nie biegł");
        let stan = stan_skarbca(&u);
        fs::create_dir_all(&stan).unwrap();
        fs::write(
            stan.join("wiedza-lint.json"),
            r#"{"data": "2026-10-25", "notatek": 4, "bledy": 1, "ostrzezenia": 2, "pierwsze_bledy": ["martwy link [[a]]"]}"#,
        )
        .unwrap();
        let r = sprawdz_lint(&u);
        assert_eq!(r["stan"], "uwaga");
        assert!(r["opis"].as_str().unwrap().contains("(np. martwy link [[a]])"));
    }

    #[test]
    fn sprawdz_lint_czyta_stary_lint_md() {
        let t = Katalog::nowy();
        let u = uklad_w(t.sciezka());
        let k = skarbiec(&u);
        fs::create_dir_all(&k).unwrap();
        fs::write(
            k.join("LINT.md"),
            "# Lint skarbca (2026-10-20)\r\n\r\nNotatek: 7 · błędy: 1 · ostrzeżenia: 3\r\n",
        )
        .unwrap();
        let r = sprawdz_lint(&u);
        assert_eq!(r["stan"], "uwaga");
        assert_eq!(r["opis"], "2026-10-20: 7 notatek, błędy: 1, ostrzeżenia: 3");
        assert_eq!(
            r["rada"],
            "Zakładka Wiedza → Lint albo `jarvo wiedza lint`; część naprawi kompilacja, resztę orzeczenie."
        );
        fs::write(k.join("LINT.md"), "Notatek: 2 · błędy: 0 · ostrzeżenia: 0\n").unwrap();
        let r = sprawdz_lint(&u);
        assert_eq!(r["stan"], "ok");
        assert_eq!(r["opis"], "?: 2 notatek, błędy: 0, ostrzeżenia: 0");
    }

    #[test]
    fn pokrycie_wektorow_liczy_tylko_aktualne() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("wiedza.db");
        {
            let db = rusqlite::Connection::open(&baza).unwrap();
            db.execute_batch(
                "CREATE TABLE wpisy(sciezka TEXT, mtime REAL, rozmiar INTEGER);
                 CREATE TABLE wektory(sciezka TEXT, model TEXT, mtime REAL, rozmiar INTEGER, wektor BLOB);
                 INSERT INTO wpisy VALUES ('pojecia/a', 1.0, 2), ('zrodla/b', 1.0, 2);
                 INSERT INTO wektory VALUES ('pojecia/a', 'm', 1.0, 2, x'01');
                 INSERT INTO wektory VALUES ('zrodla/b', 'm', 1.0, 2, x'01');",
            )
            .unwrap();
        }
        let przerwanie = || Ok::<(), Blad>(());
        let wynik = pokrycie_wektorow(&baza, "m", &["zrodla/".to_owned()], &przerwanie).unwrap();
        assert_eq!(wynik, Some((1, 1)));
        let wynik = pokrycie_wektorow(&t.sciezka().join("brak.db"), "m", &[], &przerwanie).unwrap();
        assert_eq!(wynik, None);
    }

    #[cfg(unix)]
    #[derive(Debug)]
    struct BladTimeout {
        cmd: Vec<String>,
        timeout: f64,
        output: Option<Vec<u8>>,
        stderr: Option<Vec<u8>>,
    }

    #[cfg(unix)]
    impl From<Blad> for BladTimeout {
        fn from(b: Blad) -> Self {
            panic!("nieoczekiwany błąd: {b}");
        }
    }

    #[cfg(unix)]
    impl BladOperacji for BladTimeout {
        fn oserror(&self) -> Option<String> {
            None
        }

        fn runtime(&self) -> Option<String> {
            None
        }

        fn ignorowany_mozgu(&self) -> bool {
            false
        }

        fn timeout(argv: &[String], czas: f64, stdout: Option<&[u8]>, stderr: Option<&[u8]>) -> Self {
            BladTimeout {
                cmd: argv.to_vec(),
                timeout: czas,
                output: stdout.map(|b| b.to_vec()),
                stderr: stderr.map(|b| b.to_vec()),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_hermesa_po_limicie_zwraca_dane_jak_python() {
        let argv = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf out; printf err >&2; sleep 5".to_owned(),
        ];
        let przerwanie = || Ok::<(), BladTimeout>(());
        let start = std::time::Instant::now();
        let wynik = uruchom_hermesa_z_limitem(&argv, &json!({}), None, Duration::from_millis(300), 0.3, &przerwanie);
        let blad = wynik.unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!(blad.cmd, argv);
        assert_eq!(blad.timeout, 0.3);
        assert_eq!(blad.output.as_deref(), Some(b"out".as_slice()));
        assert_eq!(blad.stderr.as_deref(), Some(b"err".as_slice()));
        let blad = <Blad as BladOperacji>::timeout(&argv, 120.0, None, None);
        assert_eq!(
            blad.to_string(),
            "Command '['sh', '-c', 'printf out; printf err >&2; sleep 5']' timed out after 120.0 seconds"
        );
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_hermesa_przerywa_czekanie() {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "sleep 5".to_owned()];
        let licznik = std::sync::atomic::AtomicU32::new(0);
        let przerwanie = || {
            if licznik.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
                return Err(Blad::komunikat(Rodzaj::System, "przerwano"));
            }
            Ok(())
        };
        let start = std::time::Instant::now();
        let blad = uruchom_hermesa(&argv, &json!({}), None, &przerwanie).unwrap_err();
        assert!(blad.to_string().contains("przerwano"));
        assert!(start.elapsed() < Duration::from_secs(4));
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_na_pierwszym_planie_zwraca_kod() {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "exit 3".to_owned()];
        let przerwanie = || Ok::<(), Blad>(());
        assert_eq!(
            uruchom_na_pierwszym_planie(&argv, &json!({}), None, true, &przerwanie).unwrap(),
            3
        );
    }
}
