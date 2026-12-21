//! Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: N12, U04, U05, E13, F08).
//!
//! Telefonem testowym jest telefon właściciela z debugowaniem USB albo bezprzewodowym (Android 11+) albo emulator
//! z Android Studio, przez adb z Android SDK Platform-Tools (vendor/natywne.yaml, `kiedy: przy-uzyciu`). Ekran
//! pokazuje scrcpy w osobnym oknie na tym komputerze. Logika bez Pythona; wiązanie PyO3 w `rust/jarvo-py/src/android.rs`.
//!
//! Zależności spoza rdzenia (`jarvo/przy_uzyciu.py`, `jarvo/zmiany_hosta.py`, moduł floty `urzadzenie.py`) idą przez
//! interfejs zwrotny `Sasiad` i `UrzadzenieFloty`; wiązanie woła prawdziwych sąsiadów z Pythona. Funkcje własne modułu
//! podlegające podmianom w testach (`adb`, `scrcpy`, `katalog_adb`, `katalog_klucza`, `klucz_wlasciciela`,
//! `uruchom_okno`, `sciezki.platforma`) też idą przez `Sasiad`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
#[cfg(windows)]
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::manifest;
use crate::przenosne;
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;

/// Plik stanu telefonu w `<stan>`.
pub const STAN: &str = "android.json";
/// Dziennik ustawień telefonu do przywrócenia (urzadzenie.py).
pub const PRZYWROCENIA: &str = "android-przywroc.json";
/// Klucz adb w katalogu konta.
pub const KLUCZE_ADB: [&str; 2] = ["adbkey", "adbkey.pub"];
/// Telefony sparowane przez Wi-Fi (`adb pair`).
pub const ZNANE_HOSTY: &str = "adb_known_hosts.pb";
/// Suma w dzienniku zmian hosta, zanim adb zapisze plik.
pub const OCZEKUJE: &str = "oczekuje-na-adb";
/// Nazwa narzędzia platform-tools w manifeście.
pub const PLATFORM_TOOLS: &str = "platform-tools";
/// Nazwa narzędzia scrcpy w manifeście.
pub const SCRCPY: &str = "scrcpy";
/// Adres licencji Android SDK.
pub const LICENCJA_URL: &str = "https://developer.android.com/studio/terms";
/// Wzór adresu host:port (IPv6 w nawiasach).
pub const ADRES_WZOR: &str = r"^(?:\[[0-9A-Fa-f:.%]+\]|[A-Za-z0-9][A-Za-z0-9.\-]*):\d{1,5}$";
/// Wzór numeru urządzenia z `adb devices`.
pub const SERIAL_WZOR: &str = r"^[A-Za-z0-9][A-Za-z0-9._:\-\[\]%]{0,127}$";
/// Wzór kodu parowania (6 cyfr).
pub const KOD_WZOR: &str = r"^\d{6}$";
/// Domyślny czas jednego polecenia adb w sekundach.
pub const CZAS_ADB: f64 = 60.0;
/// Stany urządzenia z `adb devices` po polsku.
pub const STANY: [(&str, &str); 9] = [
    ("device", "gotowy"),
    ("unauthorized", "czeka na zgodę na telefonie"),
    ("offline", "nie odpowiada"),
    ("no permissions", "brak uprawnień do USB"),
    ("authorizing", "łączy się"),
    ("connecting", "łączy się"),
    ("recovery", "tryb recovery"),
    ("sideload", "tryb sideload"),
    ("bootloader", "bootloader"),
];
/// Rady dla błędnych stanów urządzenia.
pub const RADY: [(&str, &str); 3] = [
    (
        "unauthorized",
        "odblokuj telefon i zaakceptuj okno „Zezwolić na debugowanie USB?” (zaznacz „Zawsze zezwalaj z tego komputera”), potem jarvo android on jeszcze raz",
    ),
    (
        "offline",
        "odłącz i podłącz kabel albo wyłącz i włącz debugowanie USB, potem jarvo android on",
    ),
    (
        "no permissions",
        "Linux: reguły udev dla telefonów z Androidem (np. pakiet android-sdk-platform-tools-common, wymaga sudo) i ponowne podłączenie kabla",
    ),
];
/// Instrukcja podłączenia telefonu.
pub const JAK_PODLACZYC: &str = "Telefon: Ustawienia → Informacje o telefonie → 7 razy „Numer kompilacji” (opcje programisty), potem Opcje programisty → Debugowanie USB i kabel do tego komputera (Windows: przy niektórych telefonach sterownik USB producenta). Bez kabla (Android 11+): Debugowanie bezprzewodowe → Parowanie kodem i jarvo android on --paruj ADRES:PORT --kod KOD, potem --wifi ADRES:PORT z ekranu debugowania. Emulator z Android Studio adb widzi sam.";
/// Opis podglądu w HQ.
pub const PODGLAD_HQ: &str = "ekran telefonu pokazuje okno scrcpy: `jarvo android ekran`";
/// Co testy Twórcy aplikacji zmieniają na telefonie.
pub const CO_ZMIENIAJA: &str = "Co testy Twórcy aplikacji robią na tym urządzeniu: instalują i uruchamiają testowaną aplikację, robią zrzuty ekranu i na chwilę zmieniają ustawienia (rozmiar czcionki i ekranu, tryb ciemny, tryb samolotowy z Wi-Fi i danymi tylko przy kablu USB, uprawnienia testowanej aplikacji, tryb demo paska stanu przy zrzutach do sklepów). Każdą wartość zapisują przed zmianą i przywracają po teście, także po błędzie; czego nie zdążą (telefon odłączony w trakcie), przywróci następne użycie albo jarvo android off. Danych aplikacji nie czyszczą na Twoim telefonie, tylko na emulatorze albo telefonie oznaczonym jako testowy (jarvo android on --telefon-testowy). Najlepiej podłącz telefon testowy, nie prywatny.";

const PATHSEP: &str = if cfg!(windows) { ";" } else { ":" };

/// Strumień wyjścia `print`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wyjscie {
    /// `sys.stdout`.
    Stdout,
    /// `sys.stderr`.
    Stderr,
    /// Strumień `wyjscie` podany do `zgoda_na_licencje` (domyślnie `sys.stdout`).
    Podane,
}

/// Parametry uruchomienia okna scrcpy (`subprocess.Popen` w wiązaniu).
#[derive(Debug, Clone)]
pub struct OknoKw {
    /// Plik logu, otwierany w trybie dopisywania na `stdout` dziecka.
    pub log: PathBuf,
    /// Otoczenie procesu.
    pub env: Vec<(String, String)>,
    /// Katalog bieżący (`Path(ekran).parent`).
    pub cwd: PathBuf,
    /// Flagi utworzenia procesu na Windows.
    pub creationflags: Option<u32>,
    /// Nowa sesja na POSIX.
    pub start_new_session: bool,
}

/// Wynik czekania na okno scrcpy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikOkna {
    /// Proces zakończył się w ciągu 3 s kodem.
    Zakonczyl(i32),
    /// Proces nadal działa (minęło 3 s).
    Czeka,
}

/// Wywołanie bieżącej `uruchom_okno(argv, **kw)` (funkcja publiczna modułu, podmieniana w testach).
pub fn uruchom_okno<S: Sasiad>(s: &mut S, argv: &[String], kw: &OknoKw) -> Result<WynikOkna, BladOkna<S::Blad>> {
    s.uruchom_okno(argv, kw)
}

/// Błąd `przy_uzyciu.narzedzie`: `BladPrzyUzyciu` albo błąd sąsiada.
#[derive(Debug)]
pub enum BladNarzedzia<E> {
    /// `przy_uzyciu.BladPrzyUzyciu` z komunikatem.
    PrzyUzyciu(String),
    /// Inny błąd sąsiada.
    Inny(E),
}

/// Błąd otwarcia okna scrcpy.
#[derive(Debug)]
pub enum BladOkna<E> {
    /// `OSError` z `uruchom_okno` (`e.strerror or e`).
    OSError(String),
    /// Inny błąd sąsiada.
    Inny(E),
}

/// Operacje na module `profiles/jarvo-mobile/scripts/urzadzenie.py` aktywnej wersji Jarva.
pub trait UrzadzenieFloty<E> {
    /// `_znany(wpis)`.
    fn znany(&mut self, wpis: &Value) -> Result<bool, E>;
    /// `opis(wpis)`.
    fn opis(&mut self, wpis: &Value) -> Result<String, E>;
    /// `przywroc_zalegle(Adb(serial, program, korzen=..., env=...))`: (przywrocone, nie).
    fn przywroc_zalegle(
        &mut self,
        serial: &str,
        program: &str,
        korzen: &Path,
        env: &[(String, String)],
    ) -> Result<(Vec<String>, Vec<String>), E>;
}

/// Interfejs zwrotny do sąsiadów z Pythona i podmienianych funkcji modułu.
pub trait Sasiad {
    /// Błąd wywołania sąsiada.
    type Blad: From<Blad>;
    /// Moduł `urzadzenie.py`.
    type Urzadzenie: UrzadzenieFloty<Self::Blad>;

    /// `przy_uzyciu.natywnie(u)`.
    fn natywnie(&mut self, u: &Uklad) -> Result<bool, Self::Blad>;
    /// `przy_uzyciu.app_instalacji(u)`.
    fn app_instalacji(&mut self, u: &Uklad) -> Result<PathBuf, Self::Blad>;
    /// `przy_uzyciu.gotowe_narzedzie(u, nazwa)`.
    fn gotowe_narzedzie(&mut self, u: &Uklad, nazwa: &str) -> Result<Option<Value>, Self::Blad>;
    /// `przy_uzyciu.program_narzedzia(wpis, nazwa)`.
    fn program_narzedzia(&mut self, wpis: Option<&Value>, nazwa: &str) -> Result<Option<PathBuf>, Self::Blad>;
    /// `przy_uzyciu.narzedzie(u, nazwa, log=print)`.
    fn narzedzie(&mut self, u: &Uklad, nazwa: &str) -> Result<Value, BladNarzedzia<Self::Blad>>;
    /// `przy_uzyciu.rozmiar_mb(app, nazwa)`.
    fn rozmiar_mb(&mut self, app: &Path, nazwa: &str) -> Result<Option<f64>, Self::Blad>;
    /// `przy_uzyciu.terminal(sys.stdin)`.
    fn terminal_stdin(&mut self) -> Result<bool, Self::Blad>;
    /// `przy_uzyciu.terminal(wejscie)`.
    fn terminal_wejscie(&mut self) -> Result<bool, Self::Blad>;
    /// `(sys.stdin.readline() or "")`.
    fn czytaj_stdin(&mut self) -> Result<String, Self::Blad>;
    /// `(wejscie.readline() or "")`.
    fn czytaj_wejscie(&mut self) -> Result<String, Self::Blad>;
    /// `print(tekst, end=koniec, file=..., flush=flush)`.
    fn wypisz(&mut self, gdzie: Wyjscie, tekst: &str, koniec: &str, flush: bool) -> Result<(), Self::Blad>;
    /// `przy_uzyciu.uklad()`.
    fn uklad(&mut self) -> Result<Uklad, Self::Blad>;
    /// `_urzadzenie_floty(u)`.
    fn urzadzenie_floty(&mut self, u: &Uklad) -> Result<Option<Self::Urzadzenie>, Self::Blad>;
    /// `dict(os.environ)` jako pary.
    fn env_os(&mut self) -> Result<Vec<(String, String)>, Self::Blad>;

    /// `zmiany_hosta.RODZAJE`.
    fn rodzaje(&mut self) -> Result<Vec<String>, Self::Blad>;
    /// `zmiany_hosta.dopisz(u, rodzaj, **szczegoly)`.
    fn dopisz(&mut self, u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<Value, Self::Blad>;
    /// `zmiany_hosta.wpisy(u)`.
    fn wpisy(&mut self, u: &Uklad) -> Result<Vec<Value>, Self::Blad>;
    /// `zmiany_hosta.zapomnij(u, rodzaj, **szczegoly)`.
    fn zapomnij(&mut self, u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<i64, Self::Blad>;

    /// `sciezki.platforma()`.
    fn platforma(&mut self) -> Result<String, Self::Blad>;
    /// `sciezki.krotka_sciezka(p)`.
    fn krotka_sciezka(&mut self, p: &Path) -> Result<PathBuf, Self::Blad>;

    /// Bieżąca `adb(u)` (może być podmieniona w testach).
    fn adb(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Self::Blad>;
    /// Bieżąca `scrcpy(u)`.
    fn scrcpy(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Self::Blad>;
    /// Bieżąca `katalog_adb()`.
    fn katalog_adb(&mut self) -> Result<Option<PathBuf>, Self::Blad>;
    /// Bieżąca `katalog_klucza(u)`.
    fn katalog_klucza(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Self::Blad>;
    /// Bieżąca `klucz_wlasciciela()`.
    fn klucz_wlasciciela(&mut self) -> Result<Option<PathBuf>, Self::Blad>;
    /// Bieżąca `uruchom_adb(program, argv, env, czas)`.
    fn uruchom_adb(
        &mut self,
        program: &str,
        argv: &[String],
        env: &[(String, String)],
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, String), Self::Blad>;
    /// Bieżąca `uruchom_okno(argv, **kw)` i `proc.wait(3)`.
    fn uruchom_okno(&mut self, argv: &[String], kw: &OknoKw) -> Result<WynikOkna, BladOkna<Self::Blad>>;
    /// Bieżąca `lista_urzadzen(program, env)` (może być podmieniona w testach).
    fn lista_urzadzen(
        &mut self,
        program: &str,
        env: &[(String, String)],
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Vec<Value>, Option<String>), Self::Blad> {
        lista_urzadzen(self, program, env, przerwanie)
    }
}

/// Argumenty polecenia `on`.
#[derive(Debug, Clone, Default)]
pub struct ArgOn {
    pub akceptuje_licencje: bool,
    pub wifi: Option<String>,
    pub paruj: Option<String>,
    pub kod: Option<String>,
    pub urzadzenie: Option<String>,
    pub telefon_testowy: bool,
    pub telefon_prywatny: bool,
}

/// Argumenty polecenia `off`.
#[derive(Debug, Clone, Default)]
pub struct ArgOff {
    pub zostaw_adb: bool,
}

/// Argumenty polecenia `ekran`.
#[derive(Debug, Clone, Default)]
pub struct ArgEkran {
    pub urzadzenie: Option<String>,
    pub bez_dzwieku: bool,
    pub rozmiar: Option<String>,
    pub akceptuje_licencje: bool,
}

/// Argumenty polecenia `status`.
#[derive(Debug, Clone, Default)]
pub struct ArgStatus {
    pub json: bool,
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    let p = system::pathlib(p.as_os_str());
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => system::pathlib(r.as_os_str()),
        Some(_) => PathBuf::from("."),
        None => p,
    }
}

fn klucze_adb() -> Vec<String> {
    KLUCZE_ADB.iter().map(|s| (*s).to_owned()).collect()
}

#[cfg(test)]
fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            if ma.len() != mb.len() {
                return false;
            }
            ma.iter()
                .all(|(k, va)| mb.get(k).is_some_and(|vb| wartosci_rowne(va, vb)))
        }
        (Value::Array(la), Value::Array(lb)) => {
            la.len() == lb.len() && la.iter().zip(lb).all(|(x, y)| wartosci_rowne(x, y))
        }
        _ => a == b,
    }
}

fn env_value(pary: &[(String, String)]) -> Value {
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(mapa)
}

fn ustaw_zmienna(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

fn wypisz<S: Sasiad>(s: &mut S, gdzie: Wyjscie, tekst: &str) -> Result<(), S::Blad> {
    s.wypisz(gdzie, tekst, "\n", false)
}

fn wypisz_do<S: Sasiad>(s: &mut S, gdzie: Wyjscie, tekst: &str, koniec: &str, flush: bool) -> Result<(), S::Blad> {
    s.wypisz(gdzie, tekst, koniec, flush)
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(manifest::prawdziwa)
}

fn tekst_wartosci(v: Option<&Value>) -> String {
    manifest::tekst_pythona(v.unwrap_or(&Value::Null))
}

fn pole_wartosc<'a>(d: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match d {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", manifest::typ_pythona(inne)),
        )),
    }
}

fn pole_napis(d: &Value, klucz: &str) -> Result<String, Blad> {
    match pole_wartosc(d, klucz)? {
        Value::String(s) => Ok(s.clone()),
        inne => Ok(manifest::tekst_pythona(inne)),
    }
}

fn ostatnie(tekst: &str, ile: usize) -> String {
    let liczba = tekst.chars().count();
    if liczba <= ile {
        return tekst.to_owned();
    }
    tekst.chars().skip(liczba - ile).collect()
}

fn splitlines_py(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let granica = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !granica {
            continue;
        }
        wynik.push(&s[start..i]);
        let mut po = i + z.len_utf8();
        if z == '\r'
            && let Some(&(j, '\n')) = iter.peek()
        {
            iter.next();
            po = j + 1;
        }
        start = po;
    }
    if start < s.len() {
        wynik.push(&s[start..]);
    }
    wynik
}

/// Klucz słownika w wartości JSON z Pythona. Zachowuje typ klucza, bo `json.dumps(sort_keys=True)`
/// sortuje oryginalne klucze, a dopiero potem zamienia je na napisy.
#[derive(Debug, Clone)]
pub enum KluczJson {
    Null,
    Logiczna(bool),
    Calkowita(String),
    Zmiennoprzecinkowa(f64),
    Napis(String),
}

impl KluczJson {
    /// Napis klucza w JSON, jak `json.dumps`: `None` daje `"null"`, bool `"true"`/`"false"`, liczby i napisy.
    pub fn napis(&self) -> String {
        match self {
            KluczJson::Null => "null".to_owned(),
            KluczJson::Logiczna(b) => {
                if *b {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
            KluczJson::Calkowita(s) => s.clone(),
            KluczJson::Zmiennoprzecinkowa(f) => napis_float(*f),
            KluczJson::Napis(s) => s.clone(),
        }
    }

    fn typ_pythona(&self) -> &'static str {
        match self {
            KluczJson::Null => "NoneType",
            KluczJson::Logiczna(_) => "bool",
            KluczJson::Calkowita(_) => "int",
            KluczJson::Zmiennoprzecinkowa(_) => "float",
            KluczJson::Napis(_) => "str",
        }
    }

    fn jest_liczba(&self) -> bool {
        matches!(
            self,
            KluczJson::Logiczna(_) | KluczJson::Calkowita(_) | KluczJson::Zmiennoprzecinkowa(_)
        )
    }

    fn porownaj(&self, inny: &KluczJson) -> Result<Ordering, Blad> {
        match (self, inny) {
            (KluczJson::Napis(a), KluczJson::Napis(b)) => Ok(a.cmp(b)),
            (KluczJson::Null, KluczJson::Null) => Ok(Ordering::Equal),
            (a, b) if a.jest_liczba() && b.jest_liczba() => Ok(porownaj_liczby_kluczy(a, b)),
            (a, b) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "'<' not supported between instances of '{}' and '{}'",
                    a.typ_pythona(),
                    b.typ_pythona()
                ),
            )),
        }
    }
}

/// Wartość JSON z zachowaniem semantyki Pythona: dowolnie duże liczby całkowite, `NaN` i nieskończoności,
/// typy kluczy słownika i kolejność wpisów.
#[derive(Debug, Clone)]
pub enum Json {
    Null,
    Logiczna(bool),
    Calkowita(String),
    Zmiennoprzecinkowa(f64),
    Napis(String),
    Lista(Vec<Json>),
    Slownik(Vec<(KluczJson, Json)>),
}

impl Json {
    /// Wartość z `serde_json::Value`: klucze są napisami, kolejność zostaje.
    pub fn z_value(v: &Value) -> Json {
        match v {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Logiczna(*b),
            Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
                (Some(i), _, _) => Json::Calkowita(i.to_string()),
                (_, Some(u), _) => Json::Calkowita(u.to_string()),
                (_, _, Some(f)) => Json::Zmiennoprzecinkowa(f),
                _ => Json::Calkowita(n.to_string()),
            },
            Value::String(s) => Json::Napis(s.clone()),
            Value::Array(lista) => Json::Lista(lista.iter().map(Json::z_value).collect()),
            Value::Object(mapa) => Json::Slownik(
                mapa.iter()
                    .map(|(k, v)| (KluczJson::Napis(k.clone()), Json::z_value(v)))
                    .collect(),
            ),
        }
    }

    /// Wartość `serde_json::Value` dla funkcji rdzenia (duże liczby i `NaN` tracą dokładność).
    pub fn do_value(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Logiczna(b) => Value::Bool(*b),
            Json::Calkowita(s) => {
                if let Ok(i) = s.parse::<i64>() {
                    Value::Number(i.into())
                } else if let Ok(u) = s.parse::<u64>() {
                    Value::Number(u.into())
                } else {
                    s.parse::<f64>()
                        .ok()
                        .and_then(Number::from_f64)
                        .map_or(Value::Null, Value::Number)
                }
            }
            Json::Zmiennoprzecinkowa(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Json::Napis(s) => Value::String(s.clone()),
            Json::Lista(lista) => Value::Array(lista.iter().map(Json::do_value).collect()),
            Json::Slownik(wpisy) => {
                let mut mapa = Map::new();
                for (k, v) in wpisy {
                    mapa.insert(k.napis(), v.do_value());
                }
                Value::Object(mapa)
            }
        }
    }
}

fn normalizuj_calkowita(s: &str) -> (bool, String) {
    let (ujemna, cyfry) = match s.strip_prefix('-') {
        Some(reszta) => (true, reszta),
        None => (false, s),
    };
    let cyfry = cyfry.trim_start_matches('0');
    if cyfry.is_empty() {
        (false, "0".to_owned())
    } else {
        (ujemna, cyfry.to_owned())
    }
}

fn porownaj_calkowite(a: &str, b: &str) -> Ordering {
    let (ujemna_a, cyfry_a) = normalizuj_calkowita(a);
    let (ujemna_b, cyfry_b) = normalizuj_calkowita(b);
    if cyfry_a == "0" && cyfry_b == "0" {
        return Ordering::Equal;
    }
    if ujemna_a != ujemna_b {
        return if ujemna_a {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let wartosc = if cyfry_a.len() != cyfry_b.len() {
        cyfry_a.len().cmp(&cyfry_b.len())
    } else {
        cyfry_a.as_bytes().cmp(cyfry_b.as_bytes())
    };
    if ujemna_a { wartosc.reverse() } else { wartosc }
}

fn podwoj_dziesietna(s: &str) -> String {
    let mut wynik = Vec::with_capacity(s.len() + 1);
    let mut przeniesienie = 0u8;
    for b in s.bytes().rev() {
        let wartosc = (b - b'0') * 2 + przeniesienie;
        wynik.push(b'0' + wartosc % 10);
        przeniesienie = wartosc / 10;
    }
    if przeniesienie > 0 {
        wynik.push(b'0' + przeniesienie);
    }
    wynik.reverse();
    wynik.into_iter().map(char::from).collect()
}

/// Część całkowita liczby zmiennoprzecinkowej w zapisie dziesiętnym i czy jest część ułamkowa.
fn rozloz_float(f: f64) -> (bool, String, bool) {
    let bity = f.to_bits();
    let znak = (bity >> 63) != 0;
    if f == 0.0 {
        return (znak, "0".to_owned(), false);
    }
    let wykladnik = ((bity >> 52) & 0x7ff) as i32;
    let ulamek = bity & ((1u64 << 52) - 1);
    let (mantysa, exp) = if wykladnik == 0 {
        (ulamek, -1074)
    } else {
        ((1u64 << 52) | ulamek, wykladnik - 1023 - 52)
    };
    if exp >= 0 {
        let mut dziesietna = mantysa.to_string();
        for _ in 0..exp {
            dziesietna = podwoj_dziesietna(&dziesietna);
        }
        (znak, dziesietna, false)
    } else {
        let shift = (-exp) as u32;
        if shift >= 64 {
            (znak, "0".to_owned(), mantysa != 0)
        } else {
            let calosc = mantysa >> shift;
            let reszta = mantysa & ((1u64 << shift) - 1);
            (znak, calosc.to_string(), reszta != 0)
        }
    }
}

fn porownaj_calkowita_float(calkowita: &str, f: f64) -> Ordering {
    if f.is_nan() {
        return Ordering::Equal;
    }
    if f == f64::INFINITY {
        return Ordering::Less;
    }
    if f == f64::NEG_INFINITY {
        return Ordering::Greater;
    }
    let (ujemna_c, cyfry_c) = normalizuj_calkowita(calkowita);
    if f == 0.0 {
        if cyfry_c == "0" {
            return Ordering::Equal;
        }
        return if ujemna_c {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let (ujemna_f, calosc_f, ulamek_f) = rozloz_float(f);
    if ujemna_c != ujemna_f {
        return if ujemna_c {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let wartosc = if cyfry_c.len() != calosc_f.len() {
        cyfry_c.len().cmp(&calosc_f.len())
    } else {
        cyfry_c.as_bytes().cmp(calosc_f.as_bytes())
    };
    let wynik = if wartosc == Ordering::Equal {
        if ulamek_f {
            if ujemna_c {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        } else {
            Ordering::Equal
        }
    } else {
        wartosc
    };
    if ujemna_c { wynik.reverse() } else { wynik }
}

fn porownaj_liczby_kluczy(a: &KluczJson, b: &KluczJson) -> Ordering {
    fn calkowita(k: &KluczJson) -> Option<&str> {
        match k {
            KluczJson::Logiczna(false) => Some("0"),
            KluczJson::Logiczna(true) => Some("1"),
            KluczJson::Calkowita(s) => Some(s.as_str()),
            _ => None,
        }
    }
    match (a, b) {
        (KluczJson::Zmiennoprzecinkowa(x), KluczJson::Zmiennoprzecinkowa(y)) => {
            x.partial_cmp(y).unwrap_or(Ordering::Equal)
        }
        (KluczJson::Zmiennoprzecinkowa(x), inna) => {
            let c = calkowita(inna).unwrap_or("0");
            porownaj_calkowita_float(c, *x).reverse()
        }
        (inna, KluczJson::Zmiennoprzecinkowa(y)) => {
            let c = calkowita(inna).unwrap_or("0");
            porownaj_calkowita_float(c, *y)
        }
        _ => porownaj_calkowite(calkowita(a).unwrap_or("0"), calkowita(b).unwrap_or("0")),
    }
}

fn napis_float(x: f64) -> String {
    if x.is_nan() {
        "NaN".to_owned()
    } else if x.is_infinite() {
        if x.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        }
    } else {
        Number::from_f64(x).map_or_else(
            || x.to_string(),
            |n| manifest::tekst_pythona(&Value::Number(n)),
        )
    }
}

fn escape_json(s: &str, out: &mut String) {
    out.push('"');
    for z in s.chars() {
        match z {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{09}' => out.push_str("\\t"),
            '\u{0a}' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0d}' => out.push_str("\\r"),
            z if (z as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", z as u32)),
            z => out.push(z),
        }
    }
    out.push('"');
}

fn dumps_json(
    v: &Json,
    indent: Option<usize>,
    sort_keys: bool,
    poziom: usize,
    out: &mut String,
) -> Result<(), Blad> {
    match v {
        Json::Null => out.push_str("null"),
        Json::Logiczna(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Calkowita(s) => out.push_str(s),
        Json::Zmiennoprzecinkowa(f) => out.push_str(&napis_float(*f)),
        Json::Napis(s) => escape_json(s, out),
        Json::Lista(lista) => {
            if lista.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if let Some(n) = indent {
                    out.push('\n');
                    for _ in 0..(poziom + 1) * n {
                        out.push(' ');
                    }
                } else if i > 0 {
                    out.push(' ');
                }
                dumps_json(x, indent, sort_keys, poziom + 1, out)?;
            }
            if let Some(n) = indent {
                out.push('\n');
                for _ in 0..poziom * n {
                    out.push(' ');
                }
            }
            out.push(']');
        }
        Json::Slownik(wpisy) => {
            if wpisy.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            let mut kolejnosc: Vec<usize> = (0..wpisy.len()).collect();
            if sort_keys {
                let mut blad = None;
                kolejnosc.sort_by(|&a, &b| match wpisy[a].0.porownaj(&wpisy[b].0) {
                    Ok(wartosc) => wartosc,
                    Err(e) => {
                        if blad.is_none() {
                            blad = Some(e);
                        }
                        Ordering::Equal
                    }
                });
                if let Some(e) = blad {
                    return Err(e);
                }
            }
            out.push('{');
            for (i, indeks) in kolejnosc.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if let Some(n) = indent {
                    out.push('\n');
                    for _ in 0..(poziom_plus(poziom, n)) {
                        out.push(' ');
                    }
                } else if i > 0 {
                    out.push(' ');
                }
                let (klucz, wartosc) = &wpisy[indeks];
                escape_json(&klucz.napis(), out);
                out.push_str(": ");
                dumps_json(wartosc, indent, sort_keys, poziom + 1, out)?;
            }
            if let Some(n) = indent {
                out.push('\n');
                for _ in 0..poziom * n {
                    out.push(' ');
                }
            }
            out.push('}');
        }
    }
    Ok(())
}

fn poziom_plus(poziom: usize, n: usize) -> usize {
    (poziom + 1) * n
}

fn json_dumps(v: &Json, indent: Option<usize>, sort_keys: bool) -> Result<String, Blad> {
    let mut out = String::new();
    dumps_json(v, indent, sort_keys, 0, &mut out)?;
    Ok(out)
}

struct ParserJson {
    znaki: Vec<char>,
    i: usize,
}

impl ParserJson {
    fn nowy(tekst: &str) -> Self {
        ParserJson {
            znaki: tekst.chars().collect(),
            i: 0,
        }
    }

    fn podglad(&self) -> Option<char> {
        self.znaki.get(self.i).copied()
    }

    fn zjedz(&mut self) -> Option<char> {
        let z = self.podglad()?;
        self.i += 1;
        Some(z)
    }

    fn odstepy(&mut self) {
        while matches!(self.podglad(), Some(' ' | '\t' | '\n' | '\r')) {
            self.i += 1;
        }
    }

    fn literal(&mut self, s: &str) -> bool {
        let n = s.chars().count();
        if self.i + n <= self.znaki.len() && self.znaki[self.i..self.i + n].iter().copied().eq(s.chars()) {
            self.i += n;
            true
        } else {
            false
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut wart = 0u32;
        for _ in 0..4 {
            let z = self.zjedz()?;
            wart = wart * 16 + z.to_digit(16)?;
        }
        Some(wart)
    }

    fn napis(&mut self) -> Option<String> {
        if self.zjedz()? != '"' {
            return None;
        }
        let mut wynik = String::new();
        loop {
            let z = self.zjedz()?;
            match z {
                '"' => return Some(wynik),
                '\\' => match self.zjedz()? {
                    '"' => wynik.push('"'),
                    '\\' => wynik.push('\\'),
                    '/' => wynik.push('/'),
                    'b' => wynik.push('\u{08}'),
                    'f' => wynik.push('\u{0c}'),
                    'n' => wynik.push('\n'),
                    'r' => wynik.push('\r'),
                    't' => wynik.push('\t'),
                    'u' => {
                        let kod = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&kod) {
                            let zapas = self.i;
                            if self.zjedz() == Some('\\')
                                && self.zjedz() == Some('u')
                                && let Some(dolny) = self.hex4()
                                && (0xDC00..=0xDFFF).contains(&dolny)
                            {
                                let cp = 0x10000 + ((kod - 0xD800) << 10) + (dolny - 0xDC00);
                                if let Some(znak) = char::from_u32(cp) {
                                    wynik.push(znak);
                                    continue;
                                }
                            }
                            self.i = zapas;
                            wynik.push('\u{FFFD}');
                        } else if let Some(znak) = char::from_u32(kod) {
                            wynik.push(znak);
                        } else {
                            wynik.push('\u{FFFD}');
                        }
                    }
                    _ => return None,
                },
                z if (z as u32) < 0x20 => return None,
                z => wynik.push(z),
            }
        }
    }

    fn liczba(&mut self) -> Option<Json> {
        let start = self.i;
        if self.podglad() == Some('-') {
            self.i += 1;
        }
        match self.podglad() {
            Some('0') => {
                self.i += 1;
                if matches!(self.podglad(), Some('0'..='9')) {
                    return None;
                }
            }
            Some('1'..='9') => {
                self.i += 1;
                while matches!(self.podglad(), Some('0'..='9')) {
                    self.i += 1;
                }
            }
            _ => return None,
        }
        let mut ulamek = false;
        if self.podglad() == Some('.') {
            ulamek = true;
            self.i += 1;
            if !matches!(self.podglad(), Some('0'..='9')) {
                return None;
            }
            while matches!(self.podglad(), Some('0'..='9')) {
                self.i += 1;
            }
        }
        if matches!(self.podglad(), Some('e' | 'E')) {
            ulamek = true;
            self.i += 1;
            if matches!(self.podglad(), Some('+' | '-')) {
                self.i += 1;
            }
            if !matches!(self.podglad(), Some('0'..='9')) {
                return None;
            }
            while matches!(self.podglad(), Some('0'..='9')) {
                self.i += 1;
            }
        }
        let tekst: String = self.znaki[start..self.i].iter().copied().collect();
        if ulamek {
            let f = tekst.parse::<f64>().ok()?;
            Some(Json::Zmiennoprzecinkowa(f))
        } else {
            let (ujemna, cyfry) = normalizuj_calkowita(&tekst);
            let napis = if ujemna { format!("-{cyfry}") } else { cyfry };
            Some(Json::Calkowita(napis))
        }
    }

    fn wartosc(&mut self, glebokosc: usize) -> Option<Json> {
        if glebokosc > 1000 {
            return None;
        }
        self.odstepy();
        match self.podglad()? {
            'n' => {
                if self.literal("null") {
                    Some(Json::Null)
                } else {
                    None
                }
            }
            't' => {
                if self.literal("true") {
                    Some(Json::Logiczna(true))
                } else {
                    None
                }
            }
            'f' => {
                if self.literal("false") {
                    Some(Json::Logiczna(false))
                } else {
                    None
                }
            }
            'N' => {
                if self.literal("NaN") {
                    Some(Json::Zmiennoprzecinkowa(f64::NAN))
                } else {
                    None
                }
            }
            'I' => {
                if self.literal("Infinity") {
                    Some(Json::Zmiennoprzecinkowa(f64::INFINITY))
                } else {
                    None
                }
            }
            '-' => {
                if self.literal("-Infinity") {
                    Some(Json::Zmiennoprzecinkowa(f64::NEG_INFINITY))
                } else {
                    self.liczba()
                }
            }
            '"' => self.napis().map(Json::Napis),
            '[' => {
                self.i += 1;
                self.odstepy();
                let mut lista = Vec::new();
                if self.podglad() == Some(']') {
                    self.i += 1;
                    return Some(Json::Lista(lista));
                }
                loop {
                    lista.push(self.wartosc(glebokosc + 1)?);
                    self.odstepy();
                    match self.zjedz()? {
                        ',' => self.odstepy(),
                        ']' => break,
                        _ => return None,
                    }
                }
                Some(Json::Lista(lista))
            }
            '{' => {
                self.i += 1;
                self.odstepy();
                let mut wpisy: Vec<(KluczJson, Json)> = Vec::new();
                if self.podglad() == Some('}') {
                    self.i += 1;
                    return Some(Json::Slownik(wpisy));
                }
                loop {
                    self.odstepy();
                    if self.podglad() != Some('"') {
                        return None;
                    }
                    let klucz = self.napis()?;
                    self.odstepy();
                    if self.zjedz()? != ':' {
                        return None;
                    }
                    let wartosc = self.wartosc(glebokosc + 1)?;
                    let pozycja = wpisy.iter().position(
                        |(k, _)| matches!(k, KluczJson::Napis(s) if s == &klucz),
                    );
                    if let Some(indeks) = pozycja {
                        wpisy[indeks].1 = wartosc;
                    } else {
                        wpisy.push((KluczJson::Napis(klucz), wartosc));
                    }
                    self.odstepy();
                    match self.zjedz()? {
                        ',' => self.odstepy(),
                        '}' => break,
                        _ => return None,
                    }
                }
                Some(Json::Slownik(wpisy))
            }
            '0'..='9' => self.liczba(),
            _ => None,
        }
    }
}

fn parsuj_json(tekst: &str) -> Option<Json> {
    let mut parser = ParserJson::nowy(tekst);
    let wartosc = parser.wartosc(0)?;
    parser.odstepy();
    if parser.i == parser.znaki.len() {
        Some(wartosc)
    } else {
        None
    }
}

fn cywilny_z_epoki(sekundy: i64) -> (i64, i64, i64, i64, i64, i64) {
    let dni = sekundy.div_euclid(86400);
    let reszta = sekundy.rem_euclid(86400);
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = y + if m <= 2 { 1 } else { 0 };
    (rok, m, d, reszta / 3600, (reszta % 3600) / 60, reszta % 60)
}

fn pobierz_liczbe(z: &[char], i: &mut usize, ile: usize) -> Option<i64> {
    if *i + ile > z.len() {
        return None;
    }
    let mut wart = 0i64;
    for &c in &z[*i..*i + ile] {
        if !c.is_ascii_digit() {
            return None;
        }
        wart = wart * 10 + i64::from(c as u32 - u32::from('0'));
    }
    *i += ile;
    Some(wart)
}

fn dni_w_miesiacu(rok: i64, mies: i64) -> i64 {
    match mies {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0 => 29,
        _ => 28,
    }
}

fn dni_od_1970(rok: i64, mies: i64, dzien: i64) -> i64 {
    let y = rok - i64::from(mies <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = mies + if mies > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + dzien - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[derive(Clone, Copy)]
struct DataCzas {
    rok: i64,
    mies: i64,
    dzien: i64,
    godz: i64,
    min: i64,
    sek: i64,
    mik: i64,
    offset_s: Option<f64>,
}

#[cfg(windows)]
fn lokalna_na_utc_windows(rok: i64, mies: i64, dzien: i64, godz: i64, min: i64, sek: i64) -> Option<i64> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    #[link(name = "kernel32")]
    // SAFETY: deklaracja funkcji systemowej kernel32 o ustalonym ABI i sygnaturze.
    unsafe extern "system" {
        fn TzSpecificLocalTimeToSystemTime(
            lpTimeZoneInformation: *const std::ffi::c_void,
            lpLocalTime: *const SYSTEMTIME,
            lpUniversalTime: *mut SYSTEMTIME,
        ) -> i32;
    }
    let lokalny = SYSTEMTIME {
        wYear: rok as u16,
        wMonth: mies as u16,
        wDayOfWeek: 0,
        wDay: dzien as u16,
        wHour: godz as u16,
        wMinute: min as u16,
        wSecond: sek as u16,
        wMilliseconds: 0,
    };
    // SAFETY: zero to poprawna wartosc struktury SYSTEMTIME przed wypelnieniem.
    let mut uniwersalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: funkcja wypelnia podana strukture dla podanego czasu lokalnego.
    if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &lokalny, &mut uniwersalny) } == 0 {
        return None;
    }
    let dni = dni_od_1970(
        uniwersalny.wYear as i64,
        uniwersalny.wMonth as i64,
        uniwersalny.wDay as i64,
    );
    Some(
        dni * 86400
            + uniwersalny.wHour as i64 * 3600
            + uniwersalny.wMinute as i64 * 60
            + uniwersalny.wSecond as i64,
    )
}

fn data_na_epoke(c: DataCzas) -> Option<f64> {
    let DataCzas {
        mut rok,
        mut mies,
        mut dzien,
        mut godz,
        min,
        sek,
        mik,
        offset_s,
    } = c;
    if !(1..=9999).contains(&rok) || !(1..=12).contains(&mies) {
        return None;
    }
    if dzien < 1 || dzien > dni_w_miesiacu(rok, mies) {
        return None;
    }
    if !(0..=59).contains(&min) || !(0..=59).contains(&sek) || !(0..=999_999).contains(&mik) {
        return None;
    }
    if godz == 24 {
        if min != 0 || sek != 0 || mik != 0 {
            return None;
        }
        godz = 0;
        dzien += 1;
        if dzien > dni_w_miesiacu(rok, mies) {
            dzien = 1;
            mies += 1;
            if mies > 12 {
                mies = 1;
                rok += 1;
            }
        }
        if rok > 9999 {
            return None;
        }
    } else if !(0..=23).contains(&godz) {
        return None;
    }
    let dni = dni_od_1970(rok, mies, dzien);
    let czas_dnia = godz * 3600 + min * 60 + sek;
    let sekundy = match offset_s {
        Some(offset) => dni as f64 * 86400.0 + czas_dnia as f64 - offset,
        None => {
            #[cfg(unix)]
            {
                // SAFETY: zero to poprawna wartosc struktury tm przed wypelnieniem.
                let mut tm: libc::tm = unsafe { std::mem::zeroed() };
                tm.tm_year = (rok - 1900) as libc::c_int;
                tm.tm_mon = (mies - 1) as libc::c_int;
                tm.tm_mday = dzien as libc::c_int;
                tm.tm_hour = godz as libc::c_int;
                tm.tm_min = min as libc::c_int;
                tm.tm_sec = sek as libc::c_int;
                tm.tm_isdst = -1;
                // SAFETY: mktime dostaje poprawna lokalna strukture tm.
                let wynik = unsafe { libc::mktime(&mut tm) };
                if wynik != -1 {
                    wynik as f64
                } else {
                    dni as f64 * 86400.0 + czas_dnia as f64
                }
            }
            #[cfg(windows)]
            {
                lokalna_na_utc_windows(rok, mies, dzien, godz, min, sek)
                    .map_or_else(|| dni as f64 * 86400.0 + czas_dnia as f64, |s| s as f64)
            }
            #[cfg(not(any(unix, windows)))]
            {
                dni as f64 * 86400.0 + czas_dnia as f64
            }
        }
    };
    Some(sekundy + mik as f64 / 1_000_000.0)
}

/// `datetime.fromisoformat(s).timestamp()` dla formatów ISO 8601 przyjmowanych przez Pythona 3.11+.
fn iso_epoch(s: &str) -> Option<f64> {
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let rok = pobierz_liczbe(&znaki, &mut i, 4)?;
    let (mies, dzien) = if znaki.get(i) == Some(&'-') {
        i += 1;
        let m = pobierz_liczbe(&znaki, &mut i, 2)?;
        if znaki.get(i) != Some(&'-') {
            return None;
        }
        i += 1;
        let d = pobierz_liczbe(&znaki, &mut i, 2)?;
        (m, d)
    } else {
        let m = pobierz_liczbe(&znaki, &mut i, 2)?;
        let d = pobierz_liczbe(&znaki, &mut i, 2)?;
        (m, d)
    };
    if i == znaki.len() {
        return data_na_epoke(DataCzas {
            rok,
            mies,
            dzien,
            godz: 0,
            min: 0,
            sek: 0,
            mik: 0,
            offset_s: None,
        });
    }
    i += 1; // separator daty i czasu: w Pythonie 3.11+ dowolny pojedynczy znak
    let godz = pobierz_liczbe(&znaki, &mut i, 2)?;
    let mut rozszerzony = false;
    let mut ma_minuty = false;
    let mut min = 0i64;
    if znaki.get(i) == Some(&':') {
        rozszerzony = true;
        i += 1;
        min = pobierz_liczbe(&znaki, &mut i, 2)?;
        ma_minuty = true;
    } else if matches!(znaki.get(i).copied(), Some('0'..='9')) {
        min = pobierz_liczbe(&znaki, &mut i, 2)?;
        ma_minuty = true;
    } else if matches!(znaki.get(i).copied(), Some('.' | ',')) {
        return None;
    }
    let mut ma_sekundy = false;
    let mut sek = 0i64;
    let mut mik = 0i64;
    if ma_minuty {
        if znaki.get(i) == Some(&':') {
            i += 1;
            sek = pobierz_liczbe(&znaki, &mut i, 2)?;
            ma_sekundy = true;
        } else if !rozszerzony && matches!(znaki.get(i).copied(), Some('0'..='9')) {
            sek = pobierz_liczbe(&znaki, &mut i, 2)?;
            ma_sekundy = true;
        }
        if matches!(znaki.get(i).copied(), Some('.' | ',')) {
            if !ma_sekundy {
                return None;
            }
            i += 1;
            let start = i;
            while i < znaki.len() && znaki[i].is_ascii_digit() {
                i += 1;
            }
            if i == start {
                return None;
            }
            for k in 0..6 {
                mik = mik * 10
                    + if start + k < i {
                        i64::from(znaki[start + k] as u32 - u32::from('0'))
                    } else {
                        0
                    };
            }
        }
    }
    let mut offset_s: Option<f64> = None;
    if i < znaki.len() {
        match znaki[i] {
            'Z' => {
                i += 1;
                offset_s = Some(0.0);
            }
            c @ ('+' | '-') => {
                let znak = if c == '+' { 1.0 } else { -1.0 };
                i += 1;
                let h = pobierz_liczbe(&znaki, &mut i, 2)?;
                let mut m = 0i64;
                let mut s_off = 0i64;
                let mut ma_s_off = false;
                let mut mik_off = 0i64;
                if znaki.get(i) == Some(&':') {
                    i += 1;
                    m = pobierz_liczbe(&znaki, &mut i, 2)?;
                    if znaki.get(i) == Some(&':') {
                        i += 1;
                        s_off = pobierz_liczbe(&znaki, &mut i, 2)?;
                        ma_s_off = true;
                    }
                } else if i + 2 <= znaki.len()
                    && znaki[i].is_ascii_digit()
                    && znaki[i + 1].is_ascii_digit()
                {
                    m = pobierz_liczbe(&znaki, &mut i, 2)?;
                    if i + 2 <= znaki.len()
                        && znaki[i].is_ascii_digit()
                        && znaki[i + 1].is_ascii_digit()
                    {
                        s_off = pobierz_liczbe(&znaki, &mut i, 2)?;
                        ma_s_off = true;
                    }
                }
                if matches!(znaki.get(i).copied(), Some('.' | ',')) {
                    if !ma_s_off {
                        return None;
                    }
                    i += 1;
                    let start = i;
                    while i < znaki.len() && znaki[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    for k in 0..6 {
                        mik_off = mik_off * 10
                            + if start + k < i {
                                i64::from(znaki[start + k] as u32 - u32::from('0'))
                            } else {
                                0
                            };
                    }
                }
                if h > 23 || m > 59 || s_off > 59 {
                    return None;
                }
                offset_s = Some(znak * ((h * 3600 + m * 60 + s_off) as f64 + mik_off as f64 / 1_000_000.0));
            }
            _ => return None,
        }
    }
    if i != znaki.len() {
        return None;
    }
    data_na_epoke(DataCzas {
        rok,
        mies,
        dzien,
        godz,
        min,
        sek,
        mik,
        offset_s,
    })
}

fn mtime(p: &Path) -> Result<f64, Blad> {
    let meta = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?;
    let czas = meta.modified().map_err(|e| Blad::systemu(e, p))?;
    Ok(match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -(e.duration().as_secs_f64()),
    })
}

fn kod_wyjscia(status: ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

static LICZNIK_TYMCZASOWY: AtomicU64 = AtomicU64::new(0);

struct Tymczasowy {
    plik: Option<File>,
    sciezka: Option<PathBuf>,
}

impl Tymczasowy {
    fn nowy() -> io::Result<Self> {
        let katalog = std::env::temp_dir();
        for _ in 0..100 {
            let numer = LICZNIK_TYMCZASOWY.fetch_add(1, Ordering::Relaxed);
            let nazwa = format!("jarvo-adb-{}-{numer}.tmp", std::process::id());
            let sciezka = katalog.join(nazwa);
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&sciezka)
            {
                Ok(plik) => {
                    #[cfg(unix)]
                    {
                        let _ = fs::remove_file(&sciezka);
                        return Ok(Tymczasowy {
                            plik: Some(plik),
                            sciezka: None,
                        });
                    }
                    #[cfg(not(unix))]
                    {
                        return Ok(Tymczasowy {
                            plik: Some(plik),
                            sciezka: Some(sciezka),
                        });
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "No usable temporary file name found",
        ))
    }
}

impl Drop for Tymczasowy {
    fn drop(&mut self) {
        self.plik.take();
        if let Some(p) = self.sciezka.take() {
            let _ = fs::remove_file(p);
        }
    }
}

/// `time.strftime("%Y-%m-%dT%H:%M:%S")`.
pub fn _teraz() -> String {
    #[cfg(unix)]
    {
        // SAFETY: time i localtime_r z poprawnymi wskaznikami lokalnymi.
        let teraz = unsafe { libc::time(std::ptr::null_mut()) };
        // SAFETY: zero to poprawna wartosc struktury tm przed wypelnieniem.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r wypelnia strukture tm dla podanego czasu.
        if unsafe { !libc::localtime_r(&teraz, &mut tm).is_null() } {
            return format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: zero to poprawna wartosc struktury SYSTEMTIME przed wypelnieniem.
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: GetLocalTime wypelnia podana lokalna strukture SYSTEMTIME.
        unsafe { GetLocalTime(&mut st) };
        return format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }
    #[cfg(not(windows))]
    {
        let teraz = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (rok, mies, dzien, godz, min, sek) = cywilny_z_epoki(teraz);
        format!("{rok:04}-{mies:02}-{dzien:02}T{godz:02}:{min:02}:{sek:02}")
    }
}

/// `hashlib.sha256(Path(p).read_bytes()).hexdigest()`.
pub fn _sha(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let mut skrot = Sha256::new();
    skrot.update(&dane);
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(64);
    for b in wynik {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

/// Wynik `jarvo doctor`: `{"nazwa", "stan", "opis", "rada"}`.
pub fn _wynik(nazwa: &str, stan: &str, opis: &str, rada: &str) -> Value {
    let mut m = Map::new();
    m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("stan".to_owned(), Value::String(stan.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis.to_owned()));
    m.insert("rada".to_owned(), Value::String(rada.to_owned()));
    Value::Object(m)
}

/// `<stan>/android.json` jako wartość JSON z zachowaniem dużych liczb, `NaN` i nieskończoności (brak albo błąd
/// to pusty słownik).
pub fn stan_androida_json(u: &Uklad) -> Json {
    let sciezka = zlacz(&u.stan, STAN);
    let Ok(tekst) = przenosne::czytaj_tekst(&sciezka, przenosne::Kodowanie::Utf8Sig, 10) else {
        return Json::Slownik(Vec::new());
    };
    match parsuj_json(&tekst) {
        Some(wartosc @ Json::Slownik(_)) => wartosc,
        _ => Json::Slownik(Vec::new()),
    }
}

/// `<stan>/android.json` jako słownik (brak albo błąd to `{}`).
pub fn stan_androida(u: &Uklad) -> Value {
    stan_androida_json(u).do_value()
}

/// Zapis `<stan>/android.json` atomowo z wartości JSON, `ensure_ascii=False, indent=2, sort_keys=True`.
pub fn zapisz_stan_json(u: &Uklad, dane: &Json) -> Result<(), Blad> {
    let mut tekst = json_dumps(dane, Some(2), true)?;
    tekst.push('\n');
    przenosne::zapisz_atomowo(&zlacz(&u.stan, STAN), tekst.as_bytes(), None, 20)
}

/// Zapis `<stan>/android.json` atomowo, `ensure_ascii=False, indent=2, sort_keys=True`.
pub fn zapisz_stan(u: &Uklad, dane: &Value) -> Result<(), Blad> {
    zapisz_stan_json(u, &Json::z_value(dane))
}

/// `adb` z platform-tools tej instalacji; na Linuksie arm64 adb z systemu.
pub fn adb<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Option<PathBuf>, S::Blad> {
    let wpis = s.gotowe_narzedzie(u, PLATFORM_TOOLS)?;
    let mut p = s.program_narzedzia(wpis.as_ref(), "adb")?;
    if p.is_none() && s.platforma()? == "linux-arm64" {
        p = przenosne::program(OsStr::new("adb"), None).and_then(|systemowy| {
            if Path::new(&systemowy).is_absolute() {
                Some(system::pathlib(&systemowy))
            } else {
                None
            }
        });
    }
    Ok(p)
}

/// `scrcpy` z narzędzi tej instalacji.
pub fn scrcpy<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Option<PathBuf>, S::Blad> {
    let wpis = s.gotowe_narzedzie(u, SCRCPY)?;
    s.program_narzedzia(wpis.as_ref(), "scrcpy")
}

/// `.android` w katalogu domowym konta: Windows z profilu konta, POSIX z bazy kont.
pub fn katalog_adb() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use std::ptr::null_mut;
        #[link(name = "shell32")]
        // SAFETY: deklaracja funkcji systemowej shell32 o ustalonym ABI i sygnaturze.
        unsafe extern "system" {
            fn SHGetFolderPathW(
                hwnd: *mut std::ffi::c_void,
                csidl: i32,
                htoken: *mut std::ffi::c_void,
                dwflags: u32,
                pszpath: *mut u16,
            ) -> i32;
        }
        let mut bufor = vec![0u16; 32768];
        // SAFETY: SHGetFolderPathW wypelnia podany bufor sciezka konta.
        let kod = unsafe { SHGetFolderPathW(null_mut(), 0x28, null_mut(), 0, bufor.as_mut_ptr()) };
        if kod != 0 {
            return None;
        }
        let dlugosc = bufor.iter().position(|&c| c == 0).unwrap_or(bufor.len());
        let dom = OsString::from_wide(&bufor[..dlugosc]);
        let p = system::pathlib(&dom);
        return Some(zlacz(&p, ".android"));
    }
    #[cfg(unix)]
    {
        use std::ffi::CStr;
        // SAFETY: zero to poprawna wartosc struktury passwd przed wypelnieniem.
        let mut wpis: libc::passwd = unsafe { std::mem::zeroed() };
        let mut wynik: *mut libc::passwd = std::ptr::null_mut();
        let mut bufor: Vec<libc::c_char> = vec![0; 16384];
        // SAFETY: getpwuid_r dostaje poprawne wskazniki na strukture i bufor.
        let kod = unsafe { libc::getpwuid_r(libc::getuid(), &mut wpis, bufor.as_mut_ptr(), bufor.len(), &mut wynik) };
        if kod != 0 || wynik.is_null() || wpis.pw_dir.is_null() {
            return None;
        }
        // SAFETY: pw_dir wskazuje napis zakonczony zerem w buforze, ktory jeszcze zyje.
        let dom = unsafe { CStr::from_ptr(wpis.pw_dir) }.to_bytes().to_vec();
        let p = system::pathlib(&system::z_bajtow(dom));
        Some(zlacz(&p, ".android"))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// HOME serwera adb Jarva na POSIX: `<stan>/adb-dom`; Windows: None.
pub fn dom_adb(u: &Uklad) -> Option<PathBuf> {
    if WINDOWS { None } else { Some(zlacz(&u.stan, "adb-dom")) }
}

/// Katalog klucza serwera adb Jarva: POSIX `<stan>/adb-dom/.android`, Windows katalog konta.
pub fn katalog_klucza<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Option<PathBuf>, S::Blad> {
    match dom_adb(u) {
        Some(dom) => Ok(Some(zlacz(&dom, ".android"))),
        None => s.katalog_adb(),
    }
}

/// Klucz adb właściciela dla ADB_VENDOR_KEYS (POSIX); Windows: None.
pub fn klucz_wlasciciela<S: Sasiad>(s: &mut S) -> Result<Option<PathBuf>, S::Blad> {
    if WINDOWS {
        return Ok(None);
    }
    match s.katalog_adb()? {
        Some(k) => Ok(Some(zlacz(&k, "adbkey"))),
        None => Ok(None),
    }
}

/// Czy ścieżka leży w korzeniu instalacji (`os.path.abspath` i `normcase`).
pub fn _w_korzeniu(p: &Path, u: &Uklad) -> Result<bool, Blad> {
    let a = system::abspath(p.as_os_str()).map_err(Blad::bez_sciezki)?;
    let b = system::abspath(u.root.as_os_str()).map_err(Blad::bez_sciezki)?;
    let a = system::normcase(a.as_os_str());
    let b = system::normcase(b.as_os_str());
    let ba = system::bajty(&a);
    let bb = system::bajty(&b);
    if ba == bb {
        return Ok(true);
    }
    let sep = if WINDOWS { b'\\' } else { b'/' };
    let mut koniec = bb.len();
    while koniec > 0 && (bb[koniec - 1] == b'\\' || bb[koniec - 1] == b'/') {
        koniec -= 1;
    }
    let mut prefiks = bb[..koniec].to_vec();
    prefiks.push(sep);
    Ok(ba.starts_with(&prefiks))
}

/// Pliki adb poza katalogiem Jarva, które polecenie adb może założyć albo zmienić, z wpisem w dzienniku PRZED zmianą.
pub fn slady_przed<S: Sasiad>(s: &mut S, u: &Uklad, nazwy: &[String]) -> Result<Vec<(PathBuf, String)>, S::Blad> {
    let Some(k) = s.katalog_klucza(u)? else {
        return Ok(Vec::new());
    };
    if _w_korzeniu(&k, u).map_err(S::Blad::from)? {
        return Ok(Vec::new());
    }
    if !k.exists() {
        let rodzaje = s.rodzaje()?;
        if rodzaje.iter().any(|r| r == "katalog") {
            let mut szczegoly = Map::new();
            szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&k)));
            s.dopisz(u, "katalog", &Value::Object(szczegoly))?;
        }
    }
    let wpisy = s.wpisy(u)?;
    let mut nasze: HashMap<String, Option<String>> = HashMap::new();
    for w in &wpisy {
        let Some(obj) = w.as_object() else { continue };
        if obj.get("rodzaj").and_then(Value::as_str) != Some("plik") {
            continue;
        }
        let Some(szczegoly) = obj.get("szczegoly").and_then(Value::as_object) else {
            continue;
        };
        if let Some(Value::String(sciezka)) = szczegoly.get("sciezka") {
            let suma = szczegoly.get("sha256").and_then(Value::as_str).map(str::to_owned);
            nasze.insert(sciezka.clone(), suma);
        }
    }
    let mut wynik = Vec::new();
    for n in nazwy {
        let p = zlacz(&k, n);
        if !p.exists() {
            let mut szczegoly = Map::new();
            szczegoly.insert("sciezka".to_owned(), Value::String(tekst(&p)));
            szczegoly.insert("sha256".to_owned(), Value::String(OCZEKUJE.to_owned()));
            s.dopisz(u, "plik", &Value::Object(szczegoly))?;
            wynik.push((p, OCZEKUJE.to_owned()));
        } else if p.is_file() {
            let suma = _sha(&p).map_err(S::Blad::from)?;
            let klucz = tekst(&p);
            if nasze.get(&klucz).and_then(|v| v.as_deref()) == Some(suma.as_str()) {
                wynik.push((p, suma));
            }
        }
    }
    Ok(wynik)
}

/// Po poleceniu adb: wpis z prawdziwą sumą pliku, wpis OCZEKUJE bez pliku znika.
pub fn slady_po<S: Sasiad>(s: &mut S, u: &Uklad, przed: &[(PathBuf, String)]) -> Result<Vec<PathBuf>, S::Blad> {
    if przed.is_empty() {
        return Ok(Vec::new());
    }
    let mut zapisane = Vec::new();
    for (p, stara) in przed {
        if p.is_file() {
            let nowa = _sha(p).map_err(S::Blad::from)?;
            if &nowa != stara {
                let mut nowe = Map::new();
                nowe.insert("sciezka".to_owned(), Value::String(tekst(p)));
                nowe.insert("sha256".to_owned(), Value::String(nowa));
                s.dopisz(u, "plik", &Value::Object(nowe))?;
                let mut stare = Map::new();
                stare.insert("sciezka".to_owned(), Value::String(tekst(p)));
                stare.insert("sha256".to_owned(), Value::String(stara.clone()));
                s.zapomnij(u, "plik", &Value::Object(stare))?;
            }
            zapisane.push(p.clone());
        } else if stara == OCZEKUJE {
            let mut stare = Map::new();
            stare.insert("sciezka".to_owned(), Value::String(tekst(p)));
            stare.insert("sha256".to_owned(), Value::String(OCZEKUJE.to_owned()));
            s.zapomnij(u, "plik", &Value::Object(stare))?;
        }
    }
    Ok(zapisane)
}

/// Wpisy OCZEKUJE z przerwanego `jarvo android on`: plik nowszy niż wpis dostaje sumę, reszta traci wpis.
pub fn dokoncz_slady<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<(), S::Blad> {
    for w in s.wpisy(u)? {
        let Some(obj) = w.as_object() else { continue };
        if obj.get("rodzaj").and_then(Value::as_str) != Some("plik") {
            continue;
        }
        let Some(szczegoly) = obj.get("szczegoly").and_then(Value::as_object) else {
            continue;
        };
        if szczegoly.get("sha256").and_then(Value::as_str) != Some(OCZEKUJE) {
            continue;
        }
        let sciezka_tekst = tekst_wartosci(szczegoly.get("sciezka"));
        let p = system::pathlib(OsStr::new(&sciezka_tekst));
        let od = obj
            .get("czas")
            .and_then(|c| iso_epoch(&tekst_wartosci(Some(c))))
            .map(|t| t - 2.0);
        if p.is_file()
            && let Some(od) = od
        {
            let mt = mtime(&p).map_err(S::Blad::from)?;
            if mt >= od {
                let suma = _sha(&p).map_err(S::Blad::from)?;
                let mut nowe = Map::new();
                nowe.insert("sciezka".to_owned(), Value::String(tekst(&p)));
                nowe.insert("sha256".to_owned(), Value::String(suma));
                s.dopisz(u, "plik", &Value::Object(nowe))?;
            }
        }
        let mut stare = Map::new();
        stare.insert("sciezka".to_owned(), Value::String(tekst(&p)));
        stare.insert("sha256".to_owned(), Value::String(OCZEKUJE.to_owned()));
        s.zapomnij(u, "plik", &Value::Object(stare))?;
    }
    Ok(())
}

/// Otoczenie adb: ADB_MDNS=0, log serwera w `<logi>/adb.log`, HOME adb i klucz właściciela.
pub fn env_adb<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    baza: Option<&[(String, String)]>,
) -> Result<Vec<(String, String)>, S::Blad> {
    let mut env = match baza {
        Some(b) => b.to_vec(),
        None => s.env_os()?,
    };
    if let Some(w) = s.gotowe_narzedzie(u, PLATFORM_TOOLS)?
        && let Some(mapa) = w.get("env").and_then(Value::as_object)
    {
        for (k, v) in mapa {
            ustaw_zmienna(&mut env, k, &tekst_wartosci(Some(v)));
        }
    }
    if !env.iter().any(|(k, _)| k == "ADB_MDNS") {
        env.push(("ADB_MDNS".to_owned(), "0".to_owned()));
    }
    let log = plik_logu_adb(s, u)?;
    ustaw_zmienna(&mut env, "ANDROID_ADB_LOG_PATH", &tekst(&log));
    if let Some(dom) = dom_adb(u) {
        ustaw_zmienna(&mut env, "HOME", &tekst(&dom));
    }
    if let Some(klucz) = s.klucz_wlasciciela()?
        && klucz.is_file()
    {
        let obecne = env
            .iter()
            .find(|(k, _)| k == "ADB_VENDOR_KEYS")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let mut czesci: Vec<String> = Vec::new();
        for x in obecne.split(PATHSEP) {
            if x.is_empty() || czesci.iter().any(|y| y == x) {
                continue;
            }
            czesci.push(x.to_owned());
        }
        let k = tekst(&klucz);
        if !czesci.iter().any(|y| y == &k) {
            czesci.push(k);
        }
        ustaw_zmienna(&mut env, "ADB_VENDOR_KEYS", &czesci.join(PATHSEP));
    }
    Ok(env)
}

/// `<logi>/adb.log` (na Windows krótka nazwa 8.3, gdy ścieżka ma znaki spoza ASCII).
pub fn plik_logu_adb<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<PathBuf, S::Blad> {
    let mut logi = u.logi.clone();
    if WINDOWS && !system::ascii(logi.as_os_str()) && logi.exists() {
        logi = s.krotka_sciezka(&logi)?;
    }
    Ok(zlacz(&logi, "adb.log"))
}

/// Katalog logu i HOME adb na POSIX.
pub fn _katalogi_adb(u: &Uklad) -> Result<(), Blad> {
    fs::create_dir_all(&u.logi).map_err(|e| Blad::systemu(e, &u.logi))?;
    if let Some(dom) = dom_adb(u) {
        fs::create_dir_all(&dom).map_err(|e| Blad::systemu(e, &dom))?;
    }
    Ok(())
}

/// Uruchomienie adb z wyjściem do pliku tymczasowego, z limitem czasu i przerwaniem sygnałem.
pub fn uruchom_adb(
    program: &str,
    argv: &[String],
    env: &[(String, String)],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), Blad> {
    let mut tymczasowy = Tymczasowy::nowy().map_err(Blad::bez_sciezki)?;
    let plik = tymczasowy.plik.as_ref().expect("plik tymczasowy");
    let out = plik.try_clone().map_err(Blad::bez_sciezki)?;
    let err = plik.try_clone().map_err(Blad::bez_sciezki)?;
    let mut polecenie = Command::new(program);
    polecenie.args(argv);
    polecenie.stdin(Stdio::null());
    polecenie.stdout(Stdio::from(out));
    polecenie.stderr(Stdio::from(err));
    polecenie.env_clear();
    for (k, v) in env {
        polecenie.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    let mut dziecko = match polecenie.spawn() {
        Ok(dziecko) => dziecko,
        Err(e) => {
            let pelny = e.to_string();
            if e.kind() == io::ErrorKind::InvalidInput && pelny.to_lowercase().contains("nul") {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"));
            }
            let opis = opis_oserror(&e);
            return Ok((127, format!("nie uruchomię {program}: {opis}")));
        }
    };
    let deadline = if czas.is_nan() {
        None
    } else if czas < 0.0 {
        Some(Instant::now())
    } else if czas.is_infinite() {
        None
    } else {
        Duration::try_from_secs_f64(czas)
            .ok()
            .and_then(|d| Instant::now().checked_add(d))
    };
    let mut kod = None;
    let mut timeout = false;
    loop {
        if let Err(e) = przerwanie() {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Err(Blad::bez_sciezki(e));
        }
        match dziecko.try_wait() {
            Ok(Some(status)) => {
                kod = Some(kod_wyjscia(status));
                break;
            }
            Ok(None) => {
                if let Some(limit) = deadline
                    && Instant::now() >= limit
                {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    timeout = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Err(Blad::bez_sciezki(e));
            }
        }
    }
    let kod = if timeout { 124 } else { kod.unwrap_or(-1) };
    let plik = tymczasowy.plik.as_mut().expect("plik tymczasowy");
    plik.seek(SeekFrom::Start(0)).map_err(Blad::bez_sciezki)?;
    let mut bajty = Vec::new();
    plik.read_to_end(&mut bajty).map_err(Blad::bez_sciezki)?;
    let tekst = String::from_utf8_lossy(&bajty).into_owned();
    let tekst = tekst.replace("\r\n", "\n");
    let tekst = system::py_strip(&tekst).to_owned();
    Ok((kod, tekst))
}

/// Tekst błędu jak `e.strerror or e` z Pythona: opis systemowy z kodu błędu, inaczej własny komunikat.
fn opis_oserror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn wersja_z_tekstu(tekst: &str) -> Option<String> {
    let mut na_poczatku = true;
    for (idx, c) in tekst.char_indices() {
        if na_poczatku && tekst[idx..].starts_with("Version") {
            let mut j = idx + "Version".len();
            let mut mial = false;
            while let Some(z) = tekst[j..].chars().next() {
                if system::py_isspace(z) {
                    mial = true;
                    j += z.len_utf8();
                } else {
                    break;
                }
            }
            if mial {
                let start = j;
                while let Some(z) = tekst[j..].chars().next() {
                    if system::py_isspace(z) {
                        break;
                    }
                    j += z.len_utf8();
                }
                if j > start {
                    return Some(tekst[start..j].to_owned());
                }
            }
        }
        na_poczatku = c == '\n';
    }
    None
}

/// Wersja platform-tools z `adb version` bez uruchamiania serwera.
pub fn wersja_adb<S: Sasiad>(
    s: &mut S,
    program: &str,
    env: &[(String, String)],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, S::Blad> {
    let (kod, tekst) = s.uruchom_adb(program, &["version".to_owned()], env, 20.0, przerwanie)?;
    if kod != 0 {
        return Ok(None);
    }
    Ok(Some(match wersja_z_tekstu(&tekst) {
        Some(v) => v.split('-').next().unwrap_or("").to_owned(),
        None => "?".to_owned(),
    }))
}

fn podziel_pierwszy(s: &str) -> Option<(String, String)> {
    let start = s
        .char_indices()
        .find(|(_, c)| !system::py_isspace(*c))
        .map(|(i, _)| i)?;
    let reszta = &s[start..];
    let koniec = reszta
        .char_indices()
        .find(|(_, c)| system::py_isspace(*c))
        .map(|(i, _)| i)?;
    let pierwszy = reszta[..koniec].to_owned();
    let po = &reszta[koniec..];
    let start2 = po
        .char_indices()
        .find(|(_, c)| !system::py_isspace(*c))
        .map(|(i, _)| i)?;
    Some((pierwszy, po[start2..].to_owned()))
}

/// Wiersze `adb devices -l`: [{"serial", "stan", "model", "usb", "transport"}].
pub fn urzadzenia(tekst: &str) -> Vec<Value> {
    let mut wynik = Vec::new();
    for linia in splitlines_py(tekst) {
        let linia = system::py_strip(linia);
        if linia.is_empty()
            || linia.starts_with("List of devices")
            || linia.starts_with('*')
            || linia.starts_with("adb ")
        {
            continue;
        }
        let Some((serial, reszta)) = podziel_pierwszy(linia) else {
            continue;
        };
        let stan = if reszta.starts_with("no permissions") {
            "no permissions".to_owned()
        } else {
            reszta
                .split(system::py_isspace)
                .find(|x| !x.is_empty())
                .unwrap_or("")
                .to_owned()
        };
        let mut cechy: Vec<(String, String)> = Vec::new();
        for x in reszta.split(system::py_isspace).filter(|x| !x.is_empty()) {
            if !x.contains(':') || x.starts_with("http") || x.starts_with("[http") {
                continue;
            }
            if let Some((k, v)) = x.split_once(':') {
                match cechy.iter_mut().find(|(kk, _)| kk == k) {
                    Some((_, stara)) => *stara = v.to_owned(),
                    None => cechy.push((k.to_owned(), v.to_owned())),
                }
            }
        }
        let model_raw = cechy
            .iter()
            .find(|(k, _)| k == "model")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let model = if model_raw.is_empty() {
            Value::Null
        } else {
            let m = model_raw.replace('_', " ");
            if m.is_empty() { Value::Null } else { Value::String(m) }
        };
        let usb = cechy.iter().any(|(k, _)| k == "usb");
        let transport = cechy
            .iter()
            .find(|(k, _)| k == "transport_id")
            .map(|(_, v)| Value::String(v.clone()))
            .unwrap_or(Value::Null);
        let mut m = Map::new();
        m.insert("serial".to_owned(), Value::String(serial));
        m.insert("stan".to_owned(), Value::String(stan));
        m.insert("model".to_owned(), model);
        m.insert("usb".to_owned(), Value::Bool(usb));
        m.insert("transport".to_owned(), transport);
        wynik.push(Value::Object(m));
    }
    wynik
}

/// (urządzenia, błąd): `adb devices -l`.
pub fn lista_urzadzen<S: Sasiad>(
    s: &mut S,
    program: &str,
    env: &[(String, String)],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Vec<Value>, Option<String>), S::Blad> {
    let (kod, tekst) = s.uruchom_adb(
        program,
        &["devices".to_owned(), "-l".to_owned()],
        env,
        CZAS_ADB,
        przerwanie,
    )?;
    if kod != 0 {
        let kawalek = ostatnie(&tekst, 300);
        let blad = if kawalek.is_empty() {
            format!("adb devices: kod {kod}")
        } else {
            kawalek
        };
        return Ok((Vec::new(), Some(blad)));
    }
    Ok((urzadzenia(&tekst), None))
}

/// (serial, powód): wskazany, jedyny gotowy albo poprzedni, gdy wciąż jest gotowy.
pub fn wybierz(lista: &[Value], chce: Option<&str>, poprzedni: Option<&str>) -> Result<(Option<String>, String), Blad> {
    let mut gotowe = Vec::new();
    let mut seriale = Vec::new();
    for d in lista {
        let serial = pole_napis(d, "serial")?;
        let stan = pole_wartosc(d, "stan")?;
        seriale.push(serial.clone());
        if matches!(stan, Value::String(s) if s == "device") {
            gotowe.push(serial);
        }
    }
    if let Some(chce) = chce.filter(|s| !s.is_empty()) {
        if seriale.iter().any(|s| s == chce) {
            return Ok((Some(chce.to_owned()), "wskazany".to_owned()));
        }
        return Ok((None, format!("adb nie widzi urządzenia {chce}")));
    }
    if gotowe.len() == 1 {
        return Ok((Some(gotowe[0].clone()), "jedyne gotowe".to_owned()));
    }
    if let Some(poprzedni) = poprzedni.filter(|s| !s.is_empty())
        && gotowe.iter().any(|s| s == poprzedni)
    {
        return Ok((Some(poprzedni.to_owned()), "wybrane wcześniej".to_owned()));
    }
    if gotowe.is_empty() {
        return Ok((None, "brak gotowego urządzenia".to_owned()));
    }
    Ok((
        None,
        format!(
            "kilka gotowych urządzeń ({}): wskaż jedno, --urzadzenie SERIAL",
            gotowe.join(", ")
        ),
    ))
}

/// Opis urządzenia do wydruku.
pub fn _opis_urzadzenia(d: &Value) -> Result<String, Blad> {
    let stan_val = pole_wartosc(d, "stan")?;
    let stan = match stan_val {
        Value::String(s) => STANY
            .iter()
            .find(|(k, _)| k == s)
            .map(|(_, v)| (*v).to_owned())
            .unwrap_or_else(|| s.clone()),
        inne => manifest::tekst_pythona(inne),
    };
    let serial_val = pole_wartosc(d, "serial")?;
    let serial = match serial_val {
        Value::String(s) => s.clone(),
        inne => manifest::tekst_pythona(inne),
    };
    let gdzie = if prawda(d.get("usb")) {
        "USB"
    } else if serial.starts_with("emulator-") {
        "emulator"
    } else if serial.contains(':') {
        "Wi-Fi"
    } else {
        "adb"
    };
    let model = match d.get("model") {
        Some(v) if manifest::prawdziwa(v) => manifest::tekst_pythona(v),
        _ => "urządzenie".to_owned(),
    };
    Ok(format!("{model} ({serial}, {gdzie}): {stan}"))
}

/// Wersja Androida urządzenia z `getprop ro.build.version.release`.
pub fn _android_wersja<S: Sasiad>(
    s: &mut S,
    program: &str,
    serial: &str,
    env: &[(String, String)],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, S::Blad> {
    let (kod, tekst) = s.uruchom_adb(
        program,
        &[
            "-s".to_owned(),
            serial.to_owned(),
            "shell".to_owned(),
            "getprop".to_owned(),
            "ro.build.version.release".to_owned(),
        ],
        env,
        20.0,
        przerwanie,
    )?;
    if kod != 0 {
        return Ok(None);
    }
    let przyciety = system::py_strip(&tekst);
    if przyciety.is_empty() {
        return Ok(None);
    }
    let linie = splitlines_py(przyciety);
    Ok(linie.last().map(|s| (*s).to_owned()))
}

/// `profiles/jarvo-mobile/scripts/urzadzenie.py` aktywnej wersji Jarva albo None.
pub fn _urzadzenie_floty<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Option<S::Urzadzenie>, S::Blad> {
    s.urzadzenie_floty(u)
}

/// {numer urządzenia: opisy ustawień} z `<stan>/android-przywroc.json`.
pub fn zalegle_przywrocenia<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Vec<(String, Vec<String>)>, S::Blad> {
    let dane = srodowisko::wczytaj_json(&zlacz(&u.stan, PRZYWROCENIA));
    let Some(mapa) = dane.as_object() else {
        return Ok(Vec::new());
    };
    if mapa.is_empty() {
        return Ok(Vec::new());
    }
    let mut ur = s.urzadzenie_floty(u)?;
    let mut wynik = Vec::new();
    for (serial, wpisy) in mapa {
        let lista: &[Value] = match wpisy {
            Value::Array(a) => a.as_slice(),
            _ => &[],
        };
        let mut opisy = Vec::new();
        for w in lista {
            if !w.is_object() {
                continue;
            }
            if let Some(ur) = ur.as_mut() {
                if ur.znany(w)? {
                    opisy.push(ur.opis(w)?);
                }
            } else {
                opisy.push(tekst_wartosci(w.get("ustawienie")));
            }
        }
        if !opisy.is_empty() {
            wynik.push((serial.clone(), opisy));
        }
    }
    Ok(wynik)
}

/// Przywraca zaległe ustawienia telefonów (serwer adb już działa); `widoczne` zawęża do gotowych.
pub fn przywroc_zalegle<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    program: &Path,
    env: &[(String, String)],
    widoczne: Option<&HashSet<String>>,
) -> Result<Vec<String>, S::Blad> {
    let zalegle = zalegle_przywrocenia(s, u)?;
    if zalegle.is_empty() {
        return Ok(Vec::new());
    }
    let Some(mut ur) = s.urzadzenie_floty(u)? else {
        return Ok(zalegle.into_iter().flat_map(|(_, v)| v).collect());
    };
    let mut zostaly = Vec::new();
    for (serial, opisy) in zalegle {
        if let Some(widoczne) = widoczne
            && !widoczne.contains(&serial)
        {
            zostaly.extend(opisy);
            continue;
        }
        let (przywrocone, nie) = ur.przywroc_zalegle(&serial, &tekst(program), &u.root, env)?;
        if !przywrocone.is_empty() {
            wypisz(
                s,
                Wyjscie::Stdout,
                &format!(
                    "Przywróciłem ustawienia {serial} zostawione przez przerwany test: {}.",
                    przywrocone.join(", ")
                ),
            )?;
        }
        zostaly.extend(nie);
    }
    if !zostaly.is_empty() {
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!(
                "Na telefonie zostały ustawienia zmienione przez przerwany test: {}. Podłącz telefon i uruchom jarvo android off (albo on) jeszcze raz.",
                zostaly.join(", ")
            ),
        )?;
    }
    Ok(zostaly)
}

/// Kod 1 z komunikatem, gdy polecenie wywołał proces Jarva, a nie właściciel.
pub fn _odmowa_floty<S: Sasiad>(s: &mut S, u: &Uklad, co: &str) -> Result<Option<i32>, S::Blad> {
    let env = env_value(&s.env_os()?);
    let znak = srodowisko::proces_floty(&env, &u.dane).map_err(S::Blad::from)?;
    let Some(znak) = znak else {
        return Ok(None);
    };
    wypisz(
        s,
        Wyjscie::Stderr,
        &format!(
            "{co} tylko właściciel, w swoim terminalu. To polecenie wywołał proces Jarva ({znak}): odmowa. Poproś właściciela o to polecenie."
        ),
    )?;
    Ok(Some(1))
}

/// Tekst licencji Android SDK Platform-Tools.
pub fn tekst_licencji<S: Sasiad>(s: &mut S, app: Option<&Path>, u: Option<&Uklad>) -> Result<String, S::Blad> {
    let mb = if app.is_some() || u.is_some() {
        let wybrana = match app {
            Some(a) => a.to_path_buf(),
            None => s.app_instalacji(u.expect("u"))?,
        };
        s.rozmiar_mb(&wybrana, PLATFORM_TOOLS)?
    } else {
        None
    };
    let mb_tekst = match mb {
        Some(x) if x != 0.0 => {
            let liczba = Number::from_f64(x).unwrap_or_else(|| Number::from(0u64));
            manifest::tekst_pythona(&Value::Number(liczba))
        }
        _ => "ok. 8".to_owned(),
    };
    Ok(format!(
        "Android SDK Platform-Tools (adb) to program Google na licencji Android Software Development Kit License Agreement: {LICENCJA_URL}. Jarvo pobiera go wprost od Google (dl.google.com, {mb_tekst} MB, bez kopii u nas) i sprawdza sumę SHA-256; scrcpy (ekran telefonu) ma w paczce ten sam adb."
    ))
}

/// Zgoda właściciela na licencję SDK przed pierwszym pobraniem.
pub fn zgoda_na_licencje<S: Sasiad>(s: &mut S, u: &Uklad, akceptuje_licencje: bool) -> Result<bool, S::Blad> {
    let mut st = match stan_androida(u) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if st.get("licencja_sdk").is_some_and(manifest::prawdziwa) {
        return Ok(true);
    }
    let env = env_value(&s.env_os()?);
    if let Some(znak) = srodowisko::proces_floty(&env, &u.dane).map_err(S::Blad::from)? {
        wypisz_do(
            s,
            Wyjscie::Podane,
            &format!(
                "Licencję Android SDK akceptuje tylko właściciel, w swoim terminalu (to polecenie wywołał proces Jarva, {znak}): odmowa."
            ),
            "\n",
            false,
        )?;
        return Ok(false);
    }
    let licencja = tekst_licencji(s, None, Some(u))?;
    wypisz_do(s, Wyjscie::Podane, &licencja, "\n", false)?;
    if !akceptuje_licencje {
        if !s.terminal_wejscie()? {
            wypisz_do(
                s,
                Wyjscie::Podane,
                "Bez terminala nie zapytam o licencję: uruchom jarvo android on --akceptuje-licencje, jeśli ją akceptujesz.",
                "\n",
                false,
            )?;
            return Ok(false);
        }
        wypisz_do(s, Wyjscie::Podane, "Akceptujesz tę licencję? [t/N] ", "", true)?;
        let odp = s.czytaj_wejscie()?;
        let odp = system::py_strip(&odp).to_lowercase();
        if !matches!(odp.as_str(), "t" | "tak" | "y" | "yes") {
            wypisz_do(
                s,
                Wyjscie::Podane,
                "\nBez akceptacji licencji nie pobieram programów z adb Google (platform-tools, scrcpy).",
                "\n",
                false,
            )?;
            return Ok(false);
        }
    }
    let mut zgoda = Map::new();
    zgoda.insert("zaakceptowano".to_owned(), Value::String(_teraz()));
    zgoda.insert("adres".to_owned(), Value::String(LICENCJA_URL.to_owned()));
    st.insert("licencja_sdk".to_owned(), Value::Object(zgoda));
    zapisz_stan(u, &Value::Object(st)).map_err(S::Blad::from)?;
    Ok(true)
}

/// Komunikat i kod 1, gdy nie ma instalacji natywnej.
pub fn _bez_instalacji<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<i32, S::Blad> {
    wypisz(
        s,
        Wyjscie::Stderr,
        &format!("Jarvo nie jest zainstalowane natywnie w {}.", tekst(&u.root)),
    )?;
    Ok(1)
}

/// Zapewnia adb: gotowy z instalacji, adb z systemu na Linux arm64 albo pobranie po zgodzie na licencję.
pub fn _zapewnij_adb<S: Sasiad>(s: &mut S, u: &Uklad, akceptuje_licencje: bool) -> Result<Option<PathBuf>, S::Blad> {
    if let Some(p) = s.adb(u)? {
        return Ok(Some(p));
    }
    if s.platforma()? == "linux-arm64" {
        wypisz(
            s,
            Wyjscie::Stderr,
            "Google nie wydaje platform-tools na Linux arm64. Zainstaluj adb z pakietów systemu (np. sudo apt install adb) i uruchom jarvo android on jeszcze raz.",
        )?;
        return Ok(None);
    }
    if !zgoda_na_licencje(s, u, akceptuje_licencje)? {
        return Ok(None);
    }
    match s.narzedzie(u, PLATFORM_TOOLS) {
        Ok(_) => {}
        Err(BladNarzedzia::PrzyUzyciu(msg)) => {
            wypisz(s, Wyjscie::Stderr, &format!("BŁĄD: {msg}"))?;
            return Ok(None);
        }
        Err(BladNarzedzia::Inny(e)) => return Err(e),
    }
    s.adb(u)
}

/// Zakresy cyfr dziesiętnych Unicode (kategoria Nd), jak `\d` w wyrażeniach regularnych Pythona 3.14
/// (Unicode 16.0).
const CYFRY_DZIESIETNE: [(u32, u32); 71] = [
    (0x0030, 0x0039),
    (0x0660, 0x0669),
    (0x06F0, 0x06F9),
    (0x07C0, 0x07C9),
    (0x0966, 0x096F),
    (0x09E6, 0x09EF),
    (0x0A66, 0x0A6F),
    (0x0AE6, 0x0AEF),
    (0x0B66, 0x0B6F),
    (0x0BE6, 0x0BEF),
    (0x0C66, 0x0C6F),
    (0x0CE6, 0x0CEF),
    (0x0D66, 0x0D6F),
    (0x0DE6, 0x0DEF),
    (0x0E50, 0x0E59),
    (0x0ED0, 0x0ED9),
    (0x0F20, 0x0F29),
    (0x1040, 0x1049),
    (0x1090, 0x1099),
    (0x17E0, 0x17E9),
    (0x1810, 0x1819),
    (0x1946, 0x194F),
    (0x19D0, 0x19D9),
    (0x1A80, 0x1A89),
    (0x1A90, 0x1A99),
    (0x1B50, 0x1B59),
    (0x1BB0, 0x1BB9),
    (0x1C40, 0x1C49),
    (0x1C50, 0x1C59),
    (0xA620, 0xA629),
    (0xA8D0, 0xA8D9),
    (0xA900, 0xA909),
    (0xA9D0, 0xA9D9),
    (0xA9F0, 0xA9F9),
    (0xAA50, 0xAA59),
    (0xABF0, 0xABF9),
    (0xFF10, 0xFF19),
    (0x104A0, 0x104A9),
    (0x10D30, 0x10D39),
    (0x10D40, 0x10D49),
    (0x11066, 0x1106F),
    (0x110F0, 0x110F9),
    (0x11136, 0x1113F),
    (0x111D0, 0x111D9),
    (0x112F0, 0x112F9),
    (0x11450, 0x11459),
    (0x114D0, 0x114D9),
    (0x11650, 0x11659),
    (0x116C0, 0x116C9),
    (0x116D0, 0x116E3),
    (0x11730, 0x11739),
    (0x118E0, 0x118E9),
    (0x11950, 0x11959),
    (0x11BF0, 0x11BF9),
    (0x11C50, 0x11C59),
    (0x11D50, 0x11D59),
    (0x11DA0, 0x11DA9),
    (0x11F50, 0x11F59),
    (0x16130, 0x16139),
    (0x16A60, 0x16A69),
    (0x16AC0, 0x16AC9),
    (0x16B50, 0x16B59),
    (0x16D70, 0x16D79),
    (0x1CCF0, 0x1CCF9),
    (0x1D7CE, 0x1D7FF),
    (0x1E140, 0x1E149),
    (0x1E2F0, 0x1E2F9),
    (0x1E4F0, 0x1E4F9),
    (0x1E5F1, 0x1E5FA),
    (0x1E950, 0x1E959),
    (0x1FBF0, 0x1FBF9),
];

/// Czy znak jest cyfrą dziesiętną Unicode (kategoria Nd), jak `\d` w Pythonie.
fn cyfra_dziesietna(z: char) -> bool {
    let kod = u32::from(z);
    CYFRY_DZIESIETNE
        .iter()
        .any(|&(od, do_)| (od..=do_).contains(&kod))
}

fn adres_poprawny(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let port = if let Some(reszta) = s.strip_prefix('[') {
        let Some(koniec) = reszta.find(']') else {
            return false;
        };
        let host = &reszta[..koniec];
        if host.is_empty()
            || !host
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%'))
        {
            return false;
        }
        let Some(port) = reszta[koniec + 1..].strip_prefix(':') else {
            return false;
        };
        port
    } else {
        let Some((host, port)) = s.split_once(':') else {
            return false;
        };
        let mut znaki = host.chars();
        let Some(pierwszy) = znaki.next() else {
            return false;
        };
        if !pierwszy.is_ascii_alphanumeric()
            || !znaki.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return false;
        }
        port
    };
    let mut ile = 0usize;
    for z in port.chars() {
        if !cyfra_dziesietna(z) {
            return false;
        }
        ile += 1;
        if ile > 5 {
            return false;
        }
    }
    ile >= 1
}

fn serial_poprawny(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 128 || !b[0].is_ascii_alphanumeric() {
        return false;
    }
    b[1..]
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'.' | b'_' | b':' | b'-' | b'[' | b']' | b'%'))
}

fn kod_poprawny(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let mut ile = 0usize;
    for z in s.chars() {
        if !cyfra_dziesietna(z) || ile >= 6 {
            return false;
        }
        ile += 1;
    }
    ile == 6
}

/// `jarvo android on`: platform-tools, serwer adb, parowanie i połączenie Wi-Fi, wybór urządzenia.
pub fn polecenie_on<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    a: &ArgOn,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, S::Blad> {
    if !s.natywnie(u)? {
        return _bez_instalacji(s, u);
    }
    if let Some(kod) = _odmowa_floty(s, u, "Telefon testowy włącza")? {
        return Ok(kod);
    }
    let pola = [
        ("--wifi", a.wifi.as_deref(), true),
        ("--paruj", a.paruj.as_deref(), true),
        ("--urzadzenie", a.urzadzenie.as_deref(), false),
    ];
    for (nazwa, wartosc, adres) in pola {
        if let Some(w) = wartosc.filter(|x| !x.is_empty()) {
            let ok = if adres { adres_poprawny(w) } else { serial_poprawny(w) };
            if !ok {
                let rodzaj = if adres {
                    "adres ADRES:PORT z ekranu debugowania bezprzewodowego"
                } else {
                    "numer z `adb devices`"
                };
                wypisz(
                    s,
                    Wyjscie::Stderr,
                    &format!("{nazwa} {}: potrzebny {rodzaj}", system::repr_napisu(w)),
                )?;
                return Ok(2);
            }
        }
    }
    let testowy = a.telefon_testowy;
    let prywatny = a.telefon_prywatny;
    if testowy && prywatny {
        wypisz(
            s,
            Wyjscie::Stderr,
            "--telefon-testowy i --telefon-prywatny naraz: wybierz jedno.",
        )?;
        return Ok(2);
    }
    let Some(program) = _zapewnij_adb(s, u, a.akceptuje_licencje)? else {
        return Ok(1);
    };
    let mut st = match stan_androida(u) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let mut env = env_adb(s, u, None)?;
    let program_tekst = tekst(&program);
    let wersja = wersja_adb(s, &program_tekst, &env, przerwanie)?;
    _katalogi_adb(u).map_err(S::Blad::from)?;
    dokoncz_slady(s, u)?;
    let przed = slady_przed(s, u, &klucze_adb())?;
    let (kod, tekst_adb) = s.uruchom_adb(&program_tekst, &["start-server".to_owned()], &env, CZAS_ADB, przerwanie)?;
    slady_po(s, u, &przed)?;
    if kod != 0 {
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!("BŁĄD: serwer adb nie wstał (kod {kod}): {}", ostatnie(&tekst_adb, 300)),
        )?;
        return Ok(1);
    }
    env = env_adb(s, u, None)?;
    if let Some(paruj) = a.paruj.as_deref().filter(|x| !x.is_empty()) {
        let mut kodp = a.kod.clone().filter(|x| !x.is_empty());
        if kodp.is_none() && s.terminal_stdin()? {
            wypisz_do(s, Wyjscie::Stdout, "Kod parowania z telefonu (6 cyfr): ", "", true)?;
            let linia = s.czytaj_stdin()?;
            kodp = Some(system::py_strip(&linia).to_owned());
        }
        let Some(kodp) = kodp else {
            wypisz(
                s,
                Wyjscie::Stderr,
                "--kod: 6 cyfr z okna „Paruj urządzenie za pomocą kodu” na telefonie.",
            )?;
            return Ok(2);
        };
        if kodp.is_empty() || !kod_poprawny(&kodp) {
            wypisz(
                s,
                Wyjscie::Stderr,
                "--kod: 6 cyfr z okna „Paruj urządzenie za pomocą kodu” na telefonie.",
            )?;
            return Ok(2);
        }
        let przed = slady_przed(s, u, &[ZNANE_HOSTY.to_owned()])?;
        let (kod, tekst) = s.uruchom_adb(
            &program_tekst,
            &["pair".to_owned(), paruj.to_owned(), kodp],
            &env,
            CZAS_ADB,
            przerwanie,
        )?;
        slady_po(s, u, &przed)?;
        if kod != 0 || !tekst.contains("Successfully paired") {
            wypisz(
                s,
                Wyjscie::Stderr,
                &format!("BŁĄD: parowanie z {paruj} się nie udało: {}", ostatnie(&tekst, 300)),
            )?;
            return Ok(1);
        }
        wypisz(
            s,
            Wyjscie::Stdout,
            &format!(
                "Sparowano z {paruj}. Teraz połączenie: jarvo android on --wifi ADRES:PORT (port z ekranu „Debugowanie bezprzewodowe”, inny niż port parowania)."
            ),
        )?;
    }
    if let Some(wifi) = a.wifi.as_deref().filter(|x| !x.is_empty()) {
        let (kod, tekst) = s.uruchom_adb(
            &program_tekst,
            &["connect".to_owned(), wifi.to_owned()],
            &env,
            CZAS_ADB,
            przerwanie,
        )?;
        if kod != 0 || !(tekst.contains("connected to") || tekst.contains("already connected")) {
            wypisz(
                s,
                Wyjscie::Stderr,
                &format!("BŁĄD: adb connect {wifi}: {}", ostatnie(&tekst, 300)),
            )?;
            return Ok(1);
        }
        st.insert("wifi".to_owned(), Value::String(wifi.to_owned()));
    } else if let Some(wifi) = st.get("wifi").filter(|v| manifest::prawdziwa(v)) {
        let wifi = tekst_wartosci(Some(wifi));
        s.uruchom_adb(&program_tekst, &["connect".to_owned(), wifi], &env, 20.0, przerwanie)?;
    }
    let (lista, blad) = s.lista_urzadzen(&program_tekst, &env, przerwanie)?;
    if let Some(blad) = blad.filter(|b| !b.is_empty()) {
        wypisz(s, Wyjscie::Stderr, &format!("BŁĄD: adb devices: {blad}"))?;
        return Ok(1);
    }
    let chce = a
        .urzadzenie
        .as_deref()
        .filter(|x| !x.is_empty())
        .or(a.wifi.as_deref().filter(|x| !x.is_empty()));
    let poprzedni = st.get("serial").and_then(Value::as_str);
    let (serial, powod) = wybierz(&lista, chce, poprzedni).map_err(S::Blad::from)?;
    if a.urzadzenie.as_deref().is_some_and(|x| !x.is_empty()) && serial.is_none() {
        let mut opisy = Vec::new();
        for d in &lista {
            opisy.push(_opis_urzadzenia(d).map_err(S::Blad::from)?);
        }
        let urzadzenia_tekst = if opisy.is_empty() {
            "brak".to_owned()
        } else {
            opisy.join("; ")
        };
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!("BŁĄD: {powod}. Urządzenia: {urzadzenia_tekst}"),
        )?;
        return Ok(1);
    }
    if (testowy || prywatny) && serial.is_none() {
        let flaga = if testowy {
            "--telefon-testowy"
        } else {
            "--telefon-prywatny"
        };
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!("BŁĄD: {flaga} dotyczy urządzenia floty, a nie jest wybrane ({powod})."),
        )?;
        return Ok(2);
    }
    let stare: Vec<String> = match st.get("telefon_testowy") {
        Some(Value::Array(lista)) => lista.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let jest_w_starej = serial.as_ref().is_some_and(|s| stare.iter().any(|x| x == s));
    let mut testowe: Vec<String> = stare
        .iter()
        .filter(|x| match serial.as_deref() {
            Some(s) => x.as_str() != s,
            None => true,
        })
        .cloned()
        .collect();
    if let Some(s) = &serial
        && (testowy || (jest_w_starej && !prywatny))
    {
        testowe.push(s.clone());
    }
    testowe.sort();
    st.insert("wlaczony".to_owned(), Value::Bool(true));
    st.insert(
        "serial".to_owned(),
        match &serial {
            Some(s) => Value::String(s.clone()),
            None => Value::Null,
        },
    );
    st.insert("kiedy".to_owned(), Value::String(_teraz()));
    let log_adb = plik_logu_adb(s, u)?;
    st.insert("log_adb".to_owned(), Value::String(tekst(&log_adb)));
    st.insert(
        "telefon_testowy".to_owned(),
        Value::Array(testowe.iter().map(|x| Value::String(x.clone())).collect()),
    );
    zapisz_stan(u, &Value::Object(st)).map_err(S::Blad::from)?;
    let wersja_tekst = wersja.as_deref().filter(|x| !x.is_empty()).unwrap_or("?");
    wypisz(
        s,
        Wyjscie::Stdout,
        &format!("Telefon testowy Twórcy aplikacji: włączony (adb {wersja_tekst}, {program_tekst})."),
    )?;
    for d in &lista {
        let opis = _opis_urzadzenia(d).map_err(S::Blad::from)?;
        let rada = d
            .get("stan")
            .and_then(Value::as_str)
            .and_then(|st| RADY.iter().find(|(k, _)| *k == st).map(|(_, v)| *v));
        let linia = match rada {
            Some(r) => format!("  {opis}; rada: {r}"),
            None => format!("  {opis}"),
        };
        wypisz(s, Wyjscie::Stdout, &linia)?;
    }
    if let Some(serial) = serial {
        let android = _android_wersja(s, &program_tekst, &serial, &env, przerwanie)?;
        let rodzaj = if testowe.iter().any(|x| x == &serial) {
            "telefon testowy: wolno czyścić dane testowanej aplikacji"
        } else {
            "telefon właściciela: bez czyszczenia danych aplikacji (telefon testowy: --telefon-testowy)"
        };
        let android_czesc = match android.as_deref().filter(|x| !x.is_empty()) {
            Some(a) => format!(" (Android {a})"),
            None => String::new(),
        };
        wypisz(
            s,
            Wyjscie::Stdout,
            &format!(
                "Urządzenie floty: {serial}{android_czesc} [{powod}; {rodzaj}]. Twórca aplikacji instaluje na nim aplikację, robi zrzuty i testy wrogie (urzadzenie.py)."
            ),
        )?;
        let widoczne: HashSet<String> = lista
            .iter()
            .filter(|d| d.get("stan").and_then(Value::as_str) == Some("device"))
            .filter_map(|d| d.get("serial").and_then(Value::as_str).map(str::to_owned))
            .collect();
        przywroc_zalegle(s, u, &program, &env, Some(&widoczne))?;
        wypisz(s, Wyjscie::Stdout, CO_ZMIENIAJA)?;
    } else {
        let dalsza = if lista.is_empty() {
            JAK_PODLACZYC
        } else {
            "Gdy będzie jedno gotowe urządzenie, flota weźmie je sama."
        };
        wypisz(
            s,
            Wyjscie::Stdout,
            &format!("Urządzenie floty: jeszcze nie wybrane ({powod}). {dalsza}"),
        )?;
    }
    wypisz(
        s,
        Wyjscie::Stdout,
        &format!("Ekran telefonu w osobnym oknie: jarvo android ekran. Uwaga: {PODGLAD_HQ}."),
    )?;
    Ok(0)
}

/// `jarvo android off`: zaległe przywrócenia, rozłączenie Wi-Fi, zatrzymanie serwera adb, znacznik w stanie.
pub fn polecenie_off<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    a: &ArgOff,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, S::Blad> {
    if !s.natywnie(u)? {
        return _bez_instalacji(s, u);
    }
    let mut st = match stan_androida(u) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let program = s.adb(u)?;
    let mut zostaly: Vec<String> = Vec::new();
    if let Some(program) = program {
        let env = env_adb(s, u, None)?;
        _katalogi_adb(u).map_err(S::Blad::from)?;
        let zalegle = zalegle_przywrocenia(s, u)?;
        if !zalegle.is_empty() || st.get("wifi").is_some_and(manifest::prawdziwa) {
            dokoncz_slady(s, u)?;
            let przed = slady_przed(s, u, &klucze_adb())?;
            s.uruchom_adb(
                &tekst(&program),
                &["start-server".to_owned()],
                &env,
                CZAS_ADB,
                przerwanie,
            )?;
            slady_po(s, u, &przed)?;
        }
        if !zalegle.is_empty() {
            if let Some(wifi) = st.get("wifi").filter(|v| manifest::prawdziwa(v)) {
                let wifi = tekst_wartosci(Some(wifi));
                s.uruchom_adb(&tekst(&program), &["connect".to_owned(), wifi], &env, 20.0, przerwanie)?;
            }
            zostaly = przywroc_zalegle(s, u, &program, &env, None)?;
        }
        if let Some(wifi) = st.get("wifi").filter(|v| manifest::prawdziwa(v)) {
            let wifi = tekst_wartosci(Some(wifi));
            s.uruchom_adb(
                &tekst(&program),
                &["disconnect".to_owned(), wifi],
                &env,
                20.0,
                przerwanie,
            )?;
        }
        if !a.zostaw_adb {
            s.uruchom_adb(&tekst(&program), &["kill-server".to_owned()], &env, 20.0, przerwanie)?;
        }
    }
    st.insert("wlaczony".to_owned(), Value::Bool(false));
    st.insert("kiedy".to_owned(), Value::String(_teraz()));
    zapisz_stan(u, &Value::Object(st)).map_err(S::Blad::from)?;
    wypisz(
        s,
        Wyjscie::Stdout,
        "Telefon testowy wyłączony: Twórca aplikacji go nie używa (aplikacje na telefonie zostają). Włączenie: jarvo android on.",
    )?;
    Ok(if zostaly.is_empty() { 0 } else { 1 })
}

/// `jarvo android ekran`: okno scrcpy z ekranem telefonu.
pub fn polecenie_ekran<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    a: &ArgEkran,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, S::Blad> {
    if !s.natywnie(u)? {
        return _bez_instalacji(s, u);
    }
    if let Some(kod) = _odmowa_floty(s, u, "Okno z ekranem telefonu otwiera")? {
        return Ok(kod);
    }
    let st = stan_androida(u);
    let program = s.adb(u)?;
    if !prawda(st.get("wlaczony")) || program.is_none() {
        wypisz(
            s,
            Wyjscie::Stderr,
            "Telefon testowy jest wyłączony: najpierw jarvo android on.",
        )?;
        return Ok(1);
    }
    let program = program.expect("program");
    if let Some(urzadzenie) = a.urzadzenie.as_deref().filter(|x| !x.is_empty())
        && !serial_poprawny(urzadzenie)
    {
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!(
                "--urzadzenie {}: numer z `adb devices`.",
                system::repr_napisu(urzadzenie)
            ),
        )?;
        return Ok(2);
    }
    let mut ekran = s.scrcpy(u)?;
    if ekran.is_none() {
        if s.platforma()? == "linux-arm64" {
            wypisz(
                s,
                Wyjscie::Stderr,
                "scrcpy nie ma wydania na Linux arm64: ekranu w oknie tu nie będzie (telefon działa dalej przez adb).",
            )?;
            return Ok(1);
        }
        if !zgoda_na_licencje(s, u, a.akceptuje_licencje)? {
            return Ok(1);
        }
        match s.narzedzie(u, SCRCPY) {
            Ok(_) => {}
            Err(BladNarzedzia::PrzyUzyciu(msg)) => {
                wypisz(s, Wyjscie::Stderr, &format!("BŁĄD: {msg}"))?;
                return Ok(1);
            }
            Err(BladNarzedzia::Inny(e)) => return Err(e),
        }
        ekran = s.scrcpy(u)?;
        if ekran.is_none() {
            let wpis = s.gotowe_narzedzie(u, SCRCPY)?;
            let opis = tekst_wartosci(wpis.as_ref());
            wypisz(
                s,
                Wyjscie::Stderr,
                &format!("BŁĄD: w katalogu scrcpy nie ma programu scrcpy ({opis})"),
            )?;
            return Ok(1);
        }
    }
    let ekran = ekran.expect("ekran");
    let mut env = env_adb(s, u, None)?;
    ustaw_zmienna(&mut env, "ADB", &tekst(&program));
    _katalogi_adb(u).map_err(S::Blad::from)?;
    let przed = slady_przed(s, u, &klucze_adb())?;
    let program_tekst = tekst(&program);
    let (lista, blad) = s.lista_urzadzen(&program_tekst, &env, przerwanie)?;
    slady_po(s, u, &przed)?;
    let (serial, powod) = wybierz(
        &lista,
        a.urzadzenie.as_deref(),
        st.get("serial").and_then(Value::as_str),
    )
    .map_err(S::Blad::from)?;
    if blad.as_deref().is_some_and(|b| !b.is_empty()) || serial.is_none() {
        let przyczyna = blad.filter(|b| !b.is_empty()).unwrap_or(powod);
        wypisz(
            s,
            Wyjscie::Stderr,
            &format!("Nie pokażę ekranu: {przyczyna}. {JAK_PODLACZYC}"),
        )?;
        return Ok(1);
    }
    let serial = serial.expect("serial");
    let d = lista
        .iter()
        .find(|x| x.get("serial").and_then(Value::as_str) == Some(serial.as_str()))
        .cloned()
        .unwrap_or_else(|| {
            let mut m = Map::new();
            m.insert("model".to_owned(), Value::Null);
            Value::Object(m)
        });
    let model = match d.get("model") {
        Some(v) if manifest::prawdziwa(v) => manifest::tekst_pythona(v),
        _ => serial.clone(),
    };
    let mut argv = vec![
        tekst(&ekran),
        "-s".to_owned(),
        serial.clone(),
        "--window-title".to_owned(),
        format!("Jarvo: {model}"),
    ];
    if a.bez_dzwieku {
        argv.push("--no-audio".to_owned());
    }
    if let Some(rozmiar) = a.rozmiar.as_deref().filter(|x| !x.is_empty()) {
        argv.push("--max-size".to_owned());
        argv.push(rozmiar.to_owned());
    }
    let log = zlacz(&u.logi, "scrcpy.log");
    let naglowek = format!("\n=== {} {}\n", _teraz(), argv.join(" "));
    {
        let mut plik = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&log)
            .map_err(|e| Blad::systemu(e, &log))
            .map_err(S::Blad::from)?;
        plik.write_all(naglowek.as_bytes())
            .map_err(|e| Blad::systemu(e, &log))
            .map_err(S::Blad::from)?;
    }
    let kw = OknoKw {
        log: log.clone(),
        env,
        cwd: rodzic_pathlib(&ekran),
        creationflags: if WINDOWS { Some(0x0800_0000 | 0x0000_0200) } else { None },
        start_new_session: !WINDOWS,
    };
    match uruchom_okno(s, &argv, &kw) {
        Ok(WynikOkna::Czeka) => {}
        Ok(WynikOkna::Zakonczyl(kod)) => {
            let dane = fs::read(&log)
                .map_err(|e| Blad::systemu(e, &log))
                .map_err(S::Blad::from)?;
            let tresc = String::from_utf8_lossy(&dane).into_owned();
            let linie = splitlines_py(&tresc);
            let start = linie.len().saturating_sub(8);
            let ostatnie = linie[start..].join("\n");
            wypisz(
                s,
                Wyjscie::Stderr,
                &format!(
                    "BŁĄD: scrcpy zakończył się od razu (kod {kod}); ostatnie linie w {}:\n{ostatnie}",
                    tekst(&log)
                ),
            )?;
            return Ok(1);
        }
        Err(BladOkna::OSError(msg)) => {
            wypisz(s, Wyjscie::Stderr, &format!("BŁĄD: nie uruchomię scrcpy ({msg})"))?;
            return Ok(1);
        }
        Err(BladOkna::Inny(e)) => return Err(e),
    }
    wypisz(
        s,
        Wyjscie::Stdout,
        &format!(
            "Ekran telefonu {model} w oknie scrcpy (zamknij okno, gdy skończysz; log: {}).",
            tekst(&log)
        ),
    )?;
    Ok(0)
}

fn mb_value(v: Option<f64>) -> Value {
    match v {
        Some(x) => Number::from_f64(x).map_or(Value::Null, Value::Number),
        None => Value::Null,
    }
}

fn lista_z_value(v: Option<&Value>) -> Result<Vec<Value>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Bool(false)) => Ok(Vec::new()),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Ok(Vec::new()),
        Some(Value::Array(lista)) => Ok(lista.clone()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Some(Value::Object(m)) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", manifest::typ_pythona(inne)),
        )),
    }
}

/// Stan telefonu testowego jako słownik.
pub fn opis_stanu<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, S::Blad> {
    let st = stan_androida(u);
    let program = s.adb(u)?;
    let ekran = s.scrcpy(u)?;
    let env = env_adb(s, u, None)?;
    let app = s.app_instalacji(u)?;
    let platforma = s.platforma()?;
    let adb_wersja = match &program {
        Some(p) => match wersja_adb(s, &tekst(p), &env, przerwanie)? {
            Some(w) => Value::String(w),
            None => Value::Null,
        },
        None => Value::Null,
    };
    let licencja = match st.get("licencja_sdk") {
        Some(Value::Object(m)) => m.get("zaakceptowano").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let telefon_testowy = lista_z_value(st.get("telefon_testowy")).map_err(S::Blad::from)?;
    let mut mb = Map::new();
    mb.insert(PLATFORM_TOOLS.to_owned(), mb_value(s.rozmiar_mb(&app, PLATFORM_TOOLS)?));
    mb.insert(SCRCPY.to_owned(), mb_value(s.rozmiar_mb(&app, SCRCPY)?));
    let zalegle = zalegle_przywrocenia(s, u)?;
    let mut zalegle_map = Map::new();
    for (serial, opisy) in zalegle {
        zalegle_map.insert(serial, Value::Array(opisy.into_iter().map(Value::String).collect()));
    }
    let mut wynik = Map::new();
    wynik.insert("platforma".to_owned(), Value::String(platforma));
    wynik.insert(
        "adb".to_owned(),
        program.as_ref().map(|p| Value::String(tekst(p))).unwrap_or(Value::Null),
    );
    wynik.insert("adb_wersja".to_owned(), adb_wersja);
    wynik.insert("licencja_sdk".to_owned(), licencja);
    wynik.insert("wlaczony".to_owned(), Value::Bool(prawda(st.get("wlaczony"))));
    wynik.insert("serial".to_owned(), st.get("serial").cloned().unwrap_or(Value::Null));
    wynik.insert("wifi".to_owned(), st.get("wifi").cloned().unwrap_or(Value::Null));
    wynik.insert("telefon_testowy".to_owned(), Value::Array(telefon_testowy));
    wynik.insert("urzadzenia".to_owned(), Value::Null);
    wynik.insert(
        "scrcpy".to_owned(),
        ekran.as_ref().map(|p| Value::String(tekst(p))).unwrap_or(Value::Null),
    );
    wynik.insert("pobranie_mb".to_owned(), Value::Object(mb));
    wynik.insert(
        "podglad_hq".to_owned(),
        Value::String("wyłączony natywnie (I24)".to_owned()),
    );
    wynik.insert(
        "wlaczano".to_owned(),
        Value::Bool(st.as_object().is_some_and(|m| !m.is_empty())),
    );
    wynik.insert("zalegle_przywrocenia".to_owned(), Value::Object(zalegle_map));
    if let Some(program) = &program
        && prawda(st.get("wlaczony"))
    {
        _katalogi_adb(u).map_err(S::Blad::from)?;
        let przed = slady_przed(s, u, &klucze_adb())?;
        let (lista, blad) = s.lista_urzadzen(&tekst(program), &env, przerwanie)?;
        slady_po(s, u, &przed)?;
        wynik.insert("urzadzenia".to_owned(), Value::Array(lista));
        wynik.insert("blad_adb".to_owned(), blad.map(Value::String).unwrap_or(Value::Null));
    }
    Ok(Value::Object(wynik))
}

fn napis_prawdziwy(v: Option<&Value>) -> Option<String> {
    match v {
        Some(v) if manifest::prawdziwa(v) => Some(manifest::tekst_pythona(v)),
        _ => None,
    }
}

/// `jarvo android status [--json]`.
pub fn polecenie_status<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    a: &ArgStatus,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, S::Blad> {
    if !s.natywnie(u)? {
        return _bez_instalacji(s, u);
    }
    let stan = opis_stanu(s, u, przerwanie)?;
    if a.json {
        let tekst = json_dumps(&Json::z_value(&stan), Some(2), false).map_err(S::Blad::from)?;
        wypisz(s, Wyjscie::Stdout, &tekst)?;
        return Ok(0);
    }
    let opis = if prawda(stan.get("wlaczony")) {
        "włączony"
    } else if prawda(stan.get("wlaczano")) {
        "wyłączony (jarvo android on)"
    } else {
        "jeszcze nie włączony (jarvo android on)"
    };
    wypisz(s, Wyjscie::Stdout, &format!("Telefon testowy Twórcy aplikacji: {opis}"))?;
    let mb = stan.get("pobranie_mb").and_then(Value::as_object);
    let mb_wartosc = |nazwa: &str| -> String {
        match mb.and_then(|m| m.get(nazwa)) {
            Some(v) if manifest::prawdziwa(v) => manifest::tekst_pythona(v),
            _ => "?".to_owned(),
        }
    };
    let adb_linia = match napis_prawdziwy(stan.get("adb")) {
        Some(adb) => {
            let wersja = napis_prawdziwy(stan.get("adb_wersja")).unwrap_or_else(|| "?".to_owned());
            format!("  adb: platform-tools {wersja} ({adb})")
        }
        None => format!(
            "  adb: nie zainstalowany: pobierze go jarvo android on ({} MB od Google, po akceptacji licencji)",
            mb_wartosc(PLATFORM_TOOLS)
        ),
    };
    wypisz(s, Wyjscie::Stdout, &adb_linia)?;
    if let Some(licencja) = napis_prawdziwy(stan.get("licencja_sdk")) {
        wypisz(
            s,
            Wyjscie::Stdout,
            &format!("  licencja Android SDK: zaakceptowana {licencja}"),
        )?;
    }
    if let Some(urzadzenia) = stan.get("urzadzenia")
        && !urzadzenia.is_null()
    {
        let lista = urzadzenia.as_array().cloned().unwrap_or_default();
        if !lista.is_empty() {
            let serial_stanu = stan.get("serial").cloned().unwrap_or(Value::Null);
            let testowe = stan
                .get("telefon_testowy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for d in &lista {
                let opis_d = _opis_urzadzenia(d).map_err(S::Blad::from)?;
                let serial_d = d.get("serial").cloned().unwrap_or(Value::Null);
                let flota = if serial_d == serial_stanu { " ← flota" } else { "" };
                let testowy = if testowe.iter().any(|x| x == &serial_d) {
                    ", telefon testowy"
                } else {
                    ""
                };
                wypisz(s, Wyjscie::Stdout, &format!("  {opis_d}{flota}{testowy}"))?;
            }
        } else {
            let blad = napis_prawdziwy(stan.get("blad_adb"))
                .map(|b| format!(" ({b})"))
                .unwrap_or_default();
            wypisz(
                s,
                Wyjscie::Stdout,
                &format!("  urządzenia: brak{blad}. {JAK_PODLACZYC}"),
            )?;
        }
    }
    if let Some(zalegle) = stan.get("zalegle_przywrocenia").and_then(Value::as_object) {
        for (serial, opisy) in zalegle {
            let opisy = opisy
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            wypisz(
                s,
                Wyjscie::Stdout,
                &format!(
                    "  UWAGA: na {serial} zostały ustawienia zmienione przez przerwany test ({opisy}); przywróci je jarvo android off albo następne użycie przez flotę, gdy telefon będzie podłączony"
                ),
            )?;
        }
    }
    let ekran_linia = match napis_prawdziwy(stan.get("scrcpy")) {
        Some(scrcpy) => format!("  ekran: scrcpy w osobnym oknie ({scrcpy}): jarvo android ekran"),
        None => format!(
            "  ekran: scrcpy pobierze się przy pierwszym jarvo android ekran ({} MB)",
            mb_wartosc(SCRCPY)
        ),
    };
    wypisz(s, Wyjscie::Stdout, &ekran_linia)?;
    wypisz(s, Wyjscie::Stdout, &format!("  {PODGLAD_HQ}"))?;
    Ok(0)
}

/// Wyniki dla `jarvo doctor` (niczego nie zapisują i nie uruchamiają serwera adb).
pub fn sprawdzenia<S: Sasiad>(
    s: &mut S,
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, S::Blad> {
    if !s.natywnie(u)? {
        return Ok(Vec::new());
    }
    let st = stan_androida(u);
    let program = s.adb(u)?;
    let mut wyniki = Vec::new();
    match program {
        None => {
            if prawda(st.get("wlaczony")) {
                wyniki.push(_wynik(
                    "telefon (adb)",
                    "uwaga",
                    "telefon testowy włączony, ale brak adb w instalacji",
                    "Uruchom jarvo android on (pobierze platform-tools jeszcze raz).",
                ));
            } else if s.platforma()? == "linux-arm64" {
                wyniki.push(_wynik(
                    "telefon (adb)",
                    "ok",
                    "platform-tools nie ma wydania na Linux arm64; adb z systemu (np. sudo apt install adb), gdy potrzebny telefon",
                    "",
                ));
            } else {
                wyniki.push(_wynik(
                    "telefon (adb)",
                    "ok",
                    "nie włączony (opcjonalny): jarvo android on pobierze platform-tools od Google po akceptacji licencji",
                    "",
                ));
            }
        }
        Some(program) => {
            let env = env_adb(s, u, None)?;
            let wersja = wersja_adb(s, &tekst(&program), &env, przerwanie)?;
            match wersja {
                None => {
                    wyniki.push(_wynik(
                        "telefon (adb)",
                        "uwaga",
                        &format!("{} się nie uruchamia", tekst(&program)),
                        "Uruchom jarvo android on (sprawdzi i w razie potrzeby pobierze platform-tools).",
                    ));
                }
                Some(wersja) => {
                    let stan_tekst = if prawda(st.get("wlaczony")) {
                        let urzadzenie = match st.get("serial") {
                            Some(v) if manifest::prawdziwa(v) => {
                                format!(", urządzenie {}", manifest::tekst_pythona(v))
                            }
                            _ => ", urządzenie jeszcze nie wybrane".to_owned(),
                        };
                        format!("włączony{urzadzenie}")
                    } else {
                        "wyłączony (jarvo android on)".to_owned()
                    };
                    wyniki.push(_wynik(
                        "telefon (adb)",
                        "ok",
                        &format!("platform-tools {wersja}; telefon testowy {stan_tekst}"),
                        "",
                    ));
                }
            }
        }
    }
    let zalegle = zalegle_przywrocenia(s, u)?;
    if !zalegle.is_empty() {
        let opis = zalegle
            .iter()
            .map(|(k, v)| format!("{k}: {}", v.join(", ")))
            .collect::<Vec<_>>()
            .join("; ");
        wyniki.push(_wynik(
            "ustawienia telefonu",
            "uwaga",
            &format!("przerwany test zostawił zmienione ustawienia: {opis}"),
            "Podłącz telefon i uruchom jarvo android off (przywraca je, potem wyłącza telefon dla floty) albo jarvo android on.",
        ));
    }
    let ekran = s.scrcpy(u)?;
    wyniki.push(_wynik(
        "ekran telefonu",
        "ok",
        if ekran.is_some() {
            "scrcpy w osobnym oknie: jarvo android ekran"
        } else {
            "scrcpy pobierze się przy pierwszym jarvo android ekran"
        },
        "",
    ));
    Ok(wyniki)
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    const URZADZENIA: &str = "List of devices attached\n\
        R58M123ABC             device usb:1-1 product:a51 model:SM_A515F device:a51 transport_id:3\n\
        emulator-5554          device product:sdk_gphone64 model:sdk_gphone64_x86_64 transport_id:1\n\
        192.168.1.20:37123     unauthorized transport_id:4\n\
        0123456789ABCDEF       no permissions (missing udev rules? user is in the plugdev group); see \
        [http://developer.android.com/tools/device.html] usb:1-2 transport_id:5\n";

    #[derive(Clone)]
    struct Wywolanie {
        serial: String,
        program: String,
    }

    #[derive(Clone, Default)]
    struct AtrapaUrzadzenie {
        znane: HashSet<String>,
        opisy: HashMap<String, String>,
        przywrocone: Vec<String>,
        nie: Vec<String>,
        wywolania: Rc<RefCell<Vec<Wywolanie>>>,
    }

    impl UrzadzenieFloty<Blad> for AtrapaUrzadzenie {
        fn znany(&mut self, wpis: &Value) -> Result<bool, Blad> {
            let u = wpis.get("ustawienie").and_then(Value::as_str).unwrap_or("");
            Ok(self.znane.contains(u))
        }

        fn opis(&mut self, wpis: &Value) -> Result<String, Blad> {
            let u = wpis.get("ustawienie").and_then(Value::as_str).unwrap_or("");
            Ok(self.opisy.get(u).cloned().unwrap_or_else(|| u.to_owned()))
        }

        fn przywroc_zalegle(
            &mut self,
            serial: &str,
            program: &str,
            _korzen: &Path,
            _env: &[(String, String)],
        ) -> Result<(Vec<String>, Vec<String>), Blad> {
            self.wywolania.borrow_mut().push(Wywolanie {
                serial: serial.to_owned(),
                program: program.to_owned(),
            });
            Ok((self.przywrocone.clone(), self.nie.clone()))
        }
    }

    struct Atrapa {
        u: Uklad,
        natywnie: bool,
        app: PathBuf,
        platforma: String,
        adb: Option<PathBuf>,
        scrcpy: Option<PathBuf>,
        katalog_adb: Option<PathBuf>,
        katalog_klucza: Option<PathBuf>,
        klucz: Option<PathBuf>,
        gotowe: HashMap<String, Value>,
        programy: HashMap<String, Option<PathBuf>>,
        rozmiary: HashMap<String, Option<f64>>,
        narzedzie_wynik: Option<Result<Value, String>>,
        narzedzie_wywolania: Vec<String>,
        adb_po_narzedziu: Option<PathBuf>,
        terminal_stdin: bool,
        terminal_wejscie: bool,
        wejscie: VecDeque<String>,
        podane_do_wyjscia: bool,
        wyjscie: String,
        stdout: String,
        stderr: String,
        env_os: Vec<(String, String)>,
        rodzaje: Vec<String>,
        journal: Vec<Value>,
        czas: String,
        odpowiedzi_adb: VecDeque<(i32, String)>,
        wywolania_adb: Vec<(String, Vec<String>, f64)>,
        okno_wynik: Option<Result<WynikOkna, BladOkna<Blad>>>,
        okno_wywolania: Vec<(Vec<String>, OknoKw)>,
        lista_urzadzen_wynik: Option<(Vec<Value>, Option<String>)>,
        urzadzenie: Option<AtrapaUrzadzenie>,
        urzadzenie_wywolania: usize,
    }

    fn uklad_testowy(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("Jarvo");
        let u = crate::sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap();
        for k in u.katalogi() {
            fs::create_dir_all(k).unwrap();
        }
        u
    }

    fn atrapa(t: &Katalog) -> Atrapa {
        let u = uklad_testowy(t);
        let klucze_wewnatrz = zlacz(&zlacz(&u.stan, "adb-dom"), ".android");
        let mut programy = HashMap::new();
        programy.insert("adb".to_owned(), None);
        programy.insert("scrcpy".to_owned(), None);
        let mut rozmiary = HashMap::new();
        rozmiary.insert(PLATFORM_TOOLS.to_owned(), None);
        rozmiary.insert(SCRCPY.to_owned(), None);
        let rodzaje = vec![
            "autostart-windows",
            "autostart-macos",
            "autostart-linux",
            "path-uzytkownika",
            "blok-rc",
            "plik",
            "katalog",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        Atrapa {
            u,
            natywnie: true,
            app: t.sciezka().join("app"),
            platforma: "linux-x64".to_owned(),
            adb: None,
            scrcpy: None,
            katalog_adb: Some(t.sciezka().join("dom").join(".android")),
            katalog_klucza: Some(klucze_wewnatrz),
            klucz: None,
            gotowe: HashMap::new(),
            programy,
            rozmiary,
            narzedzie_wynik: None,
            narzedzie_wywolania: Vec::new(),
            adb_po_narzedziu: None,
            terminal_stdin: false,
            terminal_wejscie: false,
            wejscie: VecDeque::new(),
            podane_do_wyjscia: false,
            wyjscie: String::new(),
            stdout: String::new(),
            stderr: String::new(),
            env_os: vec![("PATH".to_owned(), "/usr/bin".to_owned())],
            rodzaje,
            journal: Vec::new(),
            czas: "2000-01-01T00:00:00+00:00".to_owned(),
            odpowiedzi_adb: VecDeque::new(),
            wywolania_adb: Vec::new(),
            okno_wynik: None,
            okno_wywolania: Vec::new(),
            lista_urzadzen_wynik: None,
            urzadzenie: None,
            urzadzenie_wywolania: 0,
        }
    }

    impl Sasiad for Atrapa {
        type Blad = Blad;
        type Urzadzenie = AtrapaUrzadzenie;

        fn natywnie(&mut self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(self.natywnie)
        }

        fn app_instalacji(&mut self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.app.clone())
        }

        fn gotowe_narzedzie(&mut self, _u: &Uklad, nazwa: &str) -> Result<Option<Value>, Blad> {
            Ok(self.gotowe.get(nazwa).cloned())
        }

        fn program_narzedzia(&mut self, _wpis: Option<&Value>, nazwa: &str) -> Result<Option<PathBuf>, Blad> {
            Ok(self.programy.get(nazwa).cloned().flatten())
        }

        fn narzedzie(&mut self, _u: &Uklad, nazwa: &str) -> Result<Value, BladNarzedzia<Blad>> {
            self.narzedzie_wywolania.push(nazwa.to_owned());
            match self.narzedzie_wynik.clone() {
                Some(Ok(v)) => {
                    if let Some(p) = &self.adb_po_narzedziu {
                        self.adb = Some(p.clone());
                    }
                    Ok(v)
                }
                Some(Err(msg)) => Err(BladNarzedzia::PrzyUzyciu(msg)),
                None => Ok(Value::Object(Map::new())),
            }
        }

        fn rozmiar_mb(&mut self, _app: &Path, nazwa: &str) -> Result<Option<f64>, Blad> {
            Ok(self.rozmiary.get(nazwa).cloned().flatten())
        }

        fn terminal_stdin(&mut self) -> Result<bool, Blad> {
            Ok(self.terminal_stdin)
        }

        fn terminal_wejscie(&mut self) -> Result<bool, Blad> {
            Ok(self.terminal_wejscie)
        }

        fn czytaj_stdin(&mut self) -> Result<String, Blad> {
            Ok(self.wejscie.pop_front().unwrap_or_default())
        }

        fn czytaj_wejscie(&mut self) -> Result<String, Blad> {
            Ok(self.wejscie.pop_front().unwrap_or_default())
        }

        fn wypisz(&mut self, gdzie: Wyjscie, tekst: &str, koniec: &str, _flush: bool) -> Result<(), Blad> {
            let cel = match gdzie {
                Wyjscie::Stdout => &mut self.stdout,
                Wyjscie::Stderr => &mut self.stderr,
                Wyjscie::Podane => {
                    if self.podane_do_wyjscia {
                        &mut self.wyjscie
                    } else {
                        &mut self.stdout
                    }
                }
            };
            cel.push_str(tekst);
            cel.push_str(koniec);
            Ok(())
        }

        fn uklad(&mut self) -> Result<Uklad, Blad> {
            Ok(self.u.clone())
        }

        fn urzadzenie_floty(&mut self, _u: &Uklad) -> Result<Option<Self::Urzadzenie>, Blad> {
            self.urzadzenie_wywolania += 1;
            Ok(self.urzadzenie.clone())
        }

        fn env_os(&mut self) -> Result<Vec<(String, String)>, Blad> {
            Ok(self.env_os.clone())
        }

        fn rodzaje(&mut self) -> Result<Vec<String>, Blad> {
            Ok(self.rodzaje.clone())
        }

        fn dopisz(&mut self, _u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<Value, Blad> {
            for w in &self.journal {
                if w.get("rodzaj").and_then(Value::as_str) == Some(rodzaj)
                    && w.get("szczegoly").is_some_and(|s| wartosci_rowne(s, szczegoly))
                {
                    return Ok(w.clone());
                }
            }
            let wpis = wpis_journal(&self.czas, rodzaj, szczegoly.clone());
            self.journal.push(wpis.clone());
            Ok(wpis)
        }

        fn wpisy(&mut self, _u: &Uklad) -> Result<Vec<Value>, Blad> {
            Ok(self.journal.clone())
        }

        fn zapomnij(&mut self, _u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<i64, Blad> {
            let przed = self.journal.len();
            self.journal.retain(|w| {
                !(w.get("rodzaj").and_then(Value::as_str) == Some(rodzaj)
                    && w.get("szczegoly").is_some_and(|s| wartosci_rowne(s, szczegoly)))
            });
            Ok((przed - self.journal.len()) as i64)
        }

        fn platforma(&mut self) -> Result<String, Blad> {
            Ok(self.platforma.clone())
        }

        fn krotka_sciezka(&mut self, p: &Path) -> Result<PathBuf, Blad> {
            Ok(p.to_path_buf())
        }

        fn adb(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(self.adb.clone())
        }

        fn scrcpy(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(self.scrcpy.clone())
        }

        fn katalog_adb(&mut self) -> Result<Option<PathBuf>, Blad> {
            Ok(self.katalog_adb.clone())
        }

        fn katalog_klucza(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(self.katalog_klucza.clone())
        }

        fn klucz_wlasciciela(&mut self) -> Result<Option<PathBuf>, Blad> {
            Ok(self.klucz.clone())
        }

        fn uruchom_adb(
            &mut self,
            program: &str,
            argv: &[String],
            _env: &[(String, String)],
            czas: f64,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(i32, String), Blad> {
            przerwanie().map_err(Blad::bez_sciezki)?;
            self.wywolania_adb.push((program.to_owned(), argv.to_vec(), czas));
            Ok(self.odpowiedzi_adb.pop_front().unwrap_or_default())
        }

        fn uruchom_okno(&mut self, argv: &[String], kw: &OknoKw) -> Result<WynikOkna, BladOkna<Blad>> {
            self.okno_wywolania.push((argv.to_vec(), kw.clone()));
            self.okno_wynik.take().unwrap_or(Ok(WynikOkna::Czeka))
        }

        fn lista_urzadzen(
            &mut self,
            program: &str,
            env: &[(String, String)],
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(Vec<Value>, Option<String>), Blad> {
            if let Some(wynik) = self.lista_urzadzen_wynik.clone() {
                return Ok(wynik);
            }
            lista_urzadzen(self, program, env, przerwanie)
        }
    }

    fn wpis_journal(czas: &str, rodzaj: &str, szczegoly: Value) -> Value {
        let mut m = Map::new();
        m.insert("czas".to_owned(), Value::String(czas.to_owned()));
        m.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
        m.insert("szczegoly".to_owned(), szczegoly);
        Value::Object(m)
    }

    fn plik(p: &Path, tresc: &str) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    fn pole<'a>(v: &'a Value, klucz: &str) -> &'a Value {
        v.get(klucz).unwrap_or_else(|| panic!("brak {klucz}"))
    }

    fn napis(v: &Value, klucz: &str) -> String {
        pole(v, klucz).as_str().unwrap_or("").to_owned()
    }

    fn odpowiedz(a: &mut Atrapa, kod: i32, tekst: &str) {
        a.odpowiedzi_adb.push_back((kod, tekst.to_owned()));
    }

    fn klucz_tekst(k: &str) -> Vec<(String, String)> {
        vec![(k.to_owned(), "1".to_owned())]
    }

    #[test]
    fn wynik_teraz_sha() {
        let w = _wynik("telefon (adb)", "ok", "opis", "");
        assert_eq!(
            w,
            json!({"nazwa": "telefon (adb)", "stan": "ok", "opis": "opis", "rada": ""})
        );
        let teraz = _teraz();
        assert_eq!(teraz.len(), 19);
        let b = teraz.as_bytes();
        assert_eq!(b[4], b'-');
        assert_eq!(b[7], b'-');
        assert_eq!(b[10], b'T');
        assert_eq!(b[13], b':');
        assert_eq!(b[16], b':');
        let t = Katalog::nowy();
        let p = t.sciezka().join("abc");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            _sha(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(_sha(&t.sciezka().join("nie-ma")).is_err());
    }

    #[test]
    fn json_jak_python() {
        let dane = Json::Slownik(vec![
            (KluczJson::Napis("b".to_owned()), Json::Calkowita("2".to_owned())),
            (KluczJson::Napis("a".to_owned()), Json::Napis("żółć".to_owned())),
            (KluczJson::Napis("nan".to_owned()), Json::Zmiennoprzecinkowa(f64::NAN)),
            (KluczJson::Napis("inf".to_owned()), Json::Zmiennoprzecinkowa(f64::INFINITY)),
            (
                KluczJson::Napis("big".to_owned()),
                Json::Calkowita("1267650600228229401496703205376".to_owned()),
            ),
            (KluczJson::Napis("ujemna".to_owned()), Json::Calkowita("-12".to_owned())),
        ]);
        assert_eq!(
            json_dumps(&dane, Some(2), true).unwrap(),
            "{\n  \"a\": \"żółć\",\n  \"b\": 2,\n  \"big\": 1267650600228229401496703205376,\n  \"inf\": Infinity,\n  \"nan\": NaN,\n  \"ujemna\": -12\n}"
        );
        let mieszane = Json::Slownik(vec![
            (KluczJson::Calkowita("10".to_owned()), Json::Calkowita("1".to_owned())),
            (KluczJson::Null, Json::Calkowita("2".to_owned())),
            (KluczJson::Logiczna(true), Json::Calkowita("3".to_owned())),
            (KluczJson::Zmiennoprzecinkowa(f64::NAN), Json::Calkowita("4".to_owned())),
        ]);
        assert_eq!(
            json_dumps(&mieszane, None, false).unwrap(),
            "{\"10\": 1, \"null\": 2, \"true\": 3, \"NaN\": 4}"
        );
        let liczby = Json::Slownik(vec![
            (KluczJson::Calkowita("10".to_owned()), Json::Calkowita("1".to_owned())),
            (KluczJson::Calkowita("2".to_owned()), Json::Calkowita("2".to_owned())),
        ]);
        assert_eq!(
            json_dumps(&liczby, None, true).unwrap(),
            "{\"2\": 2, \"10\": 1}"
        );
        let mieszane_klucze = Json::Slownik(vec![
            (KluczJson::Calkowita("1".to_owned()), Json::Calkowita("1".to_owned())),
            (KluczJson::Napis("1".to_owned()), Json::Calkowita("2".to_owned())),
        ]);
        let blad = json_dumps(&mieszane_klucze, Some(2), true).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
        assert!(blad.to_string().contains("'<' not supported between instances"));

        let tekst = "{\"a\": NaN, \"b\": Infinity, \"c\": -Infinity, \
            \"d\": 123456789012345678901234567890, \"e\": \"\\u017c\\u00f3\\u0142\\u0107\", \
            \"f\": [1, 2.5, true, null]}";
        let wartosc = parsuj_json(tekst).unwrap();
        assert_eq!(
            json_dumps(&wartosc, None, false).unwrap(),
            "{\"a\": NaN, \"b\": Infinity, \"c\": -Infinity, \
             \"d\": 123456789012345678901234567890, \"e\": \"żółć\", \"f\": [1, 2.5, true, null]}"
        );
        assert!(parsuj_json("{zly").is_none());
        assert!(parsuj_json("[1,]").is_none());
        assert!(parsuj_json("01").is_none());
    }

    #[test]
    fn iso_epoch_jak_python() {
        assert_eq!(iso_epoch("2020-01-02T03:04:05Z"), Some(1577934245.0));
        assert_eq!(iso_epoch("2020-01-02T03:04:05+02:00"), Some(1577927045.0));
        assert_eq!(iso_epoch("2020-01-02T03:04:05+0230"), Some(1577927045.0));
        assert_eq!(iso_epoch("20200102T030405Z"), Some(1577934245.0));
        assert_eq!(iso_epoch("2020-01-02 03:04:05,5Z"), Some(1577934245.5));
        assert_eq!(iso_epoch("2020-01-02X03:04:05Z"), Some(1577934245.0));
        assert_eq!(iso_epoch("2020-01-01T24:00Z"), Some(1577923200.0));
        assert_eq!(iso_epoch("2020-01-02T03:04:05+02:30:15.5"), Some(1577925229.5));
        assert_eq!(iso_epoch("2020-01-02T03:04:05.1234567Z"), Some(1577934245.123456));
        assert!(iso_epoch("2020-01-02T03:04:05z").is_none());
        assert!(iso_epoch("2020-01-02T03:04.5").is_none());
        assert!(iso_epoch("2020-01-02T12.5").is_none());
        assert!(iso_epoch("2020-01-02T24:00:01").is_none());
        assert!(iso_epoch("2020-02-30").is_none());
        let lokalny = iso_epoch("2020-01-02T03:04:05").unwrap();
        assert!(lokalny.is_finite());
    }

    #[test]
    fn stan_zapis_i_odczyt() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert_eq!(stan_androida(&u), json!({}));
        let dane = json!({"b": 1, "a": "żółć", "c": [1, 2], "d": {}});
        zapisz_stan(&u, &dane).unwrap();
        let tekst_pliku = fs::read_to_string(zlacz(&u.stan, STAN)).unwrap();
        assert_eq!(
            tekst_pliku,
            "{\n  \"a\": \"żółć\",\n  \"b\": 1,\n  \"c\": [\n    1,\n    2\n  ],\n  \"d\": {}\n}\n"
        );
        assert_eq!(stan_androida(&u), dane);
        let dane_json = Json::Slownik(vec![
            (KluczJson::Napis("a".to_owned()), Json::Zmiennoprzecinkowa(f64::NAN)),
            (
                KluczJson::Napis("b".to_owned()),
                Json::Calkowita("1267650600228229401496703205376".to_owned()),
            ),
        ]);
        zapisz_stan_json(&u, &dane_json).unwrap();
        assert_eq!(
            fs::read_to_string(zlacz(&u.stan, STAN)).unwrap(),
            "{\n  \"a\": NaN,\n  \"b\": 1267650600228229401496703205376\n}\n"
        );
        assert_eq!(
            json_dumps(&stan_androida_json(&u), None, false).unwrap(),
            "{\"a\": NaN, \"b\": 1267650600228229401496703205376}"
        );
        fs::write(zlacz(&u.stan, STAN), "{zly").unwrap();
        assert_eq!(stan_androida(&u), json!({}));
    }

    #[test]
    fn adb_scrcpy_i_programy() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        a.gotowe.insert(PLATFORM_TOOLS.to_owned(), json!({"katalog": "/x"}));
        a.programy.insert("adb".to_owned(), Some(PathBuf::from("/x/adb")));
        let u = a.u.clone();
        assert_eq!(adb(&mut a, &u).unwrap(), Some(PathBuf::from("/x/adb")));
        a.programy.insert("adb".to_owned(), None);
        a.platforma = "linux-x64".to_owned();
        assert_eq!(adb(&mut a, &u).unwrap(), None);
        a.gotowe.insert(SCRCPY.to_owned(), json!({"katalog": "/s"}));
        a.programy.insert("scrcpy".to_owned(), Some(PathBuf::from("/s/scrcpy")));
        assert_eq!(scrcpy(&mut a, &u).unwrap(), Some(PathBuf::from("/s/scrcpy")));
        a.programy.insert("scrcpy".to_owned(), None);
        assert_eq!(scrcpy(&mut a, &u).unwrap(), None);
    }

    #[test]
    fn katalogi_adb_i_klucz() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        let k = katalog_adb().unwrap();
        assert_eq!(k.file_name(), Some(OsStr::new(".android")));
        if WINDOWS {
            assert_eq!(dom_adb(&u), None);
        } else {
            assert_eq!(dom_adb(&u), Some(zlacz(&u.stan, "adb-dom")));
        }
        assert_eq!(
            katalog_klucza(&mut a, &u).unwrap(),
            if WINDOWS {
                a.katalog_adb.clone()
            } else {
                Some(zlacz(&zlacz(&u.stan, "adb-dom"), ".android"))
            }
        );
        a.katalog_adb = Some(PathBuf::from("/dom/.android"));
        let klucz = klucz_wlasciciela(&mut a).unwrap();
        if WINDOWS {
            assert_eq!(klucz, None);
        } else {
            assert_eq!(klucz, Some(PathBuf::from("/dom/.android/adbkey")));
        }
    }

    #[test]
    fn w_korzeniu_rozpoznaje_katalog() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert!(_w_korzeniu(&u.root, &u).unwrap());
        assert!(_w_korzeniu(&u.stan.join("x"), &u).unwrap());
        assert!(!_w_korzeniu(&t.sciezka().join("Jarvo2"), &u).unwrap());
        assert!(!_w_korzeniu(&t.sciezka().join("inny"), &u).unwrap());
    }

    #[test]
    fn slady_przed_wewnatrz_i_poza_katalogiem() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        assert!(slady_przed(&mut a, &u, &klucze_adb()).unwrap().is_empty());
        assert!(a.journal.is_empty());

        let klucze = t.sciezka().join("dom").join(".android");
        a.katalog_klucza = Some(klucze.clone());
        let wynik = slady_przed(&mut a, &u, &klucze_adb()).unwrap();
        assert_eq!(wynik.len(), 2);
        assert!(wynik.iter().all(|(_, s)| s == OCZEKUJE));
        assert!(
            a.journal
                .iter()
                .any(|w| { w["rodzaj"] == json!("katalog") && w["szczegoly"]["sciezka"] == json!(tekst(&klucze)) })
        );
        assert_eq!(a.journal.iter().filter(|w| w["rodzaj"] == json!("plik")).count(), 2);

        let mut b = atrapa(&t);
        b.katalog_klucza = Some(klucze.clone());
        plik(&klucze.join("adbkey"), "PRYWATNY");
        plik(&klucze.join("adbkey.pub"), "PUBLICZNY");
        let suma = _sha(&klucze.join("adbkey")).unwrap();
        b.dopisz(
            &u,
            "plik",
            &json!({"sciezka": tekst(&klucze.join("adbkey")), "sha256": suma}),
        )
        .unwrap();
        let przed = b.journal.len();
        let wynik = slady_przed(&mut b, &u, &klucze_adb()).unwrap();
        assert_eq!(wynik, vec![(klucze.join("adbkey"), suma)]);
        assert_eq!(b.journal.len(), przed);
    }

    #[test]
    fn slady_po_aktualizuje_i_zapomina() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        let p = t.sciezka().join("x").join("adbkey");
        plik(&p, "NOWY");
        let nowa = _sha(&p).unwrap();
        a.dopisz(&u, "plik", &json!({"sciezka": tekst(&p), "sha256": OCZEKUJE}))
            .unwrap();
        let zapisane = slady_po(&mut a, &u, &[(p.clone(), OCZEKUJE.to_owned())]).unwrap();
        assert_eq!(zapisane, vec![p.clone()]);
        assert_eq!(a.journal.len(), 1);
        assert_eq!(a.journal[0]["szczegoly"]["sha256"], json!(nowa));

        let przed = a.journal.len();
        let zapisane = slady_po(&mut a, &u, &[(p.clone(), nowa.clone())]).unwrap();
        assert_eq!(zapisane, vec![p.clone()]);
        assert_eq!(a.journal.len(), przed);

        let brak = t.sciezka().join("brak");
        let zapisane = slady_po(&mut a, &u, &[(brak.clone(), OCZEKUJE.to_owned())]).unwrap();
        assert!(zapisane.is_empty());
        assert_eq!(a.journal.len(), przed);

        let zapisane = slady_po(&mut a, &u, &[]).unwrap();
        assert!(zapisane.is_empty());
    }

    #[test]
    fn dokoncz_slady_ustawia_sume_nowego_pliku() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        let p = t.sciezka().join("x").join("adbkey");
        plik(&p, "PO WPISIE");
        let p2 = t.sciezka().join("x").join("drugi");
        plik(&p2, "x");
        let brak = t.sciezka().join("x").join("nie-powstal");
        let suma = _sha(&p).unwrap();
        a.journal.push(wpis_journal(
            "2000-01-01T00:00:00+00:00",
            "plik",
            json!({"sciezka": tekst(&p), "sha256": OCZEKUJE}),
        ));
        a.journal.push(wpis_journal(
            "2000-01-01T00:00:00+00:00",
            "plik",
            json!({"sciezka": tekst(&brak), "sha256": OCZEKUJE}),
        ));
        a.journal.push(wpis_journal(
            "2099-01-01T00:00:00+00:00",
            "plik",
            json!({"sciezka": tekst(&p2), "sha256": OCZEKUJE}),
        ));
        a.journal.push(wpis_journal(
            "2000-01-01T00:00:00+00:00",
            "plik",
            json!({"sciezka": tekst(&p), "sha256": "inna"}),
        ));
        dokoncz_slady(&mut a, &u).unwrap();
        let pliki: Vec<&Value> = a.journal.iter().filter(|w| w["rodzaj"] == json!("plik")).collect();
        assert!(
            pliki
                .iter()
                .any(|w| { w["szczegoly"]["sciezka"] == json!(tekst(&p)) && w["szczegoly"]["sha256"] == json!(suma) })
        );
        assert!(!pliki.iter().any(|w| w["szczegoly"]["sha256"] == json!(OCZEKUJE)));
        assert!(
            pliki
                .iter()
                .any(|w| w["szczegoly"]["sciezka"] == json!(tekst(&p)) && w["szczegoly"]["sha256"] == json!("inna"))
        );
        assert!(!pliki.iter().any(|w| w["szczegoly"]["sciezka"] == json!(tekst(&p2))));
    }

    #[test]
    fn env_adb_plik_logu_i_katalogi() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        let log = plik_logu_adb(&mut a, &u).unwrap();
        let log_tekst = tekst(&log);
        let dom_tekst = tekst(&zlacz(&u.stan, "adb-dom"));
        assert_eq!(log, zlacz(&u.logi, "adb.log"));
        a.gotowe
            .insert(PLATFORM_TOOLS.to_owned(), json!({"env": {"ADB_MDNS": "0", "X": "Y"}}));
        let klucz = t.sciezka().join("dom").join(".android").join("adbkey");
        plik(&klucz, "k");
        a.klucz = Some(klucz.clone());
        a.env_os = vec![
            ("ADB_VENDOR_KEYS".to_owned(), "inny".to_owned()),
            ("X".to_owned(), "stare".to_owned()),
            ("PATH".to_owned(), "/bin".to_owned()),
        ];
        let env = env_adb(&mut a, &u, None).unwrap();
        let mapa: HashMap<&str, &str> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(mapa.get("ADB_MDNS").copied(), Some("0"));
        assert_eq!(mapa.get("X").copied(), Some("Y"));
        assert_eq!(mapa.get("ANDROID_ADB_LOG_PATH").copied(), Some(log_tekst.as_str()));
        assert_eq!(
            mapa.get("HOME").copied(),
            if WINDOWS { None } else { Some(dom_tekst.as_str()) }
        );
        let vendor = format!("inny{PATHSEP}{}", tekst(&klucz));
        assert_eq!(mapa.get("ADB_VENDOR_KEYS").copied(), Some(vendor.as_str()));

        a.gotowe.remove(PLATFORM_TOOLS);
        let baza = vec![
            ("ADB_MDNS".to_owned(), "1".to_owned()),
            ("ADB_VENDOR_KEYS".to_owned(), String::new()),
        ];
        let env = env_adb(&mut a, &u, Some(&baza)).unwrap();
        let mapa: HashMap<&str, &str> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(mapa.get("ADB_MDNS").copied(), Some("1"));
        let klucz_tekst = tekst(&klucz);
        assert_eq!(mapa.get("ADB_VENDOR_KEYS").copied(), Some(klucz_tekst.as_str()));

        let _ = fs::remove_dir_all(&u.logi);
        let dom = zlacz(&u.stan, "adb-dom");
        let _ = fs::remove_dir_all(&dom);
        _katalogi_adb(&u).unwrap();
        assert!(u.logi.is_dir());
        if !WINDOWS {
            assert!(dom.is_dir());
        }
    }

    #[test]
    fn uruchom_adb_bledy_i_wyjscie() {
        let mut bez = || -> io::Result<()> { Ok(()) };
        let (kod, wyjscie) = uruchom_adb("jarvo-nie-ma-takiego-programu-xyz", &[], &[], 1.0, &mut bez).unwrap();
        assert_eq!(kod, 127);
        assert!(wyjscie.starts_with("nie uruchomię "));
        #[cfg(unix)]
        assert_eq!(
            wyjscie,
            format!(
                "nie uruchomię jarvo-nie-ma-takiego-programu-xyz: {}",
                system::opis_bledu(libc::ENOENT)
            )
        );
        let blad = uruchom_adb("a\0b", &[], &[], 1.0, &mut bez).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        assert_eq!(blad.to_string(), "embedded null byte");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let t = Katalog::nowy();
            let skrypt = t.sciezka().join("adb");
            plik(&skrypt, "#!/bin/sh\nprintf 'A\\r\\nB\\n'\n");
            fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
            let (kod, wyjscie) = uruchom_adb(&tekst(&skrypt), &[], &[], 5.0, &mut bez).unwrap();
            assert_eq!(kod, 0);
            assert_eq!(wyjscie, "A\nB");
            let srodowisko = vec![("X".to_owned(), "żółć".to_owned())];
            plik(&skrypt, "#!/bin/sh\nprintf '%s' \"$X\"\n");
            let (kod, wyjscie) = uruchom_adb(&tekst(&skrypt), &[], &srodowisko, 5.0, &mut bez).unwrap();
            assert_eq!(kod, 0);
            assert_eq!(wyjscie, "żółć");
            plik(&skrypt, "#!/bin/sh\nprintf 'x'\nexec sleep 5\n");
            let (kod, _) = uruchom_adb(&tekst(&skrypt), &[], &[], 0.05, &mut bez).unwrap();
            assert_eq!(kod, 124);
            plik(&skrypt, "#!/bin/sh\nexec sleep 5\n");
            let mut przerwanie = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
            let blad = uruchom_adb(&tekst(&skrypt), &[], &[], 5.0, &mut przerwanie).unwrap_err();
            assert_eq!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::Interrupted)
            );
        }
    }

    #[test]
    fn wersja_adb_czyta_wersje() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        odpowiedz(
            &mut a,
            0,
            "Android Debug Bridge version 1.0.41\nVersion 37.0.1-15733141\nInstalled as adb",
        );
        assert_eq!(
            wersja_adb(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap(),
            Some("37.0.1".to_owned())
        );
        assert_eq!(a.wywolania_adb[0].1, vec!["version".to_owned()]);
        assert_eq!(a.wywolania_adb[0].2, 20.0);
        odpowiedz(&mut a, 0, "nic");
        assert_eq!(
            wersja_adb(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap(),
            Some("?".to_owned())
        );
        odpowiedz(&mut a, 1, "Version 37");
        assert_eq!(wersja_adb(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap(), None);
    }

    #[test]
    fn urzadzenia_i_opis() {
        let lista = urzadzenia(URZADZENIA);
        assert_eq!(lista.len(), 4);
        let d: HashMap<String, Value> = lista.iter().map(|x| (napis(x, "serial"), x.clone())).collect();
        assert_eq!(
            d["R58M123ABC"],
            json!({"serial": "R58M123ABC", "stan": "device", "model": "SM A515F", "usb": true, "transport": "3"})
        );
        assert_eq!(d["emulator-5554"]["stan"], json!("device"));
        assert_eq!(d["emulator-5554"]["usb"], json!(false));
        assert_eq!(d["192.168.1.20:37123"]["stan"], json!("unauthorized"));
        assert_eq!(d["0123456789ABCDEF"]["stan"], json!("no permissions"));
        assert_eq!(d["0123456789ABCDEF"]["usb"], json!(true));
        assert!(urzadzenia("* daemon not running; starting now at tcp:5037\nList of devices attached\n\n").is_empty());
        let opis = _opis_urzadzenia(&d["192.168.1.20:37123"]).unwrap();
        assert!(opis.contains("Wi-Fi") && opis.contains("zgodę"));
        assert_eq!(
            _opis_urzadzenia(&d["R58M123ABC"]).unwrap(),
            "SM A515F (R58M123ABC, USB): gotowy"
        );
        assert_eq!(
            _opis_urzadzenia(&json!({"serial": "emulator-5554", "stan": "offline", "model": null})).unwrap(),
            "urządzenie (emulator-5554, emulator): nie odpowiada"
        );
    }

    #[test]
    fn lista_urzadzen_blad_i_wynik() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        odpowiedz(&mut a, 0, "List of devices attached\nR58 device\n");
        let (lista, blad) = lista_urzadzen(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap();
        assert_eq!(lista.len(), 1);
        assert_eq!(blad, None);
        let dlugie = format!("{}KONIEC", "a".repeat(400));
        odpowiedz(&mut a, 1, &dlugie);
        let (lista, blad) = lista_urzadzen(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap();
        assert!(lista.is_empty());
        let blad = blad.unwrap();
        assert_eq!(blad.chars().count(), 300);
        assert!(blad.ends_with("KONIEC"));
        odpowiedz(&mut a, 1, "");
        let (_, blad) = lista_urzadzen(&mut a, "/x/adb", &[], &mut || Ok(())).unwrap();
        assert_eq!(blad.as_deref(), Some("adb devices: kod 1"));
    }

    #[test]
    fn wybor_urzadzenia() {
        let lista = urzadzenia(URZADZENIA);
        assert_eq!(
            wybierz(&lista, Some("192.168.1.20:37123"), None).unwrap().0,
            Some("192.168.1.20:37123".to_owned())
        );
        assert_eq!(wybierz(&lista, Some("nie-ma"), None).unwrap().0, None);
        let (serial, powod) = wybierz(&lista, None, None).unwrap();
        assert_eq!(serial, None);
        assert!(powod.contains("--urzadzenie"));
        assert_eq!(
            wybierz(&lista, None, Some("emulator-5554")).unwrap(),
            (Some("emulator-5554".to_owned()), "wybrane wcześniej".to_owned())
        );
        let jeden: Vec<Value> = lista
            .iter()
            .filter(|x| napis(x, "serial") != "emulator-5554")
            .cloned()
            .collect();
        assert_eq!(
            wybierz(&jeden, None, None).unwrap(),
            (Some("R58M123ABC".to_owned()), "jedyne gotowe".to_owned())
        );
        assert_eq_none(wybierz(&[], None, None).unwrap());
    }

    fn assert_eq_none(wynik: (Option<String>, String)) {
        assert_eq!(wynik.0, None);
        assert_eq!(wynik.1, "brak gotowego urządzenia");
    }

    #[test]
    fn walidacja_adresu_i_kodu_jak_python() {
        assert!(kod_poprawny("123456"));
        assert!(kod_poprawny("123456\n"));
        assert!(!kod_poprawny("12345"));
        assert!(!kod_poprawny("1234567"));
        assert!(!kod_poprawny("12345\n\n"));
        assert!(kod_poprawny("١٢٣٤٥٦"));
        assert!(kod_poprawny("１２３４５６"));
        assert!(kod_poprawny("𝟙𝟚𝟛𝟜𝟝𝟞"));
        assert!(!kod_poprawny("²³⁴⁵⁶⁷"));
        assert!(!kod_poprawny("١٢٣٤٥"));
        assert!(!kod_poprawny("١٢٣٤٥٦٧"));

        assert!(adres_poprawny("192.168.1.20:37123"));
        assert!(adres_poprawny("192.168.1.20:١٢٣٤٥"));
        assert!(adres_poprawny("192.168.1.20:１２３"));
        assert!(adres_poprawny("[::1]:5555"));
        assert!(adres_poprawny("[fe80::1%eth0]:٥٥٥٥"));
        assert!(adres_poprawny("host:1\n"));
        assert!(!adres_poprawny("host:"));
        assert!(!adres_poprawny("host:123456"));
        assert!(!adres_poprawny("host:²"));
        assert!(!adres_poprawny("[::1]5555"));
        assert!(!adres_poprawny("[::1]:12345\n\n"));
        assert!(!adres_poprawny("host:١٢٣٤٥٦"));
    }

    #[test]
    fn android_wersja_i_urzadzenie_floty() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        odpowiedz(&mut a, 0, "14\n");
        assert_eq!(
            _android_wersja(&mut a, "/x/adb", "R58", &[], &mut || Ok(())).unwrap(),
            Some("14".to_owned())
        );
        assert_eq!(
            a.wywolania_adb[0].1,
            vec![
                "-s".to_owned(),
                "R58".to_owned(),
                "shell".to_owned(),
                "getprop".to_owned(),
                "ro.build.version.release".to_owned()
            ]
        );
        odpowiedz(&mut a, 1, "14");
        assert_eq!(
            _android_wersja(&mut a, "/x/adb", "R58", &[], &mut || Ok(())).unwrap(),
            None
        );
        odpowiedz(&mut a, 0, "  \n");
        assert_eq!(
            _android_wersja(&mut a, "/x/adb", "R58", &[], &mut || Ok(())).unwrap(),
            None
        );

        let u = a.u.clone();
        assert!(_urzadzenie_floty(&mut a, &u).unwrap().is_none());
        a.urzadzenie = Some(AtrapaUrzadzenie::default());
        assert!(_urzadzenie_floty(&mut a, &u).unwrap().is_some());
    }

    #[test]
    fn zalegle_przywrocenia_i_przywracanie() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        plik(
            &zlacz(&u.stan, PRZYWROCENIA),
            &json!({
                "R58": [
                    {"ustawienie": "font_scale", "wartosc": "1.15"},
                    {"ustawienie": "nieznane", "wartosc": "1"},
                    "nie-dict"
                ],
                "B": [{"ustawienie": "noc", "wartosc": "auto"}],
                "C": [1, 2]
            })
            .to_string(),
        );
        let mut ur = AtrapaUrzadzenie::default();
        ur.znane.insert("font_scale".to_owned());
        ur.znane.insert("noc".to_owned());
        ur.opisy
            .insert("font_scale".to_owned(), "rozmiar czcionki (było: 1.15)".to_owned());
        ur.opisy.insert("noc".to_owned(), "tryb ciemny (było: auto)".to_owned());
        a.urzadzenie = Some(ur.clone());
        let zalegle = zalegle_przywrocenia(&mut a, &u).unwrap();
        assert_eq!(
            zalegle,
            vec![
                ("R58".to_owned(), vec!["rozmiar czcionki (było: 1.15)".to_owned()]),
                ("B".to_owned(), vec!["tryb ciemny (było: auto)".to_owned()]),
            ]
        );
        let mut ur2 = ur.clone();
        ur2.przywrocone = vec!["rozmiar czcionki (było: 1.15)".to_owned()];
        ur2.nie = vec!["tryb ciemny (było: auto)".to_owned()];
        a.urzadzenie = Some(ur2);
        plik(
            &zlacz(&u.stan, PRZYWROCENIA),
            &json!({"R58": [{"ustawienie": "font_scale", "wartosc": "1.15"}]}).to_string(),
        );
        let widoczne_r58: HashSet<String> = HashSet::from(["R58".to_owned()]);
        let zostaly = przywroc_zalegle(&mut a, &u, Path::new("/x/adb"), &[], Some(&widoczne_r58)).unwrap();
        assert_eq!(zostaly, vec!["tryb ciemny (było: auto)".to_owned()]);
        assert!(a.stdout.contains("Przywróciłem ustawienia R58"));
        assert!(a.stderr.contains("Na telefonie zostały ustawienia"));
        let (ile_wywolan, pierwszy_serial, pierwszy_program) = {
            let wywolania = a.urzadzenie.as_ref().unwrap().wywolania.borrow();
            (
                wywolania.len(),
                wywolania[0].serial.clone(),
                wywolania[0].program.clone(),
            )
        };
        assert_eq!(ile_wywolan, 1);
        assert_eq!(pierwszy_serial, "R58");
        assert_eq!(pierwszy_program, "/x/adb");
        let widoczne_b: HashSet<String> = HashSet::from(["B".to_owned()]);
        let zostaly = przywroc_zalegle(&mut a, &u, Path::new("/x/adb"), &[], Some(&widoczne_b)).unwrap();
        assert_eq!(zostaly, vec!["rozmiar czcionki (było: 1.15)".to_owned()]);
        plik(
            &zlacz(&u.stan, PRZYWROCENIA),
            &json!({
                "R58": [{"ustawienie": "font_scale", "wartosc": "1.15"}],
                "B": [{"ustawienie": "noc", "wartosc": "auto"}]
            })
            .to_string(),
        );
        a.urzadzenie = None;
        let zostaly = przywroc_zalegle(&mut a, &u, Path::new("/x/adb"), &[], None).unwrap();
        assert_eq!(zostaly.len(), 2);
        let _ = fs::remove_file(zlacz(&u.stan, PRZYWROCENIA));
        assert!(zalegle_przywrocenia(&mut a, &u).unwrap().is_empty());
        assert!(
            przywroc_zalegle(&mut a, &u, Path::new("/x/adb"), &[], None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn odmowa_floty_i_tekst_licencji() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        assert_eq!(_odmowa_floty(&mut a, &u, "Telefon testowy włącza").unwrap(), None);
        a.env_os = klucz_tekst("HERMES_KANBAN_TASK");
        assert_eq!(_odmowa_floty(&mut a, &u, "Telefon testowy włącza").unwrap(), Some(1));
        assert!(a.stderr.contains("tylko właściciel"));
        assert!(a.stderr.contains("HERMES_KANBAN_TASK"));
        a.stderr.clear();
        a.env_os = vec![("HERMES_HOME".to_owned(), tekst(&u.dane))];
        assert_eq!(_odmowa_floty(&mut a, &u, "x").unwrap(), Some(1));
        assert!(a.stderr.contains("HERMES_HOME"));

        a.rozmiary.insert(PLATFORM_TOOLS.to_owned(), Some(8.4));
        let tekst_l = tekst_licencji(&mut a, Some(Path::new("/app")), None).unwrap();
        assert!(tekst_l.contains("8.4 MB"));
        assert!(tekst_l.contains(LICENCJA_URL));
        a.rozmiary.insert(PLATFORM_TOOLS.to_owned(), Some(0.0));
        assert!(
            tekst_licencji(&mut a, Some(Path::new("/app")), None)
                .unwrap()
                .contains("ok. 8 MB")
        );
        a.rozmiary.insert(PLATFORM_TOOLS.to_owned(), None);
        assert!(tekst_licencji(&mut a, None, None).unwrap().contains("ok. 8 MB"));
        a.rozmiary.insert(PLATFORM_TOOLS.to_owned(), Some(9.0));
        let tekst_l = tekst_licencji(&mut a, None, Some(&u)).unwrap();
        assert!(tekst_l.contains("9.0 MB"));
    }

    #[test]
    fn zgoda_na_licencje_scenariusze() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        a.podane_do_wyjscia = true;
        let u = a.u.clone();
        a.terminal_wejscie = false;
        assert!(!zgoda_na_licencje(&mut a, &u, false).unwrap());
        assert!(a.wyjscie.contains("Bez terminala"));
        assert!(!a.wyjscie.contains("[t/N]"));
        assert!(stan_androida(&u).get("licencja_sdk").is_none());

        a.wyjscie.clear();
        a.terminal_wejscie = true;
        a.wejscie.push_back("nie\n".to_owned());
        assert!(!zgoda_na_licencje(&mut a, &u, false).unwrap());
        assert!(a.wyjscie.contains("Akceptujesz"));
        assert!(a.wyjscie.contains("Bez akceptacji"));

        a.wyjscie.clear();
        a.wejscie.push_back("t\n".to_owned());
        assert!(zgoda_na_licencje(&mut a, &u, false).unwrap());
        let st = stan_androida(&u);
        assert_eq!(st["licencja_sdk"]["adres"], json!(LICENCJA_URL));
        assert!(st["licencja_sdk"]["zaakceptowano"].is_string());
        let _ = fs::remove_file(zlacz(&u.stan, STAN));

        let mut b = atrapa(&t);
        b.podane_do_wyjscia = true;
        b.terminal_wejscie = false;
        let u2 = b.u.clone();
        assert!(zgoda_na_licencje(&mut b, &u2, true).unwrap());
        assert!(stan_androida(&u2).get("licencja_sdk").is_some());
        let _ = fs::remove_file(zlacz(&u2.stan, STAN));

        let mut c = atrapa(&t);
        c.podane_do_wyjscia = true;
        let u3 = c.u.clone();
        c.env_os = klucz_tekst_vec("HERMES_CRON_SESSION");
        assert!(!zgoda_na_licencje(&mut c, &u3, true).unwrap());
        assert!(c.wyjscie.contains("Licencję Android SDK akceptuje tylko właściciel"));
        assert!(c.wyjscie.contains("HERMES_CRON_SESSION"));
        assert!(stan_androida(&u3).get("licencja_sdk").is_none());
    }

    fn klucz_tekst_vec(k: &str) -> Vec<(String, String)> {
        vec![(k.to_owned(), "1".to_owned())]
    }

    #[test]
    fn bez_instalacji_i_zapewnij_adb() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        assert_eq!(_bez_instalacji(&mut a, &u).unwrap(), 1);
        assert!(a.stderr.contains("nie jest zainstalowane natywnie"));

        a.stderr.clear();
        a.adb = Some(PathBuf::from("/x/adb"));
        assert_eq!(_zapewnij_adb(&mut a, &u, false).unwrap(), Some(PathBuf::from("/x/adb")));

        let mut b = atrapa(&t);
        b.platforma = "linux-arm64".to_owned();
        let ub = b.u.clone();
        assert_eq!(_zapewnij_adb(&mut b, &ub, true).unwrap(), None);
        assert!(b.stderr.contains("apt install adb"));

        let mut c = atrapa(&t);
        c.platforma = "windows-x64".to_owned();
        let uc = c.u.clone();
        c.terminal_wejscie = false;
        assert_eq!(_zapewnij_adb(&mut c, &uc, false).unwrap(), None);
        assert!(c.narzedzie_wywolania.is_empty());
        assert!(c.stdout.contains("licencji"));

        let mut d = atrapa(&t);
        d.platforma = "windows-x64".to_owned();
        let ud = d.u.clone();
        d.narzedzie_wynik = Some(Err("boom".to_owned()));
        assert_eq!(_zapewnij_adb(&mut d, &ud, true).unwrap(), None);
        assert!(d.stderr.contains("BŁĄD: boom"));

        let mut e = atrapa(&t);
        e.platforma = "windows-x64".to_owned();
        let ue = e.u.clone();
        e.narzedzie_wynik = Some(Ok(json!({"wersja": "37"})));
        e.adb_po_narzedziu = Some(PathBuf::from("/x/adb"));
        assert_eq!(_zapewnij_adb(&mut e, &ue, true).unwrap(), Some(PathBuf::from("/x/adb")));
        assert_eq!(e.narzedzie_wywolania, vec![PLATFORM_TOOLS.to_owned()]);
    }

    fn on_sukces(a: &mut Atrapa, urzadzenia_tekst: &str, android: &str) {
        a.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(a, 0, "Version 37.0.1-15733141");
        odpowiedz(a, 0, "* daemon started successfully");
        odpowiedz(a, 0, urzadzenia_tekst);
        odpowiedz(a, 0, android);
    }

    #[test]
    fn polecenie_on_walidacja_i_odmowy() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.natywnie = false;
        assert_eq!(polecenie_on(&mut a, &u, &ArgOn::default(), &mut || Ok(())).unwrap(), 1);
        assert!(a.stderr.contains("nie jest zainstalowane natywnie"));

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        b.env_os = klucz_tekst("HERMES_KANBAN_TASK");
        assert_eq!(polecenie_on(&mut b, &ub, &ArgOn::default(), &mut || Ok(())).unwrap(), 1);
        assert!(b.stderr.contains("tylko właściciel"));

        let mut c = atrapa(&t);
        let uc = c.u.clone();
        let arg = ArgOn {
            wifi: Some("192.168.1.20;calc".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 2);
        assert!(c.stderr.contains("--wifi"));
        assert!(c.stderr.contains("ADRES:PORT"));
        c.stderr.clear();
        let arg = ArgOn {
            paruj: Some("zly".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 2);
        c.stderr.clear();
        let arg = ArgOn {
            urzadzenie: Some("zle;urzadzenie".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 2);
        assert!(c.stderr.contains("adb devices"));
        c.stderr.clear();
        let arg = ArgOn {
            telefon_testowy: true,
            telefon_prywatny: true,
            ..ArgOn::default()
        };
        assert_eq_2(
            polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(),
            &c.stderr,
            "naraz",
        );

        let mut d = atrapa(&t);
        let ud = d.u.clone();
        d.platforma = "windows-x64".to_owned();
        d.terminal_wejscie = false;
        assert_eq!(polecenie_on(&mut d, &ud, &ArgOn::default(), &mut || Ok(())).unwrap(), 1);
        assert!(d.stdout.contains("licencji"));
    }

    fn assert_eq_2(kod: i32, stderr: &str, fragment: &str) {
        assert_eq!(kod, 2);
        assert!(stderr.contains(fragment));
    }

    #[test]
    fn polecenie_on_wybiera_urzadzenie_i_testowy() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        on_sukces(&mut a, URZADZENIA, "14\n");
        assert_eq!(polecenie_on(&mut a, &u, &ArgOn::default(), &mut || Ok(())).unwrap(), 0);
        let st = stan_androida(&u);
        assert_eq!(st["wlaczony"], json!(true));
        assert_eq!(st["serial"], json!(null));
        assert_eq!(st["telefon_testowy"], json!([]));
        assert!(a.stdout.contains("--urzadzenie"));
        assert!(a.stdout.contains("Zawsze zezwalaj"));
        assert!(a.stdout.contains("udev"));
        assert!(a.stdout.contains("scrcpy"));
        assert_eq!(a.wywolania_adb[0].1, vec!["version".to_owned()]);
        assert_eq!(a.wywolania_adb[1].1, vec!["start-server".to_owned()]);
        assert_eq!(a.wywolania_adb[2].1, vec!["devices".to_owned(), "-l".to_owned()]);
        assert_eq!(a.wywolania_adb[0].2, 20.0);
        assert_eq!(a.wywolania_adb[1].2, CZAS_ADB);

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        let jeden = "List of devices attached\nR58M123ABC  device usb:1-1 model:SM_A515F\n";
        on_sukces(&mut b, jeden, "14\n");
        let arg = ArgOn {
            telefon_testowy: true,
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut b, &ub, &arg, &mut || Ok(())).unwrap(), 0);
        let st = stan_androida(&ub);
        assert_eq!(st["serial"], json!("R58M123ABC"));
        assert_eq!(st["telefon_testowy"], json!(["R58M123ABC"]));
        assert!(b.stdout.contains("wolno czyścić dane"));
        assert!(b.stdout.contains("Android 14"));

        odpowiedz(&mut b, 0, "Version 37.0.1-1");
        odpowiedz(&mut b, 0, "");
        odpowiedz(&mut b, 0, jeden);
        odpowiedz(&mut b, 0, "14\n");
        assert_eq!(polecenie_on(&mut b, &ub, &ArgOn::default(), &mut || Ok(())).unwrap(), 0);
        assert_eq!(stan_androida(&ub)["telefon_testowy"], json!(["R58M123ABC"]));

        odpowiedz(&mut b, 0, "Version 37.0.1-1");
        odpowiedz(&mut b, 0, "");
        odpowiedz(&mut b, 0, jeden);
        odpowiedz(&mut b, 0, "14\n");
        let arg = ArgOn {
            telefon_prywatny: true,
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut b, &ub, &arg, &mut || Ok(())).unwrap(), 0);
        assert_eq!(stan_androida(&ub)["telefon_testowy"], json!([]));

        let mut c = atrapa(&t);
        let uc = c.u.clone();
        on_sukces(&mut c, URZADZENIA, "14\n");
        let arg = ArgOn {
            urzadzenie: Some("emulator-5554".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 0);
        assert_eq!(stan_androida(&uc)["serial"], json!("emulator-5554"));

        let mut d = atrapa(&t);
        let ud = d.u.clone();
        on_sukces(&mut d, URZADZENIA, "14\n");
        let arg = ArgOn {
            urzadzenie: Some("nie-ma-go".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut d, &ud, &arg, &mut || Ok(())).unwrap(), 1);
        assert!(d.stderr.contains("adb nie widzi urządzenia nie-ma-go"));
        assert!(d.stderr.contains("Urządzenia:"));

        let mut e = atrapa(&t);
        let ue = e.u.clone();
        let _ = fs::remove_file(zlacz(&ue.stan, STAN));
        on_sukces(&mut e, URZADZENIA, "14\n");
        let arg = ArgOn {
            telefon_testowy: true,
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut e, &ue, &arg, &mut || Ok(())).unwrap(), 2);
        assert!(e.stderr.contains("--telefon-testowy"));
    }

    #[test]
    fn polecenie_on_parowanie_i_wifi() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        on_sukces(&mut a, "List of devices attached\n", "14\n");
        let arg = ArgOn {
            paruj: Some("192.168.1.20:41234".to_owned()),
            kod: Some("12".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut a, &u, &arg, &mut || Ok(())).unwrap(), 2);
        assert!(a.stderr.contains("--kod: 6 cyfr"));

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        b.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut b, 0, "Version 37.0.1-1");
        odpowiedz(&mut b, 0, "");
        odpowiedz(&mut b, 0, "Successfully paired to 192.168.1.20:41234 [guid=adb-XYZ]");
        odpowiedz(&mut b, 0, "connected to 192.168.1.20:37123");
        odpowiedz(
            &mut b,
            0,
            "List of devices attached\n192.168.1.20:37123 device model:Pixel_8\n",
        );
        odpowiedz(&mut b, 0, "14\n");
        let arg = ArgOn {
            paruj: Some("192.168.1.20:41234".to_owned()),
            kod: Some("123456".to_owned()),
            wifi: Some("192.168.1.20:37123".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut b, &ub, &arg, &mut || Ok(())).unwrap(), 0);
        let st = stan_androida(&ub);
        assert_eq!(st["wifi"], json!("192.168.1.20:37123"));
        assert_eq!(st["serial"], json!("192.168.1.20:37123"));
        assert!(b.stdout.contains("Sparowano z 192.168.1.20:41234"));
        let wywolania: Vec<Vec<String>> = b.wywolania_adb.iter().map(|(_, argv, _)| argv.clone()).collect();
        assert!(wywolania.contains(&vec![
            "pair".to_owned(),
            "192.168.1.20:41234".to_owned(),
            "123456".to_owned()
        ]));
        assert!(wywolania.contains(&vec!["connect".to_owned(), "192.168.1.20:37123".to_owned()]));

        let mut c = atrapa(&t);
        let uc = c.u.clone();
        c.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut c, 0, "Version 37.0.1-1");
        odpowiedz(&mut c, 0, "");
        odpowiedz(&mut c, 0, "Failed: Wrong password");
        let arg = ArgOn {
            paruj: Some("192.168.1.20:41234".to_owned()),
            kod: Some("111111".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 1);
        assert!(c.stderr.contains("parowanie z 192.168.1.20:41234"));

        let mut d = atrapa(&t);
        let ud = d.u.clone();
        on_sukces(&mut d, "List of devices attached\n", "14\n");
        let arg = ArgOn {
            wifi: Some("192.168.1.20:37123".to_owned()),
            ..ArgOn::default()
        };
        assert_eq!(polecenie_on(&mut d, &ud, &arg, &mut || Ok(())).unwrap(), 1);
        assert!(d.stderr.contains("BŁĄD: adb connect"));

        let mut e = atrapa(&t);
        let ue = e.u.clone();
        e.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut e, 0, "Version 37.0.1-1");
        odpowiedz(&mut e, 1, "zly serwer");
        assert_eq!(polecenie_on(&mut e, &ue, &ArgOn::default(), &mut || Ok(())).unwrap(), 1);
        assert!(e.stderr.contains("serwer adb nie wstał"));
    }

    #[test]
    fn polecenie_off_rozlacza_i_zatrzymuje() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.natywnie = false;
        assert_eq!(
            polecenie_off(&mut a, &u, &ArgOff::default(), &mut || Ok(())).unwrap(),
            1
        );

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        zapisz_stan(
            &ub,
            &json!({"wlaczony": true, "serial": "192.168.1.20:37123", "wifi": "192.168.1.20:37123"}),
        )
        .unwrap();
        b.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut b, 0, "");
        odpowiedz(&mut b, 0, "");
        odpowiedz(&mut b, 0, "");
        assert_eq!(
            polecenie_off(&mut b, &ub, &ArgOff::default(), &mut || Ok(())).unwrap(),
            0
        );
        let argv: Vec<Vec<String>> = b.wywolania_adb.iter().map(|(_, v, _)| v.clone()).collect();
        assert_eq!(argv[0], vec!["start-server".to_owned()]);
        assert_eq!(argv[1], vec!["disconnect".to_owned(), "192.168.1.20:37123".to_owned()]);
        assert_eq!(argv[2], vec!["kill-server".to_owned()]);
        assert_eq!(stan_androida(&ub)["wlaczony"], json!(false));

        let mut c = atrapa(&t);
        let uc = c.u.clone();
        zapisz_stan(&uc, &json!({"wlaczony": true, "wifi": "192.168.1.20:37123"})).unwrap();
        c.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut c, 0, "");
        odpowiedz(&mut c, 0, "");
        odpowiedz(&mut c, 0, "");
        let arg = ArgOff { zostaw_adb: true };
        assert_eq!(polecenie_off(&mut c, &uc, &arg, &mut || Ok(())).unwrap(), 0);
        assert!(
            !c.wywolania_adb
                .iter()
                .any(|(_, v, _)| v == &vec!["kill-server".to_owned()])
        );

        let mut d = atrapa(&t);
        let ud = d.u.clone();
        zapisz_stan(&ud, &json!({"wlaczony": true})).unwrap();
        plik(
            &zlacz(&ud.stan, PRZYWROCENIA),
            &json!({"R58": [{"ustawienie": "font_scale", "wartosc": "1.15"}]}).to_string(),
        );
        let mut ur = AtrapaUrzadzenie::default();
        ur.znane.insert("font_scale".to_owned());
        ur.opisy.insert("font_scale".to_owned(), "rozmiar czcionki".to_owned());
        ur.nie = vec!["rozmiar czcionki (było: 1.15)".to_owned()];
        d.urzadzenie = Some(ur);
        d.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut d, 0, "");
        odpowiedz(&mut d, 0, "");
        assert_eq!(
            polecenie_off(&mut d, &ud, &ArgOff::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(d.stderr.contains("Na telefonie zostały"));
        assert_eq!(stan_androida(&ud)["wlaczony"], json!(false));
    }

    fn ekran_sukces(a: &mut Atrapa, urzadzenia_tekst: &str, wynik: WynikOkna) {
        a.adb = Some(PathBuf::from("/x/adb"));
        a.scrcpy = Some(PathBuf::from("/x/scrcpy/scrcpy"));
        odpowiedz(a, 0, urzadzenia_tekst);
        a.okno_wynik = Some(Ok(wynik));
    }

    #[test]
    fn polecenie_ekran_okno_i_bledy() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.natywnie = false;
        assert_eq!(
            polecenie_ekran(&mut a, &u, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        b.env_os = klucz_tekst("HERMES_KANBAN_TASK");
        assert_eq!(
            polecenie_ekran(&mut b, &ub, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(b.stderr.contains("Okno z ekranem telefonu otwiera tylko właściciel"));

        let mut c = atrapa(&t);
        let uc = c.u.clone();
        zapisz_stan(&uc, &json!({"wlaczony": false})).unwrap();
        assert_eq!(
            polecenie_ekran(&mut c, &uc, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(c.stderr.contains("Telefon testowy jest wyłączony"));

        let mut d = atrapa(&t);
        let ud = d.u.clone();
        zapisz_stan(&ud, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        d.adb = Some(PathBuf::from("/x/adb"));
        let arg = ArgEkran {
            urzadzenie: Some("zly;serial".to_owned()),
            ..ArgEkran::default()
        };
        assert_eq!(polecenie_ekran(&mut d, &ud, &arg, &mut || Ok(())).unwrap(), 2);
        assert!(d.stderr.contains("numer z `adb devices`"));

        let mut e = atrapa(&t);
        let ue = e.u.clone();
        zapisz_stan(&ue, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        e.adb = Some(PathBuf::from("/x/adb"));
        e.platforma = "linux-arm64".to_owned();
        assert_eq!(
            polecenie_ekran(&mut e, &ue, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(e.stderr.contains("scrcpy nie ma wydania na Linux arm64"));

        let mut f = atrapa(&t);
        let uf = f.u.clone();
        zapisz_stan(&uf, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        f.adb = Some(PathBuf::from("/x/adb"));
        f.platforma = "windows-x64".to_owned();
        f.terminal_wejscie = false;
        assert_eq!(
            polecenie_ekran(&mut f, &uf, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(f.stdout.contains("licencji"));

        let mut g = atrapa(&t);
        let ug = g.u.clone();
        zapisz_stan(&ug, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        g.adb = Some(PathBuf::from("/x/adb"));
        g.platforma = "windows-x64".to_owned();
        g.narzedzie_wynik = Some(Err("pobranie".to_owned()));
        let arg = ArgEkran {
            akceptuje_licencje: true,
            ..ArgEkran::default()
        };
        assert_eq!(polecenie_ekran(&mut g, &ug, &arg, &mut || Ok(())).unwrap(), 1);
        assert!(g.stderr.contains("BŁĄD: pobranie"));

        let mut h = atrapa(&t);
        let uh = h.u.clone();
        zapisz_stan(&uh, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        h.adb = Some(PathBuf::from("/x/adb"));
        h.platforma = "windows-x64".to_owned();
        h.narzedzie_wynik = Some(Ok(json!({})));
        let arg = ArgEkran {
            akceptuje_licencje: true,
            ..ArgEkran::default()
        };
        assert_eq!(polecenie_ekran(&mut h, &uh, &arg, &mut || Ok(())).unwrap(), 1);
        assert!(h.stderr.contains("nie ma programu scrcpy"));

        let mut i = atrapa(&t);
        let ui = i.u.clone();
        zapisz_stan(&ui, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        ekran_sukces(
            &mut i,
            "List of devices attached\nR58 device usb:1-1 model:SM_A515F\n",
            WynikOkna::Czeka,
        );
        let arg = ArgEkran {
            bez_dzwieku: true,
            rozmiar: Some("1024".to_owned()),
            ..ArgEkran::default()
        };
        assert_eq!(polecenie_ekran(&mut i, &ui, &arg, &mut || Ok(())).unwrap(), 0);
        assert_eq!(i.okno_wywolania.len(), 1);
        let (argv, kw) = &i.okno_wywolania[0];
        assert_eq!(argv[0].as_str(), "/x/scrcpy/scrcpy");
        assert_eq!(argv[1].as_str(), "-s");
        assert_eq!(argv[2].as_str(), "R58");
        assert!(argv.contains(&"--no-audio".to_owned()));
        assert_eq!(argv[argv.len() - 2].as_str(), "--max-size");
        assert_eq!(argv[argv.len() - 1].as_str(), "1024");
        assert_eq!(
            kw.env.iter().find(|(k, _)| k == "ADB").map(|(_, v)| v.as_str()),
            Some("/x/adb")
        );
        assert_eq!(
            kw.env.iter().find(|(k, _)| k == "ADB_MDNS").map(|(_, v)| v.as_str()),
            Some("0")
        );
        assert_eq!(kw.cwd, PathBuf::from("/x/scrcpy"));
        if WINDOWS {
            assert_eq!(kw.creationflags, Some(0x0800_0000 | 0x0000_0200));
        } else {
            assert!(kw.start_new_session);
        }
        let log = fs::read_to_string(&kw.log).unwrap();
        assert!(log.contains("\n=== "));
        assert!(log.contains("Jarvo: SM A515F"));
        assert!(i.stdout.contains("SM A515F"));

        let mut j = atrapa(&t);
        let uj = j.u.clone();
        zapisz_stan(&uj, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        ekran_sukces(
            &mut j,
            "List of devices attached\nR58 device model:SM_A515F\n",
            WynikOkna::Zakonczyl(3),
        );
        assert_eq!(
            polecenie_ekran(&mut j, &uj, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(j.stderr.contains("scrcpy zakończył się od razu (kod 3)"));
        assert!(j.stderr.contains("scrcpy.log"));

        let mut k = atrapa(&t);
        let uk = k.u.clone();
        zapisz_stan(&uk, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        k.adb = Some(PathBuf::from("/x/adb"));
        k.scrcpy = Some(PathBuf::from("/x/scrcpy/scrcpy"));
        odpowiedz(&mut k, 0, "List of devices attached\nR58 device\n");
        k.okno_wynik = Some(Err(BladOkna::OSError("brak".to_owned())));
        assert_eq!(
            polecenie_ekran(&mut k, &uk, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(k.stderr.contains("nie uruchomię scrcpy (brak)"));

        let mut l = atrapa(&t);
        let ul = l.u.clone();
        zapisz_stan(&ul, &json!({"wlaczony": true, "serial": null})).unwrap();
        ekran_sukces(&mut l, "List of devices attached\n", WynikOkna::Czeka);
        assert_eq!(
            polecenie_ekran(&mut l, &ul, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(l.stderr.contains("brak gotowego urządzenia"));
    }

    #[test]
    fn polecenie_ekran_pusty_blad_uzywa_powodu() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        zapisz_stan(&u, &json!({"wlaczony": true, "serial": null})).unwrap();
        a.adb = Some(PathBuf::from("/x/adb"));
        a.scrcpy = Some(PathBuf::from("/x/scrcpy/scrcpy"));
        a.lista_urzadzen_wynik = Some((Vec::new(), Some(String::new())));
        assert_eq!(
            polecenie_ekran(&mut a, &u, &ArgEkran::default(), &mut || Ok(())).unwrap(),
            1
        );
        assert!(a.stderr.contains("Nie pokażę ekranu: brak gotowego urządzenia."));
        assert!(!a.stderr.contains("Nie pokażę ekranu: ."));
    }

    #[test]
    fn polecenie_on_pusty_blad_nie_przerywa() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut a, 0, "Version 37.0.1-1");
        odpowiedz(&mut a, 0, "");
        a.lista_urzadzen_wynik = Some((Vec::new(), Some(String::new())));
        assert_eq!(
            polecenie_on(&mut a, &u, &ArgOn::default(), &mut || Ok(())).unwrap(),
            0
        );
        assert!(!a.stderr.contains("BŁĄD: adb devices"));
        assert_eq!(stan_androida(&u)["wlaczony"], json!(true));
    }

    #[test]
    fn opis_stanu_i_status() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.adb = Some(PathBuf::from("/x/adb"));
        a.scrcpy = Some(PathBuf::from("/x/scrcpy"));
        a.rozmiary.insert(PLATFORM_TOOLS.to_owned(), Some(8.4));
        a.rozmiary.insert(SCRCPY.to_owned(), Some(20.5));
        zapisz_stan(
            &u,
            &json!({
                "wlaczony": true,
                "serial": "R58",
                "wifi": "192.168.1.20:37123",
                "licencja_sdk": {"zaakceptowano": "2026-01-01T00:00:00", "adres": LICENCJA_URL},
                "telefon_testowy": ["R58"]
            }),
        )
        .unwrap();
        odpowiedz(&mut a, 0, "Version 37.0.1-15733141");
        odpowiedz(&mut a, 0, "List of devices attached\nR58 device model:SM_A515F\n");
        let stan = opis_stanu(&mut a, &u, &mut || Ok(())).unwrap();
        assert_eq!(stan["platforma"], json!("linux-x64"));
        assert_eq!(stan["adb"], json!("/x/adb"));
        assert_eq!(stan["adb_wersja"], json!("37.0.1"));
        assert_eq!(stan["licencja_sdk"], json!("2026-01-01T00:00:00"));
        assert_eq!(stan["wlaczony"], json!(true));
        assert_eq!(stan["serial"], json!("R58"));
        assert_eq!(stan["wifi"], json!("192.168.1.20:37123"));
        assert_eq!(stan["telefon_testowy"], json!(["R58"]));
        assert_eq!(stan["urzadzenia"].as_array().unwrap().len(), 1);
        assert_eq!(stan["blad_adb"], json!(null));
        assert_eq!(stan["scrcpy"], json!("/x/scrcpy"));
        assert_eq!(stan["pobranie_mb"]["platform-tools"], json!(8.4));
        assert_eq!(stan["pobranie_mb"]["scrcpy"], json!(20.5));
        assert_eq!(stan["podglad_hq"], json!("wyłączony natywnie (I24)"));
        assert_eq!(stan["wlaczano"], json!(true));
        assert_eq!(stan["zalegle_przywrocenia"], json!({}));

        let t2 = Katalog::nowy();
        let mut b = atrapa(&t2);
        let ub = b.u.clone();
        let stan = opis_stanu(&mut b, &ub, &mut || Ok(())).unwrap();
        assert_eq!(stan["adb"], json!(null));
        assert_eq!(stan["adb_wersja"], json!(null));
        assert_eq!(stan["urzadzenia"], json!(null));
        assert_eq!(stan["wlaczano"], json!(false));
        assert!(b.wywolania_adb.is_empty());

        assert_eq!(
            polecenie_status(&mut b, &ub, &ArgStatus { json: false }, &mut || Ok(())).unwrap(),
            0
        );
        assert!(b.stdout.contains("jeszcze nie włączony"));
        assert!(b.stdout.contains("nie zainstalowany"));
        assert!(b.stdout.contains("scrcpy"));
        b.stdout.clear();
        b.adb = Some(PathBuf::from("/x/adb"));
        b.scrcpy = Some(PathBuf::from("/x/scrcpy"));
        zapisz_stan(&ub, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        odpowiedz(&mut b, 0, "Version 37.0.1-1");
        odpowiedz(&mut b, 0, "List of devices attached\n");
        assert_eq!(
            polecenie_status(&mut b, &ub, &ArgStatus { json: true }, &mut || Ok(())).unwrap(),
            0
        );
        let s: Value = serde_json::from_str(&b.stdout).unwrap();
        assert_eq!(s["wlaczony"], json!(true));
        assert_eq!(s["urzadzenia"], json!([]));
        assert_eq!(s["adb_wersja"], json!("37.0.1"));
    }

    #[test]
    fn sprawdzenia_doctora() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        a.natywnie = false;
        assert!(sprawdzenia(&mut a, &u, &mut || Ok(())).unwrap().is_empty());

        let mut b = atrapa(&t);
        let ub = b.u.clone();
        b.platforma = "windows-x64".to_owned();
        let w = sprawdzenia_test(&mut b, &ub).unwrap();
        let mapa: HashMap<String, Value> = w.into_iter().map(|x| (napis(&x, "nazwa"), x)).collect();
        assert_eq!(mapa["telefon (adb)"]["stan"], json!("ok"));
        assert!(napis(&mapa["telefon (adb)"], "opis").contains("jarvo android on"));
        assert_eq!(mapa["ekran telefonu"]["stan"], json!("ok"));
        assert!(napis(&mapa["ekran telefonu"], "opis").contains("scrcpy"));

        zapisz_stan(&ub, &json!({"wlaczony": true})).unwrap();
        let w = sprawdzenia_test(&mut b, &ub).unwrap();
        let mapa: HashMap<String, Value> = w.into_iter().map(|x| (napis(&x, "nazwa"), x)).collect();
        assert_eq!(mapa["telefon (adb)"]["stan"], json!("uwaga"));
        assert!(napis(&mapa["telefon (adb)"], "opis").contains("brak adb"));

        let tc = Katalog::nowy();
        let mut c = atrapa(&tc);
        let uc = c.u.clone();
        c.platforma = "linux-arm64".to_owned();
        let w = sprawdzenia_test(&mut c, &uc).unwrap();
        assert!(
            w.iter()
                .any(|x| napis(x, "opis").contains("nie ma wydania na Linux arm64"))
        );

        let td = Katalog::nowy();
        let mut d = atrapa(&td);
        let ud = d.u.clone();
        d.adb = Some(PathBuf::from("/x/adb"));
        odpowiedz(&mut d, 0, "Version 37.0.1-15733141");
        let w = sprawdzenia_test(&mut d, &ud).unwrap();
        let mapa: HashMap<String, Value> = w.into_iter().map(|x| (napis(&x, "nazwa"), x)).collect();
        assert_eq!(mapa["telefon (adb)"]["stan"], json!("ok"));
        assert!(napis(&mapa["telefon (adb)"], "opis").contains("37.0.1"));
        assert_eq!(d.wywolania_adb.len(), 1);
        assert_eq!(d.wywolania_adb[0].1, vec!["version".to_owned()]);

        zapisz_stan(&ud, &json!({"wlaczony": true, "serial": "R58"})).unwrap();
        odpowiedz(&mut d, 0, "Version 37.0.1-15733141");
        let w = sprawdzenia_test(&mut d, &ud).unwrap();
        let mapa: HashMap<String, Value> = w.into_iter().map(|x| (napis(&x, "nazwa"), x)).collect();
        assert!(napis(&mapa["telefon (adb)"], "opis").contains(", urządzenie R58"));

        odpowiedz(&mut d, 1, "");
        let w = sprawdzenia_test(&mut d, &ud).unwrap();
        assert!(
            w.iter()
                .any(|x| napis(x, "stan") == "uwaga" && napis(x, "opis").contains("się nie uruchamia"))
        );

        plik(
            &zlacz(&ud.stan, PRZYWROCENIA),
            &json!({"R58": [{"ustawienie": "font_scale", "wartosc": "1.15"}]}).to_string(),
        );
        let mut ur = AtrapaUrzadzenie::default();
        ur.znane.insert("font_scale".to_owned());
        ur.opisy
            .insert("font_scale".to_owned(), "rozmiar czcionki (było: 1.15)".to_owned());
        d.urzadzenie = Some(ur);
        d.scrcpy = Some(PathBuf::from("/x/scrcpy"));
        odpowiedz(&mut d, 0, "Version 37.0.1-15733141");
        let w = sprawdzenia_test(&mut d, &ud).unwrap();
        let mapa: HashMap<String, Value> = w.into_iter().map(|x| (napis(&x, "nazwa"), x)).collect();
        assert_eq!(mapa["ustawienia telefonu"]["stan"], json!("uwaga"));
        assert!(napis(&mapa["ustawienia telefonu"], "opis").contains("rozmiar czcionki"));
        assert!(napis(&mapa["ustawienia telefonu"], "rada").contains("jarvo android off"));
        assert!(napis(&mapa["ekran telefonu"], "opis").contains("scrcpy w osobnym oknie"));
    }

    fn sprawdzenia_test(a: &mut Atrapa, u: &Uklad) -> Result<Vec<Value>, Blad> {
        sprawdzenia(a, u, &mut || Ok(()))
    }

    #[test]
    fn uruchom_okno_zwraca_wynik() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let kw = OknoKw {
            log: t.sciezka().join("scrcpy.log"),
            env: Vec::new(),
            cwd: t.sciezka().to_path_buf(),
            creationflags: None,
            start_new_session: true,
        };
        a.okno_wynik = Some(Ok(WynikOkna::Czeka));
        let argv = vec!["/x/scrcpy".to_owned()];
        assert_eq!(uruchom_okno(&mut a, &argv, &kw).unwrap(), WynikOkna::Czeka);
        assert_eq!(a.okno_wywolania.len(), 1);
        assert_eq!(a.okno_wywolania[0].0, argv);
    }
}
