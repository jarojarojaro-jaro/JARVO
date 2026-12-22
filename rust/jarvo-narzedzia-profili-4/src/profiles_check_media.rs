//! Kontrola plików mediów względem specyfikacji platform (ffprobe; bez dodatkowych bibliotek).
//!
//! Logika modułu `profiles/jarvo-studio/scripts/check_media.py` bez Pythona: wymiary, długość, kodek i waga
//! plików mediów przez ffprobe względem tabeli SPECS. Wiązanie: `rust/jarvo-py/src/profiles_check_media.rs`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, prawdziwa, repr_float, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system;

/// Opis modułu z `profiles/jarvo-studio/scripts/check_media.py` (treść pomocy CLI).
pub const OPIS_MODULU: &str = "\
Kontrola plików mediów względem specyfikacji platform (ffprobe; bez dodatkowych bibliotek).

    python3 check_media.py <plik|katalog> [--spec ig-post] [--auto] [--max-mb 8] [--json]

--spec   sprawdza wszystkie pliki względem jednego klucza z tabeli SPECS
--auto   dobiera spec po wymiarach pliku (i ostrzega, gdy żaden nie pasuje)
Kod wyjścia 1, gdy jest błąd (zły wymiar, za długie wideo, plik nieczytelny).
Tabela jest zsynchronizowana z skills/studio/formaty-platform/references/specs.md.
";

/// Tabela specyfikacji platform: klucz, szerokość, wysokość, limit sekund wideo (None bez limitu).
pub const SPECS: [(&str, i64, i64, Option<i64>); 14] = [
    ("ig-post", 1080, 1350, None),
    ("ig-square", 1080, 1080, None),
    ("ig-story", 1080, 1920, Some(60)),
    ("ig-reel", 1080, 1920, Some(180)),
    ("tiktok", 1080, 1920, Some(600)),
    ("yt-short", 1080, 1920, Some(180)),
    ("yt-thumb", 1280, 720, None),
    ("yt-video", 1920, 1080, None),
    ("li-post", 1200, 627, None),
    ("li-video", 1080, 1350, Some(600)),
    ("x-post", 1600, 900, None),
    ("fb-post", 1080, 1350, None),
    ("og", 1200, 630, None),
    ("email-hero", 1200, 600, None),
];

/// Rozszerzenia plików mediów sprawdzanych w katalogu.
pub const MEDIA_EXT: [&str; 9] = [
    ".png", ".jpg", ".jpeg", ".webp", ".avif", ".gif", ".mp4", ".mov", ".webm",
];

/// Klucze SPECS posortowane alfabetycznie (choices w argparse).
const SPECS_POSORTOWANE: [&str; 14] = [
    "email-hero",
    "fb-post",
    "ig-post",
    "ig-reel",
    "ig-square",
    "ig-story",
    "li-post",
    "li-video",
    "og",
    "tiktok",
    "x-post",
    "yt-short",
    "yt-thumb",
    "yt-video",
];

/// Błąd operacji na mediach: błąd ffprobe (`RuntimeError`), błąd rdzenia, przerwanie sygnałem albo błąd
/// wywołania zwrotnego Pythona (wiązanie podnosi zapamiętany wyjątek).
#[derive(Debug)]
pub enum BladMediow {
    /// `RuntimeError` z komunikatem (np. niezerowy kod ffprobe albo wyjątek podmienionego `probe`).
    Runtime(String),
    /// Błąd rdzenia (`OSError`, `JSONDecodeError`, `ValueError`, `KeyError`, `TypeError`).
    Rdzen(Blad),
    /// Przerwanie sygnałem Pythona (`KeyboardInterrupt`).
    Przerwanie(io::Error),
    /// Błąd wywołania zwrotnego Pythona; wiązanie podnosi zapamiętany wyjątek.
    Python,
}

impl From<Blad> for BladMediow {
    fn from(blad: Blad) -> Self {
        BladMediow::Rdzen(blad)
    }
}

impl fmt::Display for BladMediow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladMediow::Runtime(tekst) => f.write_str(tekst),
            BladMediow::Rdzen(blad) => write!(f, "{blad}"),
            BladMediow::Przerwanie(blad) => write!(f, "{blad}"),
            BladMediow::Python => Ok(()),
        }
    }
}

impl std::error::Error for BladMediow {}

impl BladMediow {
    /// Czy błąd przerywa wywołanie zamiast trafić do listy „nieczytelny plik”.
    fn przerywa(&self) -> bool {
        matches!(self, BladMediow::Przerwanie(_) | BladMediow::Python)
    }
}

/// Wynik `main`: wydruk z kodem wyjścia, pomoc CLI albo błąd argumentów (jak `SystemExit` w argparse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    /// Tekst na stdout i kod wyjścia 0 albo 1.
    Wynik { tekst: String, kod: i32 },
    /// Pomoc na stdout i `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argumentów na stderr i `SystemExit(2)`.
    BladArgumentow(String),
}

/// Rozszerzenie ścieżki małymi literami, jak `Path.suffix.lower()` (prowadzące kropki należą do nazwy).
fn sufiks_maly(path: &Path) -> String {
    let nazwa = system::nazwa(path).to_string_lossy();
    let nazwa = nazwa.trim_start_matches('.');
    match nazwa.rfind('.') {
        Some(i) => nazwa[i..].to_lowercase(),
        None => String::new(),
    }
}

/// Czy wartość z `info` jest równa liczbie całkowitej (Python: `1080 == 1080.0`, `True == 1`).
fn wartosc_rownawie_int(v: &Value, n: i64) -> bool {
    match v {
        Value::Bool(b) => (*b as i64) == n,
        Value::Number(liczba) => {
            liczba.as_i64() == Some(n)
                || liczba.as_u64().is_some_and(|u| u == n as u64)
                || liczba.as_f64() == Some(n as f64)
        }
        _ => false,
    }
}

/// Liczba z wartości JSON do porównania (Python `>`); inne typy dają `TypeError`.
fn wartosc_liczba(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(liczba) => liczba
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba poza zakresem float")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'>' not supported between instances of '{}' and 'int'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn pole(info: &Map<String, Value>, nazwa: &str) -> Result<Value, Blad> {
    info.get(nazwa)
        .cloned()
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa))
}

/// `SPECS[s]` dla pary (szerokość, wysokość) albo `None` dla nieznanego klucza.
fn specyfikacja(nazwa: &str) -> Option<(i64, i64, Option<i64>)> {
    SPECS
        .iter()
        .find(|(klucz, _, _, _)| *klucz == nazwa)
        .map(|(_, szer, wys, max_s)| (*szer, *wys, *max_s))
}

/// Klucze SPECS pasujące do wymiarów (kolejność tabeli SPECS).
pub fn match_spec(w: i64, h: i64) -> Vec<&'static str> {
    SPECS
        .iter()
        .filter(|(_, szer, wys, _)| *szer == w && *wys == h)
        .map(|(klucz, _, _, _)| *klucz)
        .collect()
}

/// Klucze SPECS pasujące do wartości `width` i `height` z `info` (Python porównuje krotki).
fn dopasuj_spec(w: &Value, h: &Value) -> Vec<&'static str> {
    SPECS
        .iter()
        .filter(|(_, szer, wys, _)| wartosc_rownawie_int(w, *szer) && wartosc_rownawie_int(h, *wys))
        .map(|(klucz, _, _, _)| *klucz)
        .collect()
}

fn push_komunikat(out: &mut Map<String, Value>, klucz: &str, tekst: String) -> Result<(), Blad> {
    match out.get_mut(klucz) {
        Some(Value::Array(lista)) => {
            lista.push(Value::String(tekst));
            Ok(())
        }
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'append'", typ_pythona(inne)),
        )),
        None => Err(Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
    }
}

fn poczatkowy(path: &Path) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("file".to_owned(), Value::String(tekst_sciezki(path)));
    out.insert("errors".to_owned(), Value::Array(Vec::new()));
    out.insert("warnings".to_owned(), Value::Array(Vec::new()));
    out
}

/// Uzupełnia wynik `check_file` na podstawie słownika `info` z `probe`.
fn uzupelnij(
    out: &mut Map<String, Value>,
    info: &Map<String, Value>,
    spec: Option<&str>,
    auto: bool,
    max_mb: f64,
    max_mb_tekst: &str,
) -> Result<(), Blad> {
    let specs: Vec<String> = match spec.filter(|s| !s.is_empty()) {
        Some(s) => vec![s.to_owned()],
        None if auto => {
            let width = pole(info, "width")?;
            let height = pole(info, "height")?;
            let w = if prawdziwa(&width) {
                width.clone()
            } else {
                Value::from(0)
            };
            let h = if prawdziwa(&height) {
                height.clone()
            } else {
                Value::from(0)
            };
            let pasujace = dopasuj_spec(&w, &h);
            if pasujace.is_empty() {
                push_komunikat(
                    out,
                    "warnings",
                    format!(
                        "wymiary {}×{} nie pasują do żadnej specyfikacji platform",
                        tekst_pythona(&width),
                        tekst_pythona(&height)
                    ),
                )?;
            }
            pasujace.into_iter().map(str::to_owned).collect()
        }
        None => Vec::new(),
    };
    for s in &specs {
        let (sw, sh, max_s) = specyfikacja(s).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, s.clone()))?;
        let width = pole(info, "width")?;
        let height = pole(info, "height")?;
        if !(wartosc_rownawie_int(&width, sw) && wartosc_rownawie_int(&height, sh)) {
            push_komunikat(
                out,
                "errors",
                format!(
                    "{s}: wymiary {}×{}, oczekiwane {sw}×{sh}",
                    tekst_pythona(&width),
                    tekst_pythona(&height)
                ),
            )?;
        }
        let is_video = pole(info, "is_video")?;
        if prawdziwa(&is_video)
            && let Some(max_s) = max_s
            && max_s != 0
        {
            let duration = pole(info, "duration")?;
            if prawdziwa(&duration) && wartosc_liczba(&duration)? > max_s as f64 {
                push_komunikat(
                    out,
                    "errors",
                    format!("{s}: wideo {} s > limit {max_s} s", tekst_pythona(&duration)),
                )?;
            }
        }
    }
    out.insert(
        "specs".to_owned(),
        Value::Array(specs.into_iter().map(Value::String).collect()),
    );
    let bytes = pole(info, "bytes")?;
    let bytes_f = wartosc_liczba(&bytes)?;
    if bytes_f > max_mb * 1024.0 * 1024.0 {
        push_komunikat(
            out,
            "warnings",
            format!("plik {:.1} MB > {max_mb_tekst} MB", bytes_f / 1048576.0),
        )?;
    }
    let is_video = pole(info, "is_video")?;
    if prawdziwa(&is_video) {
        let codec = pole(info, "codec")?;
        if !matches!(codec.as_str(), Some("h264" | "hevc" | "vp9" | "av1")) {
            push_komunikat(
                out,
                "warnings",
                format!("kodek wideo {} (zalecany h264)", tekst_pythona(&codec)),
            )?;
        }
        let audio = pole(info, "audio")?;
        if !prawdziwa(&audio) {
            push_komunikat(
                out,
                "warnings",
                "brak ścieżki audio (ok dla GIF-owych animacji; reels/TikTok zwykle z dźwiękiem)".to_owned(),
            )?;
        }
    }
    Ok(())
}

/// Wynik `check_file` dla gotowego słownika `info` (także z podmienionego `probe` w Pythonie).
pub fn check_file_z_info(
    path: &Path,
    info: &Value,
    spec: Option<&str>,
    auto: bool,
    max_mb: f64,
    max_mb_tekst: &str,
) -> Result<Value, Blad> {
    let path = system::pathlib(path.as_os_str());
    let mut out = poczatkowy(&path);
    let Value::Object(mapa) = info else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(info)),
        ));
    };
    for (klucz, wartosc) in mapa {
        out.insert(klucz.clone(), wartosc.clone());
    }
    uzupelnij(&mut out, mapa, spec, auto, max_mb, max_mb_tekst)?;
    Ok(Value::Object(out))
}

/// `check_file(path, spec, auto, max_mb)` z `probe` jako wywołaniem zwrotnym.
pub fn check_file_z_probe<P>(
    path: &Path,
    spec: Option<&str>,
    auto: bool,
    max_mb: f64,
    max_mb_tekst: &str,
    mut probe: P,
) -> Result<Value, BladMediow>
where
    P: FnMut(&Path) -> Result<Value, BladMediow>,
{
    let path = system::pathlib(path.as_os_str());
    match probe(&path) {
        Ok(info) => check_file_z_info(&path, &info, spec, auto, max_mb, max_mb_tekst).map_err(Into::into),
        Err(blad) if blad.przerywa() => Err(blad),
        Err(blad) => {
            let mut out = poczatkowy(&path);
            push_komunikat(&mut out, "errors", format!("nieczytelny plik: {blad}"))?;
            Ok(Value::Object(out))
        }
    }
}

/// `check_file` z natywnym `probe` i przerwaniem sygnałem Pythona.
pub fn check_file_z_przerwaniem(
    path: &Path,
    spec: Option<&str>,
    auto: bool,
    max_mb: f64,
    max_mb_tekst: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladMediow> {
    check_file_z_probe(path, spec, auto, max_mb, max_mb_tekst, |p| {
        probe_z_przerwaniem(p, &mut *przerwanie)
    })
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

fn slownik_get<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

/// Wartości z wyjścia `ffprobe -of json` jako słownik `probe` (kolejność kluczy jak w Pythonie).
fn info_z_ffprobe(path: &Path, tekst: &str) -> Result<Value, BladMediow> {
    let data = parsuj_json(tekst)?;
    let dane = slownik_get(&data, "get")?;
    let puste: Vec<Value> = Vec::new();
    let streams: &[Value] = match dane.get("streams") {
        None => &puste,
        Some(Value::Array(lista)) => lista,
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    };
    let mut video: Option<&Map<String, Value>> = None;
    let mut audio_obecne = false;
    for stream in streams {
        let mapa = slownik_get(stream, "get")?;
        let typ = mapa.get("codec_type").and_then(Value::as_str);
        if video.is_none() && typ == Some("video") {
            video = Some(mapa);
        }
        if !audio_obecne && typ == Some("audio") {
            audio_obecne = prawdziwa(stream);
        }
    }
    let width = video.and_then(|m| m.get("width")).cloned().unwrap_or(Value::Null);
    let height = video.and_then(|m| m.get("height")).cloned().unwrap_or(Value::Null);
    let codec = video.and_then(|m| m.get("codec_name")).cloned().unwrap_or(Value::Null);
    let dur = match dane.get("format") {
        None => 0.0,
        Some(format) => {
            let mapa = slownik_get(format, "get")?;
            match mapa.get("duration") {
                Some(wartosc) if prawdziwa(wartosc) => float_json(wartosc)?,
                _ => 0.0,
            }
        }
    };
    let sufiks = sufiks_maly(path);
    let is_video = matches!(sufiks.as_str(), ".mp4" | ".mov" | ".webm") || (dur > 0.5 && sufiks == ".gif");
    let duration = if is_video {
        Value::from(zaokraglij(dur, 2))
    } else {
        Value::Null
    };
    let bytes = fs::metadata(path).map_err(|e| Blad::systemu(e, path))?.len();
    let mut wynik = Map::new();
    wynik.insert("width".to_owned(), width);
    wynik.insert("height".to_owned(), height);
    wynik.insert("codec".to_owned(), codec);
    wynik.insert("duration".to_owned(), duration);
    wynik.insert("audio".to_owned(), Value::Bool(audio_obecne));
    wynik.insert("is_video".to_owned(), Value::Bool(is_video));
    wynik.insert("bytes".to_owned(), Value::from(bytes));
    Ok(Value::Object(wynik))
}

fn uruchom_z_przerwaniem(
    cmd: &mut Command,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Output, BladMediow> {
    let mut przerwanie_b = || przerwanie().map_err(BladMediow::Przerwanie);
    let wynik = proces::wynik(cmd, Duration::MAX, false, None, &mut przerwanie_b, &mut |sekundy| {
        proces::spij::<BladMediow>(sekundy)
    })?;
    match wynik {
        Ok(Some(output)) => Ok(output),
        Ok(None) => Err(BladMediow::Rdzen(Blad::komunikat(
            Rodzaj::Nieosiagalne,
            "ffprobe nie zakończył się",
        ))),
        Err(e) => Err(BladMediow::Rdzen(Blad::systemu(e, Path::new("ffprobe")))),
    }
}

/// `ffprobe` na pliku: wymiary, kodek, czas (zaokrąglony do 2 miejsc dla wideo), ścieżka audio, waga.
pub fn probe_z_przerwaniem(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladMediow> {
    let path = system::pathlib(path.as_os_str());
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,width,height,r_frame_rate:format=duration,size",
        "-of",
        "json",
    ])
    .arg(&path);
    let output = uruchom_z_przerwaniem(&mut cmd, przerwanie)?;
    if proces::kod(output.status) != 0 {
        let stderr = proces::tekst(&output.stderr);
        let obciety: String = system::py_strip(&stderr).chars().take(200).collect();
        let komunikat = if obciety.is_empty() {
            "ffprobe error".to_owned()
        } else {
            obciety
        };
        return Err(BladMediow::Runtime(komunikat));
    }
    let stdout = proces::tekst(&output.stdout);
    info_z_ffprobe(&path, &stdout)
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    let mut ma_cyfre = false;
    let mut kropka = false;
    for z in reszta.chars() {
        if z.is_ascii_digit() {
            ma_cyfre = true;
        } else if z == '.' && !kropka {
            kropka = true;
        } else {
            return false;
        }
    }
    ma_cyfre
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1 && !wyglada_na_liczbe_ujemna(s)
}

fn dlugosc(s: &str) -> usize {
    s.chars().count()
}

fn linie_uzycia(partie: &[&str], wciecie: usize, prefiks: Option<&str>, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut biezaca: Vec<&str> = Vec::new();
    let mut dl = match prefiks {
        Some(p) => dlugosc(p).saturating_sub(1),
        None => wciecie.saturating_sub(1),
    };
    for czesc in partie {
        let d = dlugosc(czesc);
        if dl + 1 + d > szerokosc && !biezaca.is_empty() {
            linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
            biezaca.clear();
            dl = wciecie.saturating_sub(1);
        }
        biezaca.push(czesc);
        dl += d + 1;
    }
    if !biezaca.is_empty() {
        linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
    }
    if prefiks.is_some() && !linie.is_empty() {
        let pierwsza = &mut linie[0];
        if pierwsza.len() >= wciecie {
            *pierwsza = pierwsza[wciecie..].to_owned();
        }
    }
    linie
}

const PREFIX_UZYCIE: &str = "usage: ";
const OPT_PARTY: [&str; 5] = [
    "[-h]",
    "[--spec {email-hero,fb-post,ig-post,ig-reel,ig-square,ig-story,li-post,li-video,og,tiktok,x-post,yt-short,yt-thumb,yt-video}]",
    "[--auto]",
    "[--max-mb MAX_MB]",
    "[--json]",
];
const POZ_PARTY: [&str; 1] = ["target"];

fn formatuj_usage(prog: &str, szerokosc: usize) -> String {
    let pelne = format!("{prog} {} {}", OPT_PARTY.join(" "), POZ_PARTY.join(" "));
    if dlugosc(PREFIX_UZYCIE) + dlugosc(&pelne) <= szerokosc {
        return format!("{PREFIX_UZYCIE}{pelne}");
    }
    let prog_len = dlugosc(prog);
    if 4 * (dlugosc(PREFIX_UZYCIE) + prog_len) <= 3 * szerokosc {
        let wciecie = dlugosc(PREFIX_UZYCIE) + prog_len + 1;
        let mut partie_opt: Vec<&str> = Vec::with_capacity(6);
        partie_opt.push(prog);
        partie_opt.extend(OPT_PARTY);
        let mut linie = linie_uzycia(&partie_opt, wciecie, Some(PREFIX_UZYCIE), szerokosc);
        linie.extend(linie_uzycia(&POZ_PARTY, wciecie, None, szerokosc));
        let mut wynik = format!("{PREFIX_UZYCIE}{}", linie[0]);
        for linia in &linie[1..] {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    } else {
        let wciecie = dlugosc(PREFIX_UZYCIE);
        let wszystkie: Vec<&str> = OPT_PARTY.iter().chain(POZ_PARTY.iter()).copied().collect();
        let mut linie = linie_uzycia(&wszystkie, wciecie, None, szerokosc);
        if linie.len() > 1 {
            linie = linie_uzycia(&OPT_PARTY, wciecie, None, szerokosc);
            linie.extend(linie_uzycia(&POZ_PARTY, wciecie, None, szerokosc));
        }
        let mut wynik = format!("{PREFIX_UZYCIE}{prog}");
        for linia in &linie {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    }
}

fn szerokosc() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| system::py_strip(&s).parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2)
}

fn pomoc(prog: &str) -> String {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    let mut wynik = format!("{usage}\n\n{OPIS_MODULU}\n");
    wynik.push_str("positional arguments:\n  target\n\noptions:\n");
    wynik.push_str("  -h, --help            show this help message and exit\n");
    wynik.push_str("  --spec {email-hero,fb-post,ig-post,ig-reel,ig-square,ig-story,li-post,li-video,og,tiktok,x-post,yt-short,yt-thumb,yt-video}\n");
    wynik.push_str("  --auto\n");
    wynik.push_str("  --max-mb MAX_MB\n");
    wynik.push_str("  --json\n");
    wynik
}

fn blad_argumentow(prog: &str, komunikat: &str) -> WynikMain {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    WynikMain::BladArgumentow(format!("{usage}\n{prog}: error: {komunikat}\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opcja {
    Pomoc,
    Spec,
    Auto,
    MaxMb,
    Json,
}

const OPCJE_DLUGIE: [(&str, Opcja); 5] = [
    ("--help", Opcja::Pomoc),
    ("--spec", Opcja::Spec),
    ("--auto", Opcja::Auto),
    ("--max-mb", Opcja::MaxMb),
    ("--json", Opcja::Json),
];

fn dopasuj_dluga(nazwa: &str) -> Result<Option<Opcja>, Vec<&'static str>> {
    if let Some((_, opcja)) = OPCJE_DLUGIE.iter().find(|(pelna, _)| *pelna == nazwa) {
        return Ok(Some(*opcja));
    }
    if !nazwa.starts_with("--") || nazwa.len() <= 2 {
        return Ok(None);
    }
    let pasujace: Vec<&'static str> = OPCJE_DLUGIE
        .iter()
        .map(|(pelna, _)| *pelna)
        .filter(|pelna| pelna.starts_with(nazwa))
        .collect();
    match pasujace.len() {
        0 => Ok(None),
        1 => Ok(OPCJE_DLUGIE
            .iter()
            .find(|(pelna, _)| *pelna == pasujace[0])
            .map(|(_, opcja)| *opcja)),
        _ => Err(pasujace),
    }
}

struct Opcje {
    target: String,
    spec: Option<String>,
    auto: bool,
    max_mb: f64,
    max_mb_tekst: String,
    json: bool,
}

fn wartosc_opcji(
    nazwa_bledu: &str,
    wbudowana: Option<String>,
    argv: &[String],
    i: &mut usize,
    prog: &str,
) -> Result<String, WynikMain> {
    if let Some(wartosc) = wbudowana {
        return Ok(wartosc);
    }
    let Some(nastepny) = argv.get(*i) else {
        return Err(blad_argumentow(
            prog,
            &format!("argument {nazwa_bledu}: expected one argument"),
        ));
    };
    if wyglada_na_opcje(nastepny) {
        return Err(blad_argumentow(
            prog,
            &format!("argument {nazwa_bledu}: expected one argument"),
        ));
    }
    *i += 1;
    Ok(nastepny.clone())
}

fn str_float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x == f64::INFINITY {
        "inf".to_owned()
    } else if x == f64::NEG_INFINITY {
        "-inf".to_owned()
    } else {
        repr_float(x)
    }
}

fn parsuj_argumenty(argv: &[String], prog: &str) -> Result<Opcje, WynikMain> {
    let mut target: Option<String> = None;
    let mut spec: Option<String> = None;
    let mut auto = false;
    let mut max_mb = 8.0;
    let mut max_mb_tekst = "8.0".to_owned();
    let mut json = false;
    let mut extras: Vec<String> = Vec::new();
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = argv[i].clone();
        i += 1;
        if po_kreskach {
            if target.is_none() {
                target = Some(arg);
            } else {
                extras.push(arg);
            }
            continue;
        }
        if arg == "--" {
            po_kreskach = true;
            continue;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wbudowana) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_dluga(nazwa) {
                Ok(Some(opcja)) => opcja,
                Ok(None) => {
                    extras.push(arg);
                    continue;
                }
                Err(pasujace) => {
                    return Err(blad_argumentow(
                        prog,
                        &format!("ambiguous option: {arg} could match {}", pasujace.join(", ")),
                    ));
                }
            };
            match opcja {
                Opcja::Pomoc => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    return Err(WynikMain::Pomoc(pomoc(prog)));
                }
                Opcja::Auto => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument --auto: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    auto = true;
                }
                Opcja::Json => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument --json: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    json = true;
                }
                Opcja::Spec => {
                    let wartosc = wartosc_opcji("--spec", wbudowana, argv, &mut i, prog)?;
                    if !SPECS.iter().any(|(klucz, _, _, _)| *klucz == wartosc) {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument --spec: invalid choice: {} (choose from '{}')",
                                system::repr_napisu(&wartosc),
                                SPECS_POSORTOWANE.join("', '")
                            ),
                        ));
                    }
                    spec = Some(wartosc);
                }
                Opcja::MaxMb => {
                    let wartosc = wartosc_opcji("--max-mb", wbudowana, argv, &mut i, prog)?;
                    match jarvo_fundament::json::parsuj::<f64>(&wartosc) {
                        Some(v) => {
                            max_mb = v;
                            max_mb_tekst = str_float(v);
                        }
                        None => {
                            return Err(blad_argumentow(
                                prog,
                                &format!(
                                    "argument --max-mb: invalid float value: {}",
                                    system::repr_napisu(&wartosc)
                                ),
                            ));
                        }
                    }
                }
            }
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 && !wyglada_na_liczbe_ujemna(&arg) {
            if arg.starts_with("-h") {
                return Err(WynikMain::Pomoc(pomoc(prog)));
            }
            extras.push(arg);
            continue;
        }
        if target.is_none() {
            target = Some(arg);
        } else {
            extras.push(arg);
        }
    }
    let Some(target) = target else {
        return Err(blad_argumentow(prog, "the following arguments are required: target"));
    };
    if !extras.is_empty() {
        return Err(blad_argumentow(
            prog,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Opcje {
        target,
        spec,
        auto,
        max_mb,
        max_mb_tekst,
        json,
    })
}

fn zbierz_wszystkie(katalog: &Path, wynik: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let sciezka = system::pathlib(wpis.path().as_os_str());
        wynik.push(sciezka.clone());
        let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &sciezka))?;
        if typ.is_dir() {
            zbierz_wszystkie(&sciezka, wynik)?;
        }
    }
    Ok(())
}

fn zbierz_pliki(target: &Path) -> Result<Vec<PathBuf>, Blad> {
    let mut pliki = Vec::new();
    if target.is_dir() {
        zbierz_wszystkie(target, &mut pliki)?;
    } else {
        pliki.push(target.to_path_buf());
    }
    pliki.retain(|p| MEDIA_EXT.contains(&sufiks_maly(p).as_str()));
    pliki.sort();
    Ok(pliki)
}

fn podsumuj_wyniki(results: &[Value], json: bool) -> (String, i32) {
    let errors: usize = results
        .iter()
        .map(|r| r.get("errors").and_then(Value::as_array).map_or(0, Vec::len))
        .sum();
    if json {
        let mut root = Map::new();
        root.insert("files".to_owned(), Value::Array(results.to_vec()));
        root.insert("errors".to_owned(), Value::from(errors));
        let tekst = format!("{}\n", dumps(&Value::Object(root), false, false, Some(1)));
        return (tekst, if errors > 0 { 1 } else { 0 });
    }
    let mut tekst = String::new();
    for r in results {
        let Some(mapa) = r.as_object() else {
            continue;
        };
        let errors_lista = mapa.get("errors").and_then(Value::as_array);
        let warnings_lista = mapa.get("warnings").and_then(Value::as_array);
        let ma_bledy = errors_lista.is_some_and(|l| !l.is_empty());
        let ma_uwagi = warnings_lista.is_some_and(|l| !l.is_empty());
        let status = if ma_bledy {
            "BŁĄD"
        } else if ma_uwagi {
            "uwaga"
        } else {
            "ok"
        };
        let dims = match mapa.get("width") {
            Some(width) if prawdziwa(width) => format!(
                "{}×{}",
                tekst_pythona(width),
                tekst_pythona(mapa.get("height").unwrap_or(&Value::Null))
            ),
            _ => "?".to_owned(),
        };
        let dur = match mapa.get("duration") {
            Some(duration) if prawdziwa(duration) => format!(" {}s", tekst_pythona(duration)),
            _ => String::new(),
        };
        let specs = match mapa.get("specs") {
            Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect::<Vec<_>>().join(","),
            _ => String::new(),
        };
        let plik = mapa.get("file").map(tekst_pythona).unwrap_or_default();
        tekst.push_str(&format!("[{status}] {plik} {dims}{dur} {specs}\n"));
        for lista in [errors_lista, warnings_lista].into_iter().flatten() {
            for komunikat in lista {
                tekst.push_str(&format!("    - {}\n", tekst_pythona(komunikat)));
            }
        }
    }
    tekst.push_str(&format!("PODSUMOWANIE: {} plików, {errors} błędów\n", results.len()));
    (tekst, if errors > 0 { 1 } else { 0 })
}

/// `main(argv)` z `probe` jako wywołaniem zwrotnym.
pub fn main_z_probe<P>(argv: &[String], prog: &str, mut probe: P) -> Result<WynikMain, BladMediow>
where
    P: FnMut(&Path) -> Result<Value, BladMediow>,
{
    let opcje = match parsuj_argumenty(argv, prog) {
        Ok(opcje) => opcje,
        Err(wyjscie) => return Ok(wyjscie),
    };
    let target = system::pathlib(std::ffi::OsStr::new(&opcje.target));
    let pliki = zbierz_pliki(&target)?;
    let mut results = Vec::with_capacity(pliki.len());
    for plik in &pliki {
        results.push(check_file_z_probe(
            plik,
            opcje.spec.as_deref(),
            opcje.auto,
            opcje.max_mb,
            &opcje.max_mb_tekst,
            &mut probe,
        )?);
    }
    let (tekst, kod) = podsumuj_wyniki(&results, opcje.json);
    Ok(WynikMain::Wynik { tekst, kod })
}

/// `main(argv)` z natywnym `probe` i przerwaniem sygnałem Pythona.
pub fn main_z_przerwaniem(
    argv: &[String],
    prog: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladMediow> {
    main_z_probe(argv, prog, |p| probe_z_przerwaniem(p, &mut *przerwanie))
}

#[cfg(test)]
mod testy {
    #[cfg(unix)]
    use std::time::Instant;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn info_bazowe() -> Map<String, Value> {
        let mut mapa = Map::new();
        mapa.insert("width".to_owned(), json!(1080));
        mapa.insert("height".to_owned(), json!(1920));
        mapa.insert("codec".to_owned(), json!("h264"));
        mapa.insert("duration".to_owned(), json!(60.0));
        mapa.insert("audio".to_owned(), json!(true));
        mapa.insert("is_video".to_owned(), json!(true));
        mapa.insert("bytes".to_owned(), json!(1000));
        mapa
    }

    #[test]
    fn granice_czasu_i_wymiarow() {
        let path = Path::new("/tmp/reel.mp4");
        let mut info = info_bazowe();
        info.insert("duration".to_owned(), json!(180.0));
        let wynik = check_file_z_info(path, &Value::Object(info.clone()), Some("ig-reel"), false, 8.0, "8.0").unwrap();
        assert_eq!(wynik["errors"], json!([]));
        assert_eq!(wynik["specs"], json!(["ig-reel"]));

        info.insert("duration".to_owned(), json!(180.01));
        let wynik = check_file_z_info(path, &Value::Object(info.clone()), Some("ig-reel"), false, 8.0, "8.0").unwrap();
        assert_eq!(wynik["errors"], json!(["ig-reel: wideo 180.01 s > limit 180 s"]));

        let wynik = check_file_z_info(path, &Value::Object(info), Some("ig-reel"), false, 8.0, "8.0").unwrap();
        assert_eq!(wynik["specs"], json!(["ig-reel"]));

        let mut zle = info_bazowe();
        zle.insert("width".to_owned(), json!(999));
        let wynik = check_file_z_info(path, &Value::Object(zle), Some("ig-post"), false, 8.0, "8.0").unwrap();
        assert_eq!(
            wynik["errors"],
            json!(["ig-post: wymiary 999×1920, oczekiwane 1080×1350"])
        );

        let wynik = check_file_z_info(path, &Value::Object(info_bazowe()), None, true, 8.0, "8.0").unwrap();
        assert_eq!(wynik["specs"], json!(["ig-story", "ig-reel", "tiktok", "yt-short"]));
        assert_eq!(wynik["errors"], json!([]));
    }

    #[test]
    fn granice_wagi_i_kodekow() {
        let path = Path::new("/tmp/klip.mp4");
        let mut info = info_bazowe();
        info.insert("bytes".to_owned(), json!(8 * 1024 * 1024));
        let wynik = check_file_z_info(path, &Value::Object(info.clone()), None, false, 8.0, "8.0").unwrap();
        assert_eq!(wynik["warnings"], json!([]));

        info.insert("bytes".to_owned(), json!(8 * 1024 * 1024 + 1));
        info.insert("codec".to_owned(), json!("prores"));
        info.insert("audio".to_owned(), json!(false));
        let wynik = check_file_z_info(path, &Value::Object(info), None, false, 8.0, "8.0").unwrap();
        assert_eq!(
            wynik["warnings"],
            json!([
                "plik 8.0 MB > 8.0 MB",
                "kodek wideo prores (zalecany h264)",
                "brak ścieżki audio (ok dla GIF-owych animacji; reels/TikTok zwykle z dźwiękiem)"
            ])
        );
    }

    #[test]
    fn probe_parsuje_ffprobe_i_gif() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("klip.mp4");
        fs::write(&plik, b"1234567").unwrap();
        let tekst = r#"{"streams":[
            {"codec_type":"audio","codec_name":"aac"},
            {"codec_type":"video","codec_name":"h264","width":1080,"height":1920}
        ],"format":{"duration":"12.346","size":"7"}}"#;
        let info = info_z_ffprobe(&plik, tekst).unwrap();
        assert_eq!(info["width"], json!(1080));
        assert_eq!(info["height"], json!(1920));
        assert_eq!(info["codec"], json!("h264"));
        assert_eq!(info["duration"], json!(12.35));
        assert_eq!(info["audio"], json!(true));
        assert_eq!(info["is_video"], json!(true));
        assert_eq!(info["bytes"], json!(7));

        let gif = t.sciezka().join("animacja.gif");
        fs::write(&gif, b"x").unwrap();
        let krotki = r#"{"streams":[{"codec_type":"video","codec_name":"gif","width":320,"height":240}],"format":{"duration":"0.5"}}"#;
        let info = info_z_ffprobe(&gif, krotki).unwrap();
        assert_eq!(info["is_video"], json!(false));
        assert_eq!(info["duration"], Value::Null);
        let dluzszy = r#"{"streams":[{"codec_type":"video","codec_name":"gif","width":320,"height":240}],"format":{"duration":"0.6"}}"#;
        let info = info_z_ffprobe(&gif, dluzszy).unwrap();
        assert_eq!(info["is_video"], json!(true));
        assert_eq!(info["duration"], json!(0.6));

        let png = t.sciezka().join("obraz.png");
        fs::write(&png, b"x").unwrap();
        let info = info_z_ffprobe(&png, r#"{"streams":[],"format":{"duration":"3.0"}}"#).unwrap();
        assert_eq!(info["width"], Value::Null);
        assert_eq!(info["audio"], json!(false));
        assert_eq!(info["is_video"], json!(false));
        assert_eq!(info["duration"], Value::Null);
    }

    #[test]
    fn probe_bledy_json_i_ksztaltu() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("klip.mp4");
        fs::write(&plik, b"x").unwrap();
        assert!(matches!(
            info_z_ffprobe(&plik, "{zly"),
            Err(BladMediow::Rdzen(Blad::Json { .. }))
        ));
        assert!(matches!(
            info_z_ffprobe(&plik, r#"{"format":{"duration":"nie liczba"}}"#),
            Err(BladMediow::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }))
        ));
        assert!(matches!(
            info_z_ffprobe(&plik, "[]"),
            Err(BladMediow::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }))
        ));
    }

    #[test]
    fn cli_pomoc_bledy_i_json() {
        let prog = "check_media.py";
        let pomoc = main_z_probe(&["--help".to_owned()], prog, |_| unreachable!()).unwrap();
        let WynikMain::Pomoc(tekst) = pomoc else {
            panic!("oczekiwana pomoc");
        };
        assert!(tekst.starts_with("usage: check_media.py [-h]\n"));
        assert!(tekst.contains("positional arguments:\n  target\n\noptions:\n"));
        assert!(tekst.ends_with("  --json\n"));

        let blad = main_z_probe(
            &["--spec".to_owned(), "zly".to_owned(), "x".to_owned()],
            prog,
            |_| unreachable!(),
        )
        .unwrap();
        let WynikMain::BladArgumentow(tekst) = blad else {
            panic!("oczekiwany błąd argumentów");
        };
        assert!(tekst.ends_with("check_media.py: error: argument --spec: invalid choice: 'zly' (choose from 'email-hero', 'fb-post', 'ig-post', 'ig-reel', 'ig-square', 'ig-story', 'li-post', 'li-video', 'og', 'tiktok', 'x-post', 'yt-short', 'yt-thumb', 'yt-video')\n"));

        let t = Katalog::nowy();
        let plik = t.sciezka().join("klip.mp4");
        fs::write(&plik, b"x").unwrap();
        let wynik = main_z_probe(
            &["--json".to_owned(), plik.to_string_lossy().into_owned()],
            prog,
            |_| {
                Ok(json!({
                    "width": 1080, "height": 1920, "codec": "h264", "duration": 60.0,
                    "audio": true, "is_video": true, "bytes": 1
                }))
            },
        )
        .unwrap();
        let WynikMain::Wynik { tekst, kod } = wynik else {
            panic!("oczekiwany wynik");
        };
        assert_eq!(kod, 0);
        assert!(tekst.starts_with("{\n \"files\": [\n  {\n   \"file\": "));
        assert!(tekst.ends_with(" \"errors\": 0\n}\n"));
    }

    #[cfg(unix)]
    #[test]
    fn przerwanie_konczy_czekanie_na_proces() {
        let start = Instant::now();
        let mut przerwano = false;
        let mut przerwanie = || -> io::Result<()> {
            if start.elapsed() >= Duration::from_millis(100) {
                przerwano = true;
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 120"]);
        let wynik = uruchom_z_przerwaniem(&mut cmd, &mut przerwanie);
        assert!(matches!(wynik, Err(BladMediow::Przerwanie(_))));
        assert!(przerwano);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
