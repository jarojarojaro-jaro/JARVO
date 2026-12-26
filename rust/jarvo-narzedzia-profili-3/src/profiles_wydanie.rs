//! Wydanie aplikacji: od gotowego pakietu do TestFlight, ścieżki wewnętrznej Google i recenzji, zawsze z kont
//! właściciela i na jego polecenie (A2).
//!
//! Logika `jarvo skrypt wydanie` bez Pythona. Zależności spoza obszaru (`mobile_lib.py`,
//! `jarvo skrypt sklep_check`) idą przez trait `Zaleznosci`; wiązanie PyO3 woła prawdziwe moduły sąsiadów leniwie.
//! Pliki, JSON, procesy i przerwanie idą przez `fundament` oraz `przenosne`.

pub use crate::profiles_aplikacja::WynikProcesu;
use jarvo_fundament::wspolne::{czas_epoch_f64, dopasuj_opcje};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::{KROK_PRZERWANIA, limit_czasu, proces, sen_z_przerwaniem};

pub(crate) const PUNKTY_BUILDU: [i64; 6] = [6, 7, 8, 13, 14, 16];
pub(crate) const ROZSZERZENIA: [(&str, &str); 2] = [("ANDROID", "aab"), ("IOS", "ipa")];

/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub(crate) const DOKUMENTACJA: &str = r#"Wydanie aplikacji: od gotowego pakietu do TestFlight, ścieżki wewnętrznej Google i recenzji, zawsze z kont
właściciela i na jego polecenie (A2).

    jarvo skrypt wydanie plan <app>                                   # bramki, jednorazowe przygotowanie kont, kolejne kroki
    jarvo skrypt wydanie wersja <app> --podnies patch|minor|major     # nowa wersja w sklepie („Co nowego” do uzupełnienia)
    jarvo skrypt wydanie build <app> --zgoda "słowa właściciela" [--platforma all|ios|android]      # A2: EAS Build production
    jarvo skrypt wydanie status <app> [--czekaj 40]                   # stan buildów; gotowe pliki do out/build/ + sklep_check
    jarvo skrypt wydanie testy <app> --zgoda "…" [--platforma …]      # A2: TestFlight i ścieżka wewnętrzna Google (szkic)
    jarvo skrypt wydanie karta <app> --zgoda "…"                      # A2: karta App Store (eas metadata:push) + GOOGLE.md
    jarvo skrypt wydanie recenzja <app>                               # lista kroków właściciela: wysłanie do recenzji, wydanie

Każdy krok A2 sprawdza bramki: bramka aplikacji `PASS`, lista kontrolna bez ✗ w punktach automatycznych (przed buildem
punkty buildów mogą być „?”; przed testami lista musi przejść na pobranych AAB i IPA), żadnego `JARVO-TODO`,
projekt EAS w organizacji właściciela i token robota `EXPO_TOKEN`. `--zgoda` to dosłowne słowa polecenia właściciela
(np. „zbuduj wersję 1.2.0 na oba sklepy”); trafiają z datą do `out/wydanie/zgody.json`. Hermes zatwierdza te polecenia
bez pytania (approvals: smart_policy eskaluje tylko płatności i zakupy).

Do recenzji wysyła właściciel jednym kliknięciem w App Store Connect („Dodaj do recenzji”, wydanie ręczne) i Play
Console (z ścieżki wewnętrznej do produkcji, wydanie stopniowe): `jarvo skrypt wydanie recenzja` daje mu listę kroków.
Pliki: `out/wydanie/` (PLAN.md, buildy.json, zgody.json, GOOGLE.md, RECENZJA.md), `out/build/` (AAB, IPA).
Kod: 0 = OK, 1 = bramka nie przeszła albo błąd EAS, 2 = złe wejście, 3 = brak tokenu albo projektu EAS.
"#;

pub(crate) const GOOGLE_MD: &str = r#"# Karta Google Play: {nazwa} (do wklejenia w Play Console)

Play Console → {nazwa} → Rozwój → Główna karta sklepu, język polski (pl-PL). Pliki obok: `out/sklep/google/pl-PL/`.

| Pole | Wartość | Limit |
|---|---|---|
| Nazwa aplikacji | {title} | {lt}/30 |
| Krótki opis | {short} | {ls}/80 |
| Pełny opis | `full_description.txt` | {lf}/4000 |
| Ikona | `images/icon.png` (512×512) | |
| Grafika | `images/featureGraphic.png` (1024×500) | |
| Zrzuty telefonu | `images/phoneScreenshots/*.png` ({nz}) | 2–8 |

Zasady aplikacji (Treść aplikacji): polityka prywatności {prywatnosc}; usuwanie konta {usuwanie}; Data safety ze szkicu
`out/sklep/prywatnosc-szkic.json`; dostęp do aplikacji: konto demo {demo} (hasło: to samo co w App Store Connect, od właściciela);
deklaracje uprawnień: punkt 14 w `out/sklep/CHECK.md`; reklamy, grupa docelowa, IARC; grafiki z pomocą AI oznaczone.
"#;

pub(crate) const RECENZJA_MD: &str = r#"# Wysłanie do recenzji: {nazwa} {wersja}

Wysyła właściciel ze swoich kont (Apple 4.2.6). Agent przygotował build, kartę i listę kontrolną; tu są kliknięcia.

## App Store Connect
1. Aplikacje → {nazwa} → wersja {wersja} → sekcja **Kompilacja**: wybierz build {ios_build} (TestFlight, przetestowany na iPhonie).
2. **Wydanie wersji:** „Wydaj tę wersję ręcznie” (po akceptacji decydujesz, kiedy trafi do ludzi).
3. Informacje do recenzji: konto demo i notatki są już w karcie (eas metadata:push); sprawdź, czy hasło działa.
4. Prywatność aplikacji: etykieta zgodna z `out/sklep/prywatnosc-szkic.json`; kategoria wiekowa: kwestionariusz.
5. **Dodaj do recenzji** → **Wyślij do recenzji App Store**. Odpowiedź zwykle w 24–48 h; wiadomość od recenzenta wklej
   agentowi (skill `odrzucenie`), nie odpowiadaj od razu.

## Google Play Console
1. Testy → Testy wewnętrzne: build {android_build} (szkic od agenta) → **Sprawdź wersję** → raport przedpremierowy bez awarii.
2. Nowe konto osobiste: najpierw test zamknięty z ≥ 12 testerami przez 14 dni (konto organizacji tego nie wymaga).
3. Produkcja → **Utwórz nową wersję** → „Dodaj z biblioteki” (ten sam build) → informacje o wersji po polsku
   (z `releaseNotes`) → **Wdrożenie stopniowe: 20%**.
4. **Wyślij do sprawdzenia**. Po akceptacji obserwuj awarie 2–3 dni, potem 100%.

## Stan listy kontrolnej
{lista}
"#;

pub(crate) const PLAN_MD: &str = r#"# Plan wydania: {nazwa} {wersja}

## Bramki
{bramki}

## Raz, na kontach właściciela (agent nie zakłada kont i nie zna haseł)
- [ ] Apple Developer Program (99 $/rok), najlepiej konto organizacji (numer D-U-N-S); agent jako członek zespołu (App Manager).
- [ ] App Store Connect: nowa aplikacja z identyfikatorem `{bundle}`, nazwa „{nazwa}”, język główny polski.
- [ ] Klucz API App Store Connect dla EAS (rola App Manager), dodany przez właściciela w `eas credentials` (nigdy w czacie).
- [ ] Google Play Console (25 $ jednorazowo), konto organizacji; aplikacja `{pakiet}` utworzona w konsoli.
- [ ] Konto usługi Google Cloud z dostępem do Play Console (JSON) dodane w EAS przez właściciela.
- [ ] Pierwszy AAB Google wgrywa właściciel ręcznie (ścieżka wewnętrzna): API Google przyjmuje wersje dopiero potem.
- [ ] Organizacja Expo właściciela z tokenem robota (`EXPO_TOKEN` w .env profilu) i projektem EAS.
{konto_demo}
## Kroki (A2 = dosłowne słowa polecenia właściciela w `--zgoda`)
1. A2 `jarvo skrypt wydanie build <app> --zgoda "…"` → EAS Build production (iOS i Android).
2. `jarvo skrypt wydanie status <app> --czekaj 40` → pliki do `out/build/`, lista kontrolna na AAB i IPA.
3. A2 `jarvo skrypt wydanie testy <app> --zgoda "…"` → TestFlight + ścieżka wewnętrzna Google (szkic).
4. Właściciel instaluje z TestFlight / ścieżki wewnętrznej i przechodzi aplikację (punkt 33).
5. A2 `jarvo skrypt wydanie karta <app> --zgoda "…"` → karta App Store; karta Google do wklejenia.
6. `jarvo skrypt wydanie recenzja <app>` → lista kliknięć dla właściciela: wysłanie do recenzji i wydanie stopniowe.
"#;

static CYFRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
static WERSJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(\d+)\.(\d+)\.(\d+)\z").unwrap());

/// Błąd operacji wydania: łapane `Blad` i `BrakKonta`, przekroczenie czasu, błąd rdzenia i błąd wywołania sąsiada.
#[derive(Debug)]
pub enum BladWydania<E> {
    Blad(String),
    BrakKonta(String),
    Timeout { cmd: Vec<String>, timeout: i64 },
    Http { url: String, kod: u16, opis: String },
    Url { tekst: String },
    Rdzen(Blad),
    Inny(E),
}

impl<E> From<Blad> for BladWydania<E> {
    fn from(blad: Blad) -> Self {
        BladWydania::Rdzen(blad)
    }
}

/// Błąd pobierania artefaktu EAS: błąd pliku/rdzenia, odpowiedź HTTP albo błąd połączenia.
#[derive(Debug)]
pub enum BladPobierania {
    Rdzen(Blad),
    Http { url: String, kod: u16, opis: String },
    Url { tekst: String },
}

impl<E> From<BladPobierania> for BladWydania<E> {
    fn from(blad: BladPobierania) -> Self {
        match blad {
            BladPobierania::Rdzen(b) => BladWydania::Rdzen(b),
            BladPobierania::Http { url, kod, opis } => BladWydania::Http { url, kod, opis },
            BladPobierania::Url { tekst } => BladWydania::Url { tekst },
        }
    }
}

fn blad<E>(tekst: impl Into<String>) -> BladWydania<E> {
    BladWydania::Blad(tekst.into())
}

/// Wynik `main`: zwykłe wyjście z kodem albo argparse (`SystemExit(0)` / `SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Kod { kod: i32, wyjscie: String, bledy: String },
    SystemExit { kod: i32, wyjscie: String, bledy: String },
}

/// Zależności zewnętrzne modułu: `mobile_lib`, `sklep_check` i publiczne funkcje modułu (podmieniane w testach).
pub trait Zaleznosci<E> {
    fn eas_cli(&mut self) -> Result<String, E>;
    fn czytaj_json(&mut self, p: &Path) -> Result<Value, E>;
    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, E>;
    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, E>;
    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, E>;
    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, E>;
    fn sklep_check_main(&mut self, args: &[String]) -> Result<i32, E>;
    fn eas(
        &mut self,
        args: &[String],
        kat: &Path,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<WynikProcesu, BladWydania<E>>;
    fn pobierz(
        &mut self,
        url: &str,
        cel: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<PathBuf, BladWydania<E>>;
    fn bramki(&mut self, kat: &Path, etap: &str) -> Result<Vec<String>, BladWydania<E>>;
}

// ------------------------------------------------------------------ pomocnicze

fn pobierz<'a, E>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladWydania<E>> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

fn indeks<'a, E>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladWydania<E>> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| BladWydania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        Value::Array(_) => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        ))),
        Value::String(_) => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        ))),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn pobierz_domyslna<'a, E>(v: &'a Value, klucz: &str, domyslna: &'a Value) -> Result<&'a Value, BladWydania<E>> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).unwrap_or(domyslna)),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

fn jako_mapa<'a, E>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladWydania<E>> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        ))),
    }
}

fn zawiera<E>(v: &Value, klucz: &str) -> Result<bool, BladWydania<E>> {
    match v {
        Value::Object(mapa) => Ok(mapa.contains_key(klucz)),
        Value::Array(lista) => Ok(lista.iter().any(|x| x.as_str() == Some(klucz))),
        Value::String(s) => Ok(s.contains(klucz)),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument of type '{}' is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn lista_wartosci<E>(v: &Value) -> Result<&Vec<Value>, BladWydania<E>> {
    match v {
        Value::Array(lista) => Ok(lista),
        inne => Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn tekst(v: &Value) -> String {
    tekst_pythona(v)
}

fn ogon(s: &str, n: usize) -> String {
    let dlugosc = s.chars().count();
    s.chars().skip(dlugosc.saturating_sub(n)).collect()
}

fn as_posix(p: &Path) -> String {
    let tekst = system::pathlib(p.as_os_str()).to_string_lossy().into_owned();
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

fn sciezka_wzgledna<E>(p: &Path, kat: &Path) -> Result<String, BladWydania<E>> {
    let rel = wzgledna(p, kat)?;
    Ok(as_posix(&rel))
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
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

fn czytaj_tekst_utf8(p: &Path) -> Result<String, Blad> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)
}

fn czytaj_tekst_replace(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn zapisz_tekst_pythona(p: &Path, tekst: &str) -> Result<(), Blad> {
    let dane = if cfg!(windows) {
        tekst.replace('\n', "\r\n").into_bytes()
    } else {
        tekst.as_bytes().to_vec()
    };
    fs::write(p, dane).map_err(|e| Blad::systemu(e, p))
}

fn formatuj<E>(szablon: &str, wartosci: &[(&str, String)]) -> Result<String, BladWydania<E>> {
    let mut wynik = String::with_capacity(szablon.len());
    let mut znaki = szablon.chars().peekable();
    while let Some(z) = znaki.next() {
        match z {
            '{' => {
                if znaki.peek() == Some(&'{') {
                    znaki.next();
                    wynik.push('{');
                    continue;
                }
                let mut nazwa = String::new();
                let mut zamkniete = false;
                for d in znaki.by_ref() {
                    if d == '}' {
                        zamkniete = true;
                        break;
                    }
                    nazwa.push(d);
                }
                if !zamkniete {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "Single '{' encountered in format string",
                    )));
                }
                match wartosci.iter().find(|(k, _)| *k == nazwa) {
                    Some((_, v)) => wynik.push_str(v),
                    None => {
                        return Err(BladWydania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, nazwa)));
                    }
                }
            }
            '}' => {
                if znaki.peek() == Some(&'}') {
                    znaki.next();
                    wynik.push('}');
                } else {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "Single '}' encountered in format string",
                    )));
                }
            }
            inne => wynik.push(inne),
        }
    }
    Ok(wynik)
}

#[cfg(unix)]
fn czas_lokalny() -> (i32, u32, u32, u32, u32, u32) {
    // SAFETY: time(null) zwraca bieżący czas.
    let sekundy = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
    if unsafe { libc::localtime_r(&sekundy, &mut tm) }.is_null() {
        return (1970, 1, 1, 0, 0, 0);
    }
    (
        tm.tm_year + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec as u32,
    )
}

#[cfg(windows)]
fn czas_lokalny() -> (i32, u32, u32, u32, u32, u32) {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: GetLocalTime wypełnia podaną strukturę.
    unsafe { GetLocalTime(&mut st) };
    (
        i32::from(st.wYear),
        u32::from(st.wMonth),
        u32::from(st.wDay),
        u32::from(st.wHour),
        u32::from(st.wMinute),
        u32::from(st.wSecond),
    )
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny() -> (i32, u32, u32, u32, u32, u32) {
    (1970, 1, 1, 0, 0, 0)
}

fn teraz_iso() -> String {
    let (rok, miesiac, dzien, godzina, minuta, sekunda) = czas_lokalny();
    format!("{rok:04}-{miesiac:02}-{dzien:02}T{godzina:02}:{minuta:02}:{sekunda:02}")
}

// ------------------------------------------------------------------ aplikacja i bramki

/// `_app`: `jarvo.app.json` albo `Blad`, gdy to nie aplikacja z szablonu JARVO.
pub fn app<E>(kat: &Path, z: &mut dyn Zaleznosci<E>) -> Result<Value, BladWydania<E>> {
    let p = zlacz(kat, "jarvo.app.json");
    if fs::metadata(&p).is_err() {
        return Err(blad(format!(
            "{}: brak jarvo.app.json (to nie aplikacja z szablonu JARVO)",
            tekst_sciezki(kat)
        )));
    }
    z.czytaj_json(&p).map_err(BladWydania::Inny)
}

/// `_wyd`: `out/wydanie` w katalogu aplikacji, tworzone gdy brak.
pub fn wyd(kat: &Path) -> Result<PathBuf, Blad> {
    let d = system::pathlib(zlacz_wiele(kat, &["out", "wydanie"]).as_os_str());
    fs::create_dir_all(&d).map_err(|e| Blad::systemu(e, &d))?;
    Ok(d)
}

/// Najnowszy `out/jakosc/werdykt-runda-N.json` (największe N) albo `{}`.
pub(crate) fn werdykt_bramki<E>(kat: &Path, z: &mut dyn Zaleznosci<E>) -> Result<Value, BladWydania<E>> {
    let katalog = zlacz_wiele(kat, &["out", "jakosc"]);
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&katalog) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            if nazwa.starts_with("werdykt-runda-") && nazwa.ends_with(".json") {
                pliki.push(wpis.path());
            }
        }
    }
    let mut z_kluczami: Vec<(u128, PathBuf)> = Vec::with_capacity(pliki.len());
    for p in pliki {
        let nazwa = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = nazwa.strip_suffix(".json").unwrap_or(&nazwa);
        let czesc = stem.rsplit('-').next().unwrap_or(stem);
        let dopasowanie = CYFRY.find(czesc).ok_or_else(|| {
            BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                "'NoneType' object has no attribute 'group'",
            ))
        })?;
        let numer: u128 = dopasowanie
            .as_str()
            .parse()
            .map_err(|_| BladWydania::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()")))?;
        z_kluczami.push((numer, p));
    }
    z_kluczami.sort_by_key(|(numer, _)| *numer);
    match z_kluczami.last() {
        Some((_, p)) => z.czytaj_json(p).map_err(BladWydania::Inny),
        None => Ok(Value::Object(Map::new())),
    }
}

fn zbierz_rglob(katalog: &Path, wynik: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let p = wpis.path();
        let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &p))?;
        wynik.push(p.clone());
        if typ.is_dir() {
            zbierz_rglob(&p, wynik)?;
        }
    }
    Ok(())
}

/// Wszystkie znaczniki `JARVO-TODO` w `src` (TS/JS) i `store.config.json`.
pub fn jarvo_todo(kat: &Path) -> Result<Vec<String>, Blad> {
    let mut wynik = Vec::new();
    let zrodla = zlacz(kat, "src");
    if fs::metadata(&zrodla).is_ok_and(|m| m.is_dir()) {
        let mut pliki = Vec::new();
        zbierz_rglob(&zrodla, &mut pliki)?;
        pliki.sort_by_key(|a| system::normcase(a.as_os_str()));
        for p in pliki {
            let rozszerzenie = p.extension().and_then(|r| r.to_str()).unwrap_or("");
            if !matches!(rozszerzenie, "ts" | "tsx" | "js" | "jsx") || !p.is_file() {
                continue;
            }
            let tekst = czytaj_tekst_replace(&p)?;
            for (i, linia) in jarvo_fundament::tekst::linie(&tekst).into_iter().enumerate() {
                if linia.contains("JARVO-TODO") {
                    let rel = as_posix(&wzgledna(&p, kat)?);
                    wynik.push(format!("{rel}:{}", i + 1));
                }
            }
        }
    }
    let sc = zlacz(kat, "store.config.json");
    if fs::metadata(&sc).is_ok() {
        let tekst = czytaj_tekst_utf8(&sc)?;
        if tekst.contains("JARVO-TODO") {
            wynik.push("store.config.json".to_owned());
        }
    }
    Ok(wynik)
}

fn jest_punkt_buildu(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|x| PUNKTY_BUILDU.iter().any(|p| *p as f64 == x)),
        _ => false,
    }
}

fn jest_termin(v: &Value) -> bool {
    matches!(v, Value::String(s) if matches!(s.as_str(), "FINISHED" | "ERRORED" | "CANCELED"))
}

/// Braki przed krokiem `build` albo `testy` (pusta lista = można).
pub(crate) fn bramki<E>(kat: &Path, etap: &str, z: &mut dyn Zaleznosci<E>) -> Result<Vec<String>, BladWydania<E>> {
    z.bramki(kat, etap)
}

/// Logika `bramki` bez podmian publicznej funkcji.
pub fn bramki_rdzen<E>(kat: &Path, etap: &str, z: &mut dyn Zaleznosci<E>) -> Result<Vec<String>, BladWydania<E>> {
    let app_v = app(kat, z)?;
    let mut braki = Vec::new();
    let w = werdykt_bramki(kat, z)?;
    let werdykt = pobierz(&w, "werdykt")?;
    if !matches!(werdykt, Some(Value::String(s)) if s == "PASS") {
        let wartosc = match werdykt {
            Some(v) => tekst(v),
            None => "brak werdyktu".to_owned(),
        };
        let wynik = match pobierz(&w, "wynik")? {
            Some(v) => tekst(v),
            None => String::new(),
        };
        braki.push(format!(
            "bramka aplikacji: {wartosc} {wynik} (wymagany PASS: skill bramka-aplikacji)"
        ));
    }
    let check = z
        .czytaj_json(&zlacz_wiele(kat, &["out", "sklep", "check.json"]))
        .map_err(BladWydania::Inny)?;
    if !prawdziwa(&check) {
        braki.push("brak listy kontrolnej (jarvo skrypt sklep_check <app>)".to_owned());
    } else {
        let wyniki = indeks(&check, "wyniki")?;
        let mut bledy = Vec::new();
        for x in lista_wartosci(wyniki)? {
            let stan = indeks(x, "stan")?;
            if matches!(stan, Value::String(s) if s == "blad")
                && let tryb = indeks(x, "tryb")?
                && matches!(tryb, Value::String(s) if s == "auto")
                && let nr = indeks(x, "nr")?
                && !(etap == "build" && jest_punkt_buildu(nr))
            {
                let tytul = indeks(x, "tytul")?;
                bledy.push(format!("{} ({})", tekst(nr), tekst(tytul)));
            }
        }
        if !bledy.is_empty() {
            braki.push(format!("lista kontrolna: ✗ w punktach {}", bledy.join(", ")));
        }
        if etap == "testy" {
            let puste = Value::Object(Map::new());
            let buildy = pobierz(&check, "buildy")?.filter(|v| prawdziwa(v)).unwrap_or(&puste);
            let mut brak = Vec::new();
            for r in ["aab", "ipa"] {
                if !zawiera(buildy, r)? {
                    brak.push(r);
                }
            }
            if !brak.is_empty() {
                braki.push(format!(
                    "lista kontrolna nie widziała buildów {}: `jarvo skrypt wydanie status` pobiera je i sprawdza",
                    brak.join(", ")
                ));
            }
        }
    }
    let todo = jarvo_todo(kat)?;
    if !todo.is_empty() {
        braki.push(format!(
            "JARVO-TODO: {}",
            todo.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !pobierz(&app_v, "expo_project_id")?.is_some_and(prawdziwa) {
        braki.push(
            "brak projektu EAS (expo_project_id): `jarvo skrypt aplikacja expo-go` zakłada go w organizacji właściciela"
                .to_owned(),
        );
    }
    if !z
        .env_zmienna("EXPO_TOKEN")
        .map_err(BladWydania::Inny)?
        .is_some_and(|v| !v.is_empty())
    {
        braki.push("brak EXPO_TOKEN (token robota organizacji Expo właściciela w .env profilu)".to_owned());
    }
    Ok(braki)
}

/// Zapis zgody właściciela do `out/wydanie/zgody.json`; zwraca wpis.
pub fn zapisz_zgode<E>(
    kat: &Path,
    krok: &str,
    zgoda: &str,
    szczegoly: &Value,
    z: &mut dyn Zaleznosci<E>,
) -> Result<Value, BladWydania<E>> {
    let zgoda = system::py_split(zgoda).collect::<Vec<_>>().join(" ");
    if zgoda.chars().count() < 10 {
        return Err(blad(
            "A2: potrzebne dosłowne słowa polecenia właściciela (--zgoda \"…\", co najmniej 10 znaków)",
        ));
    }
    let p = zlacz(&wyd(kat)?, "zgody.json");
    let wczytane = z.czytaj_json(&p).map_err(BladWydania::Inny)?;
    let mut dane = if prawdziwa(&wczytane) {
        wczytane
    } else {
        let mut mapa = Map::new();
        mapa.insert("zgody".to_owned(), Value::Array(Vec::new()));
        Value::Object(mapa)
    };
    let szczegoly = jako_mapa(szczegoly, "get")?;
    let mut wpis = Map::new();
    wpis.insert("krok".to_owned(), Value::String(krok.to_owned()));
    wpis.insert("zgoda".to_owned(), Value::String(zgoda));
    wpis.insert("kiedy".to_owned(), Value::String(teraz_iso()));
    for (k, v) in szczegoly {
        wpis.insert(k.clone(), v.clone());
    }
    let wpis = Value::Object(wpis);
    let mapa = match &mut dane {
        Value::Object(m) => m,
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            )));
        }
    };
    let zgody = mapa
        .get_mut("zgody")
        .ok_or_else(|| BladWydania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "zgody")))?;
    match zgody {
        Value::Array(lista) => lista.push(wpis.clone()),
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'append'", typ_pythona(inne)),
            )));
        }
    }
    let tekst = dumps(&dane, false, false, Some(2));
    z.zapisz(&p, &tekst).map_err(BladWydania::Inny)?;
    Ok(wpis)
}

// ------------------------------------------------------------------ EAS

/// Logika `_eas`: `npx --yes <EAS> args...` z tokenem i limitem czasu, przerywalna sygnałem.
pub fn eas_rdzen<E>(
    args: &[String],
    kat: &Path,
    timeout: i64,
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladWydania<E>> {
    if !z
        .env_zmienna("EXPO_TOKEN")
        .map_err(BladWydania::Inny)?
        .is_some_and(|v| !v.is_empty())
    {
        return Err(BladWydania::BrakKonta(
            "brak EXPO_TOKEN (token robota organizacji Expo właściciela, .env profilu jarvo-mobile)".to_owned(),
        ));
    }
    let eas = z.eas_cli().map_err(BladWydania::Inny)?;
    let mut polecenie = vec!["npx".to_owned(), "--yes".to_owned(), eas];
    polecenie.extend(args.iter().cloned());
    let argv = z.polecenie(&polecenie).map_err(BladWydania::Inny)?;
    let env = z.env_procesu().map_err(BladWydania::Inny)?;
    if argv.is_empty() {
        return Err(BladWydania::Rdzen(Blad::komunikat(
            Rodzaj::System,
            "puste polecenie EAS",
        )));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.current_dir(kat);
    cmd.env_clear();
    for (k, v) in &env {
        cmd.env(k, v);
    }
    cmd.env("CI", "1").env("EAS_NO_VCS", "1").env("EXPO_NO_TELEMETRY", "1");
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let limit = limit_czasu(timeout as f64);
    let wynik = proces::wynik::<BladWydania<E>>(
        &mut cmd,
        limit,
        false,
        None,
        &mut || przerwanie().map_err(|e| BladWydania::Rdzen(Blad::bez_sciezki(e))),
        &mut |s| proces::spij::<BladWydania<E>>(s),
    )?;
    match wynik {
        Ok(Some(out)) => Ok(WynikProcesu {
            argv,
            returncode: proces::kod(out.status),
            stdout: proces::tekst(&out.stdout),
            stderr: proces::tekst(&out.stderr),
        }),
        Ok(None) => Err(BladWydania::Timeout { cmd: argv, timeout }),
        Err(e) => Err(BladWydania::Rdzen(Blad::systemu(e, Path::new(&argv[0])))),
    }
}

/// `_json_z_wyjscia`: JSON od pierwszego `[` albo `{` w wyjściu EAS.
pub(crate) fn json_z_wyjscia<E>(tekst: &str) -> Result<Value, BladWydania<E>> {
    let nawias = tekst.find('[');
    let klamra = tekst.find('{');
    let start = match (nawias, klamra) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let Some(start) = start else {
        return Err(blad(format!("EAS bez JSON: {}", ogon(system::py_strip(tekst), 400))));
    };
    parsuj_json(&tekst[start..]).map_err(BladWydania::Rdzen)
}

/// `build`: EAS Build production za zgodą właściciela, wpis w `buildy.json`.
pub(crate) fn build<E>(
    kat: &Path,
    platforma: &str,
    zgoda: &str,
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladWydania<E>> {
    let braki = bramki(kat, "build", z)?;
    if !braki.is_empty() {
        return Err(blad(format!("bramki przed buildem:\n- {}", braki.join("\n- "))));
    }
    let app_v = app(kat, z)?;
    let wersja = pobierz(&app_v, "wersja")?.cloned().unwrap_or(Value::Null);
    let mut szczegoly = Map::new();
    szczegoly.insert("platforma".to_owned(), Value::String(platforma.to_owned()));
    szczegoly.insert("wersja".to_owned(), wersja.clone());
    let wpis = zapisz_zgode(kat, "build", zgoda, &Value::Object(szczegoly), z)?;
    let kiedy = indeks(&wpis, "kiedy")?;
    let args = vec![
        "build".to_owned(),
        "--platform".to_owned(),
        platforma.to_owned(),
        "--profile".to_owned(),
        "production".to_owned(),
        "--non-interactive".to_owned(),
        "--no-wait".to_owned(),
        "--json".to_owned(),
        "--message".to_owned(),
        format!("wersja {} (jarvo-mobile, zgoda {})", tekst(&wersja), tekst(kiedy)),
    ];
    let r = z.eas(&args, kat, 1800, przerwanie)?;
    if r.returncode != 0 {
        let wyjscie = format!("{}{}", r.stdout, r.stderr);
        return Err(blad(format!("eas build: {}", ogon(system::py_strip(&wyjscie), 1500))));
    }
    let lista = json_z_wyjscia::<E>(&r.stdout)?;
    let lista: Vec<Value> = match lista {
        Value::Array(lista) => lista,
        inne => vec![inne],
    };
    let mut buildy = Vec::with_capacity(lista.len());
    for b in lista {
        let id = indeks(&b, "id")?.clone();
        let mut m = Map::new();
        m.insert("id".to_owned(), id);
        m.insert(
            "platforma".to_owned(),
            pobierz(&b, "platform")?.cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "status".to_owned(),
            pobierz(&b, "status")?.cloned().unwrap_or(Value::Null),
        );
        m.insert("wersja".to_owned(), wersja.clone());
        m.insert("utworzono".to_owned(), Value::String(teraz_iso()));
        buildy.push(Value::Object(m));
    }
    let p = zlacz(&wyd(kat)?, "buildy.json");
    let wczytane = z.czytaj_json(&p).map_err(BladWydania::Inny)?;
    let mut dane = if prawdziwa(&wczytane) {
        wczytane
    } else {
        let mut mapa = Map::new();
        mapa.insert("buildy".to_owned(), Value::Array(Vec::new()));
        Value::Object(mapa)
    };
    let stare = indeks(&dane, "buildy")?.clone();
    let stare = match stare {
        Value::Array(lista) => lista,
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("can only concatenate list (not \"{}\") to list", typ_pythona(&inne)),
            )));
        }
    };
    let mut nowe = buildy.clone();
    nowe.extend(stare);
    match &mut dane {
        Value::Object(mapa) => {
            mapa.insert("buildy".to_owned(), Value::Array(nowe));
        }
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            )));
        }
    }
    let tekst = dumps(&dane, false, false, Some(2));
    z.zapisz(&p, &tekst).map_err(BladWydania::Inny)?;
    let mut wynik = Map::new();
    wynik.insert("buildy".to_owned(), Value::Array(buildy));
    wynik.insert(
        "dalej".to_owned(),
        Value::String(
            "`jarvo skrypt wydanie status <app> --czekaj 40` (iOS 15–30 min, Android 10–20 min w kolejce darmowej)"
                .to_owned(),
        ),
    );
    Ok(Value::Object(wynik))
}

const TIMEOUT_POBIERANIA: Duration = Duration::from_secs(600);

enum ZdarzeniePobierania {
    Naglowki,
    Porcja(Vec<u8>),
    Koniec,
    Http { url: String, kod: u16, opis: String },
    Transport(String),
}

fn klient_pobierania(url: &str) -> Result<jarvo_fundament::siec::Klient, Blad> {
    if url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:") {
        jarvo_fundament::siec::Klient::instalator_z_limitem(TIMEOUT_POBIERANIA)
    } else {
        jarvo_fundament::siec::Klient::z_limitem(TIMEOUT_POBIERANIA)
    }
}

fn watek_pobierania(url: String, nadawca: mpsc::SyncSender<ZdarzeniePobierania>) {
    let klient = match klient_pobierania(&url) {
        Ok(klient) => klient,
        Err(e) => {
            let _ = nadawca.send(ZdarzeniePobierania::Transport(e.to_string()));
            return;
        }
    };
    let odpowiedz = match klient.odpowiedz(&url, "jarvo-mobile/1.0", &[], 0) {
        Ok(odp) if odp.status() >= 400 => {
            let _ = nadawca.send(ZdarzeniePobierania::Http {
                url: odp.get_url().to_owned(),
                kod: odp.status(),
                opis: odp.status_text().to_owned(),
            });
            return;
        }
        Ok(odpowiedz) => odpowiedz,
        Err(tekst) => {
            let _ = nadawca.send(ZdarzeniePobierania::Transport(tekst));
            return;
        }
    };
    if nadawca.send(ZdarzeniePobierania::Naglowki).is_err() {
        return;
    }
    let mut czytnik = odpowiedz.into_reader();
    let mut bufor = vec![0u8; 64 * 1024];
    loop {
        match czytnik.read(&mut bufor) {
            Ok(0) => {
                let _ = nadawca.send(ZdarzeniePobierania::Koniec);
                break;
            }
            Ok(n) => {
                if nadawca.send(ZdarzeniePobierania::Porcja(bufor[..n].to_vec())).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = nadawca.send(ZdarzeniePobierania::Transport(e.to_string()));
                break;
            }
        }
    }
}

/// `_pobierz`: pobierz artefakt EAS do pliku `.czesc` i podmien cel. Wątek sieci tylko czyta i przekazuje
/// porcje kanałem; plik zapisuje i zmienia nazwę wyłącznie wątek główny, więc przerwanie nie zostawia
/// zadania piszącego po zwrocie.
pub fn pobierz_rdzen(
    url: &str,
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<PathBuf, BladPobierania> {
    przerwanie().map_err(|e| BladPobierania::Rdzen(Blad::bez_sciezki(e)))?;
    let rodzic = rodzic_pathlib(cel);
    fs::create_dir_all(&rodzic).map_err(|e| BladPobierania::Rdzen(Blad::systemu(e, &rodzic)))?;
    let mut tmp_os = cel.as_os_str().to_os_string();
    tmp_os.push(".czesc");
    let tmp = PathBuf::from(tmp_os);
    let (tx, rx) = mpsc::sync_channel::<ZdarzeniePobierania>(1);
    let url_owned = url.to_owned();
    let _ = std::thread::spawn(move || watek_pobierania(url_owned, tx));
    let mut plik: Option<fs::File> = None;
    let mut ostatnie = Instant::now();
    loop {
        przerwanie().map_err(|e| BladPobierania::Rdzen(Blad::bez_sciezki(e)))?;
        let pozostalo = TIMEOUT_POBIERANIA.saturating_sub(ostatnie.elapsed());
        if pozostalo.is_zero() {
            return Err(BladPobierania::Rdzen(Blad::bez_sciezki(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out",
            ))));
        }
        let zdarzenie = match rx.recv_timeout(pozostalo.min(KROK_PRZERWANIA)) {
            Ok(zdarzenie) => zdarzenie,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(BladPobierania::Url {
                    tekst: "połączenie przerwane".to_owned(),
                });
            }
        };
        ostatnie = Instant::now();
        match zdarzenie {
            ZdarzeniePobierania::Naglowki => {
                if plik.is_none() {
                    plik = Some(fs::File::create(&tmp).map_err(|e| BladPobierania::Rdzen(Blad::systemu(e, &tmp)))?);
                }
            }
            ZdarzeniePobierania::Porcja(dane) => {
                przerwanie().map_err(|e| BladPobierania::Rdzen(Blad::bez_sciezki(e)))?;
                if plik.is_none() {
                    plik = Some(fs::File::create(&tmp).map_err(|e| BladPobierania::Rdzen(Blad::systemu(e, &tmp)))?);
                }
                if let Some(p) = plik.as_mut() {
                    p.write_all(&dane)
                        .map_err(|e| BladPobierania::Rdzen(Blad::systemu(e, &tmp)))?;
                }
            }
            ZdarzeniePobierania::Koniec => {
                if let Some(mut p) = plik.take() {
                    p.flush().map_err(|e| BladPobierania::Rdzen(Blad::systemu(e, &tmp)))?;
                }
                break;
            }
            ZdarzeniePobierania::Http { url, kod, opis } => {
                return Err(BladPobierania::Http { url, kod, opis });
            }
            ZdarzeniePobierania::Transport(tekst) => {
                return Err(BladPobierania::Url { tekst });
            }
        }
    }
    przerwanie().map_err(|e| BladPobierania::Rdzen(Blad::bez_sciezki(e)))?;
    przenosne::zamien(&tmp, cel).map_err(|e| BladPobierania::Rdzen(Blad::systemu2(e, &tmp, cel)))?;
    Ok(cel.to_path_buf())
}

/// `status`: stan buildów, pobranie gotowych plików i lista kontrolna `jarvo skrypt sklep_check`.
pub(crate) fn status<E>(
    kat: &Path,
    czekaj_min: f64,
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladWydania<E>> {
    let p_buildy = zlacz_wiele(kat, &["out", "wydanie", "buildy.json"]);
    let mut dane = z.czytaj_json(&p_buildy).map_err(BladWydania::Inny)?;
    if !pobierz(&dane, "buildy")?.is_some_and(prawdziwa) {
        return Err(blad("brak buildów (jarvo skrypt wydanie build)"));
    }
    let koniec = czas_epoch_f64() + czekaj_min * 60.0;
    loop {
        przerwanie().map_err(|e| BladWydania::Rdzen(Blad::bez_sciezki(e)))?;
        let mut otwarte = 0usize;
        {
            let mapa = match &mut dane {
                Value::Object(m) => m,
                inne => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object does not support item assignment", typ_pythona(inne)),
                    )));
                }
            };
            let lista = match mapa.get_mut("buildy") {
                Some(Value::Array(lista)) => lista,
                Some(inne) => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object is not iterable", typ_pythona(inne)),
                    )));
                }
                None => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "buildy")));
                }
            };
            for b in lista.iter_mut() {
                let status_b = pobierz(b, "status")?.cloned().unwrap_or(Value::Null);
                let plik_b = pobierz(b, "plik")?.cloned().unwrap_or(Value::Null);
                if jest_termin(&status_b)
                    && (prawdziwa(&plik_b) || !matches!(&status_b, Value::String(s) if s == "FINISHED"))
                {
                    continue;
                }
                let id = indeks(b, "id")?;
                let r = z.eas(
                    &["build:view".to_owned(), tekst(id), "--json".to_owned()],
                    kat,
                    120,
                    przerwanie,
                )?;
                if r.returncode != 0 {
                    let wyjscie = format!("{}{}", r.stdout, r.stderr);
                    return Err(blad(format!(
                        "eas build:view {}: {}",
                        tekst(id),
                        ogon(system::py_strip(&wyjscie), 600)
                    )));
                }
                let v = json_z_wyjscia::<E>(&r.stdout)?;
                let status_v = pobierz(&v, "status")?.cloned().unwrap_or(Value::Null);
                let numer_v = pobierz(&v, "appBuildVersion")?.cloned().unwrap_or(Value::Null);
                let runtime_v = pobierz(&v, "runtimeVersion")?.cloned().unwrap_or(Value::Null);
                let blad_v = match pobierz(&v, "error")? {
                    Some(e) if prawdziwa(e) => pobierz(e, "message")?.cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                match b {
                    Value::Object(mapa_b) => {
                        mapa_b.insert("status".to_owned(), status_v);
                        mapa_b.insert("numer".to_owned(), numer_v);
                        mapa_b.insert("runtime".to_owned(), runtime_v);
                        mapa_b.insert("blad".to_owned(), blad_v);
                    }
                    inne => {
                        return Err(BladWydania::Rdzen(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("'{}' object does not support item assignment", typ_pythona(inne)),
                        )));
                    }
                }
                let url = match pobierz(&v, "artifacts")? {
                    Some(a) if prawdziwa(a) => {
                        let pierwszy = pobierz(a, "applicationArchiveUrl")?.cloned();
                        match pierwszy {
                            Some(u) if prawdziwa(&u) => Some(u),
                            _ => pobierz(a, "buildUrl")?.cloned(),
                        }
                    }
                    _ => None,
                };
                let status_finished = matches!(indeks(b, "status")?, Value::String(s) if s == "FINISHED");
                let plik_brak = !pobierz(b, "plik")?.is_some_and(prawdziwa);
                if status_finished && url.as_ref().is_some_and(prawdziwa) && plik_brak {
                    let url = url.unwrap();
                    let platforma = pobierz(b, "platforma")?
                        .map(tekst)
                        .unwrap_or_else(|| "None".to_owned())
                        .to_uppercase();
                    let roz = ROZSZERZENIA
                        .iter()
                        .find(|(k, _)| *k == platforma)
                        .map(|(_, v)| *v)
                        .unwrap_or("bin");
                    let nazwa_kat = nazwa_path(kat);
                    let wersja = pobierz(b, "wersja")?.map(tekst).unwrap_or_else(|| "None".to_owned());
                    let numer = pobierz(b, "numer")?.map(tekst).unwrap_or_else(|| "None".to_owned());
                    let nazwa_pliku = format!("{nazwa_kat}-{wersja}-{numer}.{roz}");
                    let plik =
                        system::pathlib(zlacz(&zlacz_wiele(kat, &["out", "build"]), nazwa_pliku.as_str()).as_os_str());
                    let url_tekst = match url {
                        Value::String(s) => s,
                        inne => tekst(&inne),
                    };
                    let zwrot = z.pobierz(&url_tekst, &plik, przerwanie)?;
                    let rel = sciezka_wzgledna::<E>(&zwrot, kat)?;
                    if let Value::Object(mapa_b) = b {
                        mapa_b.insert("plik".to_owned(), Value::String(rel));
                    }
                }
                let status_b = indeks(b, "status")?;
                if !jest_termin(status_b) {
                    otwarte += 1;
                }
            }
        }
        let tekst = dumps(&dane, false, false, Some(2));
        z.zapisz(&p_buildy, &tekst).map_err(BladWydania::Inny)?;
        if otwarte == 0 || czas_epoch_f64() >= koniec {
            break;
        }
        sen_z_przerwaniem(60.0, przerwanie)?;
    }
    let buildy_lista = indeks(&dane, "buildy")?;
    let buildy_lista = lista_wartosci(buildy_lista)?;
    let mut gotowe: Vec<(String, Value)> = Vec::new();
    for b in buildy_lista {
        if pobierz(b, "plik")?.is_some_and(prawdziwa) {
            let klucz = tekst(indeks(b, "platforma")?);
            if let Some(pozycja) = gotowe.iter().position(|(k, _)| *k == klucz) {
                gotowe[pozycja].1 = b.clone();
            } else {
                gotowe.push((klucz, b.clone()));
            }
        }
    }
    let mut pierwsze = Vec::new();
    for b in buildy_lista.iter().take(4) {
        let mut m = Map::new();
        for k in ["id", "platforma", "status", "numer", "plik", "blad"] {
            m.insert(k.to_owned(), pobierz(b, k)?.cloned().unwrap_or(Value::Null));
        }
        pierwsze.push(Value::Object(m));
    }
    let mut wynik = Map::new();
    wynik.insert("buildy".to_owned(), Value::Array(pierwsze));
    if !gotowe.is_empty() {
        let mut args = vec![tekst_sciezki(kat)];
        for (_, b) in &gotowe {
            let plik = indeks(b, "plik")?;
            let plik_tekst = match plik {
                Value::String(s) => s.clone(),
                inne => tekst(inne),
            };
            let sciezka_pliku = system::pathlib(Path::new(&plik_tekst).as_os_str());
            let roz = sciezka_pliku.extension().and_then(|e| e.to_str()).unwrap_or("");
            args.push(format!("--{roz}"));
            let pelna = system::pathlib(zlacz(kat, Path::new(&plik_tekst)).as_os_str());
            args.push(tekst_sciezki(&pelna));
        }
        let kod = z.sklep_check_main(&args).map_err(BladWydania::Inny)?;
        wynik.insert("lista_kod".to_owned(), Value::Number(kod.into()));
        let check = z
            .czytaj_json(&zlacz_wiele(kat, &["out", "sklep", "check.json"]))
            .map_err(BladWydania::Inny)?;
        let domyslna = Value::String("?".to_owned());
        let lista = pobierz_domyslna(&check, "podsumowanie", &domyslna)?.clone();
        wynik.insert("lista".to_owned(), lista);
    }
    Ok(Value::Object(wynik))
}

/// `_ostatni`: ostatni ukończony build platformy z zapisanym plikiem.
pub(crate) fn ostatni<E>(
    kat: &Path,
    platforma: &str,
    z: &mut dyn Zaleznosci<E>,
) -> Result<Option<Value>, BladWydania<E>> {
    let dane = z
        .czytaj_json(&zlacz_wiele(kat, &["out", "wydanie", "buildy.json"]))
        .map_err(BladWydania::Inny)?;
    let puste = Value::Array(Vec::new());
    let lista = pobierz_domyslna(&dane, "buildy", &puste)?;
    let lista = lista_wartosci(lista)?;
    let szukana = platforma.to_uppercase();
    for b in lista {
        let platforma_b = pobierz(b, "platforma")?.map(tekst).unwrap_or_else(|| "None".to_owned());
        let status_b = pobierz(b, "status")?;
        let plik_b = pobierz(b, "plik")?;
        if platforma_b.to_uppercase() == szukana
            && matches!(status_b, Some(Value::String(s)) if s == "FINISHED")
            && plik_b.is_some_and(prawdziwa)
        {
            return Ok(Some(b.clone()));
        }
    }
    Ok(None)
}

/// `testy`: EAS Submit do TestFlight i ścieżki wewnętrznej Google za zgodą właściciela.
pub(crate) fn testy<E>(
    kat: &Path,
    platforma: &str,
    zgoda: &str,
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladWydania<E>> {
    let mut braki = bramki(kat, "testy", z)?;
    let plat: Vec<String> = if platforma == "all" {
        vec!["ios".to_owned(), "android".to_owned()]
    } else {
        vec![platforma.to_owned()]
    };
    let mut wybrane: Vec<(String, Option<Value>)> = Vec::new();
    for p in &plat {
        let b = ostatni(kat, p, z)?;
        wybrane.push((p.clone(), b));
    }
    for (p, b) in &wybrane {
        if !b.as_ref().is_some_and(prawdziwa) {
            braki.push(format!("brak gotowego buildu {p} (jarvo skrypt wydanie status)"));
        }
    }
    if !braki.is_empty() {
        return Err(blad(format!(
            "bramki przed wgraniem do testów:\n- {}",
            braki.join("\n- ")
        )));
    }
    let mut buildy_id = Map::new();
    for (p, b) in &wybrane {
        let b = b.as_ref().unwrap();
        buildy_id.insert(p.clone(), indeks(b, "id")?.clone());
    }
    let mut szczegoly = Map::new();
    szczegoly.insert("buildy".to_owned(), Value::Object(buildy_id));
    zapisz_zgode(kat, "testy", zgoda, &Value::Object(szczegoly), z)?;
    let mut wyniki = Map::new();
    for (p, b) in &wybrane {
        let b = b.as_ref().unwrap();
        let id = tekst(indeks(b, "id")?);
        let args = vec![
            "submit".to_owned(),
            "--platform".to_owned(),
            p.clone(),
            "--profile".to_owned(),
            "production".to_owned(),
            "--id".to_owned(),
            id,
            "--non-interactive".to_owned(),
            "--wait".to_owned(),
        ];
        let r = z.eas(&args, kat, 1800, przerwanie)?;
        let mut m = Map::new();
        m.insert("ok".to_owned(), Value::Bool(r.returncode == 0));
        let wyjscie = format!("{}{}", r.stdout, r.stderr);
        m.insert(
            "wyjscie".to_owned(),
            Value::String(ogon(system::py_strip(&wyjscie), 800)),
        );
        wyniki.insert(p.clone(), Value::Object(m));
    }
    wyniki.insert(
        "dalej".to_owned(),
        Value::String(
            "iOS: build w TestFlight (testerzy wewnętrzni od razu, zewnętrzni po recenzji beta); Android: szkic na ścieżce wewnętrznej, raport przedpremierowy po ok. godzinie. Potem `jarvo skrypt wydanie karta` i `recenzja`."
                .to_owned(),
        ),
    );
    let wszystko_ok = wyniki.iter().filter(|(k, _)| k.as_str() != "dalej").all(|(_, v)| {
        v.as_object()
            .and_then(|m| m.get("ok"))
            .is_some_and(|x| x.as_bool() == Some(true))
    });
    if !wszystko_ok {
        let mut bez_dalej = Map::new();
        for (k, v) in &wyniki {
            if k != "dalej" {
                bez_dalej.insert(k.clone(), v.clone());
            }
        }
        let json = dumps(&Value::Object(bez_dalej), false, false, None);
        return Err(blad(format!("eas submit: {}", ogon(&json, 1500))));
    }
    Ok(Value::Object(wyniki))
}

fn czytaj_z_google(g: &Path, nazwa: &str) -> Result<String, Blad> {
    let p = zlacz(g, nazwa);
    if fs::metadata(&p).is_err() {
        return Ok(String::new());
    }
    let tekst = czytaj_tekst_utf8(&p)?;
    Ok(system::py_strip(&tekst).to_owned())
}

fn policz_png(katalog: &Path) -> usize {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return 0;
    };
    wpisy
        .flatten()
        .filter(|w| w.file_name().to_string_lossy().ends_with(".png"))
        .count()
}

/// Oddaje plikowi dawną treść także wtedy, gdy wysyłka skończy się paniką albo wcześniejszym wyjściem:
/// `store.config.json` z hasłem konta demo nie może zostać w katalogu aplikacji.
struct PrzywracaPlik<'a> {
    plik: &'a Path,
    tresc: &'a [u8],
    przywrocony: bool,
}

impl PrzywracaPlik<'_> {
    fn przywroc(mut self) -> Result<(), Blad> {
        self.przywrocony = true;
        fs::write(self.plik, self.tresc).map_err(|e| Blad::systemu(e, self.plik))
    }
}

impl Drop for PrzywracaPlik<'_> {
    fn drop(&mut self) {
        if !self.przywrocony {
            let _ = fs::write(self.plik, self.tresc);
        }
    }
}

/// `karta`: `eas metadata:push` za zgodą i `out/wydanie/GOOGLE.md` do wklejenia.
pub(crate) fn karta<E>(
    kat: &Path,
    zgoda: &str,
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladWydania<E>> {
    let app_v = app(kat, z)?;
    let todo = jarvo_todo(kat)?;
    if !todo.is_empty() {
        return Err(blad(format!(
            "JARVO-TODO w metadanych albo kodzie: {}",
            todo.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        )));
    }
    let check = z
        .czytaj_json(&zlacz_wiele(kat, &["out", "sklep", "check.json"]))
        .map_err(BladWydania::Inny)?;
    let mut zle = Vec::new();
    {
        let puste = Value::Array(Vec::new());
        let wyniki = pobierz_domyslna(&check, "wyniki", &puste)?;
        for x in lista_wartosci(wyniki)? {
            let stan = indeks(x, "stan")?;
            if matches!(stan, Value::String(s) if s == "blad")
                && let grupa = indeks(x, "grupa")?
                && matches!(grupa, Value::String(s) if matches!(s.as_str(), "D" | "F" | "G"))
                && let tryb = indeks(x, "tryb")?
                && matches!(tryb, Value::String(s) if s == "auto")
            {
                zle.push(indeks(x, "nr")?.clone());
            }
        }
    }
    if !prawdziwa(&check) || !zle.is_empty() {
        let punkty = if zle.is_empty() {
            "brak listy".to_owned()
        } else {
            tekst(&Value::Array(zle))
        };
        return Err(blad(format!(
            "lista kontrolna: karta ma błędy w punktach {punkty} (jarvo skrypt sklep_check)"
        )));
    }
    let sc = zlacz(kat, "store.config.json");
    let oryginal = przenosne::czytaj(&sc, 10)?;
    let tekst_karty = std::str::from_utf8(&oryginal).map_err(|e| Blad::utf8(&oryginal, e))?;
    let mut dane = parsuj_json(&przenosne::nowe_linie(tekst_karty))?;
    let apple = pobierz(&dane, "apple")?.filter(|v| prawdziwa(v)).cloned();
    let review = match apple.as_ref() {
        Some(v) => pobierz(v, "review")?.cloned(),
        None => None,
    };
    let funkcje = pobierz(&app_v, "funkcje")?;
    let konta = match funkcje {
        Some(v) if prawdziwa(v) => pobierz(v, "konta")?.is_some_and(prawdziwa),
        _ => false,
    };
    if konta {
        let haslo = z.env_zmienna("JARVO_DEMO_HASLO").map_err(BladWydania::Inny)?;
        let Some(haslo) = haslo.filter(|h| !h.is_empty()) else {
            return Err(blad(
                "brak JARVO_DEMO_HASLO w .env profilu (hasło konta demo dla recenzenta, od właściciela)",
            ));
        };
        if let Some(r) = review.as_ref().filter(|v| prawdziwa(v)) {
            match r {
                Value::Object(_) => {
                    if let Value::Object(mapa) = &mut dane
                        && let Some(Value::Object(apple)) = mapa.get_mut("apple")
                        && let Some(Value::Object(review)) = apple.get_mut("review")
                    {
                        review.insert("demoPassword".to_owned(), Value::String(haslo));
                    }
                }
                Value::Array(_) => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "list indices must be integers or slices, not str",
                    )));
                }
                inne => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object does not support item assignment", typ_pythona(inne)),
                    )));
                }
            }
        }
    }
    let mut szczegoly_karty = Map::new();
    szczegoly_karty.insert(
        "wersja".to_owned(),
        pobierz(&app_v, "wersja")?.cloned().unwrap_or(Value::Null),
    );
    zapisz_zgode(kat, "karta", zgoda, &Value::Object(szczegoly_karty), z)?;
    let nowe = format!("{}\n", dumps(&dane, false, false, Some(2)));
    let straznik = PrzywracaPlik {
        plik: &sc,
        tresc: &oryginal,
        przywrocony: false,
    };
    let wynik_operacji = match zapisz_tekst_pythona(&sc, &nowe) {
        Ok(()) => z.eas(
            &[
                "metadata:push".to_owned(),
                "--profile".to_owned(),
                "production".to_owned(),
                "--non-interactive".to_owned(),
            ],
            kat,
            600,
            przerwanie,
        ),
        Err(e) => Err(BladWydania::Rdzen(e)),
    };
    straznik.przywroc().map_err(BladWydania::Rdzen)?;
    let r = wynik_operacji?;
    if r.returncode != 0 {
        let wyjscie = format!("{}{}", r.stdout, r.stderr);
        return Err(blad(format!(
            "eas metadata:push: {}",
            ogon(system::py_strip(&wyjscie), 1200)
        )));
    }
    let g = zlacz_wiele(kat, &["out", "sklep", "google", "pl-PL"]);
    let title = czytaj_z_google(&g, "title.txt")?;
    let short = czytaj_z_google(&g, "short_description.txt")?;
    let full = czytaj_z_google(&g, "full_description.txt")?;
    let nz = if fs::metadata(&g).is_ok() {
        policz_png(&zlacz_wiele(&g, &["images", "phoneScreenshots"]))
    } else {
        0
    };
    let firma_puste = Value::Object(Map::new());
    let firma = pobierz(&app_v, "firma")?
        .filter(|v| prawdziwa(v))
        .unwrap_or(&firma_puste);
    let prywatnosc = match pobierz(firma, "prywatnosc_url")? {
        Some(v) => tekst(v),
        None => "?".to_owned(),
    };
    let usuwanie = match pobierz(firma, "usuwanie_konta_url")? {
        Some(v) if prawdziwa(v) => tekst(v),
        _ => "nie dotyczy".to_owned(),
    };
    let rev_demo = match review.as_ref().filter(|v| prawdziwa(v)) {
        Some(r) => pobierz(r, "demoUsername")?.cloned(),
        None => None,
    };
    let demo = match rev_demo {
        Some(v) if prawdziwa(&v) => tekst(&v),
        _ => "nie dotyczy".to_owned(),
    };
    let nazwa = pobierz(&app_v, "nazwa")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let md = formatuj::<E>(
        GOOGLE_MD,
        &[
            ("nazwa", nazwa),
            ("title", title.clone()),
            ("short", short.clone()),
            ("lt", title.chars().count().to_string()),
            ("ls", short.chars().count().to_string()),
            ("lf", full.chars().count().to_string()),
            ("nz", nz.to_string()),
            ("prywatnosc", prywatnosc),
            ("usuwanie", usuwanie),
            ("demo", demo),
        ],
    )?;
    z.zapisz(&zlacz(&wyd(kat)?, "GOOGLE.md"), &md)
        .map_err(BladWydania::Inny)?;
    let mut wynik = Map::new();
    wynik.insert(
        "app_store".to_owned(),
        Value::String("karta wysłana (eas metadata:push)".to_owned()),
    );
    wynik.insert(
        "google".to_owned(),
        Value::String("out/wydanie/GOOGLE.md do wklejenia przez właściciela".to_owned()),
    );
    Ok(Value::Object(wynik))
}

/// `recenzja`: lista kliknięć właściciela do wysłania do recenzji i wydania.
pub(crate) fn recenzja<E>(kat: &Path, z: &mut dyn Zaleznosci<E>) -> Result<Value, BladWydania<E>> {
    let app_v = app(kat, z)?;
    let check = z
        .czytaj_json(&zlacz_wiele(kat, &["out", "sklep", "check.json"]))
        .map_err(BladWydania::Inny)?;
    let ios_b = ostatni(kat, "ios", z)?;
    let and_b = ostatni(kat, "android", z)?;
    let lista = if prawdziwa(&check) {
        let domyslna = Value::String("brak listy kontrolnej".to_owned());
        tekst(pobierz_domyslna(&check, "podsumowanie", &domyslna)?)
    } else {
        "brak listy kontrolnej".to_owned()
    };
    let puste = Value::Array(Vec::new());
    let wyniki = pobierz_domyslna(&check, "wyniki", &puste)?;
    let mut reczne = Vec::new();
    for x in lista_wartosci(wyniki)? {
        let stan = indeks(x, "stan")?;
        if matches!(stan, Value::String(s) if s == "recznie" || s == "?") {
            let nr = indeks(x, "nr")?;
            let tytul = indeks(x, "tytul")?;
            let dowod = indeks(x, "dowod")?;
            reczne.push(format!("- ☐ {}. {}: {}", tekst(nr), tekst(tytul), tekst(dowod)));
        }
    }
    let domyslny_numer = Value::String("?".to_owned());
    let ios_build = match ios_b.as_ref().filter(|v| prawdziwa(v)) {
        Some(v) => tekst(pobierz_domyslna(v, "numer", &domyslny_numer)?),
        None => "?".to_owned(),
    };
    let android_build = match and_b.as_ref().filter(|v| prawdziwa(v)) {
        Some(v) => tekst(pobierz_domyslna(v, "numer", &domyslny_numer)?),
        None => "?".to_owned(),
    };
    let lista_z_uwagami = if reczne.is_empty() {
        lista
    } else {
        format!(
            "{}\n\nDo potwierdzenia przed kliknięciem:\n{}",
            lista,
            reczne.join("\n")
        )
    };
    let nazwa = pobierz(&app_v, "nazwa")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let wersja = pobierz(&app_v, "wersja")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let md = formatuj::<E>(
        RECENZJA_MD,
        &[
            ("nazwa", nazwa),
            ("wersja", wersja),
            ("ios_build", ios_build),
            ("android_build", android_build),
            ("lista", lista_z_uwagami),
        ],
    )?;
    let p = z
        .zapisz(&zlacz(&wyd(kat)?, "RECENZJA.md"), &md)
        .map_err(BladWydania::Inny)?;
    let rel = sciezka_wzgledna::<E>(&p, kat)?;
    let mut wynik = Map::new();
    wynik.insert("plik".to_owned(), Value::String(rel));
    wynik.insert(
        "do_potwierdzenia".to_owned(),
        Value::Number((reczne.len() as u64).into()),
    );
    Ok(Value::Object(wynik))
}

/// `plan`: bramki, przygotowanie kont i kolejne kroki w `out/wydanie/PLAN.md`.
pub(crate) fn plan<E>(kat: &Path, z: &mut dyn Zaleznosci<E>) -> Result<Value, BladWydania<E>> {
    let app_v = app(kat, z)?;
    let braki = bramki(kat, "build", z)?;
    let funkcje = pobierz(&app_v, "funkcje")?;
    let konta = match funkcje {
        Some(v) if prawdziwa(v) => pobierz(v, "konta")?.is_some_and(prawdziwa),
        _ => false,
    };
    let konto = if konta {
        "- [ ] Konto demo dla recenzenta bez SMS i 2FA; hasło jako `JARVO_DEMO_HASLO` w .env profilu.\n".to_owned()
    } else {
        String::new()
    };
    let bramki_tekst = if braki.is_empty() {
        "- ✓ wszystkie przed buildem".to_owned()
    } else {
        braki.iter().map(|b| format!("- ✗ {b}")).collect::<Vec<_>>().join("\n")
    };
    let nazwa = pobierz(&app_v, "nazwa")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let wersja = pobierz(&app_v, "wersja")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let bundle = pobierz(&app_v, "bundle_ios")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let pakiet = pobierz(&app_v, "pakiet_android")?
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let md = formatuj::<E>(
        PLAN_MD,
        &[
            ("nazwa", nazwa),
            ("wersja", wersja),
            ("bundle", bundle),
            ("pakiet", pakiet),
            ("bramki", bramki_tekst),
            ("konto_demo", konto),
        ],
    )?;
    let p = z
        .zapisz(&zlacz(&wyd(kat)?, "PLAN.md"), &md)
        .map_err(BladWydania::Inny)?;
    let rel = sciezka_wzgledna::<E>(&p, kat)?;
    let mut wynik = Map::new();
    wynik.insert("plik".to_owned(), Value::String(rel));
    wynik.insert(
        "braki_przed_buildem".to_owned(),
        Value::Array(braki.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(wynik))
}

/// `wersja`: podniesienie `X.Y.Z` w `jarvo.app.json` i znacznik `JARVO-TODO` w `releaseNotes`.
pub(crate) fn wersja<E>(kat: &Path, podnies: &str, z: &mut dyn Zaleznosci<E>) -> Result<Value, BladWydania<E>> {
    let mut app_v = app(kat, z)?;
    let stara = match pobierz(&app_v, "wersja")? {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => {
                return Err(BladWydania::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected string or bytes-like object, got '{}'", typ_pythona(inne)),
                )));
            }
        },
        _ => "1.0.0".to_owned(),
    };
    let dopasowanie = WERSJA
        .captures(&stara)
        .ok_or_else(|| blad::<E>(format!("wersja {} nie ma postaci X.Y.Z", system::repr_napisu(&stara))))?;
    let a: u64 = dopasowanie[1]
        .parse()
        .map_err(|_| BladWydania::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()")))?;
    let b: u64 = dopasowanie[2]
        .parse()
        .map_err(|_| BladWydania::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()")))?;
    let c: u64 = dopasowanie[3]
        .parse()
        .map_err(|_| BladWydania::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()")))?;
    let nowa = match podnies {
        "major" => format!("{}.0.0", a + 1),
        "minor" => format!("{}.{}.0", a, b + 1),
        "patch" => format!("{}.{}.{}", a, b, c + 1),
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, inne.to_owned())));
        }
    };
    match &mut app_v {
        Value::Object(mapa) => {
            mapa.insert("wersja".to_owned(), Value::String(nowa.clone()));
        }
        inne => {
            return Err(BladWydania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            )));
        }
    }
    let app_tekst = format!("{}\n", dumps(&app_v, false, false, Some(2)));
    zapisz_tekst_pythona(&zlacz(kat, "jarvo.app.json"), &app_tekst)?;
    let sc = zlacz(kat, "store.config.json");
    if fs::metadata(&sc).is_ok() {
        let oryginal = czytaj_tekst_utf8(&sc)?;
        let mut dane = parsuj_json(&oryginal)?;
        let pl_istnieje = {
            let apple = pobierz(&dane, "apple")?.filter(|v| prawdziwa(v));
            let info = match apple {
                Some(v) => pobierz(v, "info")?,
                None => None,
            };
            let info = info.filter(|v| prawdziwa(v));
            let pl = match info {
                Some(v) => pobierz(v, "pl-PL")?,
                None => None,
            };
            matches!(pl, Some(v) if !v.is_null())
        };
        if pl_istnieje
            && let Value::Object(mapa) = &mut dane
            && let Some(Value::Object(apple)) = mapa.get_mut("apple")
            && let Some(Value::Object(info)) = apple.get_mut("info")
            && let Some(pl) = info.get_mut("pl-PL")
        {
            match pl {
                Value::Object(pl_mapa) => {
                    pl_mapa.insert(
                        "releaseNotes".to_owned(),
                        Value::String(format!(
                            "JARVO-TODO: co nowego w {nowa}, konkretnie (Apple 2.3.1(a): ogólniki są odrzucane)."
                        )),
                    );
                }
                inne => {
                    return Err(BladWydania::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object does not support item assignment", typ_pythona(inne)),
                    )));
                }
            }
        }
        if pl_istnieje {
            let tekst = format!("{}\n", dumps(&dane, false, false, Some(2)));
            zapisz_tekst_pythona(&sc, &tekst)?;
        }
    }
    let mut wynik = Map::new();
    wynik.insert("stara".to_owned(), Value::String(stara));
    wynik.insert("nowa".to_owned(), Value::String(nowa));
    wynik.insert(
        "dalej".to_owned(),
        Value::String(
            "„Co nowego” w store.config.json, jarvo skrypt aplikacja ustaw, bramka, pakiet, lista".to_owned(),
        ),
    );
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------ CLI (argparse)

const PODPOLECENIA: [&str; 7] = ["plan", "status", "recenzja", "build", "testy", "karta", "wersja"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Polecenie {
    Plan {
        app: String,
    },
    Status {
        app: String,
        czekaj: i64,
    },
    Recenzja {
        app: String,
    },
    Build {
        app: String,
        zgoda: String,
        platforma: String,
    },
    Testy {
        app: String,
        zgoda: String,
        platforma: String,
    },
    Karta {
        app: String,
        zgoda: String,
    },
    Wersja {
        app: String,
        podnies: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

fn szerokosc_terminala() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2).max(11)
}

fn linie_uzycia(parts: &[&str], indent: &str, prefix: Option<&str>, text_width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line: Vec<&str> = Vec::new();
    let indent_length = indent.chars().count();
    let mut line_len = match prefix {
        Some(p) => p.chars().count().saturating_sub(1),
        None => indent_length.saturating_sub(1),
    };
    for part in parts {
        let part_len = part.chars().count();
        if line_len + 1 + part_len > text_width && !line.is_empty() {
            lines.push(format!("{indent}{}", line.join(" ")));
            line.clear();
            line_len = indent_length.saturating_sub(1);
        }
        line.push(part);
        line_len += part_len + 1;
    }
    if !line.is_empty() {
        lines.push(format!("{indent}{}", line.join(" ")));
    }
    if prefix.is_some() && !lines.is_empty() {
        lines[0] = lines[0].chars().skip(indent_length).collect();
    }
    lines
}

fn usage(prog: &str, opt: &[&str], pos: &[&str], width: usize) -> String {
    let prefix = "usage: ";
    let mut parts: Vec<&str> = opt.to_vec();
    let pos_start = parts.len();
    parts.extend_from_slice(pos);
    let pelne = format!("{prog} {}", parts.join(" "));
    if prefix.len() + pelne.chars().count() <= width {
        return format!("{prefix}{pelne}");
    }
    let prog_len = prog.chars().count();
    let opt_parts = &parts[..pos_start];
    let pos_parts = &parts[pos_start..];
    let lines: Vec<String> = if prefix.len() + prog_len <= (width * 3) / 4 {
        let indent = " ".repeat(prefix.len() + prog_len + 1);
        let mut lines = if !opt_parts.is_empty() {
            let mut p = vec![prog];
            p.extend_from_slice(opt_parts);
            linie_uzycia(&p, &indent, Some(prefix), width)
        } else if !pos_parts.is_empty() {
            let mut p = vec![prog];
            p.extend_from_slice(pos_parts);
            linie_uzycia(&p, &indent, Some(prefix), width)
        } else {
            vec![prog.to_owned()]
        };
        if !opt_parts.is_empty() {
            lines.extend(linie_uzycia(pos_parts, &indent, None, width));
        }
        lines
    } else {
        let indent = " ".repeat(prefix.len());
        let mut lines = linie_uzycia(&parts, &indent, None, width);
        if lines.len() > 1 {
            lines = linie_uzycia(opt_parts, &indent, None, width);
            lines.extend(linie_uzycia(pos_parts, &indent, None, width));
        }
        let mut wynik = vec![prog.to_owned()];
        wynik.extend(lines);
        wynik
    };
    let mut wynik = format!("{prefix}{}", lines[0]);
    for l in lines.iter().skip(1) {
        wynik.push('\n');
        wynik.push_str(l);
    }
    wynik
}

fn usage_glowne(prog: &str) -> String {
    usage(
        prog,
        &["[-h]"],
        &["{plan,status,recenzja,build,testy,karta,wersja} ..."],
        szerokosc_terminala(),
    )
}

fn usage_pod(prog: &str, cmd: &str) -> String {
    let width = szerokosc_terminala();
    let pelny_prog = format!("{prog} {cmd}");
    match cmd {
        "status" => usage(&pelny_prog, &["[-h]", "[--czekaj CZEKAJ]"], &["app"], width),
        "build" | "testy" => usage(
            &pelny_prog,
            &["[-h]", "--zgoda ZGODA", "[--platforma {all,ios,android}]"],
            &["app"],
            width,
        ),
        "karta" => usage(&pelny_prog, &["[-h]", "--zgoda ZGODA"], &["app"], width),
        "wersja" => usage(&pelny_prog, &["[-h]", "--podnies {patch,minor,major}"], &["app"], width),
        _ => usage(&pelny_prog, &["[-h]"], &["app"], width),
    }
}

fn linie_opcji(akcje: &[(&str, Option<&str>)]) -> String {
    let max_len = akcje.iter().map(|(inv, _)| inv.chars().count() + 2).max().unwrap_or(0);
    let help_position = (max_len + 2).min(24);
    let action_width = help_position.saturating_sub(4);
    let mut wynik = String::new();
    for (inv, help) in akcje {
        let dl = inv.chars().count();
        match help {
            None => {
                wynik.push_str("  ");
                wynik.push_str(inv);
                wynik.push('\n');
            }
            Some(help) if dl <= action_width => {
                wynik.push_str("  ");
                wynik.push_str(inv);
                for _ in 0..(action_width - dl + 2) {
                    wynik.push(' ');
                }
                wynik.push_str(help);
                wynik.push('\n');
            }
            Some(help) => {
                wynik.push_str("  ");
                wynik.push_str(inv);
                wynik.push('\n');
                for _ in 0..help_position {
                    wynik.push(' ');
                }
                wynik.push_str(help);
                wynik.push('\n');
            }
        }
    }
    wynik
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "{}\n\n{DOKUMENTACJA}\npositional arguments:\n  {{plan,status,recenzja,build,testy,karta,wersja}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        usage_glowne(prog)
    )
}

fn pomoc_pod(prog: &str, cmd: &str) -> String {
    let akcje: Vec<(&str, Option<&str>)> = match cmd {
        "status" => vec![
            ("-h, --help", Some("show this help message and exit")),
            ("--czekaj CZEKAJ", Some("minuty czekania na koniec buildów")),
        ],
        "build" | "testy" => vec![
            ("-h, --help", Some("show this help message and exit")),
            ("--zgoda ZGODA", Some("dosłowne słowa polecenia właściciela (A2)")),
            ("--platforma {all,ios,android}", None),
        ],
        "karta" => vec![
            ("-h, --help", Some("show this help message and exit")),
            ("--zgoda ZGODA", Some("dosłowne słowa polecenia właściciela (A2)")),
        ],
        "wersja" => vec![
            ("-h, --help", Some("show this help message and exit")),
            ("--podnies {patch,minor,major}", None),
        ],
        _ => vec![("-h, --help", Some("show this help message and exit"))],
    };
    format!(
        "{}\n\npositional arguments:\n  app\n\noptions:\n{}",
        usage_pod(prog, cmd),
        linie_opcji(&akcje)
    )
}

fn blad_glowny(prog: &str, komunikat: &str) -> WynikParsowania {
    WynikParsowania::Blad(format!("{}\n{prog}: error: {komunikat}\n", usage_glowne(prog)))
}

fn blad_pod(prog: &str, cmd: &str, komunikat: &str) -> WynikSub {
    WynikSub::Blad(format!("{}\n{prog} {cmd}: error: {komunikat}\n", usage_pod(prog, cmd)))
}

fn czy_wartosc_opcji(token: &str) -> bool {
    if !token.starts_with('-') || token == "-" {
        return true;
    }
    token.parse::<f64>().is_ok()
}

fn wartosc_opcji(reszta: &[String], i: &mut usize, nazwa: &str, w_tej: Option<String>) -> Result<String, String> {
    if let Some(w) = w_tej {
        return Ok(w);
    }
    if *i + 1 >= reszta.len() || !czy_wartosc_opcji(&reszta[*i + 1]) {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    *i += 1;
    Ok(reszta[*i].clone())
}

enum WynikSub {
    Argumenty(Polecenie),
    Pomoc(String),
    Blad(String),
    Nadmiar(Vec<String>),
}

fn pomoc_krotka(arg: &str) -> Option<Result<(), String>> {
    if !arg.starts_with("-h") || arg.starts_with("--") {
        return None;
    }
    if let Some(w) = arg.strip_prefix("-h=") {
        return Some(Err(format!(
            "argument -h/--help: ignored explicit argument {}",
            system::repr_napisu(w)
        )));
    }
    Some(Ok(()))
}

fn parsuj_pod(prog: &str, cmd: &str, reszta: &[String]) -> WynikSub {
    let opcje: Vec<&str> = match cmd {
        "build" | "testy" => vec!["--help", "--zgoda", "--platforma"],
        "karta" => vec!["--help", "--zgoda"],
        "status" => vec!["--help", "--czekaj"],
        "wersja" => vec!["--help", "--podnies"],
        _ => vec!["--help"],
    };
    let mut app: Option<String> = None;
    let mut zgoda: Option<String> = None;
    let mut platforma = "all".to_owned();
    let mut czekaj: i64 = 0;
    let mut podnies: Option<String> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut po_kresce = false;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && arg == "--help" {
            return WynikSub::Pomoc(pomoc_pod(prog, cmd));
        }
        if !po_kresce && let Some(wynik) = pomoc_krotka(arg) {
            return match wynik {
                Ok(()) => WynikSub::Pomoc(pomoc_pod(prog, cmd)),
                Err(e) => blad_pod(prog, cmd, &e),
            };
        }
        if !po_kresce && arg.starts_with('-') && arg != "-" && arg.parse::<f64>().is_err() {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_opcje(nazwa, &opcje) {
                Ok(Some(o)) => o,
                Ok(None) => {
                    extras.push(arg.clone());
                    i += 1;
                    continue;
                }
                Err(pasujace) => {
                    return blad_pod(
                        prog,
                        cmd,
                        &format!("ambiguous option: {arg} could match {}", pasujace.join(", ")),
                    );
                }
            };
            match opcja {
                "--help" => {
                    if let Some(w) = w_tej {
                        return blad_pod(
                            prog,
                            cmd,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        );
                    }
                    return WynikSub::Pomoc(pomoc_pod(prog, cmd));
                }
                "--zgoda" => match wartosc_opcji(reszta, &mut i, opcja, w_tej) {
                    Ok(w) => zgoda = Some(w),
                    Err(e) => return blad_pod(prog, cmd, &e),
                },
                "--platforma" => {
                    let w = match wartosc_opcji(reszta, &mut i, opcja, w_tej) {
                        Ok(w) => w,
                        Err(e) => return blad_pod(prog, cmd, &e),
                    };
                    if !matches!(w.as_str(), "all" | "ios" | "android") {
                        return blad_pod(
                            prog,
                            cmd,
                            &format!(
                                "argument --platforma: invalid choice: {} (choose from 'all', 'ios', 'android')",
                                system::repr_napisu(&w)
                            ),
                        );
                    }
                    platforma = w;
                }
                "--czekaj" => {
                    let w = match wartosc_opcji(reszta, &mut i, opcja, w_tej) {
                        Ok(w) => w,
                        Err(e) => return blad_pod(prog, cmd, &e),
                    };
                    match jarvo_fundament::json::parsuj::<i64>(&w) {
                        Some(n) => czekaj = n,
                        None => {
                            return blad_pod(
                                prog,
                                cmd,
                                &format!("argument --czekaj: invalid int value: {}", system::repr_napisu(&w)),
                            );
                        }
                    }
                }
                "--podnies" => {
                    let w = match wartosc_opcji(reszta, &mut i, opcja, w_tej) {
                        Ok(w) => w,
                        Err(e) => return blad_pod(prog, cmd, &e),
                    };
                    if !matches!(w.as_str(), "patch" | "minor" | "major") {
                        return blad_pod(
                            prog,
                            cmd,
                            &format!(
                                "argument --podnies: invalid choice: {} (choose from 'patch', 'minor', 'major')",
                                system::repr_napisu(&w)
                            ),
                        );
                    }
                    podnies = Some(w);
                }
                _ => {}
            }
        } else if app.is_none() {
            app = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return WynikSub::Nadmiar(extras);
    }
    let mut brakujace: Vec<&str> = Vec::new();
    if app.is_none() {
        brakujace.push("app");
    }
    if matches!(cmd, "build" | "testy" | "karta") && zgoda.is_none() {
        brakujace.push("--zgoda");
    }
    if cmd == "wersja" && podnies.is_none() {
        brakujace.push("--podnies");
    }
    if !brakujace.is_empty() {
        return blad_pod(
            prog,
            cmd,
            &format!("the following arguments are required: {}", brakujace.join(", ")),
        );
    }
    let app = app.unwrap_or_default();
    let polecenie = match cmd {
        "plan" => Polecenie::Plan { app },
        "status" => Polecenie::Status { app, czekaj },
        "recenzja" => Polecenie::Recenzja { app },
        "build" => Polecenie::Build {
            app,
            zgoda: zgoda.unwrap_or_default(),
            platforma,
        },
        "testy" => Polecenie::Testy {
            app,
            zgoda: zgoda.unwrap_or_default(),
            platforma,
        },
        "karta" => Polecenie::Karta {
            app,
            zgoda: zgoda.unwrap_or_default(),
        },
        _ => Polecenie::Wersja {
            app,
            podnies: podnies.unwrap_or_default(),
        },
    };
    WynikSub::Argumenty(polecenie)
}

/// Parsowanie argumentów CLI jak `argparse` z oryginału.
pub(crate) fn parsuj_argumenty(argv: &[String], prog: &str) -> WynikParsowania {
    let mut i = 0usize;
    let mut cmd: Option<(String, usize)> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if PODPOLECENIA.contains(&nastepny) {
                    cmd = Some((nastepny.to_owned(), i + 1));
                } else {
                    return blad_glowny(
                        prog,
                        &format!(
                            "argument cmd: invalid choice: {} (choose from 'plan', 'status', 'recenzja', 'build', 'testy', 'karta', 'wersja')",
                            system::repr_napisu(nastepny)
                        ),
                    );
                }
            }
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            if PODPOLECENIA.contains(&arg.as_str()) {
                cmd = Some((arg.clone(), i + 1));
            } else {
                return blad_glowny(
                    prog,
                    &format!(
                        "argument cmd: invalid choice: {} (choose from 'plan', 'status', 'recenzja', 'build', 'testy', 'karta', 'wersja')",
                        system::repr_napisu(arg)
                    ),
                );
            }
            break;
        }
        if let Some(wynik) = pomoc_krotka(arg) {
            return match wynik {
                Ok(()) => WynikParsowania::Pomoc(pomoc_glowna(prog)),
                Err(e) => blad_glowny(prog, &e),
            };
        }
        let (nazwa, w_tej) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        if let Ok(Some("--help")) = dopasuj_opcje(nazwa, &["--help"]) {
            if let Some(w) = w_tej {
                return blad_glowny(
                    prog,
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(&w)
                    ),
                );
            }
            return WynikParsowania::Pomoc(pomoc_glowna(prog));
        }
        nieznane.push(arg.clone());
        i += 1;
    }
    let Some((nazwa, start)) = cmd else {
        return blad_glowny(prog, "the following arguments are required: cmd");
    };
    let reszta = &argv[start..];
    match parsuj_pod(prog, &nazwa, reszta) {
        WynikSub::Argumenty(p) => {
            if !nieznane.is_empty() {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", nieznane.join(" ")));
            }
            WynikParsowania::Polecenie(p)
        }
        WynikSub::Pomoc(t) => WynikParsowania::Pomoc(t),
        WynikSub::Blad(t) => WynikParsowania::Blad(t),
        WynikSub::Nadmiar(mut extras) => {
            extras.extend(nieznane);
            blad_glowny(prog, &format!("unrecognized arguments: {}", extras.join(" ")))
        }
    }
}

fn rozwiaz_sciezke(app: &str) -> Result<PathBuf, Blad> {
    let wejscie = if app.is_empty() { ".".to_owned() } else { app.to_owned() };
    let real = system::realpath(OsStr::new(&wejscie)).map_err(|e| Blad::systemu(e, Path::new(&wejscie)))?;
    Ok(system::pathlib(real.as_os_str()))
}

/// Główne wejście CLI: `main(argv=None)` z oryginału.
pub fn main<E>(
    prog: &str,
    argv: &[String],
    z: &mut dyn Zaleznosci<E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladWydania<E>> {
    let polecenie = match parsuj_argumenty(argv, prog) {
        WynikParsowania::Polecenie(p) => p,
        WynikParsowania::Pomoc(tekst) => {
            return Ok(WynikMain::SystemExit {
                kod: 0,
                wyjscie: tekst,
                bledy: String::new(),
            });
        }
        WynikParsowania::Blad(tekst) => {
            return Ok(WynikMain::SystemExit {
                kod: 2,
                wyjscie: String::new(),
                bledy: tekst,
            });
        }
    };
    let app_arg = match &polecenie {
        Polecenie::Plan { app }
        | Polecenie::Status { app, .. }
        | Polecenie::Recenzja { app }
        | Polecenie::Build { app, .. }
        | Polecenie::Testy { app, .. }
        | Polecenie::Karta { app, .. }
        | Polecenie::Wersja { app, .. } => app,
    };
    let kat = rozwiaz_sciezke(app_arg).map_err(BladWydania::Rdzen)?;
    let wynik = match &polecenie {
        Polecenie::Plan { .. } => plan(&kat, z),
        Polecenie::Status { czekaj, .. } => status(&kat, *czekaj as f64, z, przerwanie),
        Polecenie::Recenzja { .. } => recenzja(&kat, z),
        Polecenie::Build { zgoda, platforma, .. } => build(&kat, platforma, zgoda, z, przerwanie),
        Polecenie::Testy { zgoda, platforma, .. } => testy(&kat, platforma, zgoda, z, przerwanie),
        Polecenie::Karta { zgoda, .. } => karta(&kat, zgoda, z, przerwanie),
        Polecenie::Wersja { podnies, .. } => wersja(&kat, podnies, z),
    };
    match wynik {
        Ok(v) => Ok(WynikMain::Kod {
            kod: 0,
            wyjscie: format!("{}\n", dumps(&v, false, false, Some(2))),
            bledy: String::new(),
        }),
        Err(BladWydania::BrakKonta(msg)) => Ok(WynikMain::Kod {
            kod: 3,
            wyjscie: String::new(),
            bledy: format!("✗ {msg}\n"),
        }),
        Err(BladWydania::Blad(msg)) => {
            let kod = if msg.contains("brak jarvo.app.json") { 2 } else { 1 };
            Ok(WynikMain::Kod {
                kod,
                wyjscie: String::new(),
                bledy: format!("✗ {msg}\n"),
            })
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::time::Instant;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn haslo_demo_znika_z_pliku_takze_po_panice() {
        let kat = Katalog::nowy();
        let plik = kat.sciezka().join("store.config.json");
        let oryginal = "{\"apple\": {\"review\": {}}}\n";
        fs::write(&plik, oryginal).unwrap();
        let panika = std::panic::catch_unwind(|| {
            let _straznik = PrzywracaPlik {
                plik: &plik,
                tresc: oryginal.as_bytes(),
                przywrocony: false,
            };
            fs::write(&plik, "{\"apple\": {\"review\": {\"demoPassword\": \"Tajne\"}}}\n").unwrap();
            panic!("eas padł w połowie");
        });
        assert!(panika.is_err());
        assert_eq!(fs::read_to_string(&plik).unwrap(), oryginal);
    }

    #[derive(Default)]
    struct Fake {
        env: HashMap<String, String>,
        bramki_zwrot: Option<Vec<String>>,
        eas_wynik: Option<WynikProcesu>,
        eas_stdout: String,
        eas_wywolania: Vec<(Vec<String>, PathBuf, i64)>,
        polecenie_zwrot: Option<Vec<String>>,
    }

    impl Zaleznosci<String> for Fake {
        fn eas_cli(&mut self) -> Result<String, String> {
            Ok("eas-cli@test".to_owned())
        }

        fn czytaj_json(&mut self, p: &Path) -> Result<Value, String> {
            Ok(jarvo_fundament::json::wczytaj_json(p))
        }

        fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, String> {
            if let Some(rodzic) = p.parent() {
                fs::create_dir_all(rodzic).map_err(|e| e.to_string())?;
            }
            fs::write(p, tresc).map_err(|e| e.to_string())?;
            Ok(p.to_path_buf())
        }

        fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, String> {
            Ok(self.polecenie_zwrot.clone().unwrap_or_else(|| argv.to_vec()))
        }

        fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, String> {
            Ok(self.env.get(nazwa).cloned())
        }

        fn env_procesu(&mut self) -> Result<Vec<(String, String)>, String> {
            Ok(self.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        }

        fn sklep_check_main(&mut self, _args: &[String]) -> Result<i32, String> {
            Ok(0)
        }

        fn eas(
            &mut self,
            args: &[String],
            kat: &Path,
            timeout: i64,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<WynikProcesu, BladWydania<String>> {
            przerwanie().map_err(|e| BladWydania::Rdzen(Blad::bez_sciezki(e)))?;
            self.eas_wywolania.push((args.to_vec(), kat.to_path_buf(), timeout));
            if let Some(w) = &self.eas_wynik {
                return Ok(w.clone());
            }
            Ok(WynikProcesu {
                argv: args.to_vec(),
                returncode: 0,
                stdout: self.eas_stdout.clone(),
                stderr: String::new(),
            })
        }

        fn pobierz(
            &mut self,
            _url: &str,
            cel: &Path,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<PathBuf, BladWydania<String>> {
            przerwanie().map_err(|e| BladWydania::Rdzen(Blad::bez_sciezki(e)))?;
            Ok(cel.to_path_buf())
        }

        fn bramki(&mut self, kat: &Path, etap: &str) -> Result<Vec<String>, BladWydania<String>> {
            if let Some(b) = &self.bramki_zwrot {
                return Ok(b.clone());
            }
            bramki_rdzen(kat, etap, self)
        }
    }

    fn zapisz_plik(p: &Path, tresc: &str) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    #[test]
    fn json_z_wyjscia_obcina_prefiks_i_blad_bez_jsona() {
        let v = json_z_wyjscia::<String>("EAS log\n[{\"id\": \"b-1\"}]\n").unwrap();
        assert_eq!(v, json!([{"id": "b-1"}]));
        let v = json_z_wyjscia::<String>("log {\"status\": \"FINISHED\"}").unwrap();
        assert_eq!(v, json!({"status": "FINISHED"}));
        match json_z_wyjscia::<String>("  bez jsona \n").unwrap_err() {
            BladWydania::Blad(msg) => assert_eq!(msg, "EAS bez JSON: bez jsona"),
            inne => panic!("oczekiwano Blad, było {inne:?}"),
        }
        assert!(matches!(
            json_z_wyjscia::<String>("{zly").unwrap_err(),
            BladWydania::Rdzen(Blad::Json { .. })
        ));
    }

    #[test]
    fn zgoda_normalizuje_biale_znaki_i_zachowuje_kolejnosc_kluczy() {
        let t = Katalog::nowy();
        let mut z = Fake::default();
        let mut szczegoly = Map::new();
        szczegoly.insert("platforma".to_owned(), json!("all"));
        szczegoly.insert("wersja".to_owned(), json!("1.0.0"));
        let wpis = zapisz_zgode(
            t.sciezka(),
            "build",
            "  tak,   zbuduj  wersje  ",
            &Value::Object(szczegoly),
            &mut z,
        )
        .unwrap();
        assert_eq!(wpis["zgoda"], json!("tak, zbuduj wersje"));
        assert!(wpis["kiedy"].as_str().unwrap().len() == 19);
        let plik = fs::read_to_string(t.sciezka().join("out/wydanie/zgody.json")).unwrap();
        assert!(!plik.ends_with('\n'));
        let kolejno: Vec<usize> = ["\"krok\"", "\"zgoda\"", "\"kiedy\"", "\"platforma\"", "\"wersja\""]
            .iter()
            .map(|k| plik.find(*k).unwrap())
            .collect();
        assert!(kolejno.windows(2).all(|w| w[0] < w[1]));
        let blad = zapisz_zgode(t.sciezka(), "build", " tak ", &Value::Object(Map::new()), &mut z).unwrap_err();
        assert!(matches!(blad, BladWydania::Blad(msg) if msg.contains("słowa polecenia")));
    }

    #[test]
    fn wersja_podnosi_i_znaczy_release_notes_albo_odrzuca_format() {
        let t = Katalog::nowy();
        let kat = t.sciezka();
        zapisz_plik(
            &kat.join("jarvo.app.json"),
            r#"{"nazwa":"Salon Ola","wersja":"1.2.3","funkcje":{"konta":true}}"#,
        );
        zapisz_plik(
            &kat.join("store.config.json"),
            r#"{"configVersion":0,"apple":{"info":{"pl-PL":{"title":"Salon Ola"}}}}"#,
        );
        let mut z = Fake::default();
        let w = wersja(kat, "minor", &mut z).unwrap();
        assert_eq!(
            w,
            json!({"stara": "1.2.3", "nowa": "1.3.0", "dalej": "„Co nowego” w store.config.json, jarvo skrypt aplikacja ustaw, bramka, pakiet, lista"})
        );
        let app = jarvo_fundament::json::wczytaj_json(&kat.join("jarvo.app.json"));
        assert_eq!(app["wersja"], json!("1.3.0"));
        let sc = jarvo_fundament::json::wczytaj_json(&kat.join("store.config.json"));
        assert!(
            sc["apple"]["info"]["pl-PL"]["releaseNotes"]
                .as_str()
                .unwrap()
                .starts_with("JARVO-TODO: co nowego w 1.3.0")
        );
        zapisz_plik(&kat.join("jarvo.app.json"), r#"{"nazwa":"Salon Ola","wersja":"1.2"}"#);
        let blad = wersja(kat, "patch", &mut z).unwrap_err();
        assert!(matches!(blad, BladWydania::Blad(msg) if msg == "wersja '1.2' nie ma postaci X.Y.Z"));
    }

    #[test]
    fn status_czeka_przerywalnie_i_nie_usypia_na_dlugo() {
        let t = Katalog::nowy();
        let kat = t.sciezka();
        zapisz_plik(
            &kat.join("out/wydanie/buildy.json"),
            r#"{"buildy":[{"id":"b-1","platforma":"IOS","status":"NEW","wersja":"1.0.0"}]}"#,
        );
        let mut z = Fake {
            eas_stdout: r#"{"status":"NEW"}"#.to_owned(),
            ..Fake::default()
        };
        let mut wywolania = 0usize;
        let mut przerwanie = || {
            wywolania += 1;
            if wywolania <= 2 {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            }
        };
        let start = Instant::now();
        let blad = status(kat, 40.0, &mut z, &mut przerwanie).unwrap_err();
        assert_eq!(z.eas_wywolania.len(), 1);
        assert!(start.elapsed().as_secs() < 4);
        assert!(matches!(
            blad,
            BladWydania::Rdzen(Blad::System { ref zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
    }

    #[test]
    fn pobierz_rdzen_przerywa_przed_siecia() {
        let t = Katalog::nowy();
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        let start = Instant::now();
        let blad = pobierz_rdzen(
            "https://example.invalid/a",
            &t.sciezka().join("out/a.aab"),
            &mut przerwanie,
        )
        .unwrap_err();
        assert!(start.elapsed().as_secs() < 4);
        assert!(matches!(
            blad,
            BladPobierania::Rdzen(Blad::System { ref zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
    }

    #[test]
    fn pobierz_rdzen_http_blad_nie_tworzy_pliku() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        drop(zamek);
        let adres = format!("http://{}", listener.local_addr().unwrap());
        let serwer = std::thread::spawn(move || {
            let (mut strumien, _) = listener.accept().unwrap();
            strumien.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut naglowki = Vec::new();
            let mut bufor = [0u8; 512];
            while !naglowki.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = strumien.read(&mut bufor).unwrap_or(0);
                if n == 0 {
                    break;
                }
                naglowki.extend_from_slice(&bufor[..n]);
            }
            let _ = strumien.write_all(b"HTTP/1.1 404 Artifact missing\r\nContent-Length: 0\r\n\r\n");
        });
        let t = Katalog::nowy();
        let cel = t.sciezka().join("out/a.aab");
        let mut bez = || -> io::Result<()> { Ok(()) };
        let blad = pobierz_rdzen(&format!("{adres}/plik.aab"), &cel, &mut bez).unwrap_err();
        serwer.join().unwrap();
        assert!(matches!(
            blad,
            BladPobierania::Http { ref url, kod: 404, ref opis }
                if url.ends_with("/plik.aab") && opis == "Artifact missing"
        ));
        assert!(!cel.exists());
        let mut tmp = cel.as_os_str().to_os_string();
        tmp.push(".czesc");
        assert!(!PathBuf::from(tmp).exists());
    }

    #[test]
    fn pobierz_rdzen_przerwanie_nie_pisze_ani_nie_zmienia_nazwy_po_zwrocie() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        drop(zamek);
        let adres = format!("http://{}", listener.local_addr().unwrap());
        let serwer = std::thread::spawn(move || {
            let (mut strumien, _) = listener.accept().unwrap();
            strumien.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut naglowki = Vec::new();
            let mut bufor = [0u8; 512];
            while !naglowki.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = strumien.read(&mut bufor).unwrap_or(0);
                if n == 0 {
                    break;
                }
                naglowki.extend_from_slice(&bufor[..n]);
            }
            let _ = strumien.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n");
            for _ in 0..30 {
                if strumien.write_all(&[7u8; 1024]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let t = Katalog::nowy();
        let cel = t.sciezka().join("out/a.aab");
        let mut wywolania = 0usize;
        let mut przerwanie = || {
            wywolania += 1;
            if wywolania > 4 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            } else {
                Ok(())
            }
        };
        let blad = pobierz_rdzen(&format!("{adres}/plik.aab"), &cel, &mut przerwanie).unwrap_err();
        assert!(matches!(
            blad,
            BladPobierania::Rdzen(Blad::System { ref zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
        let mut tmp = cel.as_os_str().to_os_string();
        tmp.push(".czesc");
        let tmp = PathBuf::from(tmp);
        let przed = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        std::thread::sleep(Duration::from_millis(120));
        let po = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        assert_eq!(przed, po);
        assert!(!cel.exists());
        let _ = serwer.join();
    }

    #[test]
    fn karta_przy_konta_false_czyta_review_dopiero_po_eas() {
        let t = Katalog::nowy();
        let kat = t.sciezka();
        zapisz_plik(
            &kat.join("jarvo.app.json"),
            r#"{"nazwa":"Salon","wersja":"1.0.0","funkcje":{"konta":false}}"#,
        );
        let oryginal = "{\"apple\":\r\n{\"review\":\"zle\"}}\n";
        zapisz_plik(&kat.join("store.config.json"), oryginal);
        zapisz_plik(&kat.join("out/sklep/check.json"), r#"{"wyniki":[]}"#);
        let mut z = Fake::default();
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let blad = karta(kat, "tak, wyślij kartę do App Store", &mut z, &mut przerwanie).unwrap_err();
        assert_eq!(z.eas_wywolania.len(), 1);
        assert!(matches!(
            blad,
            BladWydania::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            })
        ));
        assert_eq!(fs::read_to_string(kat.join("store.config.json")).unwrap(), oryginal);
    }

    #[cfg(unix)]
    #[test]
    fn eas_przerywalny_i_ma_limit_czasu() {
        let t = Katalog::nowy();
        let mut env = HashMap::from([("EXPO_TOKEN".to_owned(), "token".to_owned())]);
        if let Ok(sciezka) = std::env::var("PATH") {
            env.insert("PATH".to_owned(), sciezka);
        }
        let mut z = Fake {
            env,
            polecenie_zwrot: Some(vec!["sh".to_owned(), "-c".to_owned(), "sleep 10".to_owned()]),
            ..Fake::default()
        };
        let puste: [String; 0] = [];
        let mut bez = || -> io::Result<()> { Ok(()) };
        let blad = eas_rdzen(&puste, t.sciezka(), 0, &mut z, &mut bez).unwrap_err();
        assert!(matches!(blad, BladWydania::Timeout { timeout: 0, .. }));
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        let start = Instant::now();
        let blad = eas_rdzen(&puste, t.sciezka(), 30, &mut z, &mut przerwanie).unwrap_err();
        assert!(start.elapsed().as_secs() < 4);
        assert!(matches!(blad, BladWydania::Rdzen(Blad::System { .. })));
    }

    #[test]
    fn cli_pomoc_bledy_i_skrot_opcji() {
        let pomoc = pomoc_pod("jarvo skrypt wydanie", "build");
        assert_eq!(
            pomoc,
            "usage: jarvo skrypt wydanie build [-h] --zgoda ZGODA\n                                  [--platforma {all,ios,android}]\n                                  app\n\npositional arguments:\n  app\n\noptions:\n  -h, --help            show this help message and exit\n  --zgoda ZGODA         dosłowne słowa polecenia właściciela (A2)\n  --platforma {all,ios,android}\n"
        );
        assert!(pomoc_glowna("jarvo skrypt wydanie").starts_with(
            "usage: jarvo skrypt wydanie [-h]\n                            {plan,status,recenzja,build,testy,karta,wersja} ...\n\nWydanie aplikacji:"
        ));
        let puste: [String; 0] = [];
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(&puste, "jarvo skrypt wydanie") else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("the following arguments are required: cmd"));
        let WynikParsowania::Polecenie(Polecenie::Build { app, zgoda, platforma }) = parsuj_argumenty(
            &[
                "build".to_owned(),
                "/tmp/app".to_owned(),
                "--zgo".to_owned(),
                "tak, zbuduj wersje".to_owned(),
                "--platforma".to_owned(),
                "ios".to_owned(),
            ],
            "jarvo skrypt wydanie",
        ) else {
            panic!("oczekiwano build");
        };
        assert_eq!(app, "/tmp/app");
        assert_eq!(zgoda, "tak, zbuduj wersje");
        assert_eq!(platforma, "ios");
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(
            &[
                "status".to_owned(),
                "/tmp/app".to_owned(),
                "--czekaj".to_owned(),
                "abc".to_owned(),
            ],
            "jarvo skrypt wydanie",
        ) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("argument --czekaj: invalid int value: 'abc'"));
        for argv in [
            vec!["build".to_owned(), "/tmp/app".to_owned(), "-hx".to_owned()],
            vec!["build".to_owned(), "/tmp/app".to_owned(), "-help".to_owned()],
            vec!["-hx".to_owned()],
        ] {
            let WynikParsowania::Pomoc(_) = parsuj_argumenty(&argv, "jarvo skrypt wydanie") else {
                panic!("oczekiwano pomocy dla {argv:?}");
            };
        }
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(
            &["build".to_owned(), "/tmp/app".to_owned(), "-h=x".to_owned()],
            "jarvo skrypt wydanie",
        ) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("argument -h/--help: ignored explicit argument 'x'"));
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(
            &["build".to_owned(), "/tmp/app".to_owned(), "--=x".to_owned()],
            "jarvo skrypt wydanie",
        ) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("ambiguous option: --=x could match --help, --zgoda, --platforma"));
    }
}
