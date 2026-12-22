//! Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: N12, U04, U05, E13, F08).
//!
//! Logika bez Pythona: adb z platform-tools, zgoda na licencję, stan w `<stan>/android.json`, ślady plików adb w
//! dzienniku zmian hosta, przywracanie ustawień telefonu przez `profiles/jarvo-mobile/scripts/urzadzenie.py`.
//! Wiązanie PyO3 jest w `rust/jarvo-py/src/android.rs`; sąsiedzi z Pythona idą przez `Sasiad` i `UrzadzenieFloty`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
#[cfg(windows)]
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering as KolejnoscAtomowa};
use std::time::{Instant, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Number, Value};

use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst, zlacz};
use jarvo_fundament::sciezki::{Uklad, WINDOWS};
use jarvo_fundament::skrot::plik_hex;
use jarvo_fundament::system;
use jarvo_fundament::{limit_czasu, proces, sen_z_przerwaniem, sprawdz_przerwanie};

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

static ADRES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(ADRES_WZOR).expect("wzór adresu"));
static SERIAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(SERIAL_WZOR).expect("wzór numeru"));
static KOD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(KOD_WZOR).expect("wzór kodu"));
static WERSJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^Version\s+(\S+)").expect("wzór wersji"));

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
    /// Bieżąca `lista_urzadzen(program, env)`.
    fn lista_urzadzen(
        &mut self,
        program: &str,
        env: &[(String, String)],
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Vec<Value>, Option<String>), Self::Blad>
    where
        Self: Sized,
    {
        crate::android::lista_urzadzen(self, program, env, przerwanie)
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

fn klucze_adb() -> Vec<String> {
    KLUCZE_ADB.iter().map(|s| (*s).to_owned()).collect()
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
    v.is_some_and(prawdziwa)
}

fn tekst_wartosci(v: Option<&Value>) -> String {
    tekst_pythona(v.unwrap_or(&Value::Null))
}

fn pole_wartosc<'a>(d: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match d {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole_napis(d: &Value, klucz: &str) -> Result<String, Blad> {
    match pole_wartosc(d, klucz)? {
        Value::String(s) => Ok(s.clone()),
        inne => Ok(tekst_pythona(inne)),
    }
}

fn ostatnie(tekst: &str, ile: usize) -> String {
    let liczba = tekst.chars().count();
    if liczba <= ile {
        return tekst.to_owned();
    }
    tekst.chars().skip(liczba - ile).collect()
}

fn dopasuj(re: &Regex, s: &str) -> bool {
    re.is_match(s.strip_suffix('\n').unwrap_or(s))
}

fn adres_poprawny(s: &str) -> bool {
    dopasuj(&ADRES_RE, s)
}

fn serial_poprawny(s: &str) -> bool {
    dopasuj(&SERIAL_RE, s)
}

fn kod_poprawny(s: &str) -> bool {
    dopasuj(&KOD_RE, s)
}

fn dni_cywilne(rok: i64, mies: i64, dzien: i64) -> Option<i64> {
    if !(1..=9999).contains(&rok) || !(1..=12).contains(&mies) {
        return None;
    }
    let dni_miesiaca = match mies {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0 => 29,
        _ => 28,
    };
    if !(1..=dni_miesiaca).contains(&dzien) {
        return None;
    }
    let y = rok - if mies <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = mies + if mies > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + dzien - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Czas z wpisu dziennika zmian hosta (`datetime.now().astimezone().isoformat(timespec="seconds")`).
fn czas_iso(s: &str) -> Option<f64> {
    if s.len() < 19 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ' | b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let liczba = |od: usize, do_: usize| -> Option<i64> { s.get(od..do_)?.parse().ok() };
    let rok = liczba(0, 4)?;
    let mies = liczba(5, 7)?;
    let dzien = liczba(8, 10)?;
    let godz = liczba(11, 13)?;
    let min = liczba(14, 16)?;
    let sek = liczba(17, 19)?;
    if godz > 23 || min > 59 || sek > 59 {
        return None;
    }
    let dni = dni_cywilne(rok, mies, dzien)?;
    let mut i = 19;
    let mut ulamek = 0.0;
    if matches!(b.get(i).copied(), Some(b'.' | b',')) {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let mut skala = 0.1;
        for z in b[start..i].iter().take(6) {
            ulamek += f64::from(*z - b'0') * skala;
            skala *= 0.1;
        }
    }
    let offset = if i == b.len() {
        0
    } else if b[i] == b'Z' {
        i += 1;
        0
    } else if matches!(b[i], b'+' | b'-') {
        let znak = if b[i] == b'+' { 1 } else { -1 };
        i += 1;
        if i + 2 > b.len() {
            return None;
        }
        let h: i64 = s.get(i..i + 2)?.parse().ok()?;
        i += 2;
        let mut m = 0;
        if b.get(i) == Some(&b':') {
            i += 1;
        }
        if i + 2 <= b.len() && b[i].is_ascii_digit() && b[i + 1].is_ascii_digit() {
            m = s.get(i..i + 2)?.parse().ok()?;
            i += 2;
        }
        if h > 23 || m > 59 {
            return None;
        }
        znak * (h * 3600 + m * 60)
    } else {
        return None;
    };
    if i != b.len() {
        return None;
    }
    let sekundy = dni.checked_mul(86_400)?.checked_add(godz * 3600 + min * 60 + sek)?;
    Some((sekundy - offset) as f64 + ulamek)
}

fn mtime(p: &Path) -> Result<f64, Blad> {
    let meta = fs::metadata(p).map_err(|e| Blad::systemu(e, p))?;
    let czas = meta.modified().map_err(|e| Blad::systemu(e, p))?;
    Ok(match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -(e.duration().as_secs_f64()),
    })
}

static LICZNIK_TYMCZASOWY: AtomicU64 = AtomicU64::new(0);

struct Tymczasowy {
    plik: Option<File>,
    sciezka: Option<PathBuf>,
}

impl Tymczasowy {
    fn nowy() -> Result<Self, Blad> {
        Self::w_katalogu(&std::env::temp_dir())
    }

    fn w_katalogu(katalog: &Path) -> Result<Self, Blad> {
        for _ in 0..100 {
            let numer = LICZNIK_TYMCZASOWY.fetch_add(1, KolejnoscAtomowa::Relaxed);
            let nazwa = format!("jarvo-adb-{}-{numer}.tmp", std::process::id());
            let sciezka = katalog.join(nazwa);
            let mut opcje = OpenOptions::new();
            opcje.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opcje.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // FILE_FLAG_DELETE_ON_CLOSE (O_TEMPORARY): plik znika po zamknięciu ostatniego uchwytu.
                opcje.custom_flags(0x0400_0000);
            }
            match opcje.open(&sciezka) {
                Ok(plik) => {
                    #[cfg(unix)]
                    {
                        if let Err(e) = fs::remove_file(&sciezka) {
                            drop(plik);
                            let _ = fs::remove_file(&sciezka);
                            return Err(Blad::systemu(e, &sciezka));
                        }
                        return Ok(Tymczasowy {
                            plik: Some(plik),
                            sciezka: None,
                        });
                    }
                    #[cfg(windows)]
                    {
                        return Ok(Tymczasowy {
                            plik: Some(plik),
                            sciezka: None,
                        });
                    }
                    #[cfg(not(any(unix, windows)))]
                    {
                        return Ok(Tymczasowy {
                            plik: Some(plik),
                            sciezka: Some(sciezka),
                        });
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Blad::systemu(e, &sciezka)),
            }
        }
        Err(Blad::komunikat(
            Rodzaj::PlikIstnieje,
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
    let teraz = crate::hermes::teraz();
    teraz.get(..19).unwrap_or(teraz.as_str()).to_owned()
}

/// `hashlib.sha256(Path(p).read_bytes()).hexdigest()`.
pub fn _sha(p: &Path) -> Result<String, Blad> {
    plik_hex(p, &mut || Ok(()))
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

/// `<stan>/android.json` jako słownik (brak albo błąd to `{}`).
pub fn stan_androida(u: &Uklad) -> Value {
    wczytaj_json(&zlacz(&u.stan, STAN))
}

fn stan_map(u: &Uklad) -> Map<String, Value> {
    match stan_androida(u) {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Zapis `<stan>/android.json` atomowo, `ensure_ascii=False, indent=2, sort_keys=True`.
pub fn zapisz_stan(u: &Uklad, dane: &Value) -> Result<(), Blad> {
    let mut tekst = dumps(dane, false, true, Some(2));
    tekst.push('\n');
    przenosne::zapisz_atomowo(&zlacz(&u.stan, STAN), tekst.as_bytes(), None, 20)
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
            .and_then(|c| czas_iso(&tekst_wartosci(Some(c))))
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
    let mut tymczasowy = Tymczasowy::nowy()?;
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
    let deadline = Instant::now().checked_add(limit_czasu(czas));
    let mut kod = None;
    let mut timeout = false;
    loop {
        if let Err(blad) = sprawdz_przerwanie(&mut *przerwanie) {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Err(blad);
        }
        match dziecko.try_wait() {
            Ok(Some(status)) => {
                kod = Some(proces::kod(status));
                break;
            }
            Ok(None) => {
                if deadline.is_some_and(|limit| Instant::now() >= limit) {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    timeout = true;
                    break;
                }
                if let Err(blad) = sen_z_przerwaniem(0.01, &mut *przerwanie) {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    return Err(blad);
                }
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
    let tekst = String::from_utf8_lossy(&bajty).into_owned().replace("\r\n", "\n");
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
    WERSJA_RE
        .captures(tekst)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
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
    for linia in jarvo_fundament::tekst::linie(tekst) {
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
        inne => tekst_pythona(inne),
    };
    let serial_val = pole_wartosc(d, "serial")?;
    let serial = match serial_val {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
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
        Some(v) if prawdziwa(v) => tekst_pythona(v),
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
    let linie = jarvo_fundament::tekst::linie(przyciety);
    Ok(linie.last().map(|s| (*s).to_owned()))
}

/// `profiles/jarvo-mobile/scripts/urzadzenie.py` aktywnej wersji Jarva albo None.
pub fn _urzadzenie_floty<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Option<S::Urzadzenie>, S::Blad> {
    s.urzadzenie_floty(u)
}

/// {numer urządzenia: opisy ustawień} z `<stan>/android-przywroc.json`.
pub fn zalegle_przywrocenia<S: Sasiad>(s: &mut S, u: &Uklad) -> Result<Vec<(String, Vec<String>)>, S::Blad> {
    let dane = wczytaj_json(&zlacz(&u.stan, PRZYWROCENIA));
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
    let mb = match (app, u) {
        (Some(a), _) => s.rozmiar_mb(a, PLATFORM_TOOLS)?,
        (None, Some(u)) => {
            let a = s.app_instalacji(u)?;
            s.rozmiar_mb(&a, PLATFORM_TOOLS)?
        }
        (None, None) => None,
    };
    let mb_tekst = match mb {
        Some(x) if x != 0.0 => repr_float(x),
        _ => "ok. 8".to_owned(),
    };
    Ok(format!(
        "Android SDK Platform-Tools (adb) to program Google na licencji Android Software Development Kit License Agreement: {LICENCJA_URL}. Jarvo pobiera go wprost od Google (dl.google.com, {mb_tekst} MB, bez kopii u nas) i sprawdza sumę SHA-256; scrcpy (ekran telefonu) ma w paczce ten sam adb."
    ))
}

/// Zgoda właściciela na licencję SDK przed pierwszym pobraniem.
pub fn zgoda_na_licencje<S: Sasiad>(s: &mut S, u: &Uklad, akceptuje_licencje: bool) -> Result<bool, S::Blad> {
    let mut st = stan_map(u);
    if st.get("licencja_sdk").is_some_and(prawdziwa) {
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
    let mut st = stan_map(u);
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
    } else if let Some(wifi) = st.get("wifi").filter(|v| prawdziwa(v)) {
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
    let mut st = stan_map(u);
    let program = s.adb(u)?;
    let mut zostaly: Vec<String> = Vec::new();
    if let Some(program) = program {
        let env = env_adb(s, u, None)?;
        _katalogi_adb(u).map_err(S::Blad::from)?;
        let zalegle = zalegle_przywrocenia(s, u)?;
        if !zalegle.is_empty() || st.get("wifi").is_some_and(prawdziwa) {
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
            if let Some(wifi) = st.get("wifi").filter(|v| prawdziwa(v)) {
                let wifi = tekst_wartosci(Some(wifi));
                s.uruchom_adb(&tekst(&program), &["connect".to_owned(), wifi], &env, 20.0, przerwanie)?;
            }
            zostaly = przywroc_zalegle(s, u, &program, &env, None)?;
        }
        if let Some(wifi) = st.get("wifi").filter(|v| prawdziwa(v)) {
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
        Some(v) if prawdziwa(v) => tekst_pythona(v),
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
        creationflags: if WINDOWS {
            Some(przenosne::FLAGI_TLA_WINDOWS)
        } else {
            None
        },
        start_new_session: !WINDOWS,
    };
    match uruchom_okno(s, &argv, &kw) {
        Ok(WynikOkna::Czeka) => {}
        Ok(WynikOkna::Zakonczyl(kod)) => {
            let dane = fs::read(&log)
                .map_err(|e| Blad::systemu(e, &log))
                .map_err(S::Blad::from)?;
            let tresc = String::from_utf8_lossy(&dane).into_owned();
            let linie = jarvo_fundament::tekst::linie(&tresc);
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
            format!("'{}' object is not iterable", typ_pythona(inne)),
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
        Some(v) if prawdziwa(v) => Some(tekst_pythona(v)),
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
        let tekst = dumps(&stan, false, false, Some(2));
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
            Some(v) if prawdziwa(v) => tekst_pythona(v),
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
                            Some(v) if prawdziwa(v) => {
                                format!(", urządzenie {}", tekst_pythona(v))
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
    use std::collections::{HashMap, VecDeque};

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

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

    const URZADZENIA: &str = "List of devices attached\n\
        R58M123ABC             device usb:1-1 product:a51 model:SM_A515F device:a51 transport_id:3\n\
        emulator-5554          device product:sdk_gphone64 model:sdk_gphone64_x86_64 transport_id:1\n\
        192.168.1.20:37123     unauthorized transport_id:4\n\
        0123456789ABCDEF       no permissions (missing udev rules? user is in the plugdev group); see \
        [http://developer.android.com/tools/device.html] usb:1-2 transport_id:5\n";

    #[derive(Clone, Default)]
    struct AtrapaUrzadzenie;

    impl UrzadzenieFloty<Blad> for AtrapaUrzadzenie {
        fn znany(&mut self, _wpis: &Value) -> Result<bool, Blad> {
            Ok(false)
        }

        fn opis(&mut self, _wpis: &Value) -> Result<String, Blad> {
            Ok(String::new())
        }

        fn przywroc_zalegle(
            &mut self,
            _serial: &str,
            _program: &str,
            _korzen: &Path,
            _env: &[(String, String)],
        ) -> Result<(Vec<String>, Vec<String>), Blad> {
            Ok((Vec::new(), Vec::new()))
        }
    }

    struct Atrapa {
        u: Uklad,
        katalog_klucza: Option<PathBuf>,
        klucz: Option<PathBuf>,
        gotowe: HashMap<String, Value>,
        env_os: Vec<(String, String)>,
        rodzaje: Vec<String>,
        journal: Vec<Value>,
        odpowiedzi_adb: VecDeque<(i32, String)>,
    }

    fn uklad_testowy(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("Jarvo");
        let u = jarvo_fundament::sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap();
        for k in u.katalogi() {
            fs::create_dir_all(k).unwrap();
        }
        u
    }

    fn atrapa(t: &Katalog) -> Atrapa {
        let u = uklad_testowy(t);
        let klucze = t.sciezka().join("dom").join(".android");
        Atrapa {
            u,
            katalog_klucza: Some(klucze),
            klucz: None,
            gotowe: HashMap::new(),
            env_os: vec![("PATH".to_owned(), "/usr/bin".to_owned())],
            rodzaje: vec!["plik".to_owned(), "katalog".to_owned()],
            journal: Vec::new(),
            odpowiedzi_adb: VecDeque::new(),
        }
    }

    impl Sasiad for Atrapa {
        type Blad = Blad;
        type Urzadzenie = AtrapaUrzadzenie;

        fn natywnie(&mut self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(true)
        }

        fn app_instalacji(&mut self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.u.root.join("app"))
        }

        fn gotowe_narzedzie(&mut self, _u: &Uklad, nazwa: &str) -> Result<Option<Value>, Blad> {
            Ok(self.gotowe.get(nazwa).cloned())
        }

        fn program_narzedzia(&mut self, _wpis: Option<&Value>, _nazwa: &str) -> Result<Option<PathBuf>, Blad> {
            Ok(None)
        }

        fn narzedzie(&mut self, _u: &Uklad, _nazwa: &str) -> Result<Value, BladNarzedzia<Blad>> {
            Ok(Value::Object(Map::new()))
        }

        fn rozmiar_mb(&mut self, _app: &Path, _nazwa: &str) -> Result<Option<f64>, Blad> {
            Ok(None)
        }

        fn terminal_stdin(&mut self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn terminal_wejscie(&mut self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn czytaj_stdin(&mut self) -> Result<String, Blad> {
            Ok(String::new())
        }

        fn czytaj_wejscie(&mut self) -> Result<String, Blad> {
            Ok(String::new())
        }

        fn wypisz(&mut self, _gdzie: Wyjscie, _tekst: &str, _koniec: &str, _flush: bool) -> Result<(), Blad> {
            Ok(())
        }

        fn uklad(&mut self) -> Result<Uklad, Blad> {
            Ok(self.u.clone())
        }

        fn urzadzenie_floty(&mut self, _u: &Uklad) -> Result<Option<Self::Urzadzenie>, Blad> {
            Ok(None)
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
            let wpis = wpis_journal("2000-01-01T00:00:00+00:00", rodzaj, szczegoly.clone());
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
            Ok("linux-x64".to_owned())
        }

        fn krotka_sciezka(&mut self, p: &Path) -> Result<PathBuf, Blad> {
            Ok(p.to_path_buf())
        }

        fn adb(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(None)
        }

        fn scrcpy(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(None)
        }

        fn katalog_adb(&mut self) -> Result<Option<PathBuf>, Blad> {
            Ok(None)
        }

        fn katalog_klucza(&mut self, _u: &Uklad) -> Result<Option<PathBuf>, Blad> {
            Ok(self.katalog_klucza.clone())
        }

        fn klucz_wlasciciela(&mut self) -> Result<Option<PathBuf>, Blad> {
            Ok(self.klucz.clone())
        }

        fn uruchom_adb(
            &mut self,
            _program: &str,
            argv: &[String],
            _env: &[(String, String)],
            _czas: f64,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(i32, String), Blad> {
            let _ = argv;
            przerwanie().map_err(Blad::bez_sciezki)?;
            Ok(self.odpowiedzi_adb.pop_front().unwrap_or_default())
        }

        fn uruchom_okno(&mut self, _argv: &[String], _kw: &OknoKw) -> Result<WynikOkna, BladOkna<Blad>> {
            Ok(WynikOkna::Czeka)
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
        assert_eq!((b[4], b[7], b[10], b[13], b[16]), (b'-', b'-', b'T', b':', b':'));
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
    fn stan_zapis_i_odczyt() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert_eq!(stan_androida(&u), json!({}));
        let dane = json!({"b": 1, "a": "żółć", "c": [1, 2], "d": {}});
        zapisz_stan(&u, &dane).unwrap();
        let sciezka = zlacz(&u.stan, STAN);
        assert_eq!(
            fs::read_to_string(&sciezka).unwrap(),
            "{\n  \"a\": \"żółć\",\n  \"b\": 1,\n  \"c\": [\n    1,\n    2\n  ],\n  \"d\": {}\n}\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&sciezka).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(stan_androida(&u), dane);
        fs::write(&sciezka, "{zly").unwrap();
        assert_eq!(stan_androida(&u), json!({}));
    }

    #[test]
    fn walidacja_adresu_serialu_i_kodu() {
        assert!(kod_poprawny("123456"));
        assert!(kod_poprawny("123456\n"));
        assert!(!kod_poprawny("12345"));
        assert!(!kod_poprawny("1234567"));
        assert!(!kod_poprawny("12345\n\n"));
        assert!(!kod_poprawny("²³⁴⁵⁶⁷"));
        assert!(adres_poprawny("192.168.1.20:37123"));
        assert!(adres_poprawny("[::1]:5555"));
        assert!(adres_poprawny("[fe80::1%25]:5555"));
        assert!(adres_poprawny("host:1\n"));
        assert!(!adres_poprawny("host:"));
        assert!(!adres_poprawny("host:123456"));
        assert!(!adres_poprawny("[::1]5555"));
        assert!(!adres_poprawny("[fe80::1%eth0]:5555"));
        assert!(serial_poprawny("R58M123ABC"));
        assert!(serial_poprawny(&"a".repeat(128)));
        assert!(!serial_poprawny(&"a".repeat(129)));
        assert!(!serial_poprawny("-zly"));
    }

    #[test]
    fn czas_iso_i_dokoncz_slady() {
        assert_eq!(czas_iso("2020-01-02T03:04:05Z"), Some(1577934245.0));
        assert_eq!(czas_iso("2020-01-02T03:04:05+02:00"), Some(1577927045.0));
        assert_eq!(czas_iso("2020-01-02T03:04:05+0230"), Some(1577925245.0));
        assert_eq!(czas_iso("2020-01-02 03:04:05,5Z"), Some(1577934245.5));
        assert_eq!(czas_iso("2020-01-02T03:04:05.1234567Z"), Some(1577934245.123456));
        assert!(czas_iso("2020-02-30T03:04:05Z").is_none());
        assert!(czas_iso("2020-01-02T24:00:01Z").is_none());
        assert!(czas_iso("2020-01-02T03:04:05z").is_none());
        assert!(czas_iso("nie-data").is_none());

        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        let p = t.sciezka().join("x").join("adbkey");
        plik(&p, "PO WPISIE");
        let p2 = t.sciezka().join("x").join("przyszlosc");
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
            "2999-01-01T00:00:00+00:00",
            "plik",
            json!({"sciezka": tekst(&p2), "sha256": OCZEKUJE}),
        ));
        dokoncz_slady(&mut a, &u).unwrap();
        let pliki: Vec<&Value> = a.journal.iter().filter(|w| w["rodzaj"] == json!("plik")).collect();
        assert!(
            pliki
                .iter()
                .any(|w| w["szczegoly"]["sciezka"] == json!(tekst(&p)) && w["szczegoly"]["sha256"] == json!(suma))
        );
        assert!(!pliki.iter().any(|w| w["szczegoly"]["sha256"] == json!(OCZEKUJE)));
        assert!(!pliki.iter().any(|w| w["szczegoly"]["sciezka"] == json!(tekst(&p2))));
    }

    #[test]
    fn slady_przed_po_i_w_korzeniu() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        assert!(_w_korzeniu(&u.root, &u).unwrap());
        assert!(_w_korzeniu(&u.stan.join("x"), &u).unwrap());
        assert!(!_w_korzeniu(&t.sciezka().join("Jarvo2"), &u).unwrap());

        let klucze = t.sciezka().join("dom").join(".android");
        a.katalog_klucza = Some(klucze.clone());
        let przed = slady_przed(&mut a, &u, &klucze_adb()).unwrap();
        assert_eq!(przed.len(), 2);
        assert!(przed.iter().all(|(_, s)| s == OCZEKUJE));
        assert!(a.journal.iter().any(|w| w["rodzaj"] == json!("katalog")));

        plik(&klucze.join("adbkey"), "PRYWATNY");
        plik(&klucze.join("adbkey.pub"), "PUBLICZNY");
        let zapisane = slady_po(&mut a, &u, &przed).unwrap();
        assert_eq!(zapisane.len(), 2);
        let suma = _sha(&klucze.join("adbkey")).unwrap();
        let suma_pub = _sha(&klucze.join("adbkey.pub")).unwrap();
        assert!(a.journal.iter().any(|w| {
            w["rodzaj"] == json!("plik")
                && w["szczegoly"]["sciezka"] == json!(tekst(&klucze.join("adbkey")))
                && w["szczegoly"]["sha256"] == json!(suma)
        }));
        assert!(!a.journal.iter().any(|w| w["szczegoly"]["sha256"] == json!(OCZEKUJE)));
        let ponownie = slady_przed(&mut a, &u, &klucze_adb()).unwrap();
        assert_eq!(
            ponownie,
            vec![(klucze.join("adbkey"), suma), (klucze.join("adbkey.pub"), suma_pub),]
        );

        a.katalog_klucza = Some(u.stan.join("wewnatrz"));
        assert!(slady_przed(&mut a, &u, &klucze_adb()).unwrap().is_empty());
    }

    #[test]
    fn plik_tymczasowy_prywatny_i_odlaczony() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("tmp");
        fs::create_dir_all(&katalog).unwrap();
        let tym = Tymczasowy::w_katalogu(&katalog).unwrap();
        assert!(tym.plik.is_some());
        assert!(tym.sciezka.is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                tym.plik.as_ref().unwrap().metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(fs::read_dir(&katalog).unwrap().count(), 0);
        }
    }

    #[test]
    fn katalogi_adb_i_env() {
        let t = Katalog::nowy();
        let mut a = atrapa(&t);
        let u = a.u.clone();
        _katalogi_adb(&u).unwrap();
        assert!(u.logi.is_dir());
        if !WINDOWS {
            let dom = dom_adb(&u).unwrap();
            assert!(dom.is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&dom, fs::Permissions::from_mode(0o755)).unwrap();
                _katalogi_adb(&u).unwrap();
                assert_eq!(fs::metadata(&dom).unwrap().permissions().mode() & 0o777, 0o755);
            }
        }
        let klucz = t.sciezka().join("dom").join(".android").join("adbkey");
        plik(&klucz, "k");
        a.klucz = Some(klucz.clone());
        a.gotowe.insert(PLATFORM_TOOLS.to_owned(), json!({"env": {"X": "Y"}}));
        a.env_os = vec![
            ("ADB_VENDOR_KEYS".to_owned(), "inny".to_owned()),
            ("PATH".to_owned(), "/bin".to_owned()),
        ];
        let env = env_adb(&mut a, &u, None).unwrap();
        let mapa: HashMap<&str, &str> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let log_tekst = tekst(&zlacz(&u.logi, "adb.log"));
        assert_eq!(mapa.get("ADB_MDNS").copied(), Some("0"));
        assert_eq!(mapa.get("X").copied(), Some("Y"));
        assert_eq!(mapa.get("ANDROID_ADB_LOG_PATH").copied(), Some(log_tekst.as_str()));
        if !WINDOWS {
            let dom_tekst = tekst(&dom_adb(&u).unwrap());
            assert_eq!(mapa.get("HOME").copied(), Some(dom_tekst.as_str()));
        }
        let vendor = format!("inny{PATHSEP}{}", tekst(&klucz));
        assert_eq!(mapa.get("ADB_VENDOR_KEYS").copied(), Some(vendor.as_str()));
    }

    #[test]
    fn uruchom_adb_bledy_czas_i_przerwanie() {
        let mut bez = || -> io::Result<()> { Ok(()) };
        let (kod, wyjscie) = uruchom_adb("jarvo-nie-ma-takiego-programu-xyz", &[], &[], 1.0, &mut bez).unwrap();
        assert_eq!(kod, 127);
        assert!(wyjscie.starts_with("nie uruchomię "));
        let blad = uruchom_adb("a\0b", &[], &[], 1.0, &mut bez).unwrap_err();
        assert_eq!(blad.to_string(), "embedded null byte");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let t = Katalog::nowy();
            let skrypt = t.sciezka().join("adb");
            plik(&skrypt, "#!/bin/sh\nprintf 'A\\r\\nB\\n'\n");
            fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
            let (kod, wyjscie) = uruchom_adb(&tekst(&skrypt), &[], &[], 5.0, &mut bez).unwrap();
            assert_eq!((kod, wyjscie.as_str()), (0, "A\nB"));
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
    fn urzadzenia_wybor_i_opis() {
        let lista = urzadzenia(URZADZENIA);
        assert_eq!(lista.len(), 4);
        let d: HashMap<String, Value> = lista
            .iter()
            .map(|x| (x["serial"].as_str().unwrap().to_owned(), x.clone()))
            .collect();
        assert_eq!(
            d["R58M123ABC"],
            json!({"serial": "R58M123ABC", "stan": "device", "model": "SM A515F", "usb": true, "transport": "3"})
        );
        assert_eq!(d["0123456789ABCDEF"]["stan"], json!("no permissions"));
        assert!(urzadzenia("* daemon not running; starting now at tcp:5037\nList of devices attached\n\n").is_empty());
        assert_eq!(
            _opis_urzadzenia(&d["R58M123ABC"]).unwrap(),
            "SM A515F (R58M123ABC, USB): gotowy"
        );
        assert_eq!(
            _opis_urzadzenia(&json!({"serial": "emulator-5554", "stan": "offline", "model": null})).unwrap(),
            "urządzenie (emulator-5554, emulator): nie odpowiada"
        );
        assert_eq!(
            wybierz(&lista, Some("192.168.1.20:37123"), None).unwrap(),
            (Some("192.168.1.20:37123".to_owned()), "wskazany".to_owned())
        );
        assert_eq!(wybierz(&lista, Some("nie-ma"), None).unwrap().0, None);
        let (serial, powod) = wybierz(&lista, None, None).unwrap();
        assert!(serial.is_none() && powod.contains("--urzadzenie"));
        assert_eq!(
            wybierz(&lista, None, Some("emulator-5554")).unwrap(),
            (Some("emulator-5554".to_owned()), "wybrane wcześniej".to_owned())
        );
        let jeden: Vec<Value> = lista
            .iter()
            .filter(|x| x["serial"] != json!("emulator-5554"))
            .cloned()
            .collect();
        assert_eq!(
            wybierz(&jeden, None, None).unwrap(),
            (Some("R58M123ABC".to_owned()), "jedyne gotowe".to_owned())
        );
        assert_eq!(wybierz(&[], None, None).unwrap().0, None);
    }
}
