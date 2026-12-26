//! Aplikacja Expo z szablonu JARVO: założenie, konfiguracja, kontrole, eksport webowy, podgląd w HQ i w Expo Go
//! (`jarvo skrypt aplikacja`).
//!
//! Logika bez Pythona. Zależności z `mobile_lib`, `paczki` i `zgodnosc` przychodzą przez trait `Zaleznosci`;
//! wiązanie PyO3 woła prawdziwe moduły sąsiadów leniwie. Pliki i procesy idą przez `przenosne` i `fundament`.

pub use jarvo_fundament::wspolne::WynikCli;
pub(crate) use jarvo_fundament::wspolne::rozwiaz_opcje;
use jarvo_fundament::wspolne::{blad_argumentow, koncowka};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value};

use crate::profiles_paczki::{self, Data as DataPaczki, WynikJson, WynikPobrania};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::siec::Klient;
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub(crate) const OPIS_CLI: &str = r#"Aplikacja Expo z szablonu JARVO: założenie, konfiguracja, kontrole, eksport webowy, podgląd w HQ i w Expo Go.

    jarvo skrypt aplikacja konfiguracja > out/aplikacja.yaml                 # szablon tożsamości aplikacji i danych firmy
    jarvo skrypt aplikacja nowa <katalog> --aplikacja out/aplikacja.yaml --zgodnosc out/zgodnosc.yaml [--logo logo.png|svg]
                 [--bez-instalacji]
    jarvo skrypt aplikacja ustaw <katalog> --aplikacja … --zgodnosc … [--logo …]   # ponownie: dane, kolory, ikony, uprawnienia
    jarvo skrypt aplikacja sprawdz <katalog> [--bez-sieci] [--json]               # typy, lint, wersje SDK, expo-doctor, zasady JARVO
    jarvo skrypt aplikacja eksport <katalog> [--baza /sciezka]                    # wersja webowa do dist-web/
    jarvo skrypt aplikacja podglad <katalog> [--trasy / /wiecej …] [--bez-eksportu] # link w HQ (:9120) + zrzuty iPhone i Pixel, jasny i ciemny
    jarvo skrypt aplikacja expo-go <katalog> [--kanal podglad] [--wiadomosc …]     # EAS Update + link i kod QR do Expo Go (A1, organizacja właściciela)

Szablon: `$HERMES_HOME/templates/expo-jarvo` (Expo SDK 57, expo-router, elementy zgodności ze sklepami od pierwszego
dnia). Profil zgodności: `jarvo skrypt zgodnosc`. Kolory: z koloru marki powstaje paleta jasna i ciemna z kontrastem WCAG AA
(4,5:1) dla tekstu i przycisków. Ikony i ekran startowy: `ikony.cjs` (sharp) z logo albo z inicjałów.

Kod wyjścia: 0 = OK, 1 = błąd albo nieudana kontrola, 2 = złe wejście.
"#;

/// Szablon `aplikacja.yaml` wypisywany przez `konfiguracja`.
pub(crate) const KONFIGURACJA: &str = r##"# Tożsamość aplikacji i dane firmy (jarvo skrypt aplikacja nowa/ustaw). Identyfikatora `bundle` nie da się zmienić
# po pierwszym wgraniu do sklepu: odwrotna domena firmy + nazwa, np. pl.salonola.app.
nazwa: "Salon Ola"                 # pod ikoną widać ~12 znaków, w sklepie ≤ 30
slug: salon-ola
bundle: pl.salonola.app
opis: "Rezerwuj wizyty i zbieraj pieczątki za każdą usługę."
kolor_glowny: "#C2185B"            # z brand kitu (knowledge/brands/<marka>/), paleta i kontrast liczą się same
wlasciciel_expo: ""                # organizacja Expo właściciela (podgląd w Expo Go), np. salon-ola
firma:
  nazwa: "Salon Ola sp. z o.o."
  adres: "ul. Długa 1, 00-001 Warszawa"
  email: "kontakt@salonola.pl"
  telefon: "+48 600 000 000"
  strona: "https://salonola.pl"
  prywatnosc_url: "https://salonola.pl/polityka-prywatnosci"
  usuwanie_konta_url: ""           # wymagane, gdy aplikacja ma konta (Google Play): strona z instrukcją usunięcia konta
"##;

pub(crate) const EAS_DOMYSLNE: &str = "eas-cli@24.7.0";
pub const DOCTOR_DOMYSLNE: &str = "expo-doctor@1.21.1";
pub(crate) const WZOR_BUNDLE: &str = r"^[a-z][a-z0-9]*(\.[a-z][a-z0-9_]*){1,}$";
pub(crate) const WZOR_SLUG: &str = r"^[a-z0-9][a-z0-9-]{1,40}$";
pub(crate) const WZOR_HEX: &str = r"^#[0-9A-Fa-f]{6}$";
pub(crate) const WYMAGANE: [&str; 12] = [
    "src/app/_layout.tsx",
    "src/app/(tabs)/wiecej.tsx",
    "src/app/prywatnosc.tsx",
    "src/app/kontakt.tsx",
    "src/components/BrakSieci.tsx",
    "src/components/BladEkranu.tsx",
    "src/components/Stan.tsx",
    "app.config.ts",
    "jarvo.app.json",
    "eas.json",
    ".gitignore",
    "locales/pl.json",
];
pub(crate) const SEKRETY: [(&str, &str); 7] = [
    (r"sk_live_[0-9A-Za-z]{10,}", "klucz Stripe (live)"),
    (r"AIza[0-9A-Za-z_-]{35}", "klucz Google API"),
    (r"service_role", "klucz service_role Supabase"),
    (r"-----BEGIN [A-Z ]*PRIVATE KEY-----", "klucz prywatny"),
    (r"xox[baprs]-[0-9A-Za-z-]{10,}", "token Slack"),
    (r"ghp_[0-9A-Za-z]{30,}", "token GitHub"),
    (r"sk-[A-Za-z0-9]{32,}", "klucz API modelu AI"),
];
pub(crate) const TRASY_DOMYSLNE: [&str; 4] = ["/", "/wiecej", "/kontakt", "/prywatnosc"];
pub(crate) const WIERSZ_PRZYPOMNIEN: &str = "        <Wiersz tytul=\"Przypomnienia\" opis=\"Wizyty, odbiory, wydarzenia\" ikona=\"notifications-outline\" onPress={() => router.push('/przypomnienia')} />\n";

static BUNDLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_BUNDLE).expect("poprawny wzór"));
static SLUG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SLUG).expect("poprawny wzór"));
static HEX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_HEX).expect("poprawny wzór"));
static SEKRETY_RE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    SEKRETY
        .iter()
        .map(|(wz, _)| Regex::new(wz).expect("poprawny wzór"))
        .collect()
});
static IMPORTY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"from ['"]([@\w./-]+)['"]"#).expect("poprawny wzór"));
static EXPO_PUBLIC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"EXPO_PUBLIC_[A-Z_]*(SECRET|PRIVATE|SERVICE)").expect("poprawny wzór"));
static SPLIT_INICJALY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\-_.]+").expect("poprawny wzór"));

/// Błąd modułu aplikacji: własny `Blad`, błąd rdzenia, przekroczenie czasu albo `IndexError`.
#[derive(Debug)]
pub enum BladAplikacji {
    /// `aplikacja.Blad` (komunikat po polsku).
    Blad(String),
    /// Błąd wspólnego rdzenia (OSError, ValueError, JSONDecodeError…).
    Rdzen(Blad),
    /// `subprocess.TimeoutExpired`: polecenie przekroczyło limit.
    Timeout { cmd: Vec<String>, timeout: i64 },
    /// `IndexError`: puste wyjście tam, gdzie kod bierze ostatnią linię.
    IndexError(String),
}

impl From<Blad> for BladAplikacji {
    fn from(blad: Blad) -> Self {
        BladAplikacji::Rdzen(blad)
    }
}

fn blad(tekst: impl Into<String>) -> BladAplikacji {
    BladAplikacji::Blad(tekst.into())
}

fn sprawdz_sygnal(p: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladAplikacji> {
    sprawdz_przerwanie(p).map_err(BladAplikacji::Rdzen)
}

fn czy_przerwanie(blad: &BladAplikacji) -> bool {
    matches!(
        blad,
        BladAplikacji::Rdzen(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
    )
}

/// Wynik polecenia (odpowiednik `subprocess.CompletedProcess`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikProcesu {
    pub argv: Vec<String>,
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Zależności zewnętrzne modułu: `mobile_lib`, `zgodnosc` i publiczne funkcje modułu.
pub trait Zaleznosci {
    fn tu(&self) -> PathBuf;
    fn szablon(&self) -> PathBuf;
    fn moduly(&self) -> PathBuf;
    fn eas(&self) -> String;
    fn doctor(&self) -> String;
    fn link_hq(
        &mut self,
        sciezka: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<String, BladAplikacji>;
    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAplikacji>;
    fn polecenie(&mut self, cmd: &[String]) -> Result<Vec<String>, BladAplikacji>;
    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, BladAplikacji>;
    fn zgodnosc_ocen(&mut self, zg: &Value) -> Result<Value, BladAplikacji>;
    fn zgodnosc_wczytaj(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji>;
    fn zgodnosc_raport_md(&mut self, w: &Value) -> Result<String, BladAplikacji>;
    fn wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji>;
    fn modul_do_klucza(&mut self) -> Result<Vec<(String, String)>, BladAplikacji>;
    fn zgodnosc_moduly(&mut self) -> Result<Vec<String>, BladAplikacji>;
    fn zgodnosc_dzis(&mut self) -> Result<DataPaczki, BladAplikacji>;
    fn paczki_czytaj_json(&mut self, p: &Path) -> Result<Value, BladAplikacji>;
    fn paczki_json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikJson, BladAplikacji>;
    fn paczki_pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikPobrania, BladAplikacji>;
    fn ikony(
        &mut self,
        kat: &Path,
        a: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<String>, BladAplikacji>;
    fn ustaw(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji>;
    fn nowa(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        instaluj: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji>;
    fn sprawdz(
        &mut self,
        kat: &Path,
        siec: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji>;
}

fn blad_z_aplikacji(blad: BladAplikacji) -> Blad {
    match blad {
        BladAplikacji::Rdzen(b) => b,
        BladAplikacji::Blad(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        BladAplikacji::Timeout { cmd, timeout } => {
            Blad::komunikat(Rodzaj::System, format!("timeout {timeout} s: {}", cmd.join(" ")))
        }
        BladAplikacji::IndexError(tekst) => Blad::komunikat(Rodzaj::System, tekst),
    }
}

struct PaczkiZaleznosci<'a> {
    z: &'a mut dyn Zaleznosci,
}

impl profiles_paczki::Zaleznosci for PaczkiZaleznosci<'_> {
    fn szablon(&mut self) -> Result<PathBuf, Blad> {
        Ok(self.z.szablon())
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
        self.z.paczki_czytaj_json(p).map_err(blad_z_aplikacji)
    }

    fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad> {
        self.z.zgodnosc_moduly().map_err(blad_z_aplikacji)
    }

    fn dzis(&mut self) -> Result<DataPaczki, Blad> {
        self.z.zgodnosc_dzis().map_err(blad_z_aplikacji)
    }

    fn json_z(&mut self, url: &str, pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> Result<WynikJson, Blad> {
        self.z.paczki_json_z(url, pamiec_h, naglowki).map_err(blad_z_aplikacji)
    }

    fn pobierz(&mut self, url: &str, pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> Result<WynikPobrania, Blad> {
        self.z.paczki_pobierz(url, pamiec_h, naglowki).map_err(blad_z_aplikacji)
    }

    fn rejestr(&mut self, nazwa: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
        profiles_paczki::rejestr(nazwa, self, przerwanie)
    }
}

// ------------------------------------------------------------------ wartości i błędy

fn mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladAplikacji> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(BladAplikacji::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        ))),
    }
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladAplikacji> {
    Ok(mapa(v, "get")?.get(klucz))
}

fn wymagany<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladAplikacji> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        inne => Err(BladAplikacji::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn tekst(v: &Value) -> String {
    tekst_pythona(v)
}

fn napis_wymagany<'a>(v: &'a Value, opis: &str) -> Result<&'a str, BladAplikacji> {
    match v {
        Value::String(s) => Ok(s),
        inne => Err(BladAplikacji::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, not {} ({opis})", typ_pythona(inne)),
        ))),
    }
}

fn liczba_f64(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn lista_napisow(v: &Value) -> Result<Vec<String>, BladAplikacji> {
    match v {
        Value::Array(lista) => Ok(lista.iter().map(tekst_pythona).collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        inne => Err(BladAplikacji::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn zawiera_klucz(v: &Value, klucz: &str) -> Result<bool, BladAplikacji> {
    match v {
        Value::Object(m) => Ok(m.contains_key(klucz)),
        Value::Array(lista) => Ok(lista.iter().any(|x| x.as_str() == Some(klucz))),
        Value::String(s) => Ok(s.contains(klucz)),
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(false),
    }
}

fn zbior_kluczy(v: Option<&Value>) -> BTreeSet<String> {
    match v {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        _ => BTreeSet::new(),
    }
}

fn pole_firmy(a: &Value) -> Result<Option<&Map<String, Value>>, BladAplikacji> {
    match pole(a, "firma")? {
        Some(v) if prawdziwa(v) => Ok(Some(mapa(v, "get")?)),
        _ => Ok(None),
    }
}

fn wartosc_firmy<'a>(f: Option<&'a Map<String, Value>>, klucz: &str) -> Option<&'a Value> {
    f.and_then(|m| m.get(klucz))
}

// ------------------------------------------------------------------ pliki i JSON

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let mut poczatek_wiersza = 0usize;
    for (i, znak) in tekst.chars().enumerate() {
        if i + 1 == wiersz {
            break;
        }
        if znak == '\n' {
            poczatek_wiersza = i + 1;
        }
    }
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn czytaj_tekst(p: &Path) -> Result<String, BladAplikacji> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladAplikacji::Rdzen)
}

fn czytaj_tekst_replace(p: &Path) -> Result<String, BladAplikacji> {
    let dane = przenosne::czytaj(p, 10).map_err(BladAplikacji::Rdzen)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn czytaj_json(p: &Path) -> Result<Value, BladAplikacji> {
    let tekst = czytaj_tekst(p)?;
    parsuj_json(&tekst).map_err(BladAplikacji::Rdzen)
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), BladAplikacji> {
    #[cfg(unix)]
    let tryb = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).ok().map(|m| m.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let tryb: Option<u32> = None;
    przenosne::zapisz_tekst(p, tekst, tryb).map_err(BladAplikacji::Rdzen)
}

fn zapisz_json(p: &Path, v: &Value) -> Result<(), BladAplikacji> {
    let tekst = format!("{}\n", dumps(v, false, false, Some(2)));
    zapisz_tekst(p, &tekst)
}

fn mkdir(p: &Path, rodzice: bool, istniejace: bool) -> Result<(), BladAplikacji> {
    let wynik = if rodzice {
        fs::create_dir_all(p)
    } else {
        fs::create_dir(p)
    };
    match wynik {
        Ok(()) => Ok(()),
        Err(e) if istniejace && e.kind() == io::ErrorKind::AlreadyExists && p.is_dir() => Ok(()),
        Err(e) => Err(BladAplikacji::Rdzen(Blad::systemu(e, p))),
    }
}

fn usun_plik(p: &Path) -> Result<(), BladAplikacji> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(BladAplikacji::Rdzen(Blad::systemu(e, p))),
    }
}

fn usun_drzewo(p: &Path) -> Result<(), BladAplikacji> {
    fs::remove_dir_all(p).map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, p)))
}

fn kopiuj_plik(zrodlo: &Path, cel: &Path) -> Result<(), BladAplikacji> {
    fs::copy(zrodlo, cel)
        .map(|_| ())
        .map_err(|e| BladAplikacji::Rdzen(Blad::systemu2(e, zrodlo, cel)))
}

fn ignoruj_szablon(nazwa: &OsStr) -> bool {
    let nazwa = nazwa.to_string_lossy();
    nazwa == "node_modules" || nazwa == ".expo" || nazwa.starts_with("dist")
}

fn kopiuj_drzewo(
    zrodlo: &Path,
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let wpisy: Vec<_> = fs::read_dir(zrodlo)
        .map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, zrodlo)))?
        .collect::<io::Result<Vec<_>>>()
        .map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, zrodlo)))?;
    mkdir(cel, true, true)?;
    for wpis in wpisy {
        sprawdz_sygnal(przerwanie)?;
        let nazwa = wpis.file_name();
        if ignoruj_szablon(&nazwa) {
            continue;
        }
        let typ = wpis
            .file_type()
            .map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, &wpis.path())))?;
        let sciezka = wpis.path();
        let docelowa = zlacz(cel, &nazwa);
        if typ.is_dir() {
            kopiuj_drzewo(&sciezka, &docelowa, przerwanie)?;
        } else if typ.is_file() || (typ.is_symlink() && sciezka.is_file()) {
            kopiuj_plik(&sciezka, &docelowa)?;
        }
    }
    Ok(())
}

fn rglob_zbieraj(
    katalog: &Path,
    filtruj: &dyn Fn(&Path) -> bool,
    wynik: &mut Vec<PathBuf>,
) -> Result<(), BladAplikacji> {
    let wpisy = match fs::read_dir(katalog) {
        Ok(w) => w,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(BladAplikacji::Rdzen(Blad::systemu(e, katalog))),
    };
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, katalog)))?;
        let p = wpis.path();
        let typ = wpis
            .file_type()
            .map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, &p)))?;
        if typ.is_dir() {
            rglob_zbieraj(&p, filtruj, wynik)?;
        } else if (typ.is_file() || (typ.is_symlink() && p.is_file())) && filtruj(&p) {
            wynik.push(p);
        }
    }
    Ok(())
}

fn rglob(katalog: &Path, filtruj: &dyn Fn(&Path) -> bool) -> Result<Vec<PathBuf>, BladAplikacji> {
    let mut wynik = Vec::new();
    rglob_zbieraj(katalog, filtruj, &mut wynik)?;
    Ok(wynik)
}

fn as_posix(p: &Path) -> String {
    tekst_sciezki(p).replace('\\', "/")
}

fn sciezka_str(p: &Path) -> String {
    tekst_sciezki(p)
}

fn wzgledna_posix(p: &Path, przodek: &Path) -> Result<String, BladAplikacji> {
    let rel = wzgledna(p, przodek).map_err(BladAplikacji::Rdzen)?;
    Ok(as_posix(&rel))
}

fn splitlines_keepends(s: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut poczatek = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        let koniec_linii = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if koniec_linii {
            let mut koniec = i + c.len_utf8();
            if c == '\r' && iter.peek().is_some_and(|&(_, n)| n == '\n') {
                let (j, n) = iter.next().expect("podglądnięty znak");
                koniec = j + n.len_utf8();
            }
            wynik.push(s[poczatek..koniec].to_owned());
            poczatek = koniec;
        }
    }
    if poczatek < s.len() {
        wynik.push(s[poczatek..].to_owned());
    }
    wynik
}

// ------------------------------------------------------------------ kolory (WCAG 2.2)

fn rgb(h: &str) -> Result<[f64; 3], BladAplikacji> {
    let h = h.trim_start_matches('#');
    let mut wynik = [0.0; 3];
    for (idx, start) in [0usize, 2, 4].into_iter().enumerate() {
        let czesc = h.get(start..start + 2).unwrap_or("");
        let v = u8::from_str_radix(czesc, 16).map_err(|_| {
            BladAplikacji::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 16: {}", system::repr_napisu(czesc)),
            ))
        })?;
        wynik[idx] = f64::from(v) / 255.0;
    }
    Ok(wynik)
}

fn hex_kolor(rgb: [f64; 3]) -> String {
    let mut wynik = String::from("#");
    for c in rgb {
        let x = (c.clamp(0.0, 1.0) * 255.0).round_ties_even() as i64;
        wynik.push_str(&format!("{x:02X}"));
    }
    wynik
}

fn lin(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn luminancja(h: &str) -> Result<f64, BladAplikacji> {
    let [r, g, b] = rgb(h)?;
    Ok(0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b))
}

pub(crate) fn kontrast(a: &str, b: &str) -> Result<f64, BladAplikacji> {
    let la = luminancja(a)?;
    let lb = luminancja(b)?;
    let (jasniejsza, ciemniejsza) = if la >= lb { (la, lb) } else { (lb, la) };
    Ok((jasniejsza + 0.05) / (ciemniejsza + 0.05))
}

fn miesz(a: &str, b: &str, t: f64) -> Result<String, BladAplikacji> {
    let x = rgb(a)?;
    let y = rgb(b)?;
    Ok(hex_kolor([
        x[0] + (y[0] - x[0]) * t,
        x[1] + (y[1] - x[1]) * t,
        x[2] + (y[2] - x[2]) * t,
    ]))
}

pub(crate) fn dostosuj(kolor: &str, tlo: &str, minimum: f64) -> Result<String, BladAplikacji> {
    if kontrast(kolor, tlo)? >= minimum {
        return Ok(kolor.to_uppercase());
    }
    let cel = if luminancja(tlo)? > 0.5 { "#000000" } else { "#FFFFFF" };
    for i in 1..=20 {
        let k = miesz(kolor, cel, f64::from(i) / 20.0)?;
        if kontrast(&k, tlo)? >= minimum {
            return Ok(k);
        }
    }
    Ok(cel.to_owned())
}

pub fn paleta(marka: &str) -> Result<Value, BladAplikacji> {
    let jasne_tlo = "#FFFFFF";
    let ciemne_tlo = "#0E0F12";
    let g_j = dostosuj(marka, jasne_tlo, 4.5)?;
    let g_c = dostosuj(marka, ciemne_tlo, 4.5)?;
    let na_j = if kontrast("#FFFFFF", &g_j)? >= 4.5 {
        "#FFFFFF"
    } else {
        "#111318"
    };
    let na_c = if kontrast("#0E0F12", &g_c)? >= 4.5 {
        "#0E0F12"
    } else {
        "#FFFFFF"
    };

    let mut jasny = Map::new();
    jasny.insert("tlo".to_owned(), Value::String(jasne_tlo.to_owned()));
    jasny.insert("powierzchnia".to_owned(), Value::String("#F4F5F7".to_owned()));
    jasny.insert("tekst".to_owned(), Value::String("#111318".to_owned()));
    jasny.insert("tekstDrugi".to_owned(), Value::String("#5B616E".to_owned()));
    jasny.insert("linia".to_owned(), Value::String("#E3E5EA".to_owned()));
    jasny.insert("glowny".to_owned(), Value::String(g_j.clone()));
    jasny.insert("naGlownym".to_owned(), Value::String(na_j.to_owned()));
    jasny.insert("blad".to_owned(), Value::String("#B42318".to_owned()));
    jasny.insert("sukces".to_owned(), Value::String("#067647".to_owned()));

    let mut ciemny = Map::new();
    ciemny.insert("tlo".to_owned(), Value::String(ciemne_tlo.to_owned()));
    ciemny.insert("powierzchnia".to_owned(), Value::String("#1A1C21".to_owned()));
    ciemny.insert("tekst".to_owned(), Value::String("#F2F3F5".to_owned()));
    ciemny.insert("tekstDrugi".to_owned(), Value::String("#A3A8B3".to_owned()));
    ciemny.insert("linia".to_owned(), Value::String("#2A2D33".to_owned()));
    ciemny.insert("glowny".to_owned(), Value::String(g_c.clone()));
    ciemny.insert("naGlownym".to_owned(), Value::String(na_c.to_owned()));
    ciemny.insert("blad".to_owned(), Value::String("#F97066".to_owned()));
    ciemny.insert("sukces".to_owned(), Value::String("#47CD89".to_owned()));

    let mut kontrasty = Map::new();
    for (nazwa, tlo, glowny, na_glownym, tekst_drugi) in [
        ("jasny", jasne_tlo, &g_j, na_j, "#5B616E"),
        ("ciemny", ciemne_tlo, &g_c, na_c, "#A3A8B3"),
    ] {
        let mut m = Map::new();
        m.insert(
            "glowny/tlo".to_owned(),
            liczba_f64(zaokraglij(kontrast(glowny, tlo)?, 2)),
        );
        m.insert(
            "naGlownym/glowny".to_owned(),
            liczba_f64(zaokraglij(kontrast(na_glownym, glowny)?, 2)),
        );
        m.insert(
            "tekstDrugi/tlo".to_owned(),
            liczba_f64(zaokraglij(kontrast(tekst_drugi, tlo)?, 2)),
        );
        kontrasty.insert(nazwa.to_owned(), Value::Object(m));
    }

    let mut p = Map::new();
    p.insert("jasny".to_owned(), Value::Object(jasny));
    p.insert("ciemny".to_owned(), Value::Object(ciemny));
    p.insert("kontrasty".to_owned(), Value::Object(kontrasty));
    Ok(Value::Object(p))
}

pub(crate) fn kolory_ts(p: &Value) -> Result<String, BladAplikacji> {
    let mapa_p = mapa(p, "get")?;
    let jasny = mapa_p
        .get("jasny")
        .ok_or_else(|| BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "jasny")))?;
    let ciemny = mapa_p
        .get("ciemny")
        .ok_or_else(|| BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "ciemny")))?;
    let kontrasty = mapa_p
        .get("kontrasty")
        .ok_or_else(|| BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "kontrasty")))?;
    let blok = |m: &Map<String, Value>| -> String {
        m.iter()
            .map(|(k, v)| format!("    {k}: '{}',", tekst_pythona(v)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let blok_jasny = blok(mapa(jasny, "items")?);
    let blok_ciemny = blok(mapa(ciemny, "items")?);
    let kontrasty_json = dumps(kontrasty, false, false, None);
    Ok(format!(
        "// Paleta z koloru marki (generuje `jarvo skrypt aplikacja ustaw`; kontrast WCAG AA sprawdzony przy generowaniu:\n// {kontrasty_json}).\nexport const KOLORY = {{\n  jasny: {{\n{blok_jasny}\n  }},\n  ciemny: {{\n{blok_ciemny}\n  }},\n}} as const;\n"
    ))
}

// ------------------------------------------------------------------ konfiguracja

pub(crate) fn sprawdz_konfiguracje(a: &Value, konta: bool) -> Result<Vec<String>, BladAplikacji> {
    let m = mapa(a, "get")?;
    let mut b = Vec::new();
    match m.get("nazwa") {
        Some(v) if prawdziwa(v) => {
            if tekst(v).chars().count() > 30 {
                b.push("nazwa: wymagana, ≤ 30 znaków (limit nazwy w obu sklepach)".to_owned());
            }
        }
        _ => b.push("nazwa: wymagana, ≤ 30 znaków (limit nazwy w obu sklepach)".to_owned()),
    }
    let slug = m.get("slug").map(tekst).unwrap_or_default();
    if !SLUG_RE.is_match(&slug) {
        b.push("slug: małe litery, cyfry i myślniki".to_owned());
    }
    let bundle = m.get("bundle").map(tekst).unwrap_or_default();
    if !BUNDLE_RE.is_match(&bundle)
        || bundle.starts_with("com.example")
        || bundle.starts_with("pl.example")
        || bundle.starts_with("com.test")
    {
        b.push(
            "bundle: odwrotna domena firmy, np. pl.salonola.app (bez com.example, bez myślników i wielkich liter)"
                .to_owned(),
        );
    }
    let kolor = m.get("kolor_glowny").map(tekst).unwrap_or_default();
    if !HEX_RE.is_match(&kolor) {
        b.push("kolor_glowny: #RRGGBB".to_owned());
    }
    let f = pole_firmy(a)?;
    for pole in ["nazwa", "email", "prywatnosc_url"] {
        if !wartosc_firmy(f, pole).is_some_and(prawdziwa) {
            b.push(format!("firma.{pole}: wymagane (sklepy i RODO)"));
        }
    }
    for pole in ["strona", "prywatnosc_url", "usuwanie_konta_url"] {
        if let Some(v) = wartosc_firmy(f, pole).filter(|v| prawdziwa(v))
            && !tekst(v).starts_with("https://")
        {
            b.push(format!("firma.{pole}: adres https://"));
        }
    }
    if konta && !wartosc_firmy(f, "usuwanie_konta_url").is_some_and(prawdziwa) {
        b.push(
            "firma.usuwanie_konta_url: aplikacja ma konta, Google Play wymaga strony z instrukcją usunięcia konta"
                .to_owned(),
        );
    }
    Ok(b)
}

pub(crate) fn inicjaly(nazwa: &str) -> String {
    let mut wynik = String::new();
    let mut ile = 0usize;
    for s in SPLIT_INICJALY_RE.split(nazwa) {
        if s.is_empty() {
            continue;
        }
        let Some(c) = s.chars().next() else { continue };
        if c.is_alphanumeric() {
            wynik.extend(c.to_uppercase());
            ile += 1;
            if ile == 2 {
                break;
            }
        }
    }
    if wynik.is_empty()
        && let Some(c) = nazwa.chars().next()
    {
        wynik.extend(c.to_uppercase());
    }
    wynik
}

pub(crate) fn jarvo_app(a: &Value, kz: &Value) -> Result<Value, BladAplikacji> {
    let m = mapa(a, "get")?;
    let f = pole_firmy(a)?;
    let mut wynik = Map::new();
    wynik.insert("nazwa".to_owned(), wymagany(a, "nazwa")?.clone());
    let slug_val = wymagany(a, "slug")?;
    let slug = napis_wymagany(slug_val, "slug")?;
    wynik.insert("slug".to_owned(), slug_val.clone());
    let scheme: String = slug
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    wynik.insert("scheme".to_owned(), Value::String(scheme));
    let wersja = m.get("wersja").map(tekst).unwrap_or_else(|| "1.0.0".to_owned());
    wynik.insert("wersja".to_owned(), Value::String(wersja));
    let bundle_val = wymagany(a, "bundle")?;
    let bundle = napis_wymagany(bundle_val, "bundle")?;
    wynik.insert("bundle_ios".to_owned(), bundle_val.clone());
    wynik.insert("pakiet_android".to_owned(), Value::String(bundle.replace('-', "_")));
    wynik.insert(
        "wlasciciel_expo".to_owned(),
        m.get("wlasciciel_expo")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new())),
    );
    wynik.insert(
        "expo_project_id".to_owned(),
        m.get("expo_project_id")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new())),
    );
    let kz_mapa = mapa(kz, "get")?;
    wynik.insert(
        "tablet".to_owned(),
        Value::Bool(kz_mapa.get("tablet").is_some_and(prawdziwa)),
    );
    wynik.insert(
        "opis".to_owned(),
        m.get("opis").cloned().unwrap_or_else(|| Value::String(String::new())),
    );
    let mut firma = Map::new();
    for klucz in [
        "nazwa",
        "adres",
        "email",
        "telefon",
        "strona",
        "prywatnosc_url",
        "usuwanie_konta_url",
    ] {
        let v = wartosc_firmy(f, klucz).map(tekst).unwrap_or_default();
        firma.insert(klucz.to_owned(), Value::String(v));
    }
    wynik.insert("firma".to_owned(), Value::Object(firma));
    wynik.insert("funkcje".to_owned(), wymagany(kz, "funkcje")?.clone());
    let kolor = napis_wymagany(wymagany(a, "kolor_glowny")?, "kolor_glowny")?;
    let mut kolory = Map::new();
    kolory.insert("glowny".to_owned(), Value::String(kolor.to_uppercase()));
    kolory.insert("tlo_ikony".to_owned(), Value::String(kolor.to_uppercase()));
    wynik.insert("kolory".to_owned(), Value::Object(kolory));
    wynik.insert("uprawnienia_ios".to_owned(), wymagany(kz, "uprawnienia_ios")?.clone());
    wynik.insert("wtyczki".to_owned(), wymagany(kz, "wtyczki")?.clone());
    wynik.insert(
        "zablokowane_uprawnienia_android".to_owned(),
        wymagany(kz, "zablokowane_uprawnienia_android")?.clone(),
    );
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------ procesy i pliki szablonu

fn uruchom_argv(
    argv: &[String],
    cwd: Option<&Path>,
    env: Option<&[(String, String)]>,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladAplikacji> {
    let Some((program, reszta)) = argv.split_first() else {
        return Err(BladAplikacji::IndexError("list index out of range".to_owned()));
    };
    let mut cmd = Command::new(program.as_str());
    cmd.args(reszta.iter().map(String::as_str));
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    if let Some(env) = env {
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k.as_str(), v.as_str());
        }
    }
    let limit = Duration::from_secs(u64::try_from(timeout.max(0)).unwrap_or(0));
    let wynik = {
        let mut przerwanie_e =
            || -> Result<(), BladAplikacji> { przerwanie().map_err(|e| BladAplikacji::Rdzen(Blad::bez_sciezki(e))) };
        let mut sen = |s: f64| -> Result<(), BladAplikacji> { proces::spij::<BladAplikacji>(s) };
        proces::wynik::<BladAplikacji>(
            &mut cmd,
            limit,
            false,
            Some(Duration::from_millis(500)),
            &mut przerwanie_e,
            &mut sen,
        )
    };
    match wynik {
        Err(e) => Err(e),
        Ok(Err(e)) => Err(BladAplikacji::Rdzen(Blad::systemu(e, Path::new(program.as_str())))),
        Ok(Ok(None)) => Err(BladAplikacji::Timeout {
            cmd: argv.to_vec(),
            timeout,
        }),
        Ok(Ok(Some(out))) => Ok(WynikProcesu {
            argv: argv.to_vec(),
            returncode: proces::kod(out.status),
            stdout: proces::tekst(&out.stdout),
            stderr: proces::tekst(&out.stderr),
        }),
    }
}

fn uruchom_ml(
    z: &mut dyn Zaleznosci,
    cmd: &[String],
    cwd: &Path,
    env: Option<&[(String, String)]>,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let argv = z.polecenie(cmd)?;
    let mut srodowisko = z.env_procesu()?;
    srodowisko.push(("CI".to_owned(), "1".to_owned()));
    srodowisko.push(("EXPO_NO_TELEMETRY".to_owned(), "1".to_owned()));
    if let Some(env) = env {
        srodowisko.extend(env.iter().cloned());
    }
    uruchom_argv(&argv, Some(cwd), Some(&srodowisko), timeout, przerwanie)
}

fn uruchom_bez_zaleznosci(
    argv: &[String],
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladAplikacji> {
    uruchom_argv(argv, None, None, timeout, przerwanie)
}

fn ekran_usuwania(
    kat: &Path,
    konta: bool,
    szablon: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let ekran = zlacz_wiele(kat, &["src", "app", "usun-konto.tsx"]);
    let modul = zlacz_wiele(kat, &["src", "lib", "konto.ts"]);
    let uklad = zlacz_wiele(kat, &["src", "app", "_layout.tsx"]);
    const LINIA: &str = "        <Stack.Screen name=\"usun-konto\" options={{ title: 'Usuń konto' }} />\n";
    let mut tekst = czytaj_tekst(&uklad)?;
    if konta {
        if !ekran.exists() {
            kopiuj_plik(&zlacz_wiele(szablon, &["src", "app", "usun-konto.tsx"]), &ekran)?;
        }
        if !modul.exists() {
            kopiuj_plik(&zlacz_wiele(szablon, &["src", "lib", "konto.ts"]), &modul)?;
        }
        if !tekst.contains("name=\"usun-konto\"") {
            tekst = tekst.replace("      </Stack>\n", &format!("{LINIA}      </Stack>\n"));
        }
    } else {
        usun_plik(&ekran)?;
        if modul.exists() {
            let zrodla = rglob(&zlacz(kat, "src"), &|p: &Path| {
                p.file_name()
                    .map(|n| n.to_string_lossy().contains(".ts"))
                    .unwrap_or(false)
            })?;
            let mut uzywany = false;
            for p in zrodla {
                sprawdz_sygnal(przerwanie)?;
                if p == modul {
                    continue;
                }
                if czytaj_tekst_replace(&p)?.contains("@/lib/konto") {
                    uzywany = true;
                    break;
                }
            }
            if !uzywany {
                usun_plik(&modul)?;
            }
        }
        tekst = splitlines_keepends(&tekst)
            .into_iter()
            .filter(|l| !l.contains("name=\"usun-konto\""))
            .collect();
    }
    zapisz_tekst(&uklad, &tekst)
}

fn modul_powiadomien(
    kat: &Path,
    wlaczony: bool,
    moduly: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let zrodlo = zlacz(moduly, "powiadomienia");
    let pliki_abs = rglob(&zrodlo, &|_| true)?;
    let mut pliki = Vec::with_capacity(pliki_abs.len());
    for p in &pliki_abs {
        pliki.push(wzgledna(p, &zrodlo).map_err(BladAplikacji::Rdzen)?);
    }
    let uklad = zlacz_wiele(kat, &["src", "app", "_layout.tsx"]);
    let wiecej = zlacz_wiele(kat, &["src", "app", "(tabs)", "wiecej.tsx"]);
    const LINIA: &str = "        <Stack.Screen name=\"przypomnienia\" options={{ title: 'Przypomnienia' }} />\n";
    let mut tu = czytaj_tekst(&uklad)?;
    let mut tw = czytaj_tekst(&wiecej)?;
    if wlaczony {
        for rel in &pliki {
            sprawdz_sygnal(przerwanie)?;
            let cel = zlacz(kat, rel);
            if let Some(rodzic) = cel.parent() {
                mkdir(rodzic, true, true)?;
            }
            if !cel.exists() {
                kopiuj_plik(&zlacz(&zrodlo, rel), &cel)?;
            }
        }
        if !tu.contains("name=\"przypomnienia\"") {
            tu = tu.replace("      </Stack>\n", &format!("{LINIA}      </Stack>\n"));
        }
        if !tw.contains("'/przypomnienia'") {
            let kotwica = splitlines_keepends(&tw)
                .into_iter()
                .find(|l| l.contains("router.push('/prywatnosc')"));
            let Some(kotwica) = kotwica else {
                return Err(blad(
                    "wiecej.tsx bez wiersza „Prywatność”: nie wiem, gdzie dodać „Przypomnienia”",
                ));
            };
            tw = tw.replace(&kotwica, &format!("{kotwica}{WIERSZ_PRZYPOMNIEN}"));
        }
    } else {
        for rel in &pliki {
            sprawdz_sygnal(przerwanie)?;
            usun_plik(&zlacz(kat, rel))?;
        }
        tu = splitlines_keepends(&tu)
            .into_iter()
            .filter(|l| !l.contains("name=\"przypomnienia\""))
            .collect();
        tw = splitlines_keepends(&tw)
            .into_iter()
            .filter(|l| !l.contains("'/przypomnienia'"))
            .collect();
    }
    zapisz_tekst(&uklad, &tu)?;
    zapisz_tekst(&wiecej, &tw)
}

fn sprawdz_ocen(
    z: &mut dyn Zaleznosci,
    zg: &Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let w = z.zgodnosc_ocen(zg)?;
    sprawdz_sygnal(przerwanie)?;
    let bledy = wymagany(&w, "bledy")?;
    if prawdziwa(bledy) {
        let lista = lista_napisow(bledy)?;
        if !lista.is_empty() {
            return Err(blad(format!("profil zgodności ma błędy: {}", lista.join("; "))));
        }
    }
    Ok(w)
}

fn sprawdz_konfiguracje_w(a: &Value, w: &Value) -> Result<(), BladAplikacji> {
    let kz = wymagany(w, "konfiguracja")?;
    let funkcje = wymagany(kz, "funkcje")?;
    let konta = prawdziwa(wymagany(funkcje, "konta")?);
    let bledy = sprawdz_konfiguracje(a, konta)?;
    if !bledy.is_empty() {
        return Err(blad(format!("konfiguracja aplikacji: {}", bledy.join("; "))));
    }
    Ok(())
}

// ------------------------------------------------------------------ operacje

pub fn ikony(
    tu: &Path,
    kat: &Path,
    a: &Value,
    logo: Option<&Path>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let kolor = napis_wymagany(wymagany(a, "kolor_glowny")?, "kolor_glowny")?;
    let nazwa = napis_wymagany(wymagany(a, "nazwa")?, "nazwa")?;
    let mut cmd = vec![
        "node".to_owned(),
        sciezka_str(&zlacz(tu, "ikony.cjs")),
        "--out".to_owned(),
        sciezka_str(&zlacz(kat, "assets")),
        "--kolor".to_owned(),
        kolor.to_owned(),
        "--litery".to_owned(),
        inicjaly(nazwa),
    ];
    if let Some(logo) = logo {
        let pelna = system::realpath(logo.as_os_str()).map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, logo)))?;
        cmd.push("--logo".to_owned());
        cmd.push(sciezka_str(&system::pathlib(pelna.as_os_str())));
    }
    let r = uruchom_ml(z, &cmd, kat, None, 180, przerwanie)?;
    if r.returncode != 0 {
        return Err(blad(format!(
            "ikony.cjs: {}",
            koncowka(system::py_strip(&r.stderr), 600)
        )));
    }
    let stripped = system::py_strip(&r.stdout);
    let linie_stdout = linie(stripped);
    let Some(ostatnia) = linie_stdout.last().map(|l| (*l).to_owned()) else {
        return Ok(Vec::new());
    };
    if ostatnia.is_empty() {
        return Ok(Vec::new());
    }
    let parsed = match parsuj_json(&ostatnia) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let Some(mapa_odp) = parsed.as_object() else {
        return Ok(Vec::new());
    };
    let uwagi = match mapa_odp.get("uwagi") {
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(v) if prawdziwa(v) => lista_napisow(v)?,
        _ => Vec::new(),
    };
    Ok(uwagi)
}

pub fn ustaw(
    kat: &Path,
    a: &Value,
    zg: &Value,
    logo: Option<&Path>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    let w = sprawdz_ocen(z, zg, przerwanie)?;
    sprawdz_konfiguracje_w(a, &w)?;
    let kz = wymagany(&w, "konfiguracja")?;

    let stara_sciezka = zlacz(kat, "jarvo.app.json");
    let stara = if stara_sciezka.exists() {
        czytaj_json(&stara_sciezka)?
    } else {
        Value::Object(Map::new())
    };
    let mut a2 = match a {
        Value::Object(m) => m.clone(),
        inne => {
            return Err(BladAplikacji::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(inne)),
            )));
        }
    };
    let expo = match a2.get("expo_project_id") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => {
            let stara_mapa = mapa(&stara, "get")?;
            stara_mapa
                .get("expo_project_id")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()))
        }
    };
    a2.insert("expo_project_id".to_owned(), expo);
    let app = jarvo_app(&Value::Object(a2), kz)?;
    zapisz_json(&stara_sciezka, &app)?;

    let kolor = napis_wymagany(wymagany(a, "kolor_glowny")?, "kolor_glowny")?;
    let p = paleta(kolor)?;
    zapisz_tekst(&zlacz_wiele(kat, &["src", "theme", "kolory.ts"]), &kolory_ts(&p)?)?;
    let locales = zlacz(kat, "locales");
    mkdir(&locales, false, true)?;
    let mut pl = Map::new();
    pl.insert("CFBundleDisplayName".to_owned(), wymagany(a, "nazwa")?.clone());
    let upr_ios = wymagany(kz, "uprawnienia_ios")?;
    for (k, v) in mapa(upr_ios, "items")? {
        pl.insert(k.clone(), v.clone());
    }
    zapisz_json(&zlacz(&locales, "pl.json"), &Value::Object(pl))?;

    let pkg_sciezka = zlacz(kat, "package.json");
    let mut pkg = czytaj_json(&pkg_sciezka)?;
    match &mut pkg {
        Value::Object(m) => {
            m.insert("name".to_owned(), wymagany(a, "slug")?.clone());
        }
        inne => {
            return Err(BladAplikacji::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            )));
        }
    }
    zapisz_json(&pkg_sciezka, &pkg)?;

    let funkcje = wymagany(kz, "funkcje")?;
    let konta = prawdziwa(wymagany(funkcje, "konta")?);
    ekran_usuwania(kat, konta, &z.szablon(), przerwanie)?;
    let paczki = wymagany(kz, "paczki")?;
    let powiadomienia = zawiera_klucz(paczki, "expo-notifications")?;
    modul_powiadomien(kat, powiadomienia, &z.moduly(), przerwanie)?;
    let uwagi = z.ikony(kat, a, logo, przerwanie)?;
    let mut wynik = Map::new();
    wynik.insert("paleta".to_owned(), p);
    wynik.insert("zgodnosc".to_owned(), w);
    wynik.insert(
        "uwagi".to_owned(),
        Value::Array(uwagi.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(wynik))
}

fn posprzataj_nowa(kat: &Path, istnial: bool) -> Result<(), BladAplikacji> {
    if istnial {
        let wpisy = fs::read_dir(kat).map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, kat)))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, kat)))?;
            let p = wpis.path();
            if p.is_dir() {
                usun_drzewo(&p)?;
            } else {
                usun_plik(&p)?;
            }
        }
        Ok(())
    } else {
        usun_drzewo(kat)
    }
}

pub fn nowa(
    kat: &Path,
    a: &Value,
    zg: &Value,
    logo: Option<&Path>,
    instaluj: bool,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    if kat.exists() {
        let mut wpisy = fs::read_dir(kat).map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, kat)))?;
        match wpisy.next() {
            Some(Ok(_)) => {
                return Err(blad(format!(
                    "{} nie jest pusty (do zmian w istniejącej aplikacji: `ustaw`)",
                    sciezka_str(kat)
                )));
            }
            Some(Err(e)) => return Err(BladAplikacji::Rdzen(Blad::systemu(e, kat))),
            None => {}
        }
    }
    let w = sprawdz_ocen(z, zg, przerwanie)?;
    sprawdz_konfiguracje_w(a, &w)?;
    let istnial = kat.exists();
    kopiuj_drzewo(&z.szablon(), kat, przerwanie)?;
    let gotowa = z.ustaw(kat, a, zg, logo, przerwanie).and_then(|wynik| {
        if instaluj {
            zainstaluj_paczki(kat, &wynik, z, przerwanie)?;
        }
        Ok(wynik)
    });
    let wynik = match gotowa {
        Ok(w) => w,
        Err(e) => {
            if !czy_przerwanie(&e) {
                posprzataj_nowa(kat, istnial)?;
            }
            return Err(e);
        }
    };
    if system::ktory(OsStr::new("git"), None).is_some() && !zlacz(kat, ".git").exists() {
        let _ = uruchom_ml(
            z,
            &["git".to_owned(), "init".to_owned(), "-q".to_owned()],
            kat,
            None,
            30,
            przerwanie,
        )?;
    }
    Ok(wynik)
}

/// `npm install` i `expo install` nowej aplikacji.
fn zainstaluj_paczki(
    kat: &Path,
    wynik: &Value,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladAplikacji> {
    let r = uruchom_ml(
        z,
        &[
            "npm".to_owned(),
            "install".to_owned(),
            "--no-audit".to_owned(),
            "--no-fund".to_owned(),
            "--loglevel=error".to_owned(),
        ],
        kat,
        None,
        1200,
        przerwanie,
    )?;
    if r.returncode != 0 {
        return Err(blad(format!(
            "npm install: {}",
            koncowka(system::py_strip(&r.stderr), 800)
        )));
    }
    let paczki_val = wymagany(wymagany(wymagany(wynik, "zgodnosc")?, "konfiguracja")?, "paczki")?;
    if prawdziwa(paczki_val) {
        let lista = lista_napisow(paczki_val)?;
        let mut cmd = vec!["npx".to_owned(), "expo".to_owned(), "install".to_owned()];
        cmd.extend(lista.iter().cloned());
        let r = uruchom_ml(z, &cmd, kat, None, 1200, przerwanie)?;
        if r.returncode != 0 {
            return Err(blad(format!(
                "expo install {}: {}",
                lista.join(" "),
                koncowka(system::py_strip(&r.stderr), 800)
            )));
        }
    }
    Ok(())
}

pub(crate) fn zasady_jarvo(
    kat: &Path,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let app_sciezka = zlacz(kat, "jarvo.app.json");
    let app = if app_sciezka.exists() {
        czytaj_json(&app_sciezka)?
    } else {
        Value::Object(Map::new())
    };
    let mut k: Vec<Value> = Vec::new();
    let mut sa_bledy = false;
    for rel in WYMAGANE {
        sprawdz_sygnal(przerwanie)?;
        if !zlacz(kat, rel).exists() {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("J-PLIKI".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "opis".to_owned(),
                Value::String(format!("brak {rel} (element zgodności z szablonu)")),
            );
            k.push(Value::Object(m));
            sa_bledy = true;
        }
    }
    let konta = match pole(&app, "funkcje")? {
        Some(f) if prawdziwa(f) => pole(f, "konta")?.is_some_and(prawdziwa),
        _ => false,
    };
    if konta && !zlacz_wiele(kat, &["src", "app", "usun-konto.tsx"]).exists() {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String("J-USUWANIE".to_owned()));
        m.insert("ok".to_owned(), Value::Bool(false));
        m.insert(
            "opis".to_owned(),
            Value::String("aplikacja ma konta, a nie ma ekranu Usuń konto (Apple 5.1.1(v))".to_owned()),
        );
        k.push(Value::Object(m));
        sa_bledy = true;
    }
    let zrodla = rglob(&zlacz(kat, "src"), &|p: &Path| {
        let suf = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        matches!(suf, "ts" | "tsx" | "js" | "jsx")
    })?;
    let mut kod: Vec<(PathBuf, String)> = Vec::with_capacity(zrodla.len());
    for p in zrodla {
        sprawdz_sygnal(przerwanie)?;
        let t = czytaj_tekst_replace(&p)?;
        kod.push((p, t));
    }
    let mut importy: BTreeSet<String> = BTreeSet::new();
    for (_, t) in &kod {
        for cap in IMPORTY_RE.captures_iter(t) {
            if let Some(m) = cap.get(1) {
                importy.insert(m.as_str().to_owned());
            }
        }
    }
    let puste_uprawnienia = Value::Object(Map::new());
    let plist = match pole(&app, "uprawnienia_ios")? {
        Some(v) if prawdziwa(v) => v,
        _ => &puste_uprawnienia,
    };
    let modul_do_klucza = z.modul_do_klucza()?;
    for (modul, klucz) in &modul_do_klucza {
        sprawdz_sygnal(przerwanie)?;
        let uzywa = importy
            .iter()
            .any(|i| i == modul || i.starts_with(&format!("{modul}/")));
        if uzywa && !zawiera_klucz(plist, klucz)? {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("J-UPRAWNIENIA".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "opis".to_owned(),
                Value::String(format!(
                    "kod używa {modul}, a w profilu zgodności nie ma uprawnienia z opisem {klucz} (Apple 5.1.1(ii))"
                )),
            );
            k.push(Value::Object(m));
            sa_bledy = true;
        }
    }
    let pkg_sciezka = zlacz(kat, "package.json");
    let pkg = if pkg_sciezka.exists() {
        czytaj_json(&pkg_sciezka)?
    } else {
        Value::Object(Map::new())
    };
    let zaleznosci = zbior_kluczy(pole(&pkg, "dependencies")?);
    for (modul, klucz) in &modul_do_klucza {
        sprawdz_sygnal(przerwanie)?;
        if zawiera_klucz(plist, klucz)? && !zaleznosci.contains(modul) && !importy.contains(modul) {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("J-UPRAWNIENIA-ZBEDNE".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "opis".to_owned(),
                Value::String(format!(
                    "opis {klucz} bez modułu {modul}: zbędne uprawnienie (Apple 5.1.1(iii), Google Play)"
                )),
            );
            k.push(Value::Object(m));
            sa_bledy = true;
        }
    }
    for (p, t) in &kod {
        sprawdz_sygnal(przerwanie)?;
        for (idx, (_, nazwa)) in SEKRETY.iter().copied().enumerate() {
            if SEKRETY_RE[idx].is_match(t) {
                let mut m = Map::new();
                m.insert("id".to_owned(), Value::String("J-SEKRET".to_owned()));
                m.insert("ok".to_owned(), Value::Bool(false));
                m.insert(
                    "opis".to_owned(),
                    Value::String(format!(
                        "{}: {nazwa} w kodzie aplikacji (trafia do paczki)",
                        wzgledna_posix(p, kat)?
                    )),
                );
                k.push(Value::Object(m));
                sa_bledy = true;
            }
        }
    }
    let mut wzorce = {
        let mut bridge = PaczkiZaleznosci { z: &mut *z };
        profiles_paczki::zaufane(Some(kat), &mut bridge, przerwanie).map_err(BladAplikacji::Rdzen)?
    };
    wzorce.extend(profiles_paczki::POPULARNE.iter().map(|w| (*w).to_owned()));
    let mut nazwy = zbior_kluczy(pole(&pkg, "dependencies")?);
    nazwy.extend(zbior_kluczy(pole(&pkg, "devDependencies")?));
    for nazwa in nazwy {
        sprawdz_sygnal(przerwanie)?;
        if let Some(wzor) = profiles_paczki::podszycie(&nazwa, &wzorce) {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("J-PACZKA".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "opis".to_owned(),
                Value::String(format!(
                    "package.json: {nazwa} prawie jak {wzor} (literówka albo podszycie)"
                )),
            );
            k.push(Value::Object(m));
            sa_bledy = true;
        }
    }
    let mut todo: Vec<String> = Vec::new();
    for (p, t) in &kod {
        let rel = wzgledna_posix(p, kat)?;
        for (i, l) in linie(t).iter().enumerate() {
            if l.contains("JARVO-TODO") {
                todo.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    let opis_todo = if todo.is_empty() {
        "brak znaczników JARVO-TODO".to_owned()
    } else {
        format!(
            "znaczniki JARVO-TODO: {} ({}); blokują wydanie, nie podgląd",
            todo.len(),
            todo.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        )
    };
    let mut todo_map = Map::new();
    todo_map.insert("id".to_owned(), Value::String("J-TODO".to_owned()));
    todo_map.insert("ok".to_owned(), Value::Bool(true));
    todo_map.insert("ostrz".to_owned(), Value::Bool(!todo.is_empty()));
    todo_map.insert("opis".to_owned(), Value::String(opis_todo));
    k.push(Value::Object(todo_map));
    for (p, t) in &kod {
        if EXPO_PUBLIC_RE.is_match(t) {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("J-PUBLIC".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "opis".to_owned(),
                Value::String(format!(
                    "{}: zmienna EXPO_PUBLIC_ z sekretem (trafia do paczki)",
                    wzgledna_posix(p, kat)?
                )),
            );
            k.push(Value::Object(m));
            sa_bledy = true;
        }
    }
    if !sa_bledy {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String("J-ZASADY".to_owned()));
        m.insert("ok".to_owned(), Value::Bool(true));
        m.insert(
            "opis".to_owned(),
            Value::String("elementy zgodności, uprawnienia i sekrety: bez uwag".to_owned()),
        );
        k.insert(0, Value::Object(m));
    }
    Ok(k)
}

struct KrokSprawdzania<'a> {
    id: &'a str,
    opis: &'a str,
    cmd: &'a [&'a str],
    timeout: i64,
}

fn krok_sprawdzania(
    z: &mut dyn Zaleznosci,
    kat: &Path,
    krok: KrokSprawdzania<'_>,
    wyniki: &mut Vec<Value>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladAplikacji> {
    let start = Instant::now();
    let cmd_vec: Vec<String> = krok.cmd.iter().map(|s| (*s).to_owned()).collect();
    let (ok, wyj) = match uruchom_ml(z, &cmd_vec, kat, None, krok.timeout, przerwanie) {
        Ok(r) => (r.returncode == 0, system::py_strip(&(r.stdout + &r.stderr)).to_owned()),
        Err(BladAplikacji::Timeout { timeout: t, .. }) => (false, format!("przekroczony czas {t} s")),
        Err(e) => return Err(e),
    };
    let czas = zaokraglij(start.elapsed().as_secs_f64(), 1);
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(krok.id.to_owned()));
    m.insert("ok".to_owned(), Value::Bool(ok));
    m.insert("opis".to_owned(), Value::String(krok.opis.to_owned()));
    m.insert("czas_s".to_owned(), liczba_f64(czas));
    m.insert("wyjscie".to_owned(), Value::String(koncowka(&wyj, 1500)));
    wyniki.push(Value::Object(m));
    Ok(())
}

pub fn sprawdz(
    kat: &Path,
    siec: bool,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let mut wyniki: Vec<Value> = Vec::new();
    if !zlacz(kat, "node_modules").exists() {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String("INSTALACJA".to_owned()));
        m.insert("ok".to_owned(), Value::Bool(false));
        m.insert(
            "opis".to_owned(),
            Value::String("brak node_modules: `npm install` w katalogu aplikacji".to_owned()),
        );
        wyniki.push(Value::Object(m));
    } else {
        krok_sprawdzania(
            z,
            kat,
            KrokSprawdzania {
                id: "TYPY",
                opis: "TypeScript bez błędów (tsc --noEmit)",
                cmd: &["npx", "tsc", "--noEmit"],
                timeout: 600,
            },
            &mut wyniki,
            przerwanie,
        )?;
        krok_sprawdzania(
            z,
            kat,
            KrokSprawdzania {
                id: "LINT",
                opis: "ESLint (expo lint)",
                cmd: &["npx", "expo", "lint"],
                timeout: 600,
            },
            &mut wyniki,
            przerwanie,
        )?;
        krok_sprawdzania(
            z,
            kat,
            KrokSprawdzania {
                id: "WERSJE",
                opis: "wersje paczek zgodne z SDK (expo install --check)",
                cmd: &["npx", "expo", "install", "--check"],
                timeout: 600,
            },
            &mut wyniki,
            przerwanie,
        )?;
        if siec {
            let doctor = z.doctor();
            krok_sprawdzania(
                z,
                kat,
                KrokSprawdzania {
                    id: "DOCTOR",
                    opis: "expo-doctor (konfiguracja, zależności, React Native Directory)",
                    cmd: &["npx", "--yes", doctor.as_str()],
                    timeout: 300,
                },
                &mut wyniki,
                przerwanie,
            )?;
            let zaleznosci = {
                let mut bridge = PaczkiZaleznosci { z: &mut *z };
                profiles_paczki::zaleznosci(kat, siec, &mut bridge, przerwanie).map_err(BladAplikacji::Rdzen)?
            };
            let mut zle: Vec<&Value> = Vec::new();
            for w in &zaleznosci {
                let wynik = wymagany(w, "wynik")?;
                let tekst_wynik = wynik.as_str().unwrap_or("");
                if tekst_wynik == "blad" || tekst_wynik == "?" {
                    zle.push(w);
                }
            }
            let mut linie_zle = Vec::new();
            for w in zle.iter().copied() {
                let nazwa = tekst_pythona(wymagany(w, "paczka")?);
                let powody = lista_napisow(wymagany(w, "powody")?)?;
                linie_zle.push(format!("{nazwa}: {}", powody.join("; ")));
            }
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String("PACZKI".to_owned()));
            m.insert("ok".to_owned(), Value::Bool(zle.is_empty()));
            m.insert(
                "opis".to_owned(),
                Value::String(
                    "paczki npm: rejestr, wiek, pobrania, skrypty instalacyjne (jarvo skrypt paczki)".to_owned(),
                ),
            );
            m.insert("wyjscie".to_owned(), Value::String(linie_zle.join("\n")));
            wyniki.push(Value::Object(m));
        }
    }
    let zasady = zasady_jarvo(kat, z, przerwanie)?;
    wyniki.extend(zasady);
    let mut zle_id: Vec<String> = Vec::new();
    for w in &wyniki {
        let ok = prawdziwa(wymagany(w, "ok")?);
        if !ok {
            zle_id.push(tekst(wymagany(w, "id")?));
        }
    }
    let podsumowanie = format!(
        "{}/{} kontroli OK{}",
        wyniki.len().saturating_sub(zle_id.len()),
        wyniki.len(),
        if zle_id.is_empty() {
            String::new()
        } else {
            format!("; nie przeszły: {}", zle_id.join(", "))
        }
    );
    let mut m = Map::new();
    m.insert("katalog".to_owned(), Value::String(as_posix(kat)));
    m.insert("ok".to_owned(), Value::Bool(zle_id.is_empty()));
    m.insert("kontrole".to_owned(), Value::Array(wyniki));
    m.insert("podsumowanie".to_owned(), Value::String(podsumowanie));
    Ok(Value::Object(m))
}

pub(crate) fn eksport(
    kat: &Path,
    baza: Option<&str>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<PathBuf, BladAplikacji> {
    let env: Vec<(String, String)> = baza
        .filter(|b| !b.is_empty())
        .map(|b| vec![("JARVO_BASE_URL".to_owned(), b.to_owned())])
        .unwrap_or_default();
    let cmd = vec![
        "npx".to_owned(),
        "expo".to_owned(),
        "export".to_owned(),
        "-p".to_owned(),
        "web".to_owned(),
        "--output-dir".to_owned(),
        "dist-web".to_owned(),
        "--clear".to_owned(),
    ];
    let r = uruchom_ml(z, &cmd, kat, Some(&env), 1200, przerwanie)?;
    let dist = zlacz(kat, "dist-web");
    if r.returncode != 0 || !zlacz(&dist, "index.html").exists() {
        return Err(blad(format!(
            "expo export: {}",
            koncowka(system::py_strip(&(r.stdout + &r.stderr)), 1500)
        )));
    }
    Ok(dist)
}

fn jarvo_link(z: &mut dyn Zaleznosci, program: String) -> Result<Vec<String>, BladAplikacji> {
    let mut kandydaci: Vec<String> = Vec::new();
    if let Some(repo) = z.env_zmienna("JARVO_REPO")?
        && !repo.is_empty()
    {
        kandydaci.push(repo);
    }
    let tu = z.tu();
    if let Some(repo) = tu.ancestors().nth(3) {
        kandydaci.push(sciezka_str(repo));
    }
    for kandydat in kandydaci {
        let p = zlacz_wiele(Path::new(&kandydat), &["scripts", "jarvo_link.py"]);
        if p.exists() {
            return Ok(vec![program, sciezka_str(&p)]);
        }
    }
    Err(blad("nie znaleziono scripts/jarvo_link.py (repo floty)"))
}

pub(crate) fn link_z_procesu(
    sciezka: &Path,
    program: String,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladAplikacji> {
    let mut argv = jarvo_link(z, program)?;
    argv.push(sciezka_str(sciezka));
    let r = uruchom_bez_zaleznosci(&argv, 60, przerwanie)?;
    if r.returncode != 0 {
        return Err(blad(format!("jarvo_link: {}", system::py_strip(&r.stderr))));
    }
    let wyj = system::py_strip(&r.stdout);
    let linie_wyj = linie(wyj);
    linie_wyj
        .last()
        .map(|l| (*l).to_owned())
        .ok_or_else(|| BladAplikacji::IndexError("list index out of range".to_owned()))
}

pub(crate) fn link_aplikacji(url: &str) -> String {
    if url.ends_with("/index.html") {
        url[..url.len() - "index.html".len()].to_owned()
    } else {
        url.to_owned()
    }
}

fn urlsplit_path(url: &str) -> &str {
    let url = url.trim_matches(|c: char| c <= ' ');
    let bez_fragmentu = url.split('#').next().unwrap_or("");
    let bez_zapytania = bez_fragmentu.split('?').next().unwrap_or("");
    if let Some(idx) = bez_zapytania.find("://") {
        let po = &bez_zapytania[idx + 3..];
        return match po.find('/') {
            Some(k) => &po[k..],
            None => "",
        };
    }
    if let Some(po) = bez_zapytania.strip_prefix("//") {
        return match po.find('/') {
            Some(k) => &po[k..],
            None => "",
        };
    }
    bez_zapytania
}

pub(crate) fn token_z_linku(url: &str) -> String {
    let sciezka = urlsplit_path(url).trim_start_matches('/');
    sciezka.split('/').next().unwrap_or("").to_owned()
}

fn procent_odkoduj(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0usize;
    while i < bajty.len() {
        if bajty[i] == b'%'
            && i + 2 < bajty.len()
            && let (Some(a), Some(b)) = (hex_cyfra(bajty[i + 1]), hex_cyfra(bajty[i + 2]))
        {
            wynik.push(a * 16 + b);
            i += 3;
            continue;
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn hex_cyfra(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn quote_plus(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            wynik.push(char::from(b));
        } else if b == b' ' {
            wynik.push('+');
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    wynik
}

/// `_Spa.translate_path`: `/<prefiks>/…` → `dist-web/…`, nieznane trasy → `index.html`.
pub(crate) fn spa_sciezka(katalog: &str, prefiks: &str, path: &str) -> String {
    let sciezka_bez = procent_odkoduj(urlsplit_path(path));
    let sciezka = if !prefiks.is_empty() && sciezka_bez.starts_with(prefiks) {
        let reszta = &sciezka_bez[prefiks.len()..];
        if reszta.is_empty() {
            "/".to_owned()
        } else {
            reszta.to_owned()
        }
    } else {
        sciezka_bez
    };
    let rel = sciezka.trim_start_matches('/');
    // `..`, a na Windows też `\` i litera dysku wyprowadzałyby poza katalog aplikacji
    let w_katalogu = Path::new(rel)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    let mut plik = zlacz(Path::new(katalog), rel);
    if !w_katalogu || !plik.is_file() {
        plik = zlacz(Path::new(katalog), "index.html");
    }
    sciezka_str(&plik)
}

/// Lokalny serwer podglądu aplikacji: `/<prefiks>/…` → katalog `dist-web`, nieznane trasy → `index.html`.
#[derive(Debug)]
pub struct SerwerSpa {
    port: u16,
    stop: Arc<AtomicBool>,
    watek: Option<JoinHandle<()>>,
}

impl SerwerSpa {
    pub fn nowy(
        katalog: &Path,
        prefiks: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Self, BladAplikacji> {
        sprawdz_sygnal(przerwanie)?;
        let gniazdo = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| BladAplikacji::Rdzen(Blad::bez_sciezki(e)))?;
        gniazdo
            .set_nonblocking(true)
            .map_err(|e| BladAplikacji::Rdzen(Blad::bez_sciezki(e)))?;
        let port = gniazdo
            .local_addr()
            .map_err(|e| BladAplikacji::Rdzen(Blad::bez_sciezki(e)))?
            .port();
        let katalog = katalog.to_path_buf();
        let prefiks = prefiks.trim_end_matches('/').to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_watek = Arc::clone(&stop);
        let watek = std::thread::spawn(move || {
            while !stop_watek.load(Ordering::SeqCst) {
                match gniazdo.accept() {
                    Ok((strumien, _)) => {
                        // Windows i macOS: połączenie dziedziczy po nasłuchu tryb bez czekania
                        let _ = strumien.set_nonblocking(false);
                        let katalog = katalog.clone();
                        let prefiks = prefiks.clone();
                        let _ = std::thread::spawn(move || {
                            let _ = obsluz_polaczenie(strumien, &katalog, &prefiks);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        let mut serwer = SerwerSpa {
            port,
            stop,
            watek: Some(watek),
        };
        if let Err(e) = sprawdz_sygnal(przerwanie) {
            serwer.shutdown();
            return Err(e);
        }
        Ok(serwer)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn shutdown(&mut self) {
        if let Some(watek) = self.watek.take() {
            self.stop.store(true, Ordering::SeqCst);
            let _ = watek.join();
        }
    }
}

impl Drop for SerwerSpa {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn obsluz_polaczenie(mut strumien: TcpStream, katalog: &Path, prefiks: &str) -> io::Result<()> {
    let _ = strumien.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = strumien.set_write_timeout(Some(Duration::from_secs(10)));
    let mut bufor = [0u8; 8192];
    let mut dane = Vec::new();
    loop {
        let n = strumien.read(&mut bufor)?;
        if n == 0 {
            break;
        }
        dane.extend_from_slice(&bufor[..n]);
        if dane.windows(4).any(|w| w == &b"\r\n\r\n"[..]) || dane.len() > 65536 {
            break;
        }
    }
    let tekst = String::from_utf8_lossy(&dane);
    let pierwsza = tekst.lines().next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next().unwrap_or("");
    let sciezka = czesci.next().unwrap_or("/");
    if metoda != "GET" && metoda != "HEAD" {
        return odpowiedz(
            &mut strumien,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"",
            metoda == "HEAD",
        );
    }
    let plik_tekst = spa_sciezka(&sciezka_str(katalog), prefiks, sciezka);
    let plik = Path::new(&plik_tekst);
    let (status, tresc) = match fs::read(plik) {
        Ok(d) => ("200 OK", d),
        Err(_) => ("404 Not Found", Vec::new()),
    };
    odpowiedz(&mut strumien, status, typ_zawartosci(plik), &tresc, metoda == "HEAD")
}

fn odpowiedz(strumien: &mut TcpStream, status: &str, typ: &str, tresc: &[u8], bez_tresci: bool) -> io::Result<()> {
    let naglowki = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        tresc.len()
    );
    strumien.write_all(naglowki.as_bytes())?;
    if !bez_tresci {
        strumien.write_all(tresc)?;
    }
    strumien.flush()
}

fn typ_zawartosci(p: &Path) -> &'static str {
    let rozszerzenie = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match rozszerzenie.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub(crate) fn zrzuty(
    url_bazowy: &str,
    out: &Path,
    trasy: &[String],
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    mkdir(out, true, true)?;
    let cmd = vec![
        "node".to_owned(),
        sciezka_str(&zlacz(&z.tu(), "zrzuty.cjs")),
        url_bazowy.to_owned(),
        sciezka_str(out),
        "--trasy".to_owned(),
        trasy.join(","),
    ];
    let r = uruchom_ml(z, &cmd, out, None, 600, przerwanie)?;
    let plik = zlacz(out, "zrzuty.json");
    if !(r.returncode == 0 || r.returncode == 1) || !plik.exists() {
        return Err(blad(format!(
            "zrzuty.cjs: {}",
            koncowka(system::py_strip(&(r.stdout + &r.stderr)), 1200)
        )));
    }
    czytaj_json(&plik)
}

pub(crate) fn podglad(
    kat: &Path,
    trasy: &[String],
    z_eksportem: bool,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    let dist = zlacz(kat, "dist-web");
    mkdir(&dist, false, true)?;
    let index = zlacz(&dist, "index.html");
    if !index.exists() {
        zapisz_tekst(&index, "<!doctype html><meta charset=utf-8><title>…</title>")?;
    }
    let url = z.link_hq(&dist, przerwanie)?;
    let token = token_z_linku(&url);
    if z_eksportem {
        eksport(kat, Some(&format!("/{token}")), z, przerwanie)?;
    }
    let url = link_aplikacji(&z.link_hq(&dist, przerwanie)?);
    let mut serwer = SerwerSpa::nowy(&dist, &format!("/{token}"), przerwanie)?;
    let port = serwer.port();
    let wynik_zrzutow = zrzuty(
        &format!("http://127.0.0.1:{port}/{token}"),
        &zlacz_wiele(kat, &["out", "zrzuty"]),
        trasy,
        z,
        przerwanie,
    );
    serwer.shutdown();
    let wynik = wynik_zrzutow?;
    let kontrole = pole(&wynik, "podsumowanie")?.cloned().unwrap_or(Value::Null);
    let mut m = Map::new();
    m.insert("link".to_owned(), Value::String(url));
    m.insert(
        "zrzuty".to_owned(),
        Value::String(as_posix(&zlacz_wiele(kat, &["out", "zrzuty"]))),
    );
    m.insert("kontrole".to_owned(), kontrole);
    m.insert("wynik".to_owned(), wynik);
    Ok(Value::Object(m))
}

pub(crate) fn eas(
    args: &[String],
    kat: &Path,
    env: Option<&[(String, String)]>,
    timeout: i64,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladAplikacji> {
    if !z.env_zmienna("EXPO_TOKEN")?.is_some_and(|v| !v.is_empty()) {
        return Err(blad(
            "brak EXPO_TOKEN (token robota z organizacji Expo właściciela, w .env profilu); właściciel tworzy go raz: expo.dev → organizacja → Settings → Robot users (rola Developer)",
        ));
    }
    let mut cmd = vec!["npx".to_owned(), "--yes".to_owned(), z.eas()];
    cmd.extend(args.iter().cloned());
    uruchom_ml(z, &cmd, kat, env, timeout, przerwanie)
}

struct TempKatalog {
    sciezka: PathBuf,
}

impl TempKatalog {
    fn nowy() -> Result<Self, BladAplikacji> {
        static LICZNIK: AtomicU64 = AtomicU64::new(0);
        let baza = std::env::temp_dir();
        for _ in 0..100 {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let p = baza.join(format!("jarvo-aplikacja-{}-{numer}", std::process::id()));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(TempKatalog { sciezka: p }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(BladAplikacji::Rdzen(Blad::systemu(e, &p))),
            }
        }
        Err(BladAplikacji::Rdzen(Blad::komunikat(
            Rodzaj::System,
            "nie udało się utworzyć katalogu tymczasowego",
        )))
    }

    fn sciezka(&self) -> &Path {
        &self.sciezka
    }
}

impl Drop for TempKatalog {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

pub(crate) fn projekt_expo(
    kat: &Path,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    let app_sciezka = zlacz(kat, "jarvo.app.json");
    let mut app = czytaj_json(&app_sciezka)?;
    let app_mapa = mapa(&app, "get")?;
    if let Some(v) = app_mapa.get("expo_project_id")
        && prawdziwa(v)
    {
        return Ok(v.clone());
    }
    if !app_mapa.get("wlasciciel_expo").is_some_and(prawdziwa) {
        return Err(blad(
            "brak `wlasciciel_expo` (organizacja Expo właściciela) w konfiguracji aplikacji",
        ));
    }
    let r = uruchom_ml(
        z,
        &[
            "npx".to_owned(),
            "expo".to_owned(),
            "config".to_owned(),
            "--json".to_owned(),
            "--type".to_owned(),
            "public".to_owned(),
        ],
        kat,
        None,
        180,
        przerwanie,
    )?;
    if r.returncode != 0 {
        return Err(blad(format!(
            "expo config: {}",
            koncowka(system::py_strip(&r.stderr), 600)
        )));
    }
    let expo_public = parsuj_json(&r.stdout).map_err(BladAplikacji::Rdzen)?;
    let tmp = TempKatalog::nowy()?;
    let mut app_json = Map::new();
    app_json.insert("expo".to_owned(), expo_public);
    zapisz_tekst(
        &zlacz(tmp.sciezka(), "app.json"),
        &dumps(&Value::Object(app_json), true, false, None),
    )?;
    let mut pkg = Map::new();
    pkg.insert("name".to_owned(), wymagany(&app, "slug")?.clone());
    pkg.insert("private".to_owned(), Value::Bool(true));
    zapisz_tekst(
        &zlacz(tmp.sciezka(), "package.json"),
        &dumps(&Value::Object(pkg), true, false, None),
    )?;
    let wlasciciel = tekst(wymagany(&app, "wlasciciel_expo")?);
    let r = eas(
        &[
            "init".to_owned(),
            "--account".to_owned(),
            wlasciciel,
            "--force".to_owned(),
            "--non-interactive".to_owned(),
            "--json".to_owned(),
        ],
        tmp.sciezka(),
        None,
        900,
        z,
        przerwanie,
    )?;
    drop(tmp);
    if r.returncode != 0 {
        return Err(blad(format!(
            "eas init: {}",
            koncowka(system::py_strip(&(r.stdout + &r.stderr)), 800)
        )));
    }
    let pid = wymagany(&parsuj_json(&r.stdout).map_err(BladAplikacji::Rdzen)?, "projectId")?.clone();
    if let Value::Object(m) = &mut app {
        m.insert("expo_project_id".to_owned(), pid.clone());
    }
    zapisz_json(&app_sciezka, &app)?;
    Ok(pid)
}

pub(crate) fn linki_expo_go(projekt: &str, grupa: &str) -> Value {
    let q = format!(
        "slug=exp&projectId={}&groupId={}",
        quote_plus(projekt),
        quote_plus(grupa)
    );
    let mut m = Map::new();
    m.insert(
        "qr_svg".to_owned(),
        Value::String(format!("https://qr.expo.dev/eas-update?{q}")),
    );
    m.insert(
        "url_tekst".to_owned(),
        Value::String(format!("https://qr.expo.dev/eas-update?{q}&format=url")),
    );
    Value::Object(m)
}

pub fn grupa_z_update(wyjscie: &str) -> Result<String, BladAplikacji> {
    let dane = if let Some(i) = wyjscie.find('[') {
        parsuj_json(&wyjscie[i..]).map_err(BladAplikacji::Rdzen)?
    } else {
        Value::Array(Vec::new())
    };
    let mut grupy = BTreeSet::new();
    match &dane {
        Value::Array(lista) => {
            for u in lista {
                if let Value::Object(m) = u
                    && let Some(v) = m.get("group")
                    && !v.is_null()
                {
                    match v {
                        Value::String(_) | Value::Number(_) | Value::Bool(_) => {
                            grupy.insert(tekst_pythona(v));
                        }
                        inne => {
                            return Err(BladAplikacji::Rdzen(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("unhashable type: '{}'", typ_pythona(inne)),
                            )));
                        }
                    }
                }
            }
        }
        Value::Object(_) | Value::String(_) => {}
        inne => {
            return Err(BladAplikacji::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    }
    if grupy.len() != 1 {
        return Err(blad(format!(
            "eas update: oczekiwana jedna grupa aktualizacji, jest {}",
            grupy.len()
        )));
    }
    Ok(grupy.into_iter().next().unwrap_or_default())
}

const STRONA_EXPO_GO: &str = r#"<!doctype html><html lang="pl"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>@@NAZWA@@: podgląd w Expo Go</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:520px;margin:32px auto;padding:0 16px;color:#111}a.b{display:block;
text-align:center;background:#111;color:#fff;padding:14px;border-radius:12px;text-decoration:none;font-weight:600}img{width:240px;
height:240px;display:block;margin:16px auto}ol{padding-left:20px}</style>
<h1>@@NAZWA@@</h1><p>Podgląd aplikacji na telefonie (Expo Go).</p>
<a class="b" href="@@EXP_URL@@">Otwórz w Expo Go</a>
<img src="@@QR_SVG@@" alt="Kod QR do Expo Go">
<ol><li>Zainstaluj Expo Go (App Store, Google Play) i zaloguj się kontem Expo swojej firmy.</li>
<li>Na komputerze: zeskanuj kod aparatem telefonu. Na telefonie: kliknij przycisk.</li>
<li>To podgląd: płatności, powiadomienia i logowanie mogą działać dopiero w wersji testowej (TestFlight, Google Play).</li></ol>
</html>"#;

enum WynikUrl {
    Tekst(String),
    Brak,
    Blad(Blad),
}

fn pobierz_tekst_klientem(
    klient: Klient,
    url: &str,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let url = url.to_owned();
    let (nadawca, odbiorca) = mpsc::channel();
    let _ = std::thread::spawn(move || {
        let wynik = match klient.pobierz(&url, "jarvo-mobile/1.0", &[], 0) {
            Ok(odpowiedz) => {
                let mut bajty = Vec::new();
                match odpowiedz.into_reader().read_to_end(&mut bajty) {
                    Ok(_) => match String::from_utf8(bajty) {
                        Ok(tekst) => WynikUrl::Tekst(tekst),
                        Err(e) => WynikUrl::Blad(Blad::utf8(e.as_bytes(), e.utf8_error())),
                    },
                    Err(_) => WynikUrl::Brak,
                }
            }
            Err(_) => WynikUrl::Brak,
        };
        let _ = nadawca.send(wynik);
    });
    let limit = Duration::from_secs(u64::try_from(timeout.max(0)).unwrap_or(0));
    let start = Instant::now();
    loop {
        sprawdz_sygnal(przerwanie)?;
        match odbiorca.try_recv() {
            Ok(WynikUrl::Tekst(tekst)) => return Ok(Some(tekst)),
            Ok(WynikUrl::Brak) => return Ok(None),
            Ok(WynikUrl::Blad(b)) => return Err(BladAplikacji::Rdzen(b)),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => return Ok(None),
        }
        if start.elapsed() >= limit {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn url_tekst(
    url: &str,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    let klient = match Klient::nowy() {
        Ok(k) => k,
        Err(_) => return Ok(None),
    };
    pobierz_tekst_klientem(klient, url, timeout, przerwanie)
}

pub(crate) fn strona_expo_go(
    out: &Path,
    nazwa: &str,
    exp_url: &str,
    qr_svg: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<PathBuf, BladAplikacji> {
    sprawdz_sygnal(przerwanie)?;
    mkdir(out, true, true)?;
    let p = zlacz(out, "index.html");
    let html = STRONA_EXPO_GO
        .replace("@@NAZWA@@", nazwa)
        .replace("@@EXP_URL@@", exp_url)
        .replace("@@QR_SVG@@", qr_svg);
    zapisz_tekst(&p, &html)?;
    Ok(p)
}

pub(crate) fn expo_go(
    kat: &Path,
    kanal: &str,
    wiadomosc: &str,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladAplikacji> {
    let projekt_val = projekt_expo(kat, z, przerwanie)?;
    let projekt = tekst(&projekt_val);
    let env = vec![("APP_VARIANT".to_owned(), "expo-go".to_owned())];
    let r = eas(
        &[
            "update".to_owned(),
            "--branch".to_owned(),
            kanal.to_owned(),
            "--message".to_owned(),
            wiadomosc.to_owned(),
            "--platform".to_owned(),
            "all".to_owned(),
            "--non-interactive".to_owned(),
            "--json".to_owned(),
        ],
        kat,
        Some(&env),
        900,
        z,
        przerwanie,
    )?;
    if r.returncode != 0 {
        return Err(blad(format!(
            "eas update: {}",
            koncowka(system::py_strip(&(r.stdout + &r.stderr)), 1200)
        )));
    }
    let grupa = grupa_z_update(&r.stdout)?;
    let linki = linki_expo_go(&projekt, &grupa);
    let qr = wymagany(&linki, "qr_svg")?.as_str().unwrap_or("").to_owned();
    let adres_tekstu = wymagany(&linki, "url_tekst")?.as_str().unwrap_or("").to_owned();
    let exp_url = match url_tekst(&adres_tekstu, 30, przerwanie)? {
        Some(t) => system::py_strip(&t).to_owned(),
        None => format!("exp://u.expo.dev/{projekt}/group/{grupa}"),
    };
    let app = czytaj_json(&zlacz(kat, "jarvo.app.json"))?;
    let nazwa = tekst(wymagany(&app, "nazwa")?);
    let strona = strona_expo_go(
        &zlacz_wiele(kat, &["out", "expo-go"]),
        &nazwa,
        &exp_url,
        &qr,
        przerwanie,
    )?;
    let link = z.link_hq(&strona, przerwanie)?;
    let mut m = Map::new();
    m.insert("projekt".to_owned(), Value::String(projekt));
    m.insert("grupa".to_owned(), Value::String(grupa));
    m.insert("exp_url".to_owned(), Value::String(exp_url));
    m.insert("qr".to_owned(), Value::String(qr));
    m.insert("strona".to_owned(), Value::String(link));
    Ok(Value::Object(m))
}

// ------------------------------------------------------------------ CLI

enum Argumenty {
    Konfiguracja,
    Nowa {
        katalog: String,
        aplikacja: String,
        zgodnosc: String,
        logo: Option<String>,
        bez_instalacji: bool,
    },
    Ustaw {
        katalog: String,
        aplikacja: String,
        zgodnosc: String,
        logo: Option<String>,
    },
    Sprawdz {
        katalog: String,
        bez_sieci: bool,
        json: bool,
    },
    Eksport {
        katalog: String,
        baza: Option<String>,
    },
    Podglad {
        katalog: String,
        trasy: Vec<String>,
        bez_eksportu: bool,
    },
    ExpoGo {
        katalog: String,
        kanal: String,
        wiadomosc: String,
    },
}

enum ParsowanieTop {
    Argumenty(Argumenty),
    Pomoc(String),
    Blad(String),
}

enum ParsowanieSub {
    Argumenty(Argumenty),
    Pomoc(String),
    Blad(String),
    Nadmiar(Vec<String>),
}

const WYBORY: &str = "konfiguracja,nowa,ustaw,sprawdz,eksport,podglad,expo-go";

fn odstep(prog: &str, pod: Option<&str>) -> String {
    let dlugosc = 7 + prog.chars().count() + 1 + pod.map_or(0, |p| p.chars().count() + 1);
    " ".repeat(dlugosc)
}

fn uzycie_glowne(prog: &str) -> String {
    format!("usage: {prog} [-h]\n{}{{{WYBORY}}} ...\n", odstep(prog, None))
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "{}\n{OPIS_CLI}\npositional arguments:\n  {{{WYBORY}}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        uzycie_glowne(prog)
    )
}

fn uzycie_konfiguracja(prog: &str) -> String {
    format!("usage: {prog} konfiguracja [-h]\n")
}

fn pomoc_konfiguracja(prog: &str) -> String {
    format!(
        "{}\noptions:\n  -h, --help  show this help message and exit\n",
        uzycie_konfiguracja(prog)
    )
}

fn uzycie_nowa(prog: &str) -> String {
    let o = odstep(prog, Some("nowa"));
    format!(
        "usage: {prog} nowa [-h] --aplikacja APLIKACJA --zgodnosc ZGODNOSC\n{o}[--logo LOGO] [--bez-instalacji]\n{o}katalog\n"
    )
}

fn pomoc_nowa(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help            show this help message and exit\n  --aplikacja APLIKACJA\n  --zgodnosc ZGODNOSC\n  --logo LOGO\n  --bez-instalacji\n",
        uzycie_nowa(prog)
    )
}

fn uzycie_ustaw(prog: &str) -> String {
    let o = odstep(prog, Some("ustaw"));
    format!("usage: {prog} ustaw [-h] --aplikacja APLIKACJA --zgodnosc ZGODNOSC\n{o}[--logo LOGO]\n{o}katalog\n")
}

fn pomoc_ustaw(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help            show this help message and exit\n  --aplikacja APLIKACJA\n  --zgodnosc ZGODNOSC\n  --logo LOGO\n",
        uzycie_ustaw(prog)
    )
}

fn uzycie_sprawdz(prog: &str) -> String {
    format!("usage: {prog} sprawdz [-h] [--bez-sieci] [--json] katalog\n")
}

fn pomoc_sprawdz(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help   show this help message and exit\n  --bez-sieci\n  --json\n",
        uzycie_sprawdz(prog)
    )
}

fn uzycie_eksport(prog: &str) -> String {
    format!("usage: {prog} eksport [-h] [--baza BAZA] katalog\n")
}

fn pomoc_eksport(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help   show this help message and exit\n  --baza BAZA\n",
        uzycie_eksport(prog)
    )
}

fn uzycie_podglad(prog: &str) -> String {
    let o = odstep(prog, Some("podglad"));
    format!("usage: {prog} podglad [-h] [--trasy [TRASY ...]] [--bez-eksportu]\n{o}katalog\n")
}

fn pomoc_podglad(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help           show this help message and exit\n  --trasy [TRASY ...]\n  --bez-eksportu\n",
        uzycie_podglad(prog)
    )
}

fn uzycie_expo_go(prog: &str) -> String {
    let o = odstep(prog, Some("expo-go"));
    format!("usage: {prog} expo-go [-h] [--kanal KANAL] [--wiadomosc WIADOMOSC]\n{o}katalog\n")
}

fn pomoc_expo_go(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  katalog\n\noptions:\n  -h, --help            show this help message and exit\n  --kanal KANAL\n  --wiadomosc WIADOMOSC\n",
        uzycie_expo_go(prog)
    )
}

fn parsuj_argumenty(prog: &str, argv: &[String]) -> ParsowanieTop {
    let mut i = 0usize;
    let mut cmd: Option<(&str, usize)> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if WYBORY.split(',').any(|w| w == nastepny) {
                    cmd = Some((nastepny, i + 1));
                } else {
                    return ParsowanieTop::Blad(blad_argumentow(
                        prog,
                        None,
                        &uzycie_glowne(prog),
                        &format!(
                            "argument cmd: invalid choice: {} (choose from '{}')",
                            system::repr_napisu(nastepny),
                            WYBORY.replace(',', "', '")
                        ),
                    ));
                }
            }
            break;
        }
        let (nazwa_opt, wartosc) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (arg.as_str(), None),
        };
        if nazwa_opt == "-h" || rozwiaz_opcje(nazwa_opt, &["--help"]) == Some("--help") {
            if let Some(v) = wartosc {
                return ParsowanieTop::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_glowne(prog),
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(v)
                    ),
                ));
            }
            return ParsowanieTop::Pomoc(pomoc_glowna(prog));
        }
        if arg.starts_with("-h") && !arg.starts_with("--") {
            return ParsowanieTop::Pomoc(pomoc_glowna(prog));
        }
        if !arg.starts_with('-') || arg == "-" {
            if WYBORY.split(',').any(|w| w == arg.as_str()) {
                cmd = Some((arg.as_str(), i + 1));
            } else {
                return ParsowanieTop::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_glowne(prog),
                    &format!(
                        "argument cmd: invalid choice: {} (choose from '{}')",
                        system::repr_napisu(arg),
                        WYBORY.replace(',', "', '")
                    ),
                ));
            }
            break;
        }
        nieznane.push(arg.clone());
        i += 1;
    }
    let Some((nazwa, start)) = cmd else {
        return ParsowanieTop::Blad(blad_argumentow(
            prog,
            None,
            &uzycie_glowne(prog),
            "the following arguments are required: cmd",
        ));
    };
    let reszta = &argv[start..];
    let wynik = match nazwa {
        "konfiguracja" => parsuj_konfiguracja(prog, reszta),
        "nowa" => parsuj_nowa(prog, reszta),
        "ustaw" => parsuj_ustaw(prog, reszta),
        "sprawdz" => parsuj_sprawdz(prog, reszta),
        "eksport" => parsuj_eksport(prog, reszta),
        "podglad" => parsuj_podglad(prog, reszta),
        "expo-go" => parsuj_expo_go(prog, reszta),
        _ => unreachable!(),
    };
    match wynik {
        ParsowanieSub::Argumenty(a) => {
            if !nieznane.is_empty() {
                return ParsowanieTop::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_glowne(prog),
                    &format!("unrecognized arguments: {}", nieznane.join(" ")),
                ));
            }
            ParsowanieTop::Argumenty(a)
        }
        ParsowanieSub::Pomoc(tekst) => ParsowanieTop::Pomoc(tekst),
        ParsowanieSub::Blad(tekst) => ParsowanieTop::Blad(tekst),
        ParsowanieSub::Nadmiar(extras) => {
            let mut wszystkie = extras;
            wszystkie.extend(nieznane);
            ParsowanieTop::Blad(blad_argumentow(
                prog,
                None,
                &uzycie_glowne(prog),
                &format!("unrecognized arguments: {}", wszystkie.join(" ")),
            ))
        }
    }
}

#[derive(Default)]
struct Parsowane {
    wartosci: Vec<(String, String)>,
    flagi: Vec<String>,
    pozycyjne: Vec<String>,
    extras: Vec<String>,
    trasy: Option<Vec<String>>,
}

impl Parsowane {
    fn wartosc(&self, nazwa: &str) -> Option<String> {
        self.wartosci
            .iter()
            .rev()
            .find(|(k, _)| k == nazwa)
            .map(|(_, v)| v.clone())
    }

    fn flaga(&self, nazwa: &str) -> bool {
        self.flagi.iter().any(|k| k == nazwa)
    }
}

fn parsuj_opcje(
    prog: &str,
    pod: &str,
    args: &[String],
    spec: &[(&str, bool)],
    uzycie: &str,
    pomoc: impl Fn(&str) -> String,
    trasy_nargs: bool,
) -> Result<Parsowane, ParsowanieSub> {
    let mut znane: Vec<&str> = vec!["--help"];
    for (nazwa, _) in spec {
        znane.push(*nazwa);
    }
    let mut p = Parsowane::default();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            let (nazwa_opt, wartosc_opt) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg.as_str(), None),
            };
            if nazwa_opt == "-h" || rozwiaz_opcje(nazwa_opt, &znane) == Some("--help") {
                if let Some(v) = wartosc_opt {
                    return Err(blad_sub(
                        prog,
                        pod,
                        uzycie,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ),
                    ));
                }
                return Err(ParsowanieSub::Pomoc(pomoc(prog)));
            }
            if arg.starts_with("-h") && !arg.starts_with("--") {
                return Err(ParsowanieSub::Pomoc(pomoc(prog)));
            }
            if let Some(opt) = rozwiaz_opcje(nazwa_opt, &znane) {
                if opt == "--trasy" && trasy_nargs {
                    if let Some(v) = wartosc_opt {
                        p.trasy = Some(vec![v.to_owned()]);
                        i += 1;
                        continue;
                    }
                    let mut lista = Vec::new();
                    i += 1;
                    while i < args.len() && (!args[i].starts_with('-') || args[i] == "-") {
                        lista.push(args[i].clone());
                        i += 1;
                    }
                    p.trasy = Some(lista);
                    continue;
                }
                let bierze = spec.iter().find(|(n, _)| *n == opt).map(|(_, b)| *b).unwrap_or(false);
                if bierze {
                    let wartosc = match wartosc_opt {
                        Some(v) => {
                            i += 1;
                            v.to_owned()
                        }
                        None => {
                            if i + 1 < args.len() && (!args[i + 1].starts_with('-') || args[i + 1] == "-") {
                                let v = args[i + 1].clone();
                                i += 2;
                                v
                            } else {
                                return Err(blad_sub(
                                    prog,
                                    pod,
                                    uzycie,
                                    &format!("argument {opt}: expected one argument"),
                                ));
                            }
                        }
                    };
                    p.wartosci.push((opt.to_owned(), wartosc));
                    continue;
                }
                if let Some(v) = wartosc_opt {
                    return Err(blad_sub(
                        prog,
                        pod,
                        uzycie,
                        &format!("argument {opt}: ignored explicit argument {}", system::repr_napisu(v)),
                    ));
                }
                p.flagi.push(opt.to_owned());
                i += 1;
                continue;
            }
            if arg.starts_with('-') && arg != "-" {
                p.extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        p.pozycyjne.push(arg.clone());
        i += 1;
    }
    Ok(p)
}

fn blad_sub(prog: &str, pod: &str, uzycie: &str, komunikat: &str) -> ParsowanieSub {
    ParsowanieSub::Blad(blad_argumentow(prog, Some(pod), uzycie, komunikat))
}

fn sprawdz_wymagane(
    prog: &str,
    pod: &str,
    uzycie: &str,
    p: &Parsowane,
    katalog: bool,
    opcje: &[&str],
) -> Result<(), ParsowanieSub> {
    let mut brak: Vec<&str> = Vec::new();
    if katalog && p.pozycyjne.is_empty() {
        brak.push("katalog");
    }
    for opcja in opcje {
        if p.wartosc(opcja).is_none() {
            brak.push(*opcja);
        }
    }
    if !brak.is_empty() {
        return Err(blad_sub(
            prog,
            pod,
            uzycie,
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    Ok(())
}

fn koniec_pozycyjnych(p: Parsowane) -> Result<Parsowane, ParsowanieSub> {
    if p.pozycyjne.len() > 1 {
        let mut nadmiar = p.pozycyjne[1..].to_vec();
        nadmiar.extend(p.extras);
        return Err(ParsowanieSub::Nadmiar(nadmiar));
    }
    if !p.extras.is_empty() {
        return Err(ParsowanieSub::Nadmiar(p.extras));
    }
    Ok(p)
}

fn parsuj_konfiguracja(prog: &str, args: &[String]) -> ParsowanieSub {
    let p = match parsuj_opcje(
        prog,
        "konfiguracja",
        args,
        &[],
        &uzycie_konfiguracja(prog),
        pomoc_konfiguracja,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if !p.pozycyjne.is_empty() || !p.extras.is_empty() {
        let mut nadmiar = p.pozycyjne;
        nadmiar.extend(p.extras);
        return ParsowanieSub::Nadmiar(nadmiar);
    }
    ParsowanieSub::Argumenty(Argumenty::Konfiguracja)
}

fn parsuj_nowa(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_nowa(prog);
    let p = match parsuj_opcje(
        prog,
        "nowa",
        args,
        &[
            ("--aplikacja", true),
            ("--zgodnosc", true),
            ("--logo", true),
            ("--bez-instalacji", false),
        ],
        &uzycie,
        pomoc_nowa,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "nowa", &uzycie, &p, true, &["--aplikacja", "--zgodnosc"]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    ParsowanieSub::Argumenty(Argumenty::Nowa {
        katalog: p.pozycyjne[0].clone(),
        aplikacja: p.wartosc("--aplikacja").unwrap_or_default(),
        zgodnosc: p.wartosc("--zgodnosc").unwrap_or_default(),
        logo: p.wartosc("--logo"),
        bez_instalacji: p.flaga("--bez-instalacji"),
    })
}

fn parsuj_ustaw(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_ustaw(prog);
    let p = match parsuj_opcje(
        prog,
        "ustaw",
        args,
        &[("--aplikacja", true), ("--zgodnosc", true), ("--logo", true)],
        &uzycie,
        pomoc_ustaw,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "ustaw", &uzycie, &p, true, &["--aplikacja", "--zgodnosc"]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    ParsowanieSub::Argumenty(Argumenty::Ustaw {
        katalog: p.pozycyjne[0].clone(),
        aplikacja: p.wartosc("--aplikacja").unwrap_or_default(),
        zgodnosc: p.wartosc("--zgodnosc").unwrap_or_default(),
        logo: p.wartosc("--logo"),
    })
}

fn parsuj_sprawdz(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_sprawdz(prog);
    let p = match parsuj_opcje(
        prog,
        "sprawdz",
        args,
        &[("--bez-sieci", false), ("--json", false)],
        &uzycie,
        pomoc_sprawdz,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "sprawdz", &uzycie, &p, true, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    ParsowanieSub::Argumenty(Argumenty::Sprawdz {
        katalog: p.pozycyjne[0].clone(),
        bez_sieci: p.flaga("--bez-sieci"),
        json: p.flaga("--json"),
    })
}

fn parsuj_eksport(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_eksport(prog);
    let p = match parsuj_opcje(
        prog,
        "eksport",
        args,
        &[("--baza", true)],
        &uzycie,
        pomoc_eksport,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "eksport", &uzycie, &p, true, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    ParsowanieSub::Argumenty(Argumenty::Eksport {
        katalog: p.pozycyjne[0].clone(),
        baza: p.wartosc("--baza"),
    })
}

fn parsuj_podglad(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_podglad(prog);
    let p = match parsuj_opcje(
        prog,
        "podglad",
        args,
        &[("--trasy", true), ("--bez-eksportu", false)],
        &uzycie,
        pomoc_podglad,
        true,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "podglad", &uzycie, &p, true, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let trasy = p
        .trasy
        .clone()
        .unwrap_or_else(|| TRASY_DOMYSLNE.iter().map(|s| (*s).to_owned()).collect());
    ParsowanieSub::Argumenty(Argumenty::Podglad {
        katalog: p.pozycyjne[0].clone(),
        trasy,
        bez_eksportu: p.flaga("--bez-eksportu"),
    })
}

fn parsuj_expo_go(prog: &str, args: &[String]) -> ParsowanieSub {
    let uzycie = uzycie_expo_go(prog);
    let p = match parsuj_opcje(
        prog,
        "expo-go",
        args,
        &[("--kanal", true), ("--wiadomosc", true)],
        &uzycie,
        pomoc_expo_go,
        false,
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "expo-go", &uzycie, &p, true, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    ParsowanieSub::Argumenty(Argumenty::ExpoGo {
        katalog: p.pozycyjne[0].clone(),
        kanal: p.wartosc("--kanal").unwrap_or_else(|| "podglad".to_owned()),
        wiadomosc: p
            .wartosc("--wiadomosc")
            .unwrap_or_else(|| "podgląd Twórcy aplikacji".to_owned()),
    })
}

fn rozwin_katalog(katalog: &str) -> Result<PathBuf, BladAplikacji> {
    let real = system::realpath(OsStr::new(katalog))
        .map_err(|e| BladAplikacji::Rdzen(Blad::systemu(e, Path::new(katalog))))?;
    Ok(system::pathlib(real.as_os_str()))
}

struct NowaUstaw<'a> {
    kat: &'a Path,
    cmd: &'a str,
    aplikacja: &'a str,
    zgodnosc: &'a str,
    logo: Option<&'a str>,
    nowa_flaga: bool,
    bez_instalacji: bool,
}

fn nowa_lub_ustaw(
    dane: NowaUstaw<'_>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, BladAplikacji> {
    let NowaUstaw {
        kat,
        cmd,
        aplikacja,
        zgodnosc,
        logo,
        nowa_flaga,
        bez_instalacji,
    } = dane;
    let a = z.wczytaj_yaml(Path::new(aplikacja))?;
    let zg = z.zgodnosc_wczytaj(Path::new(zgodnosc))?;
    let logo_path = logo.map(PathBuf::from);
    let w = if nowa_flaga {
        z.nowa(kat, &a, &zg, logo_path.as_deref(), !bez_instalacji, przerwanie)?
    } else {
        z.ustaw(kat, &a, &zg, logo_path.as_deref(), przerwanie)?
    };
    let w_zgodnosc = wymagany(&w, "zgodnosc")?;
    let md = z.zgodnosc_raport_md(w_zgodnosc)?;
    zapisz_tekst(&zlacz(kat, "ZGODNOSC.md"), &md)?;
    let paleta_val = wymagany(&w, "paleta")?;
    let kontrasty = wymagany(paleta_val, "kontrasty")?;
    let kontrasty_json = dumps(kontrasty, false, false, None);
    let paczki_val = wymagany(wymagany(w_zgodnosc, "konfiguracja")?, "paczki")?;
    let paczki = lista_napisow(paczki_val)?;
    let moduly = if paczki.is_empty() {
        "szablon".to_owned()
    } else {
        paczki.join(", ")
    };
    let mut wyjscie = format!(
        "✓ {} ({cmd}): paleta {kontrasty_json}; moduły: {moduly}; ZGODNOSC.md\n",
        sciezka_str(kat)
    );
    if let Some(uwagi) = pole(&w, "uwagi")?
        && prawdziwa(uwagi)
    {
        for u in lista_napisow(uwagi)? {
            wyjscie.push_str(&format!("⚠ ikony: {u}\n"));
        }
    }
    Ok(WynikCli::Kod {
        kod: 0,
        wyjscie,
        bledy: String::new(),
    })
}

fn rowny_zero(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::Bool(b)) => !*b,
        Some(Value::Null) => false,
        Some(Value::String(_)) => false,
        Some(_) => false,
    }
}

/// Logika `main` modułu: argparse, konfiguracja, kontrole, eksport, podgląd i Expo Go.
pub fn main(
    prog: &str,
    argv: &[String],
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, BladAplikacji> {
    let argumenty = match parsuj_argumenty(prog, argv) {
        ParsowanieTop::Argumenty(a) => a,
        ParsowanieTop::Pomoc(tekst) => {
            return Ok(WynikCli::SystemExitKod {
                kod: 0,
                wyjscie: tekst,
                bledy: String::new(),
            });
        }
        ParsowanieTop::Blad(tekst) => {
            return Ok(WynikCli::SystemExitKod {
                kod: 2,
                wyjscie: String::new(),
                bledy: tekst,
            });
        }
    };
    let wynik = (|| -> Result<WynikCli, BladAplikacji> {
        match argumenty {
            Argumenty::Konfiguracja => Ok(WynikCli::Kod {
                kod: 0,
                wyjscie: KONFIGURACJA.to_owned(),
                bledy: String::new(),
            }),
            Argumenty::Nowa {
                katalog,
                aplikacja,
                zgodnosc,
                logo,
                bez_instalacji,
            } => {
                let kat = rozwin_katalog(&katalog)?;
                nowa_lub_ustaw(
                    NowaUstaw {
                        kat: &kat,
                        cmd: "nowa",
                        aplikacja: &aplikacja,
                        zgodnosc: &zgodnosc,
                        logo: logo.as_deref(),
                        nowa_flaga: true,
                        bez_instalacji,
                    },
                    z,
                    przerwanie,
                )
            }
            Argumenty::Ustaw {
                katalog,
                aplikacja,
                zgodnosc,
                logo,
            } => {
                let kat = rozwin_katalog(&katalog)?;
                nowa_lub_ustaw(
                    NowaUstaw {
                        kat: &kat,
                        cmd: "ustaw",
                        aplikacja: &aplikacja,
                        zgodnosc: &zgodnosc,
                        logo: logo.as_deref(),
                        nowa_flaga: false,
                        bez_instalacji: false,
                    },
                    z,
                    przerwanie,
                )
            }
            Argumenty::Sprawdz {
                katalog,
                bez_sieci,
                json,
            } => {
                let kat = rozwin_katalog(&katalog)?;
                let w = z.sprawdz(&kat, !bez_sieci, przerwanie)?;
                let out = zlacz_wiele(&kat, &["out", "jakosc"]);
                mkdir(&out, true, true)?;
                let json_tekst = dumps(&w, false, false, Some(2));
                zapisz_tekst(&zlacz(&out, "sprawdz.json"), &json_tekst)?;
                let mut wyjscie = String::new();
                if json {
                    wyjscie.push_str(&json_tekst);
                    wyjscie.push('\n');
                } else {
                    let kontrole = wymagany(&w, "kontrole")?;
                    if let Value::Array(lista) = kontrole {
                        for k in lista {
                            let id = tekst(wymagany(k, "id")?);
                            let opis = tekst(wymagany(k, "opis")?);
                            let ok = prawdziwa(wymagany(k, "ok")?);
                            let znak = if pole(k, "ostrz")?.is_some_and(prawdziwa) {
                                "⚠"
                            } else if ok {
                                "✓"
                            } else {
                                "✗"
                            };
                            wyjscie.push_str(&format!("{znak} {id}: {opis}"));
                            if !ok {
                                let wyj = pole(k, "wyjscie")?.map(tekst).unwrap_or_default();
                                wyjscie.push_str(&format!("\n    {}", koncowka(&wyj, 400)));
                            }
                            wyjscie.push('\n');
                        }
                    }
                    wyjscie.push_str(&tekst(wymagany(&w, "podsumowanie")?));
                    wyjscie.push('\n');
                }
                let ok = pole(&w, "ok")?.is_some_and(prawdziwa);
                Ok(WynikCli::Kod {
                    kod: if ok { 0 } else { 1 },
                    wyjscie,
                    bledy: String::new(),
                })
            }
            Argumenty::Eksport { katalog, baza } => {
                let kat = rozwin_katalog(&katalog)?;
                let p = eksport(&kat, baza.as_deref(), z, przerwanie)?;
                Ok(WynikCli::Kod {
                    kod: 0,
                    wyjscie: format!("{}\n", sciezka_str(&p)),
                    bledy: String::new(),
                })
            }
            Argumenty::Podglad {
                katalog,
                trasy,
                bez_eksportu,
            } => {
                let kat = rozwin_katalog(&katalog)?;
                let w = podglad(&kat, &trasy, !bez_eksportu, z, przerwanie)?;
                let mut filtr = match &w {
                    Value::Object(m) => m.clone(),
                    inne => {
                        return Err(BladAplikacji::Rdzen(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("'{}' object is not a mapping", typ_pythona(inne)),
                        )));
                    }
                };
                filtr.remove("wynik");
                let wyjscie = format!("{}\n", dumps(&Value::Object(filtr), false, false, Some(2)));
                let wynik = wymagany(&w, "wynik")?;
                let ok = rowny_zero(pole(wynik, "bledy_lacznie")?);
                Ok(WynikCli::Kod {
                    kod: if ok { 0 } else { 1 },
                    wyjscie,
                    bledy: String::new(),
                })
            }
            Argumenty::ExpoGo {
                katalog,
                kanal,
                wiadomosc,
            } => {
                let kat = rozwin_katalog(&katalog)?;
                let w = expo_go(&kat, &kanal, &wiadomosc, z, przerwanie)?;
                Ok(WynikCli::Kod {
                    kod: 0,
                    wyjscie: format!("{}\n", dumps(&w, false, false, Some(2))),
                    bledy: String::new(),
                })
            }
        }
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(BladAplikacji::Blad(msg)) => Ok(WynikCli::Kod {
            kod: 1,
            wyjscie: String::new(),
            bledy: format!("✗ {msg}\n"),
        }),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;
    use crate::profiles_paczki::{Odpowiedz, WynikZewn};
    use jarvo_fundament::testowe::Katalog;

    struct Fake {
        tu: PathBuf,
        szablon: PathBuf,
        moduly: PathBuf,
        env: HashMap<String, String>,
        ocen: Value,
        wczytaj: Value,
        raport: String,
        modul_do_klucza: Vec<(String, String)>,
        zgodnosc_moduly: Vec<String>,
        dzis: DataPaczki,
        paczki_json: HashMap<PathBuf, Value>,
        ikony_wynik: Vec<String>,
        ustaw_blad: Option<String>,
        ustaw_ok: Value,
        sprawdz_wynik: Value,
        polecenia: Vec<Vec<String>>,
    }

    impl Fake {
        fn nowy(kat: &Path) -> Self {
            Fake {
                tu: kat.join("skrypty"),
                szablon: kat.join("szablon"),
                moduly: kat.join("moduly"),
                env: HashMap::new(),
                ocen: json!({"bledy": [], "konfiguracja": {"funkcje": {"konta": false}, "paczki": []}}),
                wczytaj: json!({}),
                raport: "# Profil zgodności aplikacji\n".to_owned(),
                modul_do_klucza: Vec::new(),
                zgodnosc_moduly: Vec::new(),
                dzis: DataPaczki::nowa(2026, 10, 2).unwrap(),
                paczki_json: HashMap::new(),
                ikony_wynik: Vec::new(),
                ustaw_blad: None,
                ustaw_ok: json!({"paleta": {}, "zgodnosc": {}, "uwagi": []}),
                sprawdz_wynik: json!({"ok": true, "podsumowanie": "1/1 kontroli OK", "kontrole": []}),
                polecenia: Vec::new(),
            }
        }
    }

    impl Zaleznosci for Fake {
        fn tu(&self) -> PathBuf {
            self.tu.clone()
        }

        fn szablon(&self) -> PathBuf {
            self.szablon.clone()
        }

        fn moduly(&self) -> PathBuf {
            self.moduly.clone()
        }

        fn eas(&self) -> String {
            EAS_DOMYSLNE.to_owned()
        }

        fn doctor(&self) -> String {
            DOCTOR_DOMYSLNE.to_owned()
        }

        fn link_hq(
            &mut self,
            sciezka: &Path,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<String, BladAplikacji> {
            link_z_procesu(sciezka, "python".to_owned(), self, przerwanie)
        }

        fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAplikacji> {
            Ok(self.env.get(nazwa).cloned())
        }

        fn polecenie(&mut self, cmd: &[String]) -> Result<Vec<String>, BladAplikacji> {
            self.polecenia.push(cmd.to_vec());
            Err(blad("polecenie w teście"))
        }

        fn env_procesu(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
            Ok(Vec::new())
        }

        fn zgodnosc_ocen(&mut self, _zg: &Value) -> Result<Value, BladAplikacji> {
            Ok(self.ocen.clone())
        }

        fn zgodnosc_wczytaj(&mut self, _sciezka: &Path) -> Result<Value, BladAplikacji> {
            Ok(self.wczytaj.clone())
        }

        fn zgodnosc_raport_md(&mut self, _w: &Value) -> Result<String, BladAplikacji> {
            Ok(self.raport.clone())
        }

        fn wczytaj_yaml(&mut self, _sciezka: &Path) -> Result<Value, BladAplikacji> {
            Ok(self.wczytaj.clone())
        }

        fn modul_do_klucza(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
            Ok(self.modul_do_klucza.clone())
        }

        fn zgodnosc_moduly(&mut self) -> Result<Vec<String>, BladAplikacji> {
            Ok(self.zgodnosc_moduly.clone())
        }

        fn zgodnosc_dzis(&mut self) -> Result<DataPaczki, BladAplikacji> {
            Ok(self.dzis)
        }

        fn paczki_czytaj_json(&mut self, p: &Path) -> Result<Value, BladAplikacji> {
            Ok(self
                .paczki_json
                .get(p)
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new())))
        }

        fn paczki_json_z(
            &mut self,
            _url: &str,
            _pamiec_h: f64,
            _naglowki: Option<&[(&str, &str)]>,
        ) -> Result<WynikJson, BladAplikacji> {
            Ok(WynikZewn::Ok(None))
        }

        fn paczki_pobierz(
            &mut self,
            _url: &str,
            _pamiec_h: f64,
            _naglowki: Option<&[(&str, &str)]>,
        ) -> Result<WynikPobrania, BladAplikacji> {
            Ok(WynikZewn::Ok(Odpowiedz {
                kod: 404,
                tresc: String::new(),
            }))
        }

        fn ikony(
            &mut self,
            _kat: &Path,
            _a: &Value,
            _logo: Option<&Path>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Vec<String>, BladAplikacji> {
            sprawdz_sygnal(przerwanie)?;
            Ok(self.ikony_wynik.clone())
        }

        fn ustaw(
            &mut self,
            _kat: &Path,
            _a: &Value,
            _zg: &Value,
            _logo: Option<&Path>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladAplikacji> {
            sprawdz_sygnal(przerwanie)?;
            if let Some(msg) = &self.ustaw_blad {
                return Err(blad(msg.clone()));
            }
            Ok(self.ustaw_ok.clone())
        }

        fn nowa(
            &mut self,
            kat: &Path,
            a: &Value,
            zg: &Value,
            logo: Option<&Path>,
            instaluj: bool,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladAplikacji> {
            crate::profiles_aplikacja::nowa(kat, a, zg, logo, instaluj, self, przerwanie)
        }

        fn sprawdz(
            &mut self,
            _kat: &Path,
            _siec: bool,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladAplikacji> {
            sprawdz_sygnal(przerwanie)?;
            Ok(self.sprawdz_wynik.clone())
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn aplikacja() -> Value {
        json!({
            "nazwa": "Salon Ola",
            "slug": "salon-ola",
            "bundle": "pl.salonola.app",
            "opis": "Rezerwacje.",
            "kolor_glowny": "#C2185B",
            "firma": {
                "nazwa": "Salon Ola sp. z o.o.",
                "email": "kontakt@salonola.pl",
                "strona": "https://salonola.pl",
                "prywatnosc_url": "https://salonola.pl/prywatnosc",
                "usuwanie_konta_url": "https://salonola.pl/usun"
            }
        })
    }

    fn wymagane_pliki(kat: &Path) {
        for rel in WYMAGANE {
            let p = zlacz(kat, rel);
            if let Some(rodzic) = p.parent() {
                fs::create_dir_all(rodzic).unwrap();
            }
            fs::write(&p, "").unwrap();
        }
        fs::create_dir_all(kat.join("src/lib")).unwrap();
    }

    #[test]
    fn paleta_kontrast_inicjaly_i_kolory_ts() {
        let p = paleta("#C2185B").unwrap();
        let klucze: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["jasny", "ciemny", "kontrasty"]);
        for m in ["jasny", "ciemny"] {
            let mapa_m = p[m].as_object().unwrap();
            let glowny = mapa_m["glowny"].as_str().unwrap();
            let tlo = mapa_m["tlo"].as_str().unwrap();
            assert!(kontrast(glowny, tlo).unwrap() >= 4.5);
            let na = mapa_m["naGlownym"].as_str().unwrap();
            assert!(kontrast(na, glowny).unwrap() >= 4.5);
            assert!(kontrast(mapa_m["tekst"].as_str().unwrap(), tlo).unwrap() >= 4.5);
            assert!(kontrast(mapa_m["tekstDrugi"].as_str().unwrap(), tlo).unwrap() >= 4.5);
        }
        assert!((kontrast("#000000", "#FFFFFF").unwrap() - 21.0).abs() < 0.01);
        assert!(kontrast("#777777", "#FFFFFF").unwrap() < 4.5);
        let d = dostosuj("#777777", "#FFFFFF", 4.5).unwrap();
        assert!(kontrast(&d, "#FFFFFF").unwrap() >= 4.5);
        assert_eq!(inicjaly("Salon Ola"), "SO");
        assert_eq!(inicjaly("żabka"), "Ż");
        assert_eq!(inicjaly("Moja Firma Krawiecka"), "MF");
        assert_eq!(inicjaly(""), "");
        let ts = kolory_ts(&p).unwrap();
        assert!(ts.contains("export const KOLORY"));
        assert!(ts.contains("glowny/tlo"));
        assert!(ts.contains("glowny: '#"));
        assert!(kontrast("zła", "#FFFFFF").is_err());
    }

    #[test]
    fn konfiguracja_walidacja_i_jarvo_app() {
        let a = aplikacja();
        assert!(sprawdz_konfiguracje(&a, true).unwrap().is_empty());
        let zle = json!({
            "nazwa": "x".repeat(31),
            "slug": "Salon Ola",
            "bundle": "com.example.app",
            "kolor_glowny": "red",
            "firma": {
                "nazwa": "Firma",
                "email": "a@b.pl",
                "prywatnosc_url": "http://x.pl/p",
                "strona": "http://x.pl",
                "usuwanie_konta_url": ""
            }
        });
        let bledy = sprawdz_konfiguracje(&zle, true).unwrap();
        assert_eq!(bledy.len(), 7, "{bledy:?}");
        assert!(bledy.iter().any(|b| b.contains("usuwanie_konta_url")));
        assert!(bledy.iter().any(|b| b.contains("firma.prywatnosc_url: adres https://")));
        assert!(sprawdz_konfiguracje(&json!([]), false).is_err());

        let kz = json!({
            "tablet": true,
            "funkcje": {"konta": false},
            "uprawnienia_ios": {"NSCameraUsageDescription": "Aparat"},
            "wtyczki": ["expo-camera"],
            "zablokowane_uprawnienia_android": ["android.permission.RECORD_AUDIO"]
        });
        let app = jarvo_app(&a, &kz).unwrap();
        assert_eq!(app["scheme"], "salonola");
        assert_eq!(app["bundle_ios"], "pl.salonola.app");
        assert_eq!(app["pakiet_android"], "pl.salonola.app");
        assert_eq!(app["kolory"]["glowny"], "#C2185B");
        assert_eq!(app["tablet"], true);
        let klucze: Vec<&str> = app.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "nazwa",
                "slug",
                "scheme",
                "wersja",
                "bundle_ios",
                "pakiet_android",
                "wlasciciel_expo",
                "expo_project_id",
                "tablet",
                "opis",
                "firma",
                "funkcje",
                "kolory",
                "uprawnienia_ios",
                "wtyczki",
                "zablokowane_uprawnienia_android"
            ]
        );
    }

    #[test]
    fn zasady_jarvo_lapia_problemy_i_przerwanie() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        fs::create_dir_all(&kat).unwrap();
        wymagane_pliki(&kat);
        fs::remove_file(kat.join("src/app/prywatnosc.tsx")).ok();
        fs::write(
            kat.join("jarvo.app.json"),
            json!({"funkcje": {"konta": true}, "uprawnienia_ios": {}}).to_string(),
        )
        .unwrap();
        fs::write(
            kat.join("package.json"),
            json!({"dependencies": {"expo-notifcations": "1.0.0"}}).to_string(),
        )
        .unwrap();
        fs::write(
            kat.join("src/lib/skaner.ts"),
            "import { CameraView } from 'expo-camera';\nconst k = 'sk_live_abcdefghijklmnop1234';\nconst s = process.env.EXPO_PUBLIC_SUPABASE_SERVICE_ROLE;\n// JARVO-TODO: dokończyć\n",
        )
        .unwrap();
        let mut fake = Fake::nowy(t.sciezka());
        fake.modul_do_klucza = vec![("expo-camera".to_owned(), "NSCameraUsageDescription".to_owned())];
        fake.zgodnosc_moduly = vec!["expo-camera".to_owned()];
        let mut p = bez_przerwania();
        let k = zasady_jarvo(&kat, &mut fake, &mut p).unwrap();
        let ids: BTreeSet<&str> = k.iter().map(|x| x["id"].as_str().unwrap()).collect();
        for id in [
            "J-USUWANIE",
            "J-UPRAWNIENIA",
            "J-SEKRET",
            "J-PACZKA",
            "J-TODO",
            "J-PUBLIC",
        ] {
            assert!(ids.contains(id), "brak {id}: {k:?}");
        }
        assert!(!ids.contains("J-ZASADY"));
        let todo = k
            .iter()
            .find(|x| x.get("id").and_then(Value::as_str) == Some("J-TODO"))
            .unwrap();
        assert_eq!(todo["ostrz"], true);
        assert!(todo["opis"].as_str().unwrap().contains("JARVO-TODO"));

        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let blad = zasady_jarvo(&kat, &mut fake, &mut przerwane).unwrap_err();
        assert!(czy_przerwanie(&blad));
    }

    #[test]
    fn zasady_jarvo_szablon_czysty_daje_j_zasady_na_poczatku() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        fs::create_dir_all(&kat).unwrap();
        wymagane_pliki(&kat);
        fs::write(
            kat.join("jarvo.app.json"),
            json!({"funkcje": {"konta": false}, "uprawnienia_ios": {"NSCameraUsageDescription": "Aparat"}}).to_string(),
        )
        .unwrap();
        fs::write(
            kat.join("package.json"),
            json!({"dependencies": {"expo-camera": "1.0.0"}}).to_string(),
        )
        .unwrap();
        fs::write(
            kat.join("src/lib/skaner.ts"),
            "import { CameraView } from 'expo-camera';\n",
        )
        .unwrap();
        let mut fake = Fake::nowy(t.sciezka());
        fake.modul_do_klucza = vec![("expo-camera".to_owned(), "NSCameraUsageDescription".to_owned())];
        fake.zgodnosc_moduly = vec!["expo-camera".to_owned()];
        let mut p = bez_przerwania();
        let k = zasady_jarvo(&kat, &mut fake, &mut p).unwrap();
        assert_eq!(k[0]["id"], "J-ZASADY");
        let todo = k
            .iter()
            .find(|x| x.get("id").and_then(Value::as_str) == Some("J-TODO"))
            .unwrap();
        assert_eq!(todo["ok"], true);
        assert_eq!(todo["ostrz"], false);
        assert_eq!(todo["opis"], "brak znaczników JARVO-TODO");
    }

    #[test]
    fn nowa_sprzata_po_bledzie_i_pusty_katalog() {
        let t = Katalog::nowy();
        let szablon = t.sciezka().join("szablon");
        fs::create_dir_all(&szablon).unwrap();
        fs::write(szablon.join("plik.txt"), "x").unwrap();
        let kat = t.sciezka().join("app");
        let mut fake = Fake::nowy(t.sciezka());
        fake.szablon = szablon;
        fake.ustaw_blad = Some("ikony.cjs: brak sharp".to_owned());
        let a = aplikacja();
        let zg = json!({});
        let mut p = bez_przerwania();
        let blad = nowa(&kat, &a, &zg, None, false, &mut fake, &mut p).unwrap_err();
        assert!(matches!(&blad, BladAplikacji::Blad(m) if m.contains("brak sharp")));
        assert!(!kat.exists());

        fs::create_dir_all(&kat).unwrap();
        let blad = nowa(&kat, &a, &zg, None, false, &mut fake, &mut p).unwrap_err();
        assert!(matches!(blad, BladAplikacji::Blad(_)));
        assert!(kat.exists());
        assert_eq!(fs::read_dir(&kat).unwrap().count(), 0);

        fs::remove_dir(&kat).unwrap();
        fake.ustaw_blad = None;
        let blad = nowa(&kat, &a, &zg, None, true, &mut fake, &mut p).unwrap_err();
        assert_eq!(fake.polecenia[0][..2], ["npm", "install"]);
        assert!(matches!(&blad, BladAplikacji::Blad(m) if m.contains("polecenie w teście")));
        assert!(!kat.exists(), "po nieudanym npm install nie zostaje połowa aplikacji");

        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("cudze.txt"), "x").unwrap();
        let blad = nowa(&kat, &a, &zg, None, false, &mut fake, &mut p).unwrap_err();
        assert!(matches!(&blad, BladAplikacji::Blad(m) if m.contains("nie jest pusty")));
        assert_eq!(fs::read_dir(&kat).unwrap().count(), 1);
    }

    #[test]
    fn grupa_linki_strona_i_spa() {
        let wyj = "Uploading…\n[{\"id\":\"u1\",\"group\":\"g-123\"},{\"id\":\"u2\",\"group\":\"g-123\"}]";
        assert_eq!(grupa_z_update(wyj).unwrap(), "g-123");
        let blad = grupa_z_update("[{\"group\":\"a\"},{\"group\":\"b\"}]").unwrap_err();
        assert!(matches!(&blad, BladAplikacji::Blad(m) if m.contains("jest 2")));
        let blad = grupa_z_update("bez jsona").unwrap_err();
        assert!(matches!(&blad, BladAplikacji::Blad(m) if m.contains("jest 0")));
        assert!(matches!(
            grupa_z_update("[zle").unwrap_err(),
            BladAplikacji::Rdzen(Blad::Json { .. })
        ));

        assert_eq!(link_aplikacji("http://x:9120/Ab_Cd/index.html"), "http://x:9120/Ab_Cd/");
        assert_eq!(link_aplikacji("http://x:9120/Ab_Cd/"), "http://x:9120/Ab_Cd/");
        assert_eq!(
            token_z_linku("http://100.64.0.7:9120/Ab_Cd-12/index.html?x=1#f"),
            "Ab_Cd-12"
        );
        let linki = linki_expo_go("proj 1/x", "g-1");
        assert!(linki["qr_svg"].as_str().unwrap().contains("projectId=proj+1%2Fx"));
        assert!(linki["url_tekst"].as_str().unwrap().ends_with("&format=url"));

        let t = Katalog::nowy();
        let out = t.sciezka().join("expo-go");
        let mut p = bez_przerwania();
        let strona = strona_expo_go(&out, "Salon Ola", "exp://u.expo.dev/p/g", "https://qr/x", &mut p).unwrap();
        let html = fs::read_to_string(&strona).unwrap();
        assert!(html.contains("href=\"exp://u.expo.dev/p/g\""));
        assert!(html.contains("<img src=\"https://qr/x\""));
        assert!(html.contains("Salon Ola"));

        let dist = t.sciezka().join("dist");
        fs::create_dir_all(&dist).unwrap();
        fs::write(dist.join("index.html"), "INDEX").unwrap();
        fs::create_dir_all(dist.join("_expo")).unwrap();
        fs::write(dist.join("_expo/a.js"), "JS").unwrap();
        assert_eq!(
            spa_sciezka(&sciezka_str(&dist), "/tok", "/tok/_expo/a.js"),
            sciezka_str(&zlacz_wiele(&dist, &["_expo", "a.js"]))
        );
        assert_eq!(
            spa_sciezka(&sciezka_str(&dist), "/tok", "/tok/wiecej"),
            sciezka_str(&zlacz(&dist, "index.html"))
        );
        assert_eq!(
            spa_sciezka(&sciezka_str(&dist), "/tok", "/tok/"),
            sciezka_str(&zlacz(&dist, "index.html"))
        );
        fs::write(t.sciezka().join("sekret.txt"), "S").unwrap();
        for adres in [
            "/tok/../sekret.txt",
            "/tok/%2e%2e/sekret.txt",
            "/tok/_expo/..%2F../sekret.txt",
        ] {
            assert_eq!(
                spa_sciezka(&sciezka_str(&dist), "/tok", adres),
                sciezka_str(&zlacz(&dist, "index.html")),
                "{adres}"
            );
        }
    }

    #[test]
    fn serwer_spa_i_pobieranie_url_lokalnie() {
        let _zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("dist");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("index.html"), "APLIKACJA").unwrap();
        fs::write(katalog.join("url.txt"), " exp://u.expo.dev/p/g \n").unwrap();
        let mut p = bez_przerwania();
        let mut serwer = SerwerSpa::nowy(&katalog, "/tok123/", &mut p).unwrap();
        let port = serwer.port();
        let klient = Klient::instalator().unwrap();
        let tekst = pobierz_tekst_klientem(klient, &format!("http://127.0.0.1:{port}/tok123/"), 5, &mut p)
            .unwrap()
            .unwrap();
        assert_eq!(tekst, "APLIKACJA");
        let klient = Klient::instalator().unwrap();
        let url = pobierz_tekst_klientem(klient, &format!("http://127.0.0.1:{port}/tok123/url.txt"), 5, &mut p)
            .unwrap()
            .unwrap();
        assert!(url.contains("exp://u.expo.dev/p/g"));
        serwer.shutdown();
        serwer.shutdown();
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        let pusty = t.sciezka().join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        let mut pusty_serwer = SerwerSpa::nowy(&pusty, "/x", &mut p).unwrap();
        let klient = Klient::instalator().unwrap();
        assert_eq!(
            pobierz_tekst_klientem(
                klient,
                &format!("http://127.0.0.1:{}/x/", pusty_serwer.port()),
                5,
                &mut p,
            )
            .unwrap(),
            None
        );
        pusty_serwer.shutdown();

        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let blad = SerwerSpa::nowy(&katalog, "/tok", &mut przerwane).unwrap_err();
        assert!(czy_przerwanie(&blad));
        let klient = Klient::instalator().unwrap();
        let blad = pobierz_tekst_klientem(klient, "http://127.0.0.1:1/x", 1, &mut przerwane).unwrap_err();
        assert!(czy_przerwanie(&blad));
    }

    #[test]
    fn main_pomoc_bledy_konfiguracja_i_przerwanie() {
        let t = Katalog::nowy();
        let mut fake = Fake::nowy(t.sciezka());
        let mut p = bez_przerwania();
        let WynikCli::SystemExitKod { kod, wyjscie, bledy } =
            main("jarvo skrypt aplikacja", &["--help".to_owned()], &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 0);
        assert!(bledy.is_empty());
        assert!(wyjscie.starts_with("usage: jarvo skrypt aplikacja [-h]\n                              {konfiguracja,nowa,ustaw,sprawdz,eksport,podglad,expo-go} ...\n\nAplikacja Expo"));
        assert!(wyjscie.ends_with("options:\n  -h, --help            show this help message and exit\n"));

        for argument in ["-hx", "--he"] {
            let WynikCli::SystemExitKod { kod, bledy, .. } =
                main("jarvo skrypt aplikacja", &[argument.to_owned()], &mut fake, &mut p).unwrap()
            else {
                panic!("oczekiwano SystemExit");
            };
            assert_eq!(kod, 0);
            assert!(bledy.is_empty());
        }

        let WynikCli::SystemExitKod { kod, bledy, .. } = main(
            "jarvo skrypt aplikacja",
            &["nowa".to_owned(), "k".to_owned(), "--ap".to_owned(), "a".to_owned()],
            &mut fake,
            &mut p,
        )
        .unwrap() else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("--zgodnosc"));

        let WynikCli::SystemExitKod { kod, wyjscie, bledy } = main(
            "jarvo skrypt aplikacja",
            &["podglad".to_owned(), "--help".to_owned()],
            &mut fake,
            &mut p,
        )
        .unwrap() else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 0);
        assert!(wyjscie.starts_with("usage: jarvo skrypt aplikacja podglad [-h] [--trasy [TRASY ...]] [--bez-eksportu]\n                                      katalog\n"));
        assert!(bledy.is_empty());

        let WynikCli::SystemExitKod { kod, wyjscie, bledy } =
            main("jarvo skrypt aplikacja", &[], &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(wyjscie.is_empty());
        assert!(bledy.contains("the following arguments are required: cmd"));

        let WynikCli::SystemExitKod { kod, bledy, .. } =
            main("jarvo skrypt aplikacja", &["nowa".to_owned()], &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("the following arguments are required: katalog, --aplikacja, --zgodnosc"));

        let WynikCli::Kod { kod, wyjscie, bledy: _ } = main(
            "jarvo skrypt aplikacja",
            &["konfiguracja".to_owned()],
            &mut fake,
            &mut p,
        )
        .unwrap() else {
            panic!("oczekiwano kodu");
        };
        assert_eq!(kod, 0);
        assert_eq!(wyjscie, KONFIGURACJA);

        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let blad = main(
            "jarvo skrypt aplikacja",
            &["sprawdz".to_owned(), "x".to_owned()],
            &mut fake,
            &mut przerwane,
        )
        .unwrap_err();
        assert!(czy_przerwanie(&blad));
    }
}
