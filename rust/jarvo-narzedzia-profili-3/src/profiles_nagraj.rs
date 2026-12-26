//! Film z pracy na ekranie Komputera Jarva: krótkie segmenty tylko z kroków, które działają, i film z szybkimi
//! cięciami (skill praca-na-ekranie, `profiles/jarvo/skills/ekran/praca-na-ekranie/scripts/nagraj.py`).
//!
//! Logika bez Pythona: ekran z ustawień Komputera, ffmpeg z twardym limitem `-t`, strażnik w osobnym procesie
//! czytający dziennik Komputera, stan w `stan.json` i montaż przyspieszonego filmu MP4 z udanych segmentów.
//! Czasy, sen i przerwanie są w `Zegar` oraz w parametrze `przerwanie` (Ctrl+C w wiązaniu PyO3).

use jarvo_fundament::wspolne::jako_slownik;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::otoczenie::{Otoczenie, Proces};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, z_nazwa, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki;
use jarvo_fundament::system;
use jarvo_fundament::{KROK_PRZERWANIA, proces, sen_z_przerwaniem, sprawdz_przerwanie};

/// Twardy limit jednego segmentu w sekundach (`ffmpeg -t`).
pub(crate) const MAKS_SEGMENT: i64 = 75;
/// Sekundy bez kroku w dzienniku Komputera: koniec segmentu.
pub(crate) const CISZA: i64 = 20;
/// Maksimum segmentów w jednym katalogu nagrania.
pub(crate) const MAKS_SEGMENTOW: i64 = 40;
/// Najdłuższe ujęcie w filmie w sekundach (dłuższy segment jest przyspieszany).
pub(crate) const MAKS_UJECIE: i64 = 5;
/// Sekundy obrazu po ostatnim kroku, gdy segment zamknęła cisza.
pub(crate) const ZAPAS_PO_KROKU: i64 = 3;
/// Klatki na sekundę w nagraniu.
pub(crate) const KLATKI: i64 = 10;
/// Krok pętli strażnika w sekundach.
pub(crate) const CO_ILE: f64 = 0.5;
/// Sekundy bez znaku życia strażnika: segment uznany za przerwany.
pub(crate) const MARTWY: i64 = 10;
/// Sekundy, które `stop` czeka na zamknięcie segmentu.
pub(crate) const CZAS_ZAMKNIECIA: i64 = 25;
/// Szerokość filmu w pikselach.
pub(crate) const FILM_SZER: i64 = 1280;
/// Wysokość filmu w pikselach.
pub(crate) const FILM_WYS: i64 = 720;
/// Klatki na sekundę w filmie.
pub(crate) const FILM_KLATKI: i64 = 30;
/// Decyzje wejścia Komputera (`zasady.py`) oznaczające krok, który nie wyszedł.
pub(crate) const NIEUDANE: [&str; 3] = ["odmowa", "czlowiek", "wstrzymane"];
/// Wpisy kanału `ster`: Komputer stoi albo ma go właściciel.
pub(crate) const PRZEJECIE: [&str; 2] = ["pauza", "przejmij"];
/// Ten kod działa na Windows.
pub(crate) const WINDOWS: bool = sciezki::WINDOWS;
/// Ten kod działa na macOS.
pub(crate) const MACOS: bool = sciezki::MACOS;
/// Nazwa pliku stanu nagrania w katalogu roboczym.
pub(crate) const PLIK_STANU: &str = "stan.json";
/// Nazwa gotowego filmu w katalogu roboczym.
pub(crate) const PLIK_FILMU: &str = "film.mp4";

const OPIS_MODULU: &str = r#"Film z pracy na ekranie Komputera Jarva: krótkie segmenty tylko z kroków, które działają, i film z szybkimi cięciami.

    jarvo skrypt nagraj start "<opis kroku>"     # nagrywa jeden krok (najwyżej MAKS_SEGMENT s); poprzedni segment zamyka
    jarvo skrypt nagraj stop                     # koniec kroku: segment udany (chyba że strażnik już zamknął go jako nieudany)
    jarvo skrypt nagraj stop --nieudany          # koniec kroku, który nie wyszedł: segment nie trafi do filmu
    jarvo skrypt nagraj film [--wyjscie P.mp4]   # film.mp4 tylko z udanych segmentów, każdy przyspieszony do MAKS_UJECIE s
    jarvo skrypt nagraj stan                     # segmenty i ich stan (JSON)
    jarvo skrypt nagraj wyczysc [--z-filmem]     # po wysłaniu filmu: usuwa robocze nagrania (i film z --z-filmem)

Wszystkie polecenia przyjmują `--katalog` (domyślnie `out/nagranie` w bieżącym katalogu) i piszą JSON na stdout;
błąd to `{"ok": false, "blad": …}` i kod wyjścia 1.

Nagrywa tylko ekran, na którym jest okno Komputera Jarva (`jarvo komputer okno on`): na Linuksie pulpit X11 z ustawienia
`ekran` Komputera (`<stan>/komputer/ustawienia.json`, DISPLAY i XAUTHORITY z terminala właściciela), inaczej DISPLAY
procesu; na macOS ekran 0 (avfoundation), na Windows pulpit (gdigrab). Komputer w tle (headless) albo wstrzymany:
odmowa, bo nagranie pokazałoby pulpit bez przeglądarki. ffmpeg z PATH floty (pełny ffmpeg z manifestu narzędzi),
z `nice -n 15` i `-threads 2`.

Każdy segment ma twardy limit ffmpeg `-t MAKS_SEGMENT`, więc kończy się sam, nawet gdy nikt nie wywoła `stop`.
Strażnik segmentu (ten skrypt w tle, polecenie `_pilnuj`) czyta dziennik Komputera (`<dane>/jarvo/komputer/
dziennik.jsonl`) i zamyka segment wcześniej:
- jako nieudany przy odmowie, kroku właściciela albo wstrzymaniu (`decyzja` odmowa, czlowiek, wstrzymane; pauza,
  przejęcie) i przy pauzie Komputera (plik `<dane>/jarvo/komputer/pauza`); nagranie nieudanego segmentu kasuje,
- jako nieudany, gdy przez CISZA s od startu w Komputerze nie było żadnego kroku (praca gdzie indziej, np. telefon),
- jako udany, gdy po krokach Komputer milczy CISZA s (krok skończony, a agent jeszcze nie wywołał `stop`); do filmu
  idzie wtedy tylko czas do ostatniego kroku plus ZAPAS_PO_KROKU s.
"#;

/// Zegar i sen: wiązanie daje czas i sen z Pythona, testy w Ruście własny zegar.
pub trait Zegar {
    /// Bieżący czas epoch w sekundach.
    fn teraz(&mut self) -> f64;
    /// Sen przerywalny sygnałem.
    fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad>;
}

/// Zegar systemowy: `time.time()` i przerywalny sen.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZegarSystemowy;

impl Zegar for ZegarSystemowy {
    fn teraz(&mut self) -> f64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(czas) => czas.as_secs_f64(),
            Err(blad) => -blad.duration().as_secs_f64(),
        }
    }

    fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        sen_z_przerwaniem(sekundy, przerwanie)
    }
}

/// Wynik `main`: kod wyjścia i teksty do wypisania; `wyjscie` = argparse kończy procesem (`SystemExit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikCli {
    pub kod: i32,
    pub stdout: String,
    pub stderr: String,
    pub wyjscie: bool,
}

fn blad_nagraj(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Nagraj, tekst)
}

fn jest_blad_nagraj(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::Nagraj,
            ..
        }
    )
}

fn jest_przerwaniem(blad: &Blad) -> bool {
    matches!(blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted)
}

fn float_value(liczba: f64) -> Value {
    Number::from_f64(liczba).map_or(Value::Null, Value::Number)
}

fn jako_slownik_mut(v: &mut Value) -> Result<&mut Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn klucz<'a>(dane: &'a Value, nazwa: &str) -> Result<&'a Value, Blad> {
    match dane {
        Value::Object(mapa) => mapa
            .get(nazwa)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn segmenty(stan: &Value) -> Result<&Vec<Value>, Blad> {
    match klucz(stan, "segmenty")? {
        Value::Array(lista) => Ok(lista),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn segmenty_mut(stan: &mut Value) -> Result<&mut Vec<Value>, Blad> {
    match jako_slownik_mut(stan)?.get_mut("segmenty") {
        Some(Value::Array(lista)) => Ok(lista),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
        None => Err(Blad::komunikat(Rodzaj::BrakKlucza, "segmenty")),
    }
}

fn int_z(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return i64::try_from(u).map_err(|_| blad_nagraj("liczba za duża"));
            }
            match n.as_f64() {
                Some(f) if f.is_finite() => Ok(f.trunc() as i64),
                _ => Err(blad_nagraj("liczba za duża")),
            }
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn int_lub_zero(v: Option<&Value>) -> Result<i64, Blad> {
    match v {
        Some(w) if prawdziwa(w) => int_z(w),
        _ => Ok(0),
    }
}

fn liczba_rowna(v: &Value, nr: i64) -> bool {
    match v {
        Value::Bool(b) => (if *b { 1 } else { 0 }) == nr,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i == nr
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).is_ok_and(|u| u == nr)
            } else {
                n.as_f64().is_some_and(|f| f == nr as f64)
            }
        }
        _ => false,
    }
}

fn sciezka_z_wartosci(v: &Value) -> Result<PathBuf, Blad> {
    match v {
        Value::String(s) => Ok(PathBuf::from(s)),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "unsupported operand type(s) for /: 'PosixPath' and '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn usun_jesli_jest(p: &Path) -> Result<(), Blad> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn skroc_znaki(s: &str, ile: usize) -> String {
    s.chars().take(ile).collect()
}

fn ostatnie_znaki(s: &str, ile: usize) -> String {
    let liczba = s.chars().count();
    if liczba <= ile {
        s.to_owned()
    } else {
        s.chars().skip(liczba - ile).collect()
    }
}

fn cywil_z_dni(dni: i64) -> (i64, i64, i64) {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let rok = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = if miesiac <= 2 { rok + 1 } else { rok };
    (rok, miesiac, dzien)
}

fn iso_z_epoch(ts: f64) -> String {
    let mikro = (ts * 1_000_000.0).round() as i64;
    let sekundy = mikro.div_euclid(1_000_000);
    let dni = sekundy.div_euclid(86_400);
    let reszta = sekundy.rem_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let godzina = reszta / 3600;
    let minuta = (reszta % 3600) / 60;
    let sekunda = reszta % 60;
    format!("{rok:04}-{miesiac:02}-{dzien:02}T{godzina:02}:{minuta:02}:{sekunda:02}+00:00")
}

fn teraz_iso(zegar: &mut dyn Zegar) -> String {
    iso_z_epoch(zegar.teraz())
}

fn program(nazwa: &str) -> Option<String> {
    przenosne::program(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned())
}

pub(crate) fn flagi_procesu(w_tle: bool) -> u32 {
    if !WINDOWS {
        return 0;
    }
    if w_tle {
        0x0000_0008 | 0x0000_0200
    } else {
        0x0000_4000 | 0x0800_0000
    }
}

/// Korzeń instalacji (rust/jarvo-fundament/src/sciezki.rs): JARVO_ROOT, a bez niego z JARVO_DATA_DIR (`<root>/dane/jarvo`)
/// albo HERMES_HOME (`<root>/dane` lub `<root>/dane/profiles/<agent>`), na końcu domyślny korzeń systemu.
pub(crate) fn korzen() -> Result<PathBuf, Blad> {
    let env = Proces;
    if env.zmienna("JARVO_ROOT").is_some() {
        return sciezki::korzen(&env);
    }
    if let Some(jd) = env.zmienna("JARVO_DATA_DIR") {
        let p = system::pathlib(jd.as_os_str());
        return Ok(rodzic_pathlib(&rodzic_pathlib(&p)));
    }
    if let Some(hh) = env.zmienna("HERMES_HOME") {
        let h = system::pathlib(hh.as_os_str());
        let rodzic = rodzic_pathlib(&h);
        if nazwa_path(&rodzic) == "profiles" {
            return Ok(rodzic_pathlib(&rodzic_pathlib(&rodzic)));
        }
        return Ok(rodzic);
    }
    sciezki::korzen(&env)
}

/// `<dane>/jarvo/komputer`: dziennik decyzji i plik pauzy (komputer/usluga.py katalogi).
pub(crate) fn dane_komputera() -> Result<PathBuf, Blad> {
    let baza = match Proces.zmienna("JARVO_DATA_DIR") {
        Some(jd) => system::pathlib(jd.as_os_str()),
        None => zlacz_wiele(&korzen()?, &["dane", "jarvo"]),
    };
    Ok(zlacz_wiele(&baza, &["komputer"]))
}

/// JSON z pliku jak `json.loads(Path.read_text(encoding="utf-8"))`: ścisłe UTF-8 bez BOM, brak lub błąd to `{}`.
fn wczytaj_json_strict(p: &Path) -> Value {
    let tekst = match przenosne::czytaj_tekst(p, Kodowanie::Utf8, 1) {
        Ok(tekst) => tekst,
        Err(_) => return Value::Object(Map::new()),
    };
    match jarvo_fundament::json::loads(&tekst) {
        Ok(Value::Object(mapa)) => Value::Object(mapa),
        _ => Value::Object(Map::new()),
    }
}

/// `<stan>/komputer/ustawienia.json`: wlaczony, okno, na Linuksie `ekran` (zmienne pulpitu).
pub(crate) fn ustawienia_komputera() -> Result<Value, Blad> {
    let plik = zlacz_wiele(&korzen()?, &["stan", "komputer", "ustawienia.json"]);
    Ok(wczytaj_json_strict(&plik))
}

/// Argumenty wejścia ffmpeg dla ekranu z oknem Komputera i zmienne środowiska dla ffmpeg.
pub(crate) fn wejscie_ekranu(ust: &Value, env: Option<&Value>) -> Result<(Vec<String>, Value), Blad> {
    let mapa = jako_slownik(ust, "get")?;
    if !prawdziwa(mapa.get("okno").unwrap_or(&Value::Null)) {
        return Err(blad_nagraj(
            "Komputer Jarva nie ma okna na ekranie (działa w tle albo nie jest włączony): nagranie pokazałoby \
             pulpit bez przeglądarki. Okno włącza właściciel: `jarvo komputer okno on`.",
        ));
    }
    if WINDOWS {
        return Ok((
            vec![
                "-f".to_owned(),
                "gdigrab".to_owned(),
                "-framerate".to_owned(),
                KLATKI.to_string(),
                "-draw_mouse".to_owned(),
                "1".to_owned(),
                "-i".to_owned(),
                "desktop".to_owned(),
            ],
            Value::Object(Map::new()),
        ));
    }
    if MACOS {
        return Ok((
            vec![
                "-f".to_owned(),
                "avfoundation".to_owned(),
                "-framerate".to_owned(),
                KLATKI.to_string(),
                "-capture_cursor".to_owned(),
                "1".to_owned(),
                "-i".to_owned(),
                "Capture screen 0:none".to_owned(),
            ],
            Value::Object(Map::new()),
        ));
    }
    let puste = Map::new();
    let ekran = match mapa.get("ekran") {
        Some(Value::Object(m)) => m,
        _ => &puste,
    };
    let mut display = ekran.get("DISPLAY").filter(|v| prawdziwa(v)).map(tekst_pythona);
    if display.is_none() {
        display = match env {
            Some(v) => {
                let m = jako_slownik(v, "get")?;
                m.get("DISPLAY").filter(|v| prawdziwa(v)).map(tekst_pythona)
            }
            None => std::env::var_os("DISPLAY")
                .filter(|v| !v.is_empty())
                .map(|v| v.to_string_lossy().into_owned()),
        };
    }
    let display = display.unwrap_or_default();
    if display.is_empty() {
        return Err(blad_nagraj(
            "brak pulpitu X11 (DISPLAY) dla okna Komputera; sam Wayland bez Xwayland nie da się nagrać. \
             Właściciel: `jarvo komputer okno on` w terminalu na pulpicie.",
        ));
    }
    let mut dodatkowe = Map::new();
    dodatkowe.insert("DISPLAY".to_owned(), Value::String(display.clone()));
    if let Some(xauth) = ekran.get("XAUTHORITY").filter(|v| prawdziwa(v)) {
        dodatkowe.insert("XAUTHORITY".to_owned(), Value::String(tekst_pythona(xauth)));
    }
    Ok((
        vec![
            "-f".to_owned(),
            "x11grab".to_owned(),
            "-framerate".to_owned(),
            KLATKI.to_string(),
            "-draw_mouse".to_owned(),
            "1".to_owned(),
            "-i".to_owned(),
            display,
        ],
        Value::Object(dodatkowe),
    ))
}

fn nice(program: &mut dyn FnMut(&str) -> Option<String>) -> Vec<String> {
    if WINDOWS {
        return Vec::new();
    }
    match program("nice") {
        Some(n) => vec![n, "-n".to_owned(), "15".to_owned()],
        None => Vec::new(),
    }
}

fn polecenie_ffmpeg_z(
    ffmpeg: &str,
    wejscie: &[String],
    plik: &Path,
    program: &mut dyn FnMut(&str) -> Option<String>,
) -> Vec<String> {
    let mut argv = nice(program);
    argv.push(ffmpeg.to_owned());
    argv.extend(
        ["-hide_banner", "-loglevel", "error", "-y"]
            .into_iter()
            .map(str::to_owned),
    );
    argv.extend(wejscie.iter().cloned());
    argv.push("-t".to_owned());
    argv.push(MAKS_SEGMENT.to_string());
    argv.extend(
        [
            "-vf",
            "crop=trunc(iw/2)*2:trunc(ih/2)*2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "30",
            "-pix_fmt",
            "yuv420p",
            "-threads",
            "2",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    argv.push(tekst_sciezki(plik));
    argv
}

/// Nagranie jednego segmentu: twardy limit `-t MAKS_SEGMENT`, h264 ultrafast (parzyste wymiary dla yuv420p).
pub(crate) fn polecenie_ffmpeg(ffmpeg: &str, wejscie: &[String], plik: &Path) -> Vec<String> {
    let mut znajdz = |nazwa: &str| program(nazwa);
    polecenie_ffmpeg_z(ffmpeg, wejscie, plik, &mut znajdz)
}

fn stan_pusty() -> Value {
    let mut mapa = Map::new();
    mapa.insert("segmenty".to_owned(), Value::Array(Vec::new()));
    Value::Object(mapa)
}

/// Stan nagrania z `stan.json`; brak, zły JSON albo zły kształt to `{"segmenty": []}`.
pub(crate) fn wczytaj(k: &Path) -> Value {
    let dane = wczytaj_json_strict(&zlacz(k, Path::new(PLIK_STANU)));
    match dane {
        Value::Object(mapa) if matches!(mapa.get("segmenty"), Some(Value::Array(_))) => Value::Object(mapa),
        _ => stan_pusty(),
    }
}

/// Zapis stanu nagrania przez plik tymczasowy i podmianę (`json.dumps(..., indent=1) + "\n"`).
pub(crate) fn zapisz(k: &Path, stan: &Value) -> Result<(), Blad> {
    let mut brak = || -> io::Result<()> { Ok(()) };
    zapisz_z_przerwaniem(k, stan, &mut brak)
}

pub(crate) fn zapisz_z_przerwaniem(
    k: &Path,
    stan: &Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let tekst = format!("{}\n", dumps(stan, false, false, Some(1)));
    let cel = zlacz(k, Path::new(PLIK_STANU));
    let mut proba = 0;
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match przenosne::zapisz_platformowo(&cel, &tekst) {
            Ok(()) => return Ok(()),
            Err(blad) => {
                let ponow = matches!(
                    &blad,
                    Blad::System {
                        zrodlo,
                        sciezka2: Some(_),
                        ..
                    } if system::odmowa_dostepu(zrodlo)
                );
                proba += 1;
                if !ponow || proba >= 20 {
                    return Err(blad);
                }
                sen_z_przerwaniem(0.05, przerwanie)?;
            }
        }
    }
}

fn segment(stan: &Value, nr: i64) -> Result<Value, Blad> {
    for s in segmenty(stan)? {
        let mapa = jako_slownik(s, "get")?;
        if mapa.get("nr").is_some_and(|v| liczba_rowna(v, nr)) {
            return Ok(s.clone());
        }
    }
    Err(blad_nagraj(format!("nie ma segmentu {nr}")))
}

fn nagrywany(stan: &Value) -> Result<Option<Value>, Blad> {
    for s in segmenty(stan)? {
        let mapa = jako_slownik(s, "get")?;
        if matches!(mapa.get("status"), Some(Value::String(x)) if x == "nagrywa") {
            return Ok(Some(s.clone()));
        }
    }
    Ok(None)
}

fn nazwa(nr: i64, rozszerzenie: &str) -> String {
    format!("seg-{nr:02}.{rozszerzenie}")
}

fn krotko(s: &Value) -> Result<Value, Blad> {
    let mapa = jako_slownik(s, "get")?;
    let mut wynik = Map::new();
    for klucz in [
        "nr",
        "opis",
        "status",
        "powod",
        "start",
        "koniec",
        "dlugosc_s",
        "kroki_komputera",
    ] {
        if let Some(v) = mapa.get(klucz)
            && !v.is_null()
        {
            wynik.insert(klucz.to_owned(), v.clone());
        }
    }
    Ok(Value::Object(wynik))
}

fn nr_z(s: &Value) -> Result<i64, Blad> {
    let v = klucz(s, "nr")?;
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nr segmentu musi być liczbą całkowitą")),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "nr segmentu musi być liczbą całkowitą",
        )),
    }
}

fn status_ok(s: &Value) -> Result<bool, Blad> {
    let mapa = jako_slownik(s, "get")?;
    Ok(matches!(mapa.get("status"), Some(Value::String(x)) if x == "ok"))
}

/// Zapis końca segmentu (jedyne miejsce, które ustawia status ok/nieudany); nagranie nieudanego idzie do kosza.
pub(crate) fn zakoncz_segment(
    k: &Path,
    nr: i64,
    status: &str,
    powod: &str,
    ostatni_krok: Option<f64>,
    kroki: i64,
) -> Result<Value, Blad> {
    let mut zegar = ZegarSystemowy;
    zakoncz_segment_z(k, nr, status, powod, ostatni_krok, kroki, &mut zegar)
}

pub(crate) fn zakoncz_segment_z(
    k: &Path,
    nr: i64,
    status: &str,
    powod: &str,
    ostatni_krok: Option<f64>,
    kroki: i64,
    zegar: &mut dyn Zegar,
) -> Result<Value, Blad> {
    let mut stan = wczytaj(k);
    let mut s = segment(&stan, nr)?;
    let koniec = zegar.teraz();
    let start_ts = float_json(klucz(&s, "start_ts")?)?;
    let dlugosc = 0.0_f64.max((koniec - start_ts).min(MAKS_SEGMENT as f64));
    let uzyteczne = match ostatni_krok {
        Some(ostatni) if powod.starts_with("cisza") => {
            1.0_f64.max(dlugosc.min(ostatni - start_ts + ZAPAS_PO_KROKU as f64))
        }
        _ => dlugosc,
    };
    let iso = teraz_iso(zegar);
    {
        let mapa = jako_slownik_mut(&mut s)?;
        mapa.insert("status".to_owned(), Value::String(status.to_owned()));
        mapa.insert("powod".to_owned(), Value::String(powod.to_owned()));
        mapa.insert("koniec".to_owned(), Value::String(iso));
        mapa.insert("koniec_ts".to_owned(), float_value(koniec));
        mapa.insert("dlugosc_s".to_owned(), float_value(zaokraglij(dlugosc, 1)));
        mapa.insert("uzyteczne_s".to_owned(), float_value(zaokraglij(uzyteczne, 1)));
        mapa.insert("kroki_komputera".to_owned(), Value::from(kroki));
    }
    let plik = sciezka_z_wartosci(klucz(&s, "plik")?)?;
    {
        let lista = segmenty_mut(&mut stan)?;
        let indeks = lista
            .iter()
            .position(|x| x.get("nr").is_some_and(|v| liczba_rowna(v, nr)))
            .ok_or_else(|| blad_nagraj(format!("nie ma segmentu {nr}")))?;
        lista[indeks] = s.clone();
    }
    zapisz(k, &stan)?;
    if status != "ok" {
        usun_jesli_jest(&zlacz(k, &plik))?;
    }
    for rozszerzenie in ["straz", "stop"] {
        usun_jesli_jest(&zlacz(k, Path::new(&nazwa(nr, rozszerzenie))))?;
    }
    Ok(s)
}

fn straz(k: &Path, nr: i64) -> Value {
    wczytaj_json_strict(&zlacz(k, Path::new(&nazwa(nr, "straz"))))
}

fn zabij(pid: Option<&Value>) {
    let Some(v) = pid else { return };
    let pid = match v {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    };
    let Some(pid) = pid else { return };
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    {
        if let Ok(pid) = libc::pid_t::try_from(pid) {
            // SAFETY: kill z poprawnym numerem procesu i sygnałem; błędy ESRCH i EPERM ignorujemy.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
        if let Ok(pid) = u32::try_from(pid) {
            // SAFETY: uchwyt procesu otwarty z uprawnieniem PROCESS_TERMINATE; zamykamy go po użyciu.
            unsafe {
                let uchwyt = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if !uchwyt.is_null() {
                    TerminateProcess(uchwyt, 15);
                    CloseHandle(uchwyt);
                }
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
    }
}

/// Segment „nagrywa”, którego strażnik nie daje znaku życia (awaria, restart komputera): nieudany.
pub(crate) fn odswiez(k: &Path) -> Result<Value, Blad> {
    let mut zegar = ZegarSystemowy;
    odswiez_z(k, &mut zegar)
}

pub(crate) fn odswiez_z(k: &Path, zegar: &mut dyn Zegar) -> Result<Value, Blad> {
    let mut stan = wczytaj(k);
    if let Some(s) = nagrywany(&stan)? {
        let nr = nr_z(&s)?;
        let st = straz(k, nr);
        let st_map = jako_slownik(&st, "get")?;
        let t = match st_map.get("t").filter(|v| prawdziwa(v)) {
            Some(v) => float_json(v)?,
            None => float_json(klucz(&s, "start_ts")?)?,
        };
        if zegar.teraz() - t > MARTWY as f64 {
            zabij(st_map.get("ffmpeg"));
            zabij(st_map.get("pid"));
            zakoncz_segment_z(k, nr, "nieudany", "nadzór nagrania nie odpowiada", None, 0, zegar)?;
            stan = wczytaj(k);
        }
    }
    Ok(stan)
}

/// Prosi strażnika o koniec bieżącego segmentu i czeka na jego zapis; None, gdy nic się nie nagrywa.
pub(crate) fn zatrzymaj_z_przerwaniem(
    k: &Path,
    nieudany: bool,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Value>, Blad> {
    let Some(s) = nagrywany(&odswiez_z(k, zegar)?)? else {
        return Ok(None);
    };
    let nr = nr_z(&s)?;
    let mut stop = Map::new();
    stop.insert("nieudany".to_owned(), Value::Bool(nieudany));
    let plik_stop = zlacz(k, Path::new(&nazwa(nr, "stop")));
    przenosne::zapisz_platformowo(&plik_stop, &dumps(&Value::Object(stop), false, false, None))?;
    let koniec = zegar.teraz() + CZAS_ZAMKNIECIA as f64;
    while zegar.teraz() < koniec {
        let stan = odswiez_z(k, zegar)?;
        let s = segment(&stan, nr)?;
        let mapa = jako_slownik(&s, "get")?;
        if !matches!(mapa.get("status"), Some(Value::String(x)) if x == "nagrywa") {
            return Ok(Some(s));
        }
        zegar.spij(0.2, przerwanie)?;
    }
    let st = straz(k, nr);
    let st_map = jako_slownik(&st, "get")?;
    zabij(st_map.get("ffmpeg"));
    zabij(st_map.get("pid"));
    zakoncz_segment_z(
        k,
        nr,
        "nieudany",
        &format!("segment nie zamknął się w {CZAS_ZAMKNIECIA} s"),
        None,
        0,
        zegar,
    )
    .map(Some)
}

fn odpal_straz_z(k: &Path, argv: &[OsString]) -> Result<(), Blad> {
    if argv.is_empty() {
        return Err(blad_nagraj("brak programu strażnika"));
    }
    let log_sciezka = zlacz(k, Path::new("straz.log"));
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_sciezka)
        .map_err(|e| Blad::systemu(e, &log_sciezka))?;
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .current_dir(k);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: w procesie potomnym po fork wywołujemy tylko `setsid`, jak `start_new_session=True` w Pythonie.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(flagi_procesu(true));
    }
    let _ = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
    Ok(())
}

/// Strażnik segmentu jako osobny proces w tle (przeżywa to wywołanie; ffmpeg jest jego dzieckiem).
fn odpal_straz(k: &Path, nr: i64, polecenie: &[&Path]) -> Result<(), Blad> {
    let mut argv = Vec::with_capacity(polecenie.len() + 5);
    argv.extend(polecenie.iter().map(|p| p.as_os_str().to_owned()));
    argv.extend([
        OsString::from("_pilnuj"),
        OsString::from("--katalog"),
        OsString::from(tekst_sciezki(k)),
        OsString::from("--nr"),
        OsString::from(nr.to_string()),
    ]);
    odpal_straz_z(k, &argv)
}

fn start_wewnatrz(
    k: &Path,
    opis: &str,
    program: &mut dyn FnMut(&str) -> Option<String>,
    uruchom_straz: &mut dyn FnMut(&Path, i64) -> Result<(), Blad>,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let opis: String = system::py_split(opis).collect::<Vec<_>>().join(" ");
    let opis: String = opis.chars().take(120).collect();
    if opis.is_empty() {
        return Err(blad_nagraj("podaj opis kroku: start \"<krok>\""));
    }
    let poprzedni = zatrzymaj_z_przerwaniem(k, false, zegar, przerwanie)?;
    let mut stan = wczytaj(k);
    let liczba = segmenty(&stan)?.len() as i64;
    if liczba >= MAKS_SEGMENTOW {
        return Err(blad_nagraj(format!(
            "limit {MAKS_SEGMENTOW} segmentów w jednym nagraniu: zrób film albo wyczyść katalog"
        )));
    }
    let ffmpeg =
        program("ffmpeg").ok_or_else(|| blad_nagraj("brak ffmpeg w PATH (pełny ffmpeg floty z manifestu narzędzi)"))?;
    let dane = dane_komputera()?;
    if zlacz(&dane, Path::new("pauza")).exists() {
        return Err(blad_nagraj(
            "Komputer Jarva jest wstrzymany: nie nagrywam (czekaj na właściciela)",
        ));
    }
    let ust = ustawienia_komputera()?;
    let (wejscie, env) = wejscie_ekranu(&ust, None)?;
    let nr = liczba + 1;
    let plik = nazwa(nr, "mkv");
    let dziennik = zlacz(&dane, Path::new("dziennik.jsonl"));
    let od = fs::metadata(&dziennik).map(|m| m.len() as i64).unwrap_or(0);
    let mut seg = Map::new();
    seg.insert("nr".to_owned(), Value::from(nr));
    seg.insert("opis".to_owned(), Value::String(opis.clone()));
    seg.insert("plik".to_owned(), Value::String(plik.clone()));
    seg.insert("status".to_owned(), Value::String("nagrywa".to_owned()));
    seg.insert("start".to_owned(), Value::String(teraz_iso(zegar)));
    seg.insert("start_ts".to_owned(), float_value(zegar.teraz()));
    seg.insert("dziennik".to_owned(), Value::String(tekst_sciezki(&dziennik)));
    seg.insert("dziennik_od".to_owned(), Value::from(od));
    seg.insert(
        "pauza".to_owned(),
        Value::String(tekst_sciezki(&zlacz(&dane, Path::new("pauza")))),
    );
    let polecenie = polecenie_ffmpeg_z(&ffmpeg, &wejscie, &zlacz(k, Path::new(&plik)), program);
    seg.insert(
        "ffmpeg".to_owned(),
        Value::Array(polecenie.into_iter().map(Value::String).collect()),
    );
    seg.insert("env".to_owned(), env);
    segmenty_mut(&mut stan)?.push(Value::Object(seg));
    zapisz_z_przerwaniem(k, &stan, przerwanie)?;
    uruchom_straz(k, nr)?;
    let poprzedni = match poprzedni {
        Some(p) if prawdziwa(&p) => krotko(&p)?,
        _ => Value::Null,
    };
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("segment".to_owned(), Value::from(nr));
    wynik.insert("opis".to_owned(), Value::String(opis));
    wynik.insert("maks_s".to_owned(), Value::from(MAKS_SEGMENT));
    wynik.insert("cisza_s".to_owned(), Value::from(CISZA));
    wynik.insert("poprzedni".to_owned(), poprzedni);
    Ok(Value::Object(wynik))
}

/// Start jednego kroku: nagrywa segment (najwyżej `MAKS_SEGMENT` s), poprzedni zamyka.
pub(crate) fn start_z_przerwaniem(
    k: &Path,
    opis: &str,
    straznik: &[&Path],
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let mut znajdz = |nazwa: &str| program(nazwa);
    let mut odpal = |k: &Path, nr: i64| odpal_straz(k, nr, straznik);
    start_wewnatrz(k, opis, &mut znajdz, &mut odpal, zegar, przerwanie)
}

fn dodaj_krotko(wynik: &mut Map<String, Value>, s: &Value) -> Result<(), Blad> {
    let Value::Object(mapa) = krotko(s)? else {
        return Ok(());
    };
    for (k, v) in mapa {
        wynik.insert(k, v);
    }
    Ok(())
}

/// Koniec kroku: segment udany (chyba że strażnik już zamknął go jako nieudany).
pub(crate) fn stop_z_przerwaniem(
    k: &Path,
    nieudany: bool,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    if let Some(s) = zatrzymaj_z_przerwaniem(k, nieudany, zegar, przerwanie)? {
        let mut wynik = Map::new();
        wynik.insert("ok".to_owned(), Value::Bool(true));
        dodaj_krotko(&mut wynik, &s)?;
        wynik.insert("do_filmu".to_owned(), Value::Bool(status_ok(&s)?));
        return Ok(Value::Object(wynik));
    }
    let stan = wczytaj(k);
    let lista = segmenty(&stan)?;
    let Some(s) = lista.last() else {
        return Err(blad_nagraj("nic się nie nagrywa (start \"<krok>\")"));
    };
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    dodaj_krotko(&mut wynik, s)?;
    wynik.insert("do_filmu".to_owned(), Value::Bool(status_ok(s)?));
    wynik.insert("juz_zakonczony".to_owned(), Value::Bool(true));
    Ok(Value::Object(wynik))
}

fn podziel_bajty_linie(dane: &[u8]) -> Vec<&[u8]> {
    let mut wynik = Vec::new();
    let mut poczatek = 0;
    let mut i = 0;
    while i < dane.len() {
        match dane[i] {
            b'\n' => {
                wynik.push(&dane[poczatek..i]);
                i += 1;
                poczatek = i;
            }
            b'\r' => {
                wynik.push(&dane[poczatek..i]);
                i += 1;
                if i < dane.len() && dane[i] == b'\n' {
                    i += 1;
                }
                poczatek = i;
            }
            _ => i += 1,
        }
    }
    if poczatek < dane.len() {
        wynik.push(&dane[poczatek..]);
    }
    wynik
}

/// Nowe pełne wiersze dziennika od bajtu `od`; po rotacji (plik krótszy) od początku.
pub(crate) fn czytaj_dziennik(sciezka: &Path, od: i64) -> Result<(Vec<Value>, i64), Blad> {
    let rozmiar = match fs::metadata(sciezka) {
        Ok(m) => m.len() as i64,
        Err(_) => return Ok((Vec::new(), od)),
    };
    let od = if rozmiar < od { 0 } else { od };
    if rozmiar == od {
        return Ok((Vec::new(), od));
    }
    let mut plik = File::open(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    plik.seek(SeekFrom::Start(od as u64))
        .map_err(|e| Blad::systemu(e, sciezka))?;
    let mut dane = Vec::with_capacity((rozmiar - od) as usize);
    plik.take((rozmiar - od) as u64)
        .read_to_end(&mut dane)
        .map_err(|e| Blad::systemu(e, sciezka))?;
    let Some(koniec) = dane.iter().rposition(|&b| b == b'\n') else {
        return Ok((Vec::new(), od));
    };
    let mut wpisy = Vec::new();
    for linia in podziel_bajty_linie(&dane[..koniec]) {
        if let Ok(w) = jarvo_fundament::json::z_bajtow(linia)
            && w.is_object()
        {
            wpisy.push(w);
        }
    }
    Ok((wpisy, od + koniec as i64 + 1))
}

trait ProcesFfmpeg {
    fn pid(&self) -> u32;
    fn poll(&mut self) -> Result<Option<i32>, Blad>;
    fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad>;
}

struct DzieckoFfmpeg {
    dziecko: Child,
    stdin: Option<ChildStdin>,
}

impl ProcesFfmpeg for DzieckoFfmpeg {
    fn pid(&self) -> u32 {
        self.dziecko.id()
    }

    fn poll(&mut self) -> Result<Option<i32>, Blad> {
        self.dziecko
            .try_wait()
            .map(|wynik| wynik.map(proces::kod))
            .map_err(Blad::bez_sciezki)
    }

    fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        if self.poll()?.is_some() {
            return Ok(());
        }
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"q");
            let _ = stdin.flush();
        }
        let koniec = Instant::now() + Duration::from_secs(10);
        loop {
            sprawdz_przerwanie(przerwanie)?;
            if self.poll()?.is_some() {
                return Ok(());
            }
            if Instant::now() >= koniec {
                break;
            }
            std::thread::sleep(Duration::from_millis(10).min(KROK_PRZERWANIA));
        }
        let _ = self.dziecko.kill();
        let koniec = Instant::now() + Duration::from_secs(5);
        loop {
            sprawdz_przerwanie(przerwanie)?;
            if self.poll()?.is_some() {
                return Ok(());
            }
            if Instant::now() >= koniec {
                return Err(blad_nagraj("ffmpeg nie zakończył się po zabiciu"));
            }
            std::thread::sleep(Duration::from_millis(10).min(KROK_PRZERWANIA));
        }
    }
}

fn uruchom_ffmpeg_z(
    argv: &[OsString],
    env: &HashMap<OsString, OsString>,
    log: File,
) -> Result<Box<dyn ProcesFfmpeg>, Blad> {
    if argv.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu ffmpeg"));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .env_clear();
    cmd.envs(env);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(flagi_procesu(false));
    }
    let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
    let stdin = dziecko.stdin.take();
    Ok(Box::new(DzieckoFfmpeg { dziecko, stdin }))
}

fn ogon(plik: &Path) -> String {
    let Ok(dane) = fs::read(plik) else {
        return String::new();
    };
    let tekst = String::from_utf8_lossy(&dane);
    let slowa: Vec<&str> = system::py_split(&tekst).collect();
    let poczatek = slowa.len().saturating_sub(25);
    slowa[poczatek..].join(" ")
}

fn typ_wyjatku(blad: &Blad) -> &'static str {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::Interrupted => "InterruptedError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            io::ErrorKind::IsADirectory => "IsADirectoryError",
            io::ErrorKind::NotADirectory => "NotADirectoryError",
            _ => "OSError",
        },
        Blad::Komunikat { rodzaj, .. } => rodzaj.nazwa(),
        Blad::Utf8 { .. } => "UnicodeDecodeError",
        Blad::Json { .. } => "JSONDecodeError",
    }
}

fn argv_dla_ffmpeg(s: &Value) -> Result<Vec<OsString>, Blad> {
    let v = klucz(s, "ffmpeg")?;
    let Value::Array(lista) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(v)),
        ));
    };
    let mut argv = Vec::with_capacity(lista.len());
    for element in lista {
        match element {
            Value::String(tekst) => argv.push(OsString::from(tekst)),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, bytes or os.PathLike object, not '{}'", typ_pythona(inne)),
                ));
            }
        }
    }
    Ok(argv)
}

fn env_dla_ffmpeg(s: &Value) -> Result<HashMap<OsString, OsString>, Blad> {
    let mut env: HashMap<OsString, OsString> = std::env::vars_os().collect();
    let mapa = jako_slownik(s, "get")?;
    if let Some(v) = mapa.get("env").filter(|v| prawdziwa(v)) {
        let nadpisz = jako_slownik(v, "get")?;
        for (k, v) in nadpisz {
            let Value::String(wartosc) = v else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, bytes or os.PathLike object, not '{}'", typ_pythona(v)),
                ));
            };
            env.insert(OsString::from(k), OsString::from(wartosc));
        }
    }
    Ok(env)
}

fn ocena(
    k: &Path,
    nr: i64,
    s: &Value,
    p: &mut dyn ProcesFfmpeg,
    log: &mut dyn Write,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, String, i64, Option<f64>), Blad> {
    let start_ts = float_json(klucz(s, "start_ts")?)?;
    let dziennik = sciezka_z_wartosci(klucz(s, "dziennik")?)?;
    let pauza = sciezka_z_wartosci(klucz(s, "pauza")?)?;
    let mapa_s = jako_slownik(s, "get")?;
    let mut od = int_lub_zero(mapa_s.get("dziennik_od"))?;
    let plik_logu = zlacz(k, Path::new(&nazwa(nr, "log")));
    let plik_stop = zlacz(k, Path::new(&nazwa(nr, "stop")));
    let plik_straz = zlacz(k, Path::new(&nazwa(nr, "straz")));
    let mut kroki = 0i64;
    let mut ostatni_krok: Option<f64> = None;
    loop {
        let teraz = zegar.teraz();
        let mut straz_obj = Map::new();
        straz_obj.insert("pid".to_owned(), Value::from(std::process::id() as i64));
        straz_obj.insert("ffmpeg".to_owned(), Value::from(p.pid() as i64));
        straz_obj.insert("t".to_owned(), float_value(teraz));
        przenosne::zapisz_platformowo(&plik_straz, &dumps(&Value::Object(straz_obj), false, false, None))?;
        if plik_stop.exists() {
            let stop = wczytaj_json_strict(&plik_stop);
            let nieudany = stop.get("nieudany").is_some_and(prawdziwa);
            return Ok(if nieudany {
                ("nieudany".to_owned(), "stop --nieudany".to_owned(), kroki, ostatni_krok)
            } else {
                ("ok".to_owned(), "stop".to_owned(), kroki, ostatni_krok)
            });
        }
        match p.poll()? {
            Some(0) => {
                return Ok(("ok".to_owned(), format!("limit {MAKS_SEGMENT} s"), kroki, ostatni_krok));
            }
            Some(kod) => {
                log.flush().map_err(Blad::bez_sciezki)?;
                let powod = skroc_znaki(&format!("ffmpeg zakończył się kodem {kod}: {}", ogon(&plik_logu)), 300);
                return Ok(("nieudany".to_owned(), powod, kroki, ostatni_krok));
            }
            None => {}
        }
        let (wpisy, nowy_od) = czytaj_dziennik(&dziennik, od)?;
        od = nowy_od;
        for w in wpisy {
            let mapa = jako_slownik(&w, "get")?;
            let d = mapa
                .get("decyzja")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let ster = matches!(mapa.get("narzedzie"), Some(Value::String(x)) if x == "ster");
            if PRZEJECIE.contains(&d.as_str()) || (NIEUDANE.contains(&d.as_str()) && !ster) {
                let zasada = match mapa.get("zasada") {
                    Some(v) if prawdziwa(v) => format!(" ({})", tekst_pythona(v)),
                    _ => String::new(),
                };
                return Ok((
                    "nieudany".to_owned(),
                    format!("Komputer: {d}{zasada}"),
                    kroki,
                    ostatni_krok,
                ));
            }
            if d == "tak" {
                kroki += 1;
                ostatni_krok = Some(teraz);
            }
        }
        if pauza.exists() {
            return Ok((
                "nieudany".to_owned(),
                "Komputer wstrzymany (pauza)".to_owned(),
                kroki,
                ostatni_krok,
            ));
        }
        if ostatni_krok.is_none() && teraz - start_ts >= CISZA as f64 {
            return Ok((
                "nieudany".to_owned(),
                format!("brak kroków w Komputerze przez {CISZA} s od startu"),
                kroki,
                ostatni_krok,
            ));
        }
        if let Some(ostatni) = ostatni_krok
            && teraz - ostatni >= CISZA as f64
        {
            return Ok((
                "ok".to_owned(),
                format!("cisza {CISZA} s po ostatnim kroku"),
                kroki,
                ostatni_krok,
            ));
        }
        zegar.spij(CO_ILE, przerwanie)?;
    }
}

fn pilnuj_z_procesem(
    k: &Path,
    nr: i64,
    s: &Value,
    p: &mut dyn ProcesFfmpeg,
    log: &mut dyn Write,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, String, i64, Option<f64>), Blad> {
    let ocena_wynik = ocena(k, nr, s, p, log, zegar, przerwanie);
    match ocena_wynik {
        Ok(wynik) => {
            p.zamknij(przerwanie)?;
            Ok(wynik)
        }
        Err(e) if jest_przerwaniem(&e) => {
            let _ = p.zamknij(przerwanie);
            Err(e)
        }
        Err(e) => {
            let powod = skroc_znaki(&format!("nadzór nagrania: {}: {e}", typ_wyjatku(&e)), 300);
            p.zamknij(przerwanie)?;
            Ok(("nieudany".to_owned(), powod, 0, None))
        }
    }
}

/// Strażnik segmentu: uruchamia ffmpeg i zamyka segment na `stop`, przy odmowie, pauzie, ciszy albo limicie.
pub(crate) fn pilnuj_z_przerwaniem(
    k: &Path,
    nr: i64,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let s = segment(&wczytaj(k), nr)?;
    let plik_logu = zlacz(k, Path::new(&nazwa(nr, "log")));
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&plik_logu)
        .map_err(|e| Blad::systemu(e, &plik_logu))?;
    let argv = argv_dla_ffmpeg(&s)?;
    let env = env_dla_ffmpeg(&s)?;
    let log_dziecka = log.try_clone().map_err(|e| Blad::systemu(e, &plik_logu))?;
    let mut p = uruchom_ffmpeg_z(&argv, &env, log_dziecka)?;
    let wynik = pilnuj_z_procesem(k, nr, &s, p.as_mut(), &mut log, zegar, przerwanie);
    drop(log);
    let (status, powod, kroki, ostatni_krok) = wynik?;
    zakoncz_segment_z(k, nr, &status, &powod, ostatni_krok, kroki, zegar)
}

fn polecenie_filmu_z(
    ffmpeg: &str,
    k: &Path,
    segmenty: &[Value],
    cel: &Path,
    program: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<(Vec<String>, f64), Blad> {
    let mut wejscia = Vec::new();
    let mut filtry = Vec::new();
    let mut etykiety = Vec::new();
    let mut razem = 0.0_f64;
    for (i, s) in segmenty.iter().enumerate() {
        let mapa = jako_slownik(s, "get")?;
        let wartosc = mapa
            .get("uzyteczne_s")
            .filter(|v| prawdziwa(v))
            .or_else(|| mapa.get("dlugosc_s").filter(|v| prawdziwa(v)))
            .cloned()
            .unwrap_or_else(|| Value::from(MAKS_SEGMENT));
        let u = 0.5_f64.max(float_json(&wartosc)?);
        let tempo = 1.0_f64.max(u / MAKS_UJECIE as f64);
        razem += u / tempo;
        let plik = sciezka_z_wartosci(klucz(s, "plik")?)?;
        wejscia.push("-i".to_owned());
        wejscia.push(tekst_sciezki(&zlacz(k, &plik)));
        filtry.push(format!(
            "[{i}:v]setpts=PTS-STARTPTS,trim=duration={u:.2},setpts=(PTS-STARTPTS)/{tempo:.3},\
             fps={FILM_KLATKI},scale={FILM_SZER}:{FILM_WYS}:force_original_aspect_ratio=decrease,\
             pad={FILM_SZER}:{FILM_WYS}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p[v{i}]"
        ));
        etykiety.push(format!("[v{i}]"));
    }
    filtry.push(format!(
        "{}concat=n={}:v=1:a=0[film]",
        etykiety.concat(),
        segmenty.len()
    ));
    let mut argv = nice(program);
    argv.push(ffmpeg.to_owned());
    argv.extend(
        ["-hide_banner", "-loglevel", "error", "-y"]
            .into_iter()
            .map(str::to_owned),
    );
    argv.extend(wejscia);
    argv.push("-filter_complex".to_owned());
    argv.push(filtry.join(";"));
    argv.extend(
        [
            "-map",
            "[film]",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "26",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-threads",
            "2",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    argv.push(tekst_sciezki(cel));
    Ok((argv, razem))
}

/// Jedno wywołanie ffmpeg: każdy segment przycięty do części z pracą, przyspieszony do najwyżej `MAKS_UJECIE` s,
/// wpasowany w 1280×720 i sklejony (concat) bez przejść; h264 yuv420p, bez dźwięku.
pub(crate) fn polecenie_filmu(ffmpeg: &str, k: &Path, segmenty: &[Value], cel: &Path) -> Result<(Vec<String>, f64), Blad> {
    let mut znajdz = |nazwa: &str| program(nazwa);
    polecenie_filmu_z(ffmpeg, k, segmenty, cel, &mut znajdz)
}

fn stem_pathlib(nazwa: &str) -> &str {
    match nazwa.rfind('.') {
        Some(i) if i > 0 && nazwa[..i].chars().any(|c| c != '.') => &nazwa[..i],
        _ => nazwa,
    }
}

/// Film z udanych segmentów, każdy przyspieszony do `MAKS_UJECIE` s; błąd to brak udanych segmentów.
pub(crate) fn film_z_przerwaniem(
    k: &Path,
    wyjscie: Option<&Path>,
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let zamkniety = zatrzymaj_z_przerwaniem(k, false, zegar, przerwanie)?;
    let stan = wczytaj(k);
    let lista = segmenty(&stan)?;
    let mut udane: Vec<Value> = Vec::new();
    for s in lista {
        let mapa = jako_slownik(s, "get")?;
        if !matches!(mapa.get("status"), Some(Value::String(x)) if x == "ok") {
            continue;
        }
        let plik = sciezka_z_wartosci(klucz(s, "plik")?)?;
        let sciezka = zlacz(k, &plik);
        if !sciezka.is_file() {
            continue;
        }
        let meta = fs::metadata(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
        if meta.len() > 0 {
            udane.push(s.clone());
        }
    }
    if udane.is_empty() {
        return Err(blad_nagraj(
            "brak udanych segmentów: film nie powstał (nagrywaj tylko kroki, które działają)",
        ));
    }
    let mut znajdz = |nazwa: &str| program(nazwa);
    let ffmpeg =
        znajdz("ffmpeg").ok_or_else(|| blad_nagraj("brak ffmpeg w PATH (pełny ffmpeg floty z manifestu narzędzi)"))?;
    let zrodlo = match wyjscie {
        Some(w) => w.to_path_buf(),
        None => zlacz(k, Path::new(PLIK_FILMU)),
    };
    let cel = system::realpath(zrodlo.as_os_str()).map_err(|e| Blad::systemu(e, &zrodlo))?;
    if let Some(rodzic) = cel.parent() {
        fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
    }
    let nazwa_celu = nazwa_path(&cel);
    let tmp = z_nazwa(&cel, &format!("{}.tmp.mp4", stem_pathlib(&nazwa_celu)))?;
    let (argv, dlugosc) = polecenie_filmu_z(&ffmpeg, k, &udane, &tmp, &mut znajdz)?;
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(flagi_procesu(false));
    }
    let mut przerwanie_rdzen = || przerwanie().map_err(Blad::bez_sciezki);
    let mut sen = proces::spij::<Blad>;
    let wynik = match proces::wynik::<Blad>(
        &mut cmd,
        Duration::from_secs(900),
        false,
        None,
        &mut przerwanie_rdzen,
        &mut sen,
    ) {
        Ok(wynik) => wynik,
        Err(blad) => {
            let _ = usun_jesli_jest(&tmp);
            return Err(blad);
        }
    };
    let output = match wynik {
        Ok(Some(output)) => output,
        Ok(None) => {
            usun_jesli_jest(&tmp)?;
            return Err(blad_nagraj("ffmpeg nie skończył filmu w 15 min"));
        }
        Err(e) => {
            let _ = usun_jesli_jest(&tmp);
            let program = match argv.first() {
                Some(p) => Path::new(p.as_str()),
                None => Path::new("ffmpeg"),
            };
            return Err(Blad::systemu(e, program));
        }
    };
    let kod = proces::kod(output.status);
    if kod != 0 || !tmp.is_file() {
        usun_jesli_jest(&tmp)?;
        let tekst = String::from_utf8_lossy(&output.stderr);
        let blad = ostatnie_znaki(system::py_strip(&tekst), 300);
        return Err(blad_nagraj(format!("ffmpeg nie złożył filmu (kod {kod}): {blad}")));
    }
    if let Err(e) = przenosne::zamien(&tmp, &cel) {
        let _ = usun_jesli_jest(&tmp);
        return Err(Blad::systemu2(e, &tmp, &cel));
    }
    let mut pominiete = Vec::new();
    for s in lista {
        if !udane.iter().any(|u| u == s) {
            pominiete.push(krotko(s)?);
        }
    }
    let mut ujecia = Vec::new();
    for s in &udane {
        let mut ujecie = Map::new();
        ujecie.insert("nr".to_owned(), klucz(s, "nr")?.clone());
        ujecie.insert("opis".to_owned(), klucz(s, "opis")?.clone());
        ujecia.push(Value::Object(ujecie));
    }
    let zamkniety_segment = match zamkniety {
        Some(z) if prawdziwa(&z) => krotko(&z)?,
        _ => Value::Null,
    };
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("film".to_owned(), Value::String(tekst_sciezki(&cel)));
    wynik.insert("dlugosc_s".to_owned(), float_value(zaokraglij(dlugosc, 1)));
    wynik.insert("ujecia".to_owned(), Value::Array(ujecia));
    wynik.insert("pominiete".to_owned(), Value::Array(pominiete));
    wynik.insert("zamkniety_segment".to_owned(), zamkniety_segment);
    Ok(Value::Object(wynik))
}

/// Stan nagrania: nagrywany segment, udane, lista segmentów, film i limity.
pub(crate) fn stan_nagrania(k: &Path) -> Result<Value, Blad> {
    let mut zegar = ZegarSystemowy;
    stan_nagrania_z(k, &mut zegar)
}

pub(crate) fn stan_nagrania_z(k: &Path, zegar: &mut dyn Zegar) -> Result<Value, Blad> {
    let stan = odswiez_z(k, zegar)?;
    let s = nagrywany(&stan)?;
    let lista = segmenty(&stan)?;
    let mut udane = 0i64;
    let mut segmenty_krotkie = Vec::with_capacity(lista.len());
    for x in lista {
        let mapa = jako_slownik(x, "get")?;
        if matches!(mapa.get("status"), Some(Value::String(status)) if status == "ok") {
            udane += 1;
        }
        segmenty_krotkie.push(krotko(x)?);
    }
    let plik_filmu = zlacz(k, Path::new(PLIK_FILMU));
    let mut limity = Map::new();
    limity.insert("maks_segment_s".to_owned(), Value::from(MAKS_SEGMENT));
    limity.insert("cisza_s".to_owned(), Value::from(CISZA));
    limity.insert("maks_segmentow".to_owned(), Value::from(MAKS_SEGMENTOW));
    limity.insert("maks_ujecie_s".to_owned(), Value::from(MAKS_UJECIE));
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("katalog".to_owned(), Value::String(tekst_sciezki(k)));
    wynik.insert(
        "nagrywa".to_owned(),
        match s {
            Some(s) => klucz(&s, "nr")?.clone(),
            None => Value::Null,
        },
    );
    wynik.insert("udane".to_owned(), Value::from(udane));
    wynik.insert("segmenty".to_owned(), Value::Array(segmenty_krotkie));
    wynik.insert(
        "film".to_owned(),
        if plik_filmu.is_file() {
            Value::String(tekst_sciezki(&plik_filmu))
        } else {
            Value::Null
        },
    );
    wynik.insert("limity".to_owned(), Value::Object(limity));
    Ok(Value::Object(wynik))
}

/// Po wysłaniu filmu: usuwa robocze nagrania (i film z `--z-filmem`).
pub(crate) fn wyczysc(k: &Path, z_filmem: bool) -> Result<Value, Blad> {
    let mut zegar = ZegarSystemowy;
    wyczysc_z(k, z_filmem, &mut zegar)
}

pub(crate) fn wyczysc_z(k: &Path, z_filmem: bool, zegar: &mut dyn Zegar) -> Result<Value, Blad> {
    if nagrywany(&odswiez_z(k, zegar)?)?.is_some() {
        return Err(blad_nagraj("trwa nagrywanie: najpierw stop"));
    }
    let mut usuniete = 0i64;
    if k.is_dir() {
        let wpisy = fs::read_dir(k).map_err(|e| Blad::systemu(e, k))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| Blad::systemu(e, k))?;
            let p = wpis.path();
            if !p.is_file() {
                continue;
            }
            let nazwa_pliku = wpis.file_name().to_string_lossy().into_owned();
            let tmp_stanu = nazwa_pliku
                .strip_prefix('.')
                .is_some_and(|n| n.starts_with(PLIK_STANU) && n.ends_with(".tmp"));
            let pasuje = nazwa_pliku.starts_with("seg-")
                || nazwa_pliku.starts_with(PLIK_STANU)
                || tmp_stanu
                || nazwa_pliku == "straz.log"
                || (z_filmem && nazwa_pliku == PLIK_FILMU);
            if pasuje {
                fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
                usuniete += 1;
            }
        }
        let mut wpisy = fs::read_dir(k).map_err(|e| Blad::systemu(e, k))?;
        match wpisy.next() {
            None => {
                fs::remove_dir(k).map_err(|e| Blad::systemu(e, k))?;
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(Blad::systemu(e, k)),
        }
    }
    let film = zlacz(k, Path::new(PLIK_FILMU));
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("usuniete".to_owned(), Value::from(usuniete));
    wynik.insert("film_zostal".to_owned(), Value::Bool(film.is_file()));
    Ok(Value::Object(wynik))
}

fn usage_glowne(prog: &str) -> String {
    format!("usage: {prog} [-h] {{start,stop,film,stan,wyczysc}} ...")
}

fn usage_pod(prog: &str, polecenie: &str) -> String {
    match polecenie {
        "start" => format!("usage: {prog} start [-h] [--katalog KATALOG] opis"),
        "stop" => format!("usage: {prog} stop [-h] [--katalog KATALOG] [--nieudany]"),
        "film" => format!("usage: {prog} film [-h] [--katalog KATALOG] [--wyjscie WYJSCIE]"),
        "stan" => format!("usage: {prog} stan [-h] [--katalog KATALOG]"),
        "wyczysc" => format!("usage: {prog} wyczysc [-h] [--katalog KATALOG] [--z-filmem]"),
        "_pilnuj" => format!("usage: {prog} _pilnuj [-h] [--katalog KATALOG] --nr NR"),
        _ => usage_glowne(prog),
    }
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS_MODULU}\n{}",
        usage_glowne(prog),
        concat!(
            "positional arguments:\n",
            "  {start,stop,film,stan,wyczysc}\n",
            "    start               nagrywa jeden krok\n",
            "    stop                koniec kroku\n",
            "    film                film z udanych segmentów\n",
            "    stan                stan nagrania (JSON)\n",
            "    wyczysc             usuwa robocze nagrania\n\n",
            "options:\n",
            "  -h, --help            show this help message and exit\n",
        )
    )
}

fn pomoc_pod(prog: &str, polecenie: &str) -> String {
    let usage = usage_pod(prog, polecenie);
    match polecenie {
        "start" => format!(
            concat!(
                "{usage}\n\npositional arguments:\n",
                "  opis\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
            ),
            usage = usage
        ),
        "stop" => format!(
            concat!(
                "{usage}\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
                "  --nieudany         krok nie wyszedł: segment nie trafi do filmu\n",
            ),
            usage = usage
        ),
        "film" => format!(
            concat!(
                "{usage}\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
                "  --wyjscie WYJSCIE\n",
            ),
            usage = usage
        ),
        "stan" => format!(
            concat!(
                "{usage}\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
            ),
            usage = usage
        ),
        "wyczysc" => format!(
            concat!(
                "{usage}\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
                "  --z-filmem\n",
            ),
            usage = usage
        ),
        "_pilnuj" => format!(
            concat!(
                "{usage}\n\noptions:\n",
                "  -h, --help         show this help message and exit\n",
                "  --katalog KATALOG  katalog roboczy nagrania (domyślnie out/nagranie)\n",
                "  --nr NR\n",
            ),
            usage = usage
        ),
        _ => pomoc_glowna(prog),
    }
}

fn wynik_wyjscie(kod: i32, stdout: String, stderr: String, wyjscie: bool) -> WynikCli {
    WynikCli {
        kod,
        stdout,
        stderr,
        wyjscie,
    }
}

fn blad_glowny(prog: &str, komunikat: &str) -> WynikCli {
    wynik_wyjscie(
        2,
        String::new(),
        format!("{}\n{prog}: error: {komunikat}\n", usage_glowne(prog)),
        true,
    )
}

fn blad_pod(prog: &str, polecenie: &str, komunikat: &str) -> WynikCli {
    wynik_wyjscie(
        2,
        String::new(),
        format!(
            "{}\n{prog} {polecenie}: error: {komunikat}\n",
            usage_pod(prog, polecenie)
        ),
        true,
    )
}

fn dopasuj_dluga<'a>(token: &str, opcje: &[(&'a str, bool)]) -> Result<Option<(&'a str, Option<String>)>, String> {
    let (nazwa, wartosc) = match token.split_once('=') {
        Some((n, w)) => (n, Some(w.to_owned())),
        None => (token, None),
    };
    if let Some(para) = opcje.iter().find(|para| para.0 == nazwa) {
        return Ok(Some((para.0, wartosc)));
    }
    let pasujace: Vec<&'a str> = opcje
        .iter()
        .filter(|para| para.0.starts_with(nazwa))
        .map(|para| para.0)
        .collect();
    match pasujace.as_slice() {
        [jedna] => Ok(Some((*jedna, wartosc))),
        [] => Ok(None),
        wiele => Err(format!("ambiguous option: {nazwa} could match {}", wiele.join(", "))),
    }
}

struct Polecenie {
    nazwa: &'static str,
    katalog: PathBuf,
    opis: Option<String>,
    nieudany: bool,
    wyjscie: Option<PathBuf>,
    z_filmem: bool,
    nr: Option<i64>,
}

fn parsuj_cli(argv: &[String], prog: &str) -> Result<Polecenie, WynikCli> {
    let mut nieznane_glowne = Vec::new();
    let mut indeks = 0;
    let mut podkomenda: Option<&'static str> = None;
    while indeks < argv.len() {
        let token = &argv[indeks];
        if token == "-h" || token == "--help" {
            return Err(wynik_wyjscie(0, pomoc_glowna(prog), String::new(), true));
        }
        if token == "--" {
            indeks += 1;
            continue;
        }
        if token.starts_with('-') && token != "-" {
            nieznane_glowne.push(token.clone());
            indeks += 1;
            continue;
        }
        podkomenda = match token.as_str() {
            "start" => Some("start"),
            "stop" => Some("stop"),
            "film" => Some("film"),
            "stan" => Some("stan"),
            "wyczysc" => Some("wyczysc"),
            "_pilnuj" => Some("_pilnuj"),
            inne => {
                return Err(blad_glowny(
                    prog,
                    &format!(
                        "argument {{start,stop,film,stan,wyczysc}}: invalid choice: {} \
                         (choose from 'start', 'stop', 'film', 'stan', 'wyczysc', '_pilnuj')",
                        system::repr_napisu(inne)
                    ),
                ));
            }
        };
        indeks += 1;
        break;
    }
    let Some(nazwa) = podkomenda else {
        return Err(blad_glowny(
            prog,
            "the following arguments are required: {start,stop,film,stan,wyczysc}",
        ));
    };
    let opcje: Vec<(&str, bool)> = match nazwa {
        "start" => vec![("--help", false), ("--katalog", true)],
        "stop" => vec![("--help", false), ("--katalog", true), ("--nieudany", false)],
        "film" => vec![("--help", false), ("--katalog", true), ("--wyjscie", true)],
        "stan" => vec![("--help", false), ("--katalog", true)],
        "wyczysc" => vec![("--help", false), ("--katalog", true), ("--z-filmem", false)],
        "_pilnuj" => vec![("--help", false), ("--katalog", true), ("--nr", true)],
        _ => Vec::new(),
    };
    let mut katalog = system::pathlib(Path::new("out").join("nagranie").as_os_str());
    let mut opis = None;
    let mut nieudany = false;
    let mut wyjscie = None;
    let mut z_filmem = false;
    let mut nr = None;
    let mut nieznane = nieznane_glowne;
    let mut koniec_opcji = false;
    while indeks < argv.len() {
        let token = argv[indeks].clone();
        indeks += 1;
        if !koniec_opcji && token == "--" {
            koniec_opcji = true;
            continue;
        }
        if !koniec_opcji && token.starts_with('-') && token != "-" {
            if token == "-h" {
                return Err(wynik_wyjscie(0, pomoc_pod(prog, nazwa), String::new(), true));
            }
            if !token.starts_with("--") {
                nieznane.push(token);
                continue;
            }
            let dopasowanie = match dopasuj_dluga(&token, &opcje) {
                Ok(d) => d,
                Err(komunikat) => return Err(blad_pod(prog, nazwa, &komunikat)),
            };
            let Some((opcja, inline)) = dopasowanie else {
                nieznane.push(token);
                continue;
            };
            if opcja == "--help" {
                return Err(wynik_wyjscie(0, pomoc_pod(prog, nazwa), String::new(), true));
            }
            let wymaga = opcje.iter().find(|(n, _)| *n == opcja).is_some_and(|(_, w)| *w);
            if !wymaga {
                if inline.is_some() {
                    return Err(blad_pod(
                        prog,
                        nazwa,
                        &format!(
                            "argument {opcja}: ignored explicit argument {}",
                            system::repr_napisu(inline.as_deref().unwrap_or(""))
                        ),
                    ));
                }
                match opcja {
                    "--nieudany" => nieudany = true,
                    "--z-filmem" => z_filmem = true,
                    _ => {}
                }
                continue;
            }
            let wartosc = match inline {
                Some(w) => w,
                None => {
                    let nast = argv.get(indeks).cloned();
                    let ok_nast = match nast.as_deref() {
                        None => false,
                        Some("-") => true,
                        Some(n) if !n.starts_with('-') => true,
                        Some(n) if opcja == "--nr" => parsuj::<i64>(n).is_some(),
                        Some(_) => false,
                    };
                    if !ok_nast {
                        return Err(blad_pod(
                            prog,
                            nazwa,
                            &format!("argument {opcja}: expected one argument"),
                        ));
                    }
                    indeks += 1;
                    nast.unwrap_or_default()
                }
            };
            match opcja {
                "--katalog" => katalog = system::pathlib(OsStr::new(&wartosc)),
                "--wyjscie" => wyjscie = Some(system::pathlib(OsStr::new(&wartosc))),
                "--nr" => match parsuj::<i64>(&wartosc) {
                    Some(w) => nr = Some(w),
                    None => {
                        return Err(blad_pod(
                            prog,
                            nazwa,
                            &format!("argument --nr: invalid int value: {}", system::repr_napisu(&wartosc)),
                        ));
                    }
                },
                _ => {}
            }
            continue;
        }
        if nazwa == "start" && opis.is_none() {
            opis = Some(token);
        } else {
            nieznane.push(token);
        }
    }
    if nazwa == "start" && opis.is_none() {
        return Err(blad_pod(prog, nazwa, "the following arguments are required: opis"));
    }
    if nazwa == "_pilnuj" && nr.is_none() {
        return Err(blad_pod(prog, nazwa, "the following arguments are required: --nr"));
    }
    if !nieznane.is_empty() {
        return Err(blad_glowny(
            prog,
            &format!("unrecognized arguments: {}", nieznane.join(" ")),
        ));
    }
    Ok(Polecenie {
        nazwa,
        katalog,
        opis,
        nieudany,
        wyjscie,
        z_filmem,
        nr,
    })
}

fn json_blad(tekst: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("ok".to_owned(), Value::Bool(false));
    mapa.insert("blad".to_owned(), Value::String(tekst.to_owned()));
    Value::Object(mapa)
}

/// Polecenie CLI bez wypisywania: zwraca kod i teksty dla `stdout`/`stderr` oraz czy argparse kończy procesem.
pub fn main_z_przerwaniem(
    argv: &[String],
    prog: &str,
    straznik: &[&Path],
    zegar: &mut dyn Zegar,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, Blad> {
    let polecenie = match parsuj_cli(argv, prog) {
        Ok(p) => p,
        Err(wynik) => return Ok(wynik),
    };
    let katalog = system::rozwin_dom(polecenie.katalog.as_os_str())?;
    let katalog = system::realpath(katalog.as_os_str()).map_err(|e| Blad::systemu(e, &katalog))?;
    let wynik = match polecenie.nazwa {
        "start" => start_z_przerwaniem(
            &katalog,
            polecenie.opis.as_deref().unwrap_or(""),
            straznik,
            zegar,
            przerwanie,
        )
        .map(Some),
        "stop" => stop_z_przerwaniem(&katalog, polecenie.nieudany, zegar, przerwanie).map(Some),
        "film" => film_z_przerwaniem(&katalog, polecenie.wyjscie.as_deref(), zegar, przerwanie).map(Some),
        "stan" => stan_nagrania_z(&katalog, zegar).map(Some),
        "wyczysc" => wyczysc_z(&katalog, polecenie.z_filmem, zegar).map(Some),
        "_pilnuj" => pilnuj_z_przerwaniem(&katalog, polecenie.nr.unwrap_or(0), zegar, przerwanie).map(|_| None),
        _ => Ok(None),
    };
    match wynik {
        Ok(Some(wynik)) => Ok(wynik_wyjscie(
            0,
            format!("{}\n", dumps(&wynik, false, false, None)),
            String::new(),
            false,
        )),
        Ok(None) => Ok(wynik_wyjscie(0, String::new(), String::new(), false)),
        Err(e) if jest_blad_nagraj(&e) => Ok(wynik_wyjscie(
            1,
            format!("{}\n", dumps(&json_blad(&e.to_string()), false, false, None)),
            String::new(),
            false,
        )),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    use jarvo_fundament::testowe::Katalog;

    type Reakcja = Box<dyn FnMut(&mut f64)>;

    struct ZegarTestowy {
        t: f64,
        przy_spaniu: Vec<Reakcja>,
    }

    impl ZegarTestowy {
        fn nowy(t: f64) -> Self {
            ZegarTestowy {
                t,
                przy_spaniu: Vec::new(),
            }
        }
    }

    impl Zegar for ZegarTestowy {
        fn teraz(&mut self) -> f64 {
            self.t
        }

        fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            przerwanie().map_err(Blad::bez_sciezki)?;
            self.t += sekundy;
            let t = &mut self.t;
            for f in &mut self.przy_spaniu {
                f(t);
            }
            Ok(())
        }
    }

    struct AtrapaProcesu {
        pid: u32,
        kod: Option<i32>,
        wejscie: Vec<u8>,
    }

    impl AtrapaProcesu {
        fn nowy(kod: Option<i32>) -> Self {
            AtrapaProcesu {
                pid: 4242,
                kod,
                wejscie: Vec::new(),
            }
        }
    }

    impl ProcesFfmpeg for AtrapaProcesu {
        fn pid(&self) -> u32 {
            self.pid
        }

        fn poll(&mut self) -> Result<Option<i32>, Blad> {
            Ok(self.kod)
        }

        fn zamknij(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
            przerwanie().map_err(Blad::bez_sciezki)?;
            if self.kod.is_none() {
                self.wejscie.extend_from_slice(b"q");
                self.kod = Some(0);
            }
            Ok(())
        }
    }

    fn segment_do_stanu(k: &Path, nr: i64, plik: &str, start_ts: f64) -> Value {
        let mut seg = Map::new();
        seg.insert("nr".to_owned(), Value::from(nr));
        seg.insert("opis".to_owned(), Value::String("Krok".to_owned()));
        seg.insert("plik".to_owned(), Value::String(plik.to_owned()));
        seg.insert("status".to_owned(), Value::String("nagrywa".to_owned()));
        seg.insert("start_ts".to_owned(), float_value(start_ts));
        seg.insert(
            "dziennik".to_owned(),
            Value::String(tekst_sciezki(&zlacz(k, Path::new("dziennik.jsonl")))),
        );
        seg.insert(
            "pauza".to_owned(),
            Value::String(tekst_sciezki(&zlacz(k, Path::new("pauza")))),
        );
        seg.insert("dziennik_od".to_owned(), Value::from(0));
        let mut stan = Map::new();
        stan.insert("segmenty".to_owned(), Value::Array(vec![Value::Object(seg)]));
        Value::Object(stan)
    }

    #[test]
    fn wczytaj_i_zapisz_zachowuja_format_i_kolejnosc() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        let stan = segment_do_stanu(&k, 1, "seg-01.mkv", 100.0);
        zapisz(&k, &stan).unwrap();
        let tekst = fs::read_to_string(k.join(PLIK_STANU)).unwrap().replace("\r\n", "\n");
        assert!(tekst.ends_with("}\n"));
        assert!(tekst.contains("\n \"segmenty\": [\n  {"));
        assert_eq!(wczytaj(&k), stan);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let wzor = k.join("wzor.txt");
            fs::write(&wzor, b"x").unwrap();
            let oczekiwany = fs::metadata(&wzor).unwrap().permissions().mode() & 0o777;
            let zapisany = fs::metadata(k.join(PLIK_STANU)).unwrap().permissions().mode() & 0o777;
            assert_eq!(zapisany, oczekiwany);
        }
        fs::write(k.join(PLIK_STANU), "{zły json").unwrap();
        assert_eq!(wczytaj(&k), stan_pusty());
        fs::write(k.join(PLIK_STANU), r#"{"segmenty": "nie lista"}"#).unwrap();
        assert_eq!(wczytaj(&k), stan_pusty());
        fs::write(k.join(PLIK_STANU), b"\xef\xbb\xbf{\"segmenty\": []}").unwrap();
        assert_eq!(wczytaj(&k), stan_pusty());
        fs::remove_file(k.join(PLIK_STANU)).unwrap();
        fs::create_dir(k.join(PLIK_STANU)).unwrap();
        assert!(zapisz(&k, &stan).is_err());
        let zostal_tmp = fs::read_dir(&k)
            .unwrap()
            .filter_map(Result::ok)
            .any(|w| w.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!zostal_tmp);
        fs::remove_dir(k.join(PLIK_STANU)).unwrap();
        fs::write(k.join(".stan.json.reszta.tmp"), b"x").unwrap();
        let mut zegar = ZegarTestowy::nowy(100.0);
        wyczysc_z(&k, false, &mut zegar).unwrap();
        assert!(!k.join(".stan.json.reszta.tmp").exists());
    }

    #[test]
    fn zakoncz_segment_ok_zostawia_plik_a_nieudany_kasuje() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        fs::create_dir_all(&k).unwrap();
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        let plik = k.join("seg-01.mkv");
        fs::write(&plik, b"x").unwrap();
        fs::write(k.join("seg-01.straz"), "{}").unwrap();
        fs::write(k.join("seg-01.stop"), "{}").unwrap();
        let mut zegar = ZegarTestowy::nowy(102.5);
        let s = zakoncz_segment_z(&k, 1, "ok", "stop", None, 0, &mut zegar).unwrap();
        assert_eq!(s["dlugosc_s"], float_value(2.5));
        assert_eq!(s["uzyteczne_s"], float_value(2.5));
        assert!(plik.exists());
        assert!(!k.join("seg-01.straz").exists() && !k.join("seg-01.stop").exists());
        let s = zakoncz_segment_z(&k, 1, "nieudany", "stop --nieudany", None, 2, &mut zegar).unwrap();
        assert_eq!(s["status"], "nieudany");
        assert_eq!(s["kroki_komputera"], Value::from(2));
        assert!(!plik.exists());
        let blad = zakoncz_segment_z(&k, 9, "ok", "stop", None, 0, &mut zegar).unwrap_err();
        assert_eq!(blad.to_string(), "nie ma segmentu 9");
    }

    #[test]
    fn cisza_po_krokach_liczy_uzyteczny_czas_z_zapasem() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        let mut zegar = ZegarTestowy::nowy(125.0);
        let s = zakoncz_segment_z(&k, 1, "ok", "cisza 20 s po ostatnim kroku", Some(120.0), 3, &mut zegar).unwrap();
        assert_eq!(s["dlugosc_s"], float_value(25.0));
        assert_eq!(s["uzyteczne_s"], float_value(23.0));
        let mut zegar = ZegarTestowy::nowy(103.5);
        let s = zakoncz_segment_z(&k, 1, "ok", "cisza", Some(100.0), 1, &mut zegar).unwrap();
        assert_eq!(s["uzyteczne_s"], float_value(3.0));
    }

    #[test]
    fn odswiez_konczy_martwego_straznika() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        let mut zegar = ZegarTestowy::nowy(110.0);
        let stan = odswiez_z(&k, &mut zegar).unwrap();
        assert_eq!(stan["segmenty"][0]["status"], "nagrywa");
        let mut zegar = ZegarTestowy::nowy(110.1);
        let stan = odswiez_z(&k, &mut zegar).unwrap();
        assert_eq!(stan["segmenty"][0]["status"], "nieudany");
        assert_eq!(stan["segmenty"][0]["powod"], "nadzór nagrania nie odpowiada");
    }

    #[test]
    fn czytaj_dziennik_czyta_pelne_wiersze_i_rotacje() {
        let kat = Katalog::nowy();
        let dziennik = kat.sciezka().join("dziennik.jsonl");
        let zawartosc = "{\"decyzja\": \"tak\"}\nzly\n[1]\n{\"decyzja\": \"odmowa\"}\n{\"niepełny\": true}";
        fs::write(&dziennik, zawartosc).unwrap();
        let (wpisy, od) = czytaj_dziennik(&dziennik, 0).unwrap();
        assert_eq!(wpisy.len(), 2);
        assert_eq!(wpisy[0]["decyzja"], "tak");
        assert_eq!(wpisy[1]["decyzja"], "odmowa");
        assert_eq!(od, zawartosc.rfind('\n').unwrap() as i64 + 1);
        let nowa = "{\"decyzja\": \"pauza\"}\n";
        fs::write(&dziennik, nowa).unwrap();
        let (wpisy, od) = czytaj_dziennik(&dziennik, 100).unwrap();
        assert_eq!(wpisy.len(), 1);
        assert_eq!(od, nowa.len() as i64);
        assert_eq!(czytaj_dziennik(&dziennik, 0).unwrap().0.len(), 1);
    }

    #[test]
    fn pilnuj_konczy_na_odmowie_i_ciszy_a_przerwanie_nie_konczy_segmentu() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        fs::create_dir_all(&k).unwrap();
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        fs::write(k.join("seg-01.mkv"), b"x").unwrap();
        let dziennik = k.join("dziennik.jsonl");
        let mut zegar = ZegarTestowy::nowy(100.0);
        let wpis = dziennik.clone();
        zegar.przy_spaniu.push(Box::new(move |_| {
            let wpisy = concat!(
                "{\"narzedzie\": \"click\", \"decyzja\": \"tak\"}\n",
                "{\"narzedzie\": \"click\", \"decyzja\": \"odmowa\", \"zasada\": \"weryfikacja\"}\n",
            );
            fs::write(&wpis, wpisy).unwrap();
        }));
        let s = segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)["segmenty"][0].clone();
        let mut p = AtrapaProcesu::nowy(None);
        let mut log = Vec::new();
        let mut brak = || -> io::Result<()> { Ok(()) };
        let (status, powod, kroki, _) = pilnuj_z_procesem(&k, 1, &s, &mut p, &mut log, &mut zegar, &mut brak).unwrap();
        assert_eq!(status, "nieudany");
        assert_eq!(powod, "Komputer: odmowa (weryfikacja)");
        assert_eq!(kroki, 1);
        assert_eq!(p.wejscie, b"q");
        zakoncz_segment_z(&k, 1, &status, &powod, None, kroki, &mut zegar).unwrap();
        assert!(!k.join("seg-01.mkv").exists());

        fs::write(&dziennik, "").unwrap();
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        let mut zegar = ZegarTestowy::nowy(100.0);
        let mut p = AtrapaProcesu::nowy(None);
        let mut licznik = 0;
        let mut przerwanie = || -> io::Result<()> {
            licznik += 1;
            if licznik > 1 {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            Ok(())
        };
        let blad = pilnuj_z_procesem(&k, 1, &s, &mut p, &mut log, &mut zegar, &mut przerwanie).unwrap_err();
        assert!(jest_przerwaniem(&blad));
        assert_eq!(wczytaj(&k)["segmenty"][0]["status"], "nagrywa");
    }

    #[test]
    fn pilnuj_konczy_cisze_po_kroku_udanie() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        fs::write(k.join("seg-01.mkv"), b"x").unwrap();
        let dziennik = k.join("dziennik.jsonl");
        let mut zegar = ZegarTestowy::nowy(100.0);
        let wpis = dziennik.clone();
        let mut napisane = false;
        zegar.przy_spaniu.push(Box::new(move |t| {
            if !napisane && *t >= 101.5 {
                fs::write(&wpis, "{\"narzedzie\": \"click\", \"decyzja\": \"tak\"}\n").unwrap();
                napisane = true;
            }
        }));
        let s = segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)["segmenty"][0].clone();
        let mut p = AtrapaProcesu::nowy(None);
        let mut log = Vec::new();
        let mut brak = || -> io::Result<()> { Ok(()) };
        let (status, powod, kroki, ostatni_krok) =
            pilnuj_z_procesem(&k, 1, &s, &mut p, &mut log, &mut zegar, &mut brak).unwrap();
        assert_eq!(status, "ok");
        assert!(powod.starts_with("cisza"));
        assert_eq!(kroki, 1);
        assert_eq!(ostatni_krok, Some(101.5));
        assert_eq!(p.wejscie, b"q");
        let wynik = zakoncz_segment_z(&k, 1, &status, &powod, ostatni_krok, kroki, &mut zegar).unwrap();
        assert_eq!(wynik["status"], "ok");
        assert_eq!(wynik["uzyteczne_s"], float_value(1.5 + ZAPAS_PO_KROKU as f64));
        assert!(k.join("seg-01.mkv").exists());
    }

    #[test]
    fn zatrzymaj_przerywa_czekanie_na_stop() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        zapisz(&k, &segment_do_stanu(&k, 1, "seg-01.mkv", 100.0)).unwrap();
        let mut zegar = ZegarTestowy::nowy(100.0);
        let mut licznik = 0;
        let mut przerwanie = || -> io::Result<()> {
            licznik += 1;
            if licznik > 0 {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            Ok(())
        };
        let blad = zatrzymaj_z_przerwaniem(&k, false, &mut zegar, &mut przerwanie).unwrap_err();
        assert!(jest_przerwaniem(&blad));
        assert!(k.join("seg-01.stop").exists());
        assert_eq!(wczytaj(&k)["segmenty"][0]["status"], "nagrywa");
    }

    #[test]
    fn wejscie_ekranu_waliduje_okno_i_display() {
        let brak_okna = Value::Object(Map::new());
        let blad = wejscie_ekranu(&brak_okna, None).unwrap_err();
        assert!(blad.to_string().contains("nie ma okna"));
        let mut ust = Map::new();
        ust.insert("okno".to_owned(), Value::Bool(true));
        if !WINDOWS && !MACOS {
            let mut env = Map::new();
            env.insert("DISPLAY".to_owned(), Value::String(":9".to_owned()));
            let (wejscie, dodatkowe) = wejscie_ekranu(&Value::Object(ust.clone()), Some(&Value::Object(env))).unwrap();
            assert_eq!(wejscie[wejscie.len() - 1], ":9");
            assert_eq!(dodatkowe["DISPLAY"], ":9");
            ust.insert(
                "ekran".to_owned(),
                Value::Object(Map::from_iter([
                    ("DISPLAY".to_owned(), Value::String(":7".to_owned())),
                    ("XAUTHORITY".to_owned(), Value::String("/tmp/xauth".to_owned())),
                ])),
            );
            let (wejscie, dodatkowe) = wejscie_ekranu(&Value::Object(ust), Some(&Value::Object(Map::new()))).unwrap();
            assert_eq!(wejscie[wejscie.len() - 1], ":7");
            assert_eq!(dodatkowe["XAUTHORITY"], "/tmp/xauth");
            let mut bez_display = Map::new();
            bez_display.insert("okno".to_owned(), Value::Bool(true));
            let blad = wejscie_ekranu(&Value::Object(bez_display), Some(&Value::Object(Map::new()))).unwrap_err();
            assert!(blad.to_string().contains("DISPLAY"));
        }
    }

    #[test]
    fn polecenia_ffmpeg_maja_limity_i_przyspieszenie() {
        let wejscie = vec!["-f".to_owned(), "x11grab".to_owned(), "-i".to_owned(), ":7".to_owned()];
        let argv = polecenie_ffmpeg("/opt/ffmpeg", &wejscie, Path::new("/tmp/seg-01.mkv"));
        let i = argv.iter().position(|x| x == "-i").unwrap();
        let t = argv.iter().position(|x| x == "-t").unwrap();
        assert!(t > i);
        assert_eq!(argv[t + 1], MAKS_SEGMENT.to_string());
        assert_eq!(argv[argv.iter().position(|x| x == "-threads").unwrap() + 1], "2");
        let mut s1 = Map::new();
        s1.insert("plik".to_owned(), Value::String("seg-01.mkv".to_owned()));
        s1.insert("dlugosc_s".to_owned(), float_value(30.0));
        s1.insert("uzyteczne_s".to_owned(), float_value(0.0));
        let mut s2 = Map::new();
        s2.insert("plik".to_owned(), Value::String("seg-02.mkv".to_owned()));
        s2.insert("uzyteczne_s".to_owned(), float_value(2.0));
        let segmenty = vec![Value::Object(s1), Value::Object(s2)];
        let (argv, dlugosc) =
            polecenie_filmu("/opt/ffmpeg", Path::new("/k"), &segmenty, Path::new("/k/film.mp4")).unwrap();
        let graf = &argv[argv.iter().position(|x| x == "-filter_complex").unwrap() + 1];
        assert!(graf.contains("trim=duration=30.00"));
        assert!(graf.contains("setpts=(PTS-STARTPTS)/6.000"));
        assert!(graf.contains("trim=duration=2.00"));
        assert!(graf.contains("concat=n=2:v=1:a=0"));
        assert!((dlugosc - 7.0).abs() < 0.001);
        assert_eq!(iso_z_epoch(0.0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_z_epoch(1_700_000_000.0), "2023-11-14T22:13:20+00:00");
        assert_eq!(iso_z_epoch(-1.0), "1969-12-31T23:59:59+00:00");
    }

    #[test]
    fn film_bez_udanych_segmentow_to_blad() {
        let kat = Katalog::nowy();
        let k = kat.sciezka().join("nagranie");
        zapisz(&k, &stan_pusty()).unwrap();
        let mut zegar = ZegarTestowy::nowy(100.0);
        let mut brak = || -> io::Result<()> { Ok(()) };
        let blad = film_z_przerwaniem(&k, None, &mut zegar, &mut brak).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "brak udanych segmentów: film nie powstał (nagrywaj tylko kroki, które działają)"
        );
    }

    #[test]
    fn main_ma_pomoc_i_bledy_cli() {
        let kat = Katalog::nowy();
        let katalog = kat.sciezka().join("nagranie");
        let mut zegar = ZegarTestowy::nowy(100.0);
        let mut brak = || -> io::Result<()> { Ok(()) };
        let python = Path::new("/usr/bin/python3");
        let skrypt = Path::new("/x/nagraj.py");
        let pomoc = main_z_przerwaniem(
            &["--help".to_owned()],
            "jarvo skrypt nagraj",
            &[python, skrypt],
            &mut zegar,
            &mut brak,
        )
        .unwrap();
        assert_eq!(pomoc.kod, 0);
        assert!(pomoc.wyjscie);
        assert!(
            pomoc
                .stdout
                .starts_with("usage: jarvo skrypt nagraj [-h] {start,stop,film,stan,wyczysc} ...\n\n")
        );
        assert!(
            pomoc
                .stdout
                .ends_with("  -h, --help            show this help message and exit\n")
        );
        let blad = main_z_przerwaniem(
            &["x".to_owned()],
            "jarvo skrypt nagraj",
            &[python, skrypt],
            &mut zegar,
            &mut brak,
        )
        .unwrap();
        assert_eq!(blad.kod, 2);
        assert!(blad.stderr.contains("invalid choice: 'x'"));
        let stan = main_z_przerwaniem(
            &["stan".to_owned(), "--katalog".to_owned(), tekst_sciezki(&katalog)],
            "jarvo skrypt nagraj",
            &[python, skrypt],
            &mut zegar,
            &mut brak,
        )
        .unwrap();
        assert_eq!(stan.kod, 0);
        assert!(!stan.wyjscie);
        let json: Value = jarvo_fundament::json::loads(stan.stdout.trim()).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["nagrywa"], Value::Null);
    }
}
