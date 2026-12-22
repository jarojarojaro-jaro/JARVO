//! Narzędzie `schemat`: SVG od agenta → PNG w rozmowie (pomysł Karpathy'ego: schemat rozumie się szybciej niż tekst).
//! Port `wiedza/plugin/schemat.py` (c69cbc2b, bez zmian do 15860eb5), bez PyO3.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::rodzic_pathlib;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

pub const MAX_ZNAKOW: usize = 200_000;
pub const BOK: (u32, u32) = (200, 2400);
pub const DOMYSLNY: (u32, u32) = (1200, 800);
pub const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:";
pub const CHROMIUM: [&str; 4] = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser"];
pub const WINDOWS: bool = cfg!(windows);
pub const CHROMIUM_WINDOWS: [&str; 3] = ["chrome", "msedge", "chromium"];
pub const INSTALACJE_WINDOWS: [(&str, &str, &str, &str, &str); 5] = [
    ("PROGRAMFILES", "Google", "Chrome", "Application", "chrome.exe"),
    ("PROGRAMFILES(X86)", "Google", "Chrome", "Application", "chrome.exe"),
    ("LOCALAPPDATA", "Google", "Chrome", "Application", "chrome.exe"),
    ("PROGRAMFILES(X86)", "Microsoft", "Edge", "Application", "msedge.exe"),
    ("PROGRAMFILES", "Microsoft", "Edge", "Application", "msedge.exe"),
];

static RE_SVG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<svg").expect("wzór <svg"));
static RE_ALNUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{L}\p{N}]\z").expect("wzór znaku słowa"));
static RE_ATRYBUTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([\p{L}\p{N}_:-]+)[\s\x1c-\x1f]*=[\s\x1c-\x1f]*"([^"]*)""#)
        .expect("wzór atrybutów")
});
static RE_LICZBA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\s\x1c-\x1f]*([\d.]+)[\s\x1c-\x1f]*(?:px)?[\s\x1c-\x1f]*\z")
        .expect("wzór liczby")
});
static RE_VIEWBOX_LICZBA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A-?[\d.]+\z").expect("wzór liczby viewBox"));
static RE_OTWARCIE_SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<script").expect("wzór <script"));
static RE_ZAMKNIECIE_SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)</script[\s\x1c-\x1f]*>").expect("wzór </script>")
});
static RE_WYMIAR_ATRYBUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[\s\x1c-\x1f](?:width|height)[\s\x1c-\x1f]*=[\s\x1c-\x1f]*"[^"]*""#)
        .expect("wzór width/height")
});
static RE_POCZATEK_SVG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\A<svg").expect("wzór początku <svg"));

/// Schemat narzędzia `schemat` (`SCHEMA` z oryginału).
pub fn schemat_narzedzia() -> Value {
    let mut svg = Map::new();
    svg.insert("type".to_owned(), Value::String("string".to_owned()));
    svg.insert(
        "description".to_owned(),
        Value::String("pełny element <svg> z width/height albo viewBox; podpisy po polsku".to_owned()),
    );
    let mut tytul = Map::new();
    tytul.insert("type".to_owned(), Value::String("string".to_owned()));
    tytul.insert(
        "description".to_owned(),
        Value::String("krótki tytuł (nazwa pliku i podpis), np. „Jak działa skarbiec”".to_owned()),
    );
    let mut wlasciwosci = Map::new();
    wlasciwosci.insert("svg".to_owned(), Value::Object(svg));
    wlasciwosci.insert("tytul".to_owned(), Value::Object(tytul));
    let mut parametry = Map::new();
    parametry.insert("type".to_owned(), Value::String("object".to_owned()));
    parametry.insert("properties".to_owned(), Value::Object(wlasciwosci));
    parametry.insert(
        "required".to_owned(),
        Value::Array(vec![
            Value::String("svg".to_owned()),
            Value::String("tytul".to_owned()),
        ]),
    );
    let mut wynik = Map::new();
    wynik.insert("name".to_owned(), Value::String("schemat".to_owned()));
    wynik.insert(
        "description".to_owned(),
        Value::String(
            "Rysuje schemat dla właściciela: podajesz kod SVG, dostajesz PNG i linię MEDIA:<ścieżka> do wklejenia w odpowiedź (obraz w rozmowie). Zasady rysunku: skill `schemat`. Bez sieci: obrazy tylko jako data:."
                .to_owned(),
        ),
    );
    wynik.insert("parameters".to_owned(), Value::Object(parametry));
    Value::Object(wynik)
}

fn slowo_py(c: char) -> bool {
    if c == '_' {
        return true;
    }
    let mut bufor = [0u8; 4];
    RE_ALNUM.is_match(c.encode_utf8(&mut bufor))
}

fn znajdz_tag_svg(svg: &str) -> Option<(usize, usize)> {
    let mut od = 0usize;
    while od < svg.len() {
        let Some(m) = RE_SVG.find(&svg[od..]) else {
            break;
        };
        let start = od + m.start();
        let po = od + m.end();
        let granica = match svg[po..].chars().next() {
            Some(c) => !slowo_py(c),
            None => true,
        };
        if granica {
            if let Some(rel) = svg[po..].find('>') {
                return Some((start, po + rel + 1));
            }
            return None;
        }
        od = start + 1;
    }
    None
}

fn zawiera_svg(svg: &str) -> bool {
    let mut od = 0usize;
    while od < svg.len() {
        let Some(m) = RE_SVG.find(&svg[od..]) else {
            return false;
        };
        let start = od + m.start();
        let po = od + m.end();
        let granica = match svg[po..].chars().next() {
            Some(c) => !slowo_py(c),
            None => true,
        };
        if granica {
            return true;
        }
        od = start + 1;
    }
    false
}

fn atrybuty(svg: &str) -> HashMap<String, String> {
    let mut mapa = HashMap::new();
    if let Some((start, koniec)) = znajdz_tag_svg(svg) {
        let tag = &svg[start..koniec];
        for caps in RE_ATRYBUTY.captures_iter(tag) {
            if let (Some(k), Some(v)) = (caps.get(1), caps.get(2)) {
                mapa.insert(k.as_str().to_owned(), v.as_str().to_owned());
            }
        }
    }
    mapa
}

fn liczba(v: Option<&str>) -> Result<Option<f64>, Blad> {
    let tekst = v.unwrap_or("");
    let Some(caps) = RE_LICZBA.captures(tekst) else {
        return Ok(None);
    };
    let grupa = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    match parsuj::<f64>(grupa) {
        Some(x) => Ok(Some(x)),
        None => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "could not convert string to float: {}",
                system::repr_napisu(grupa)
            ),
        )),
    }
}

fn podziel_viewbox(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut separator = false;
    for (i, c) in s.char_indices() {
        let czy_sep = c == ',' || system::py_isspace(c);
        if czy_sep {
            if !separator {
                wynik.push(&s[start..i]);
                separator = true;
            }
        } else if separator {
            start = i;
            separator = false;
        }
    }
    if separator {
        wynik.push("");
    } else {
        wynik.push(&s[start..]);
    }
    wynik
}

/// Rozmiar logiczny rysunku z width/height (px) albo viewBox; brak obu = 1200×800.
pub fn rozmiar(svg: &str) -> Result<(f64, f64), Blad> {
    let atr = atrybuty(svg);
    let w = liczba(atr.get("width").map(String::as_str))?;
    let h = liczba(atr.get("height").map(String::as_str))?;
    let vb_tekst = atr.get("viewBox").map(String::as_str).unwrap_or("");
    let vb_przyciety = system::py_strip(vb_tekst);
    let mut vb: Vec<f64> = Vec::new();
    for x in podziel_viewbox(vb_przyciety) {
        if RE_VIEWBOX_LICZBA.is_match(x) {
            match parsuj::<f64>(x) {
                Some(v) => vb.push(v),
                None => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("could not convert string to float: {}", system::repr_napisu(x)),
                    ));
                }
            }
        }
    }
    let (dom_w, dom_h) = DOMYSLNY;
    let domyslny = (dom_w as f64, dom_h as f64);
    let mut w = w;
    let mut h = h;
    let w_prawda = w.is_some_and(|x| x != 0.0);
    let h_prawda = h.is_some_and(|x| x != 0.0);
    if (!w_prawda || !h_prawda) && vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 {
        if w_prawda {
            let ww = w.unwrap_or(0.0);
            h = Some(ww * vb[3] / vb[2]);
        } else if h_prawda {
            let hh = h.unwrap_or(0.0);
            w = Some(hh * vb[2] / vb[3]);
        } else {
            w = Some(vb[2]);
            h = Some(vb[3]);
        }
    }
    let w_ok = w.is_some_and(|x| x != 0.0);
    let h_ok = h.is_some_and(|x| x != 0.0);
    if w_ok && h_ok {
        Ok((w.unwrap_or(domyslny.0), h.unwrap_or(domyslny.1)))
    } else {
        Ok(domyslny)
    }
}

/// Rozmiar zrzutu: rozmiar logiczny, za duży zmniejszony z zachowaniem proporcji, boki w granicach BOK.
pub fn wymiary(svg: &str) -> Result<(u32, u32), Blad> {
    let (w, h) = rozmiar(svg)?;
    let (bok_min, bok_max) = BOK;
    let maks = match h.partial_cmp(&w) {
        Some(std::cmp::Ordering::Greater) => h,
        _ => w,
    };
    let mini = match h.partial_cmp(&w) {
        Some(std::cmp::Ordering::Less) => h,
        _ => w,
    };
    let mut k = f64::min(1.0, bok_max as f64 / maks);
    if k >= 1.0 || k.is_nan() {
        let b = bok_min as f64 / mini;
        k = 1.0_f64.max(b);
    }
    let mut wynik = [0u32; 2];
    for (i, x) in [w, h].into_iter().enumerate() {
        let iloczyn = x * k;
        if iloczyn.is_nan() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "cannot convert float NaN to integer",
            ));
        }
        if iloczyn.is_infinite() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "cannot convert float infinity to integer",
            ));
        }
        let zaokraglone = iloczyn.round_ties_even();
        let bok = zaokraglone.max(bok_min as f64).min(bok_max as f64);
        wynik[i] = bok as u32;
    }
    Ok((wynik[0], wynik[1]))
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let neg = x.is_sign_negative();
    let abs = x.abs();
    let zapis = format!("{:.5e}", abs);
    let (mantysa, wykladnik_str) = zapis.split_once('e').unwrap_or((zapis.as_str(), "0"));
    let exp: i32 = wykladnik_str.parse().unwrap_or(0);
    let cyfry: String = mantysa.chars().filter(|c| c.is_ascii_digit()).collect();
    let cyfry = cyfry.trim_end_matches('0');
    let cyfry = if cyfry.is_empty() { "0" } else { cyfry };
    let mut wynik = String::new();
    if neg {
        wynik.push('-');
    }
    if exp < -4 || exp >= 6 {
        let mut it = cyfry.chars();
        if let Some(pierwsza) = it.next() {
            wynik.push(pierwsza);
            let reszta: String = it.collect();
            if !reszta.is_empty() {
                wynik.push('.');
                wynik.push_str(&reszta);
            }
        } else {
            wynik.push('0');
        }
        wynik.push('e');
        if exp >= 0 {
            wynik.push('+');
        } else {
            wynik.push('-');
        }
        let e_abs = exp.unsigned_abs();
        if e_abs < 10 {
            wynik.push('0');
        }
        wynik.push_str(&e_abs.to_string());
    } else if exp >= 0 {
        let przed = (exp + 1) as usize;
        if cyfry.len() <= przed {
            wynik.push_str(cyfry);
            for _ in cyfry.len()..przed {
                wynik.push('0');
            }
        } else {
            wynik.push_str(&cyfry[..przed]);
            wynik.push('.');
            wynik.push_str(&cyfry[przed..]);
        }
    } else {
        wynik.push_str("0.");
        let zera = (-exp - 1) as usize;
        for _ in 0..zera {
            wynik.push('0');
        }
        wynik.push_str(cyfry);
    }
    wynik
}

fn usun_scripty(svg: &str) -> String {
    let mut wynik = String::with_capacity(svg.len());
    let mut kursor = 0usize;
    let mut szukaj = 0usize;
    while szukaj < svg.len() {
        let Some(m) = RE_OTWARCIE_SCRIPT.find(&svg[szukaj..]) else {
            break;
        };
        let start = szukaj + m.start();
        let po = szukaj + m.end();
        let granica = match svg[po..].chars().next() {
            Some(c) => !slowo_py(c),
            None => true,
        };
        if !granica {
            szukaj = start + 1;
            continue;
        }
        let Some(zamk) = RE_ZAMKNIECIE_SCRIPT.find(&svg[po..]) else {
            szukaj = start + 1;
            continue;
        };
        let koniec = po + zamk.end();
        wynik.push_str(&svg[kursor..start]);
        kursor = koniec;
        szukaj = koniec;
    }
    if kursor < svg.len() {
        wynik.push_str(&svg[kursor..]);
    }
    wynik
}

fn otwarcie_tag(tag: &str, w: u32, h: u32, vb: &str) -> String {
    let bez = RE_WYMIAR_ATRYBUT.replace_all(tag, "");
    let tekst = bez.as_ref();
    if let Some(m) = RE_POCZATEK_SVG.find(tekst) {
        format!(
            "<svg width=\"{w}\" height=\"{h}\"{vb}{}",
            &tekst[m.end()..]
        )
    } else {
        tekst.to_owned()
    }
}

/// Strona do zrzutu: tylko rysunek, białe tło, CSP bez sieci i skryptów, SVG rozciągnięty na całe okno.
pub fn strona(svg: &str, w: u32, h: u32) -> Result<String, Blad> {
    let (w0, h0) = rozmiar(svg)?;
    let atr = atrybuty(svg);
    let vb = if atr.contains_key("viewBox") {
        String::new()
    } else {
        format!(" viewBox=\"0 0 {} {}\"", format_g(w0), format_g(h0))
    };
    let bez_scriptow = usun_scripty(svg);
    let wynik = if let Some((start, koniec)) = znajdz_tag_svg(&bez_scriptow) {
        let tag = &bez_scriptow[start..koniec];
        let nowy = otwarcie_tag(tag, w, h, &vb);
        format!(
            "{}{}{}",
            &bez_scriptow[..start],
            nowy,
            &bez_scriptow[koniec..]
        )
    } else {
        bez_scriptow
    };
    Ok(format!(
        "<!doctype html><html lang=\"pl\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\"><style>html,body{{margin:0;background:#fff}}svg{{display:block}}body{{font-family:'Inter','Segoe UI',system-ui,sans-serif}}</style></head><body>{wynik}</body></html>"
    ))
}

/// Nazwa pliku z tytułu: litery i cyfry ASCII, myślnik między słowami, najwyżej 48 znaków.
pub fn slug(tekst: &str) -> String {
    let podmienione = tekst.replace('ł', "l").replace('Ł', "L");
    let s: String = podmienione
        .as_str()
        .nfkd()
        .filter(|c| c.is_ascii())
        .collect();
    let maly = s.to_ascii_lowercase();
    let mut wynik = String::new();
    let mut ostatni_myslnik = false;
    for c in maly.chars() {
        let ok = c.is_ascii_lowercase() || c.is_ascii_digit();
        if ok {
            wynik.push(c);
            ostatni_myslnik = false;
        } else if !ostatni_myslnik {
            wynik.push('-');
            ostatni_myslnik = true;
        }
    }
    let przyciete = wynik.trim_matches('-');
    let wynik = if przyciete.is_empty() {
        "schemat"
    } else {
        przyciete
    };
    wynik.chars().take(48).collect()
}

/// JARVO_CHROMIUM, CHROME_PATH (Google Chrome z systemu) albo przeglądarka z PATH; na Windows także Chrome lub Edge
/// z typowych miejsc.
pub fn chromium() -> Option<String> {
    if let Some(v) = std::env::var_os("JARVO_CHROMIUM").filter(|v| !v.is_empty()) {
        return Some(v.to_string_lossy().into_owned());
    }
    let mut kandydaci: Vec<String> = Vec::new();
    if let Some(v) = std::env::var_os("CHROME_PATH").filter(|v| !v.is_empty()) {
        kandydaci.push(v.to_string_lossy().into_owned());
    }
    if WINDOWS {
        for nazwa in CHROMIUM_WINDOWS {
            if let Some(p) = system::ktory(OsStr::new(nazwa), None) {
                kandydaci.push(p.to_string_lossy().into_owned());
            }
        }
        for (zmienna, a, b, c, d) in INSTALACJE_WINDOWS {
            if let Some(baza) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
                let mut p = PathBuf::from(baza);
                p.push(a);
                p.push(b);
                p.push(c);
                p.push(d);
                kandydaci.push(p.to_string_lossy().into_owned());
            }
        }
    } else {
        for nazwa in CHROMIUM {
            if let Some(p) = system::ktory(OsStr::new(nazwa), None) {
                kandydaci.push(p.to_string_lossy().into_owned());
            }
        }
    }
    kandydaci
        .into_iter()
        .find(|k| !k.is_empty() && Path::new(k.as_str()).is_file())
}

/// `Path.as_posix()`: na Windows ukośniki zwykłe zamiast `\`.
fn as_posix(p: &Path) -> String {
    let tekst = system::pathlib(p.as_os_str()).to_string_lossy().into_owned();
    if WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst
    }
}

fn hermes_home_z_env() -> Result<PathBuf, Blad> {
    if let Some(h) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        return Ok(system::pathlib(Path::new(h.as_os_str())));
    }
    // Python: bez HERMES_HOME próbuje hermes_constants.get_hermes_home(); w czystym Rust styk
    // przekazuje home wprost, a poza Hermesem zostaje katalog danych w układzie natywnym.
    dane_bez_hermesa()
}

fn dane_bez_hermesa() -> Result<PathBuf, Blad> {
    let os_name = if WINDOWS { "nt" } else { "posix" };
    jarvo_rdzen::hq_sciezki::domyslne_dane(&Proces, os_name, system::SYS_PLATFORM)
}

/// `<dane>/jarvo/workspaces/jarvo/schematy` z HERMES_HOME profilu, który woła narzędzie; bez niego HERMES_HOME procesu.
pub fn katalog_schematow(hermes_home: Option<&Path>) -> Result<PathBuf, Blad> {
    let h = match hermes_home.filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => system::pathlib(p.as_os_str()),
        None => hermes_home_z_env()?,
    };
    let rodzic = rodzic_pathlib(&h);
    let korzen = if system::nazwa(&rodzic) == OsStr::new("profiles") {
        rodzic_pathlib(&rodzic)
    } else {
        h
    };
    if let Some(katalog) = std::env::var_os("JARVO_SCHEMATY_DIR").filter(|v| !v.is_empty()) {
        return Ok(system::pathlib(Path::new(katalog.as_os_str())));
    }
    let mut wynik = korzen;
    for czesc in ["jarvo", "workspaces", "jarvo", "schematy"] {
        wynik.push(czesc);
    }
    Ok(system::pathlib(wynik.as_os_str()))
}

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy() -> Result<Self, Blad> {
        let baza = std::env::temp_dir();
        for proba in 0..1000u64 {
            let nazwa = format!("jarvo-schemat-{}", losowy_sufiks());
            let sciezka = baza.join(&nazwa);
            let wynik = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    let mut builder = fs::DirBuilder::new();
                    builder.mode(0o700);
                    builder.create(&sciezka)
                }
                #[cfg(not(unix))]
                {
                    fs::create_dir(&sciezka)
                }
            };
            match wynik {
                Ok(()) => {
                    return Ok(Self {
                        sciezka: system::pathlib(sciezka.as_os_str()),
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && proba < 999 => continue,
                Err(e) => return Err(Blad::systemu(e, &sciezka)),
            }
        }
        Err(Blad::komunikat(
            Rodzaj::PlikIstnieje,
            "No usable temporary directory name found",
        ))
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

fn losowy_sufiks() -> String {
    const ZNAKI: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
    let czas = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut x = (czas ^ ((std::process::id() as u64) << 32) ^ numer.wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1;
    let mut wynik = String::with_capacity(8);
    for _ in 0..8 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        wynik.push(char::from(ZNAKI[(x % ZNAKI.len() as u64) as usize]));
    }
    wynik
}

fn cytuj_uri(bajty: &[u8], dwukropek: bool) -> String {
    let mut wynik = String::with_capacity(bajty.len() * 3);
    for &b in bajty {
        let bezpieczny = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/')
            || (dwukropek && b == b':');
        if bezpieczny {
            wynik.push(b as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            wynik.push('%');
            wynik.push(HEX[(b >> 4) as usize] as char);
            wynik.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    wynik
}

fn as_uri(p: &Path) -> Result<String, Blad> {
    let p = system::pathlib(p.as_os_str());
    if !system::isabs(p.as_os_str()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "relative paths can't be expressed as file URIs",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bajty = p.as_os_str().as_bytes();
        Ok(format!("file://{}", cytuj_uri(bajty, false)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let szeroki: Vec<u16> = p.as_os_str().encode_wide().collect();
        let tekst = String::from_utf16_lossy(&szeroki).replace('\\', "/");
        if tekst.starts_with("//") {
            Ok(format!("file:{}", cytuj_uri(tekst.as_bytes(), true)))
        } else {
            Ok(format!("file:///{}", cytuj_uri(tekst.as_bytes(), true)))
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "file URI nieobsługiwany",
        ))
    }
}

fn wartosc_b64(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn dekoduj_base64(v: &Value) -> Result<Vec<u8>, Blad> {
    let tekst = match v {
        Value::String(s) => s.as_str(),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "a bytes-like object is required, not '{}'",
                    typ_pythona(inne)
                ),
            ));
        }
    };
    if let Some((i, c)) = tekst.chars().enumerate().find(|(_, c)| !c.is_ascii()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "'ascii' codec can't encode character '\\u{:04x}' in position {i}: ordinal not in range(128)",
                c as u32
            ),
        ));
    }
    let mut dane: Vec<u8> = Vec::new();
    let mut padding = 0usize;
    let mut po_paddingu = false;
    for &b in tekst.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' => {
                if po_paddingu {
                    return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Incorrect padding"));
                }
                dane.push(b);
            }
            b'=' => {
                po_paddingu = true;
                padding += 1;
            }
            _ => {}
        }
    }
    if dane.len() % 4 == 1 {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Incorrect padding"));
    }
    let wymagany = (4 - dane.len() % 4) % 4;
    if wymagany > padding {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Incorrect padding"));
    }
    let mut wyjscie = Vec::new();
    let mut i = 0usize;
    while i < dane.len() {
        let pozostalo = dane.len() - i;
        let grupa_len = pozostalo.min(4);
        let mut grupa = [0u8; 4];
        for (j, slot) in grupa.iter_mut().enumerate() {
            if j < grupa_len {
                match wartosc_b64(dane[i + j]) {
                    Some(w) => *slot = w,
                    None => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlaWartosc,
                            "Invalid base64-encoded string",
                        ));
                    }
                }
            }
        }
        let n = match grupa_len {
            2 => 1usize,
            3 => 2usize,
            4 => 3usize,
            _ => return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Incorrect padding")),
        };
        wyjscie.push((grupa[0] << 2) | (grupa[1] >> 4));
        if n >= 2 {
            wyjscie.push((grupa[1] << 4) | (grupa[2] >> 2));
        }
        if n >= 3 {
            wyjscie.push((grupa[2] << 6) | grupa[3]);
        }
        i += grupa_len;
    }
    Ok(wyjscie)
}

/// Cały PNG: nagłówek i końcowy blok IEND (plik zapisany do końca).
pub fn pelny_png(plik: &Path) -> bool {
    let Ok(mut f) = File::open(plik) else {
        return false;
    };
    let mut naglowek = [0u8; 8];
    if f.read_exact(&mut naglowek).is_err() {
        return false;
    }
    if naglowek != *b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    if f.seek(SeekFrom::End(-12)).is_err() {
        return false;
    }
    let mut koniec = [0u8; 12];
    if f.read_exact(&mut koniec).is_err() {
        return false;
    }
    koniec == *b"\x00\x00\x00\x00IEND\xaeB`\x82"
}

#[cfg(unix)]
mod posix {
    use super::*;
    use std::ffi::c_void;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    // SAFETY: deklaracje funkcji libc używane wyłącznie z poprawnymi deskryptorami i buforami.
    unsafe extern "C" {
        fn pipe(fds: *mut i32) -> i32;
        fn dup2(oldfd: i32, newfd: i32) -> i32;
        fn close(fd: i32) -> i32;
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        fn read(fd: i32, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: i32, buf: *const c_void, count: usize) -> isize;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }

    fn zamknij_fd(fd: i32) {
        // SAFETY: fd pochodzi z pipe() i jest zamykany raz.
        unsafe {
            close(fd);
        }
    }

    fn ustaw_cloexec(fd: i32) -> Result<(), Blad> {
        // SAFETY: fcntl na otwartym deskryptorze z F_GETFD.
        let flagi = unsafe { fcntl(fd, 1, 0) };
        if flagi < 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        // SAFETY: fcntl z F_SETFD ustawia FD_CLOEXEC na otwartym deskryptorze.
        let wynik = unsafe { fcntl(fd, 2, flagi | 1) };
        if wynik < 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn utworz_potok() -> Result<(i32, i32), Blad> {
        let mut fds = [0i32; 2];
        // SAFETY: pipe zapisuje dwa deskryptory do tablicy o rozmiarze 2.
        let wynik = unsafe { pipe(fds.as_mut_ptr()) };
        if wynik != 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        for fd in fds {
            if let Err(e) = ustaw_cloexec(fd) {
                zamknij_fd(fds[0]);
                zamknij_fd(fds[1]);
                return Err(e);
            }
        }
        Ok((fds[0], fds[1]))
    }

    pub struct Potok {
        dziecko: Child,
        pisz_fd: Option<i32>,
        czyt_fd: Option<i32>,
        kod_wyjscia: Option<i32>,
    }

    impl Potok {
        pub fn nowy(argv: &[String], err: &File) -> Result<Self, Blad> {
            let Some(program) = argv.first() else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "brak programu do uruchomienia",
                ));
            };
            let (do_chrome, my_pisz) = utworz_potok()?;
            let (my_czyt, od_chrome) = match utworz_potok() {
                Ok(para) => para,
                Err(e) => {
                    zamknij_fd(do_chrome);
                    zamknij_fd(my_pisz);
                    return Err(e);
                }
            };
            let mut cmd = Command::new(program.as_str());
            cmd.args(&argv[1..]);
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            let err_kopia = match err.try_clone() {
                Ok(f) => f,
                Err(e) => {
                    zamknij_fd(do_chrome);
                    zamknij_fd(my_pisz);
                    zamknij_fd(my_czyt);
                    zamknij_fd(od_chrome);
                    return Err(Blad::bez_sciezki(e));
                }
            };
            cmd.stderr(Stdio::from(err_kopia));
            // SAFETY: pre_exec uruchamia tylko async-signal-safe dup2 na deskryptorach potoków.
            unsafe {
                cmd.pre_exec(move || {
                    // SAFETY: dup2 kopiuje odczyt potoku na fd 3 przed exec.
                    let r1 = unsafe { dup2(do_chrome, 3) };
                    if r1 < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // SAFETY: dup2 kopiuje zapis potoku na fd 4 przed exec.
                    let r2 = unsafe { dup2(od_chrome, 4) };
                    if r2 < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // SAFETY: fcntl czysci FD_CLOEXEC na fd 3, gdy dup2 nic nie zmienil.
                    if unsafe { fcntl(3, 2, 0) } < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // SAFETY: fcntl czysci FD_CLOEXEC na fd 4.
                    if unsafe { fcntl(4, 2, 0) } < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let wynik = cmd.spawn();
            zamknij_fd(do_chrome);
            zamknij_fd(od_chrome);
            match wynik {
                Ok(dziecko) => Ok(Self {
                    dziecko,
                    pisz_fd: Some(my_pisz),
                    czyt_fd: Some(my_czyt),
                    kod_wyjscia: None,
                }),
                Err(e) => {
                    zamknij_fd(my_pisz);
                    zamknij_fd(my_czyt);
                    Err(Blad::systemu(e, Path::new(program.as_str())))
                }
            }
        }

        pub fn pisz(&mut self, dane: &[u8]) -> Result<(), Blad> {
            let Some(fd) = self.pisz_fd else {
                return Err(Blad::bez_sciezki(std::io::Error::from_raw_os_error(9)));
            };
            let mut zapisane = 0usize;
            while zapisane < dane.len() {
                // SAFETY: fd jest otwartym końcem zapisu, wskaźnik obejmuje pozostałe bajty.
                let n = unsafe {
                    write(
                        fd,
                        dane[zapisane..].as_ptr().cast::<c_void>(),
                        dane.len() - zapisane,
                    )
                };
                if n < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(Blad::bez_sciezki(e));
                }
                if n == 0 {
                    return Err(Blad::bez_sciezki(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "write zero bytes",
                    )));
                }
                zapisane += n as usize;
            }
            Ok(())
        }

        pub fn kawalek(&mut self, zostalo: f64) -> Result<Option<Vec<u8>>, Blad> {
            let Some(fd) = self.czyt_fd else {
                return Ok(Some(Vec::new()));
            };
            let mut ms = (zostalo * 1000.0).ceil();
            if !ms.is_finite() || ms > i32::MAX as f64 {
                ms = i32::MAX as f64;
            }
            if ms < 0.0 {
                ms = 0.0;
            }
            let mut pfd = PollFd {
                fd,
                events: 1,
                revents: 0,
            };
            loop {
                // SAFETY: pfd wskazuje strukturę pollfd z otwartym deskryptorem.
                let r = unsafe { poll(&mut pfd, 1, ms as i32) };
                if r < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(Blad::bez_sciezki(e));
                }
                if r == 0 {
                    return Ok(None);
                }
                break;
            }
            let PollFd {
                fd: _,
                events: _,
                revents,
            } = pfd;
            if revents == 0 {
                return Ok(None);
            }
            let mut bufor = vec![0u8; 1 << 20];
            loop {
                // SAFETY: fd jest otwartym końcem odczytu, bufor ma podaną długość.
                let n = unsafe { read(fd, bufor.as_mut_ptr().cast::<c_void>(), bufor.len()) };
                if n < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(Blad::bez_sciezki(e));
                }
                bufor.truncate(n as usize);
                return Ok(Some(bufor));
            }
        }

        pub fn poll(&mut self) -> Option<i32> {
            if let Some(k) = self.kod_wyjscia {
                return Some(k);
            }
            match self.dziecko.try_wait() {
                Ok(Some(status)) => {
                    let k = jarvo_rdzen::fundament::proces::kod(status);
                    self.kod_wyjscia = Some(k);
                    Some(k)
                }
                _ => None,
            }
        }

        pub fn zamknij(&mut self) -> Result<(), Blad> {
            if let Some(fd) = self.pisz_fd.take() {
                zamknij_fd(fd);
            }
            if let Some(fd) = self.czyt_fd.take() {
                zamknij_fd(fd);
            }
            if self.kod_wyjscia.is_none() {
                let start = Instant::now();
                loop {
                    match self.dziecko.try_wait() {
                        Ok(Some(status)) => {
                            self.kod_wyjscia = Some(jarvo_rdzen::fundament::proces::kod(status));
                            break;
                        }
                        Ok(None) => {
                            if start.elapsed() >= Duration::from_secs(5) {
                                let _ = self.dziecko.kill();
                                let _ = self.dziecko.wait();
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            }
            Ok(())
        }
    }

    impl Drop for Potok {
        fn drop(&mut self) {
            let _ = self.zamknij();
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::io::{Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;

    #[repr(C)]
    struct SecurityAttributes {
        n_length: Dword,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: Bool,
    }

    const HANDLE_FLAG_INHERIT: Dword = 1;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[link(name = "kernel32")]
    // SAFETY: deklaracje CreatePipe i SetHandleInformation z kernel32 używane z poprawnymi uchwytami.
    unsafe extern "system" {
        #[link_name = "CreatePipe"]
        fn create_pipe(
            ph_read_pipe: *mut Handle,
            ph_write_pipe: *mut Handle,
            lp_pipe_attributes: *const SecurityAttributes,
            n_size: Dword,
        ) -> Bool;
        #[link_name = "SetHandleInformation"]
        fn set_handle_information(h_object: Handle, dw_mask: Dword, dw_flags: Dword) -> Bool;
    }

    fn utworz_potok() -> Result<(OwnedHandle, OwnedHandle), Blad> {
        let atrybuty = SecurityAttributes {
            n_length: std::mem::size_of::<SecurityAttributes>() as Dword,
            lp_security_descriptor: std::ptr::null_mut(),
            b_inherit_handle: 1,
        };
        let mut odczyt: Handle = std::ptr::null_mut();
        let mut zapis: Handle = std::ptr::null_mut();
        // SAFETY: CreatePipe zapisuje dwa uchwyty pod poprawne wskaźniki i ustawia dziedziczenie z atrybutów.
        let wynik = unsafe { create_pipe(&mut odczyt, &mut zapis, &atrybuty, 0) };
        if wynik == 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        // SAFETY: CreatePipe zwrócił dwa ważne uchwyty; OwnedHandle przejmuje ich własność.
        let odczyt = unsafe { OwnedHandle::from_raw_handle(odczyt) };
        // SAFETY: drugi ważny uchwyt z CreatePipe.
        let zapis = unsafe { OwnedHandle::from_raw_handle(zapis) };
        Ok((odczyt, zapis))
    }

    fn nie_dziedzicz(uchwyt: RawHandle) -> Result<(), Blad> {
        // SAFETY: uchwyt pochodzi z CreatePipe i należy do bieżącego procesu.
        let ok = unsafe { set_handle_information(uchwyt, HANDLE_FLAG_INHERIT, 0) };
        if ok == 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        Ok(())
    }

    pub struct Potok {
        dziecko: Child,
        pisz: Option<File>,
        odbiornik: Receiver<Vec<u8>>,
        watek: Option<JoinHandle<()>>,
        kod_wyjscia: Option<i32>,
    }

    impl Potok {
        pub fn nowy(argv: &[String], err: &File) -> Result<Self, Blad> {
            let (do_chrome, my_pisz_h) = utworz_potok()?;
            let (my_czyt_h, od_chrome) = utworz_potok()?;
            nie_dziedzicz(my_pisz_h.as_raw_handle())?;
            nie_dziedzicz(my_czyt_h.as_raw_handle())?;
            let pisz_plik = File::from(my_pisz_h);
            let czyt_plik = File::from(my_czyt_h);
            let do_chrome_wart = do_chrome.as_raw_handle() as usize;
            let od_chrome_wart = od_chrome.as_raw_handle() as usize;
            let mut argv2 = argv.to_vec();
            if let Some(ostatni) = argv2.pop() {
                argv2.push(format!(
                    "--remote-debugging-io-pipes={do_chrome_wart},{od_chrome_wart}"
                ));
                argv2.push(ostatni);
            }
            if argv2.is_empty() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "brak programu do uruchomienia",
                ));
            }
            let mut cmd = Command::new(&argv2[0]);
            cmd.args(&argv2[1..]);
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            let err_kopia = err.try_clone().map_err(Blad::bez_sciezki)?;
            cmd.stderr(Stdio::from(err_kopia));
            cmd.creation_flags(CREATE_NO_WINDOW);
            let wynik = cmd.spawn();
            drop(do_chrome);
            drop(od_chrome);
            match wynik {
                Ok(mut dziecko) => {
                    let (nadawca, odbiornik) = mpsc::channel::<Vec<u8>>();
                    let watek = std::thread::Builder::new()
                        .name("jarvo-schemat-cdp".to_owned())
                        .spawn(move || {
                            let mut plik = czyt_plik;
                            loop {
                                let mut bufor = vec![0u8; 1 << 20];
                                match plik.read(&mut bufor) {
                                    Ok(0) => {
                                        let _ = nadawca.send(Vec::new());
                                        break;
                                    }
                                    Ok(n) => {
                                        bufor.truncate(n);
                                        if nadawca.send(bufor).is_err() {
                                            break;
                                        }
                                    }
                                    Err(_) => {
                                        let _ = nadawca.send(Vec::new());
                                        break;
                                    }
                                }
                            }
                        });
                    match watek {
                        Ok(watek) => Ok(Self {
                            dziecko,
                            pisz: Some(pisz_plik),
                            odbiornik,
                            watek: Some(watek),
                            kod_wyjscia: None,
                        }),
                        Err(e) => {
                            drop(pisz_plik);
                            let _ = dziecko.kill();
                            let _ = dziecko.wait();
                            Err(Blad::bez_sciezki(e))
                        }
                    }
                }
                Err(e) => {
                    drop(pisz_plik);
                    drop(czyt_plik);
                    Err(Blad::systemu(e, Path::new(&argv[0])))
                }
            }
        }

        pub fn pisz(&mut self, dane: &[u8]) -> Result<(), Blad> {
            let Some(plik) = self.pisz.as_mut() else {
                return Err(Blad::bez_sciezki(std::io::Error::from_raw_os_error(9)));
            };
            plik.write_all(dane).map_err(Blad::bez_sciezki)
        }

        pub fn kawalek(&mut self, zostalo: f64) -> Result<Option<Vec<u8>>, Blad> {
            let czas = if zostalo.is_finite() && zostalo > 0.0 {
                Duration::from_secs_f64(zostalo)
            } else {
                Duration::ZERO
            };
            match self.odbiornik.recv_timeout(czas) {
                Ok(dane) => Ok(Some(dane)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => Ok(Some(Vec::new())),
            }
        }

        pub fn poll(&mut self) -> Option<i32> {
            if let Some(k) = self.kod_wyjscia {
                return Some(k);
            }
            match self.dziecko.try_wait() {
                Ok(Some(status)) => {
                    let k = jarvo_rdzen::fundament::proces::kod(status);
                    self.kod_wyjscia = Some(k);
                    Some(k)
                }
                _ => None,
            }
        }

        fn zabij_drzewo(&mut self) {
            let system_root = std::env::var_os("SystemRoot")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let taskkill = system_root.join("System32").join("taskkill.exe");
            let pid = self.dziecko.id();
            let mut cmd = Command::new(&taskkill);
            cmd.arg("/PID")
                .arg(pid.to_string())
                .arg("/T")
                .arg("/F")
                .stdin(Stdio::null());
            let _ = jarvo_rdzen::fundament::proces::proba(&mut cmd, Duration::from_secs(15));
            let _ = self.dziecko.kill();
            let _ = self.dziecko.wait();
        }

        pub fn zamknij(&mut self) -> Result<(), Blad> {
            let _ = self.pisz.take();
            if self.kod_wyjscia.is_none() {
                let start = Instant::now();
                loop {
                    match self.dziecko.try_wait() {
                        Ok(Some(status)) => {
                            self.kod_wyjscia = Some(jarvo_rdzen::fundament::proces::kod(status));
                            break;
                        }
                        Ok(None) => {
                            if start.elapsed() >= Duration::from_secs(5) {
                                self.zabij_drzewo();
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            }
            if let Some(watek) = self.watek.take() {
                let start = Instant::now();
                loop {
                    if watek.is_finished() {
                        let _ = watek.join();
                        break;
                    }
                    if start.elapsed() >= Duration::from_secs(5) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Ok(())
        }
    }

    impl Drop for Potok {
        fn drop(&mut self) {
            let _ = self.zamknij();
        }
    }
}

#[cfg(unix)]
use posix::Potok;
#[cfg(windows)]
use win::Potok;

fn jako_obiekt(v: &Value) -> Result<&Map<String, Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn pole_obiektu<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn indeksuj(v: &Value, klucz: &str) -> Result<Value, Blad> {
    match v {
        Value::Object(m) => match m.get(klucz) {
            Some(x) => Ok(x.clone()),
            None => Err(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        },
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str".to_owned(),
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'".to_owned(),
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn id_rowne(v: Option<&Value>, nr: u64) -> bool {
    match v {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i >= 0 && i as u64 == nr
            } else if let Some(u) = n.as_u64() {
                u == nr
            } else if let Some(f) = n.as_f64() {
                f == nr as f64
            } else {
                false
            }
        }
        Some(Value::Bool(b)) => (*b && nr == 1) || (!*b && nr == 0),
        _ => false,
    }
}

fn rowna_py(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(fx), Some(fy)) => fx == fy,
            _ => false,
        },
        (Value::Bool(x), Value::Number(y)) => {
            y.as_f64() == Some(if *x { 1.0 } else { 0.0 })
        }
        (Value::Number(x), Value::Bool(y)) => {
            x.as_f64() == Some(if *y { 1.0 } else { 0.0 })
        }
        _ => false,
    }
}

fn rowna_opcja(v: Option<&Value>, wzor: &Value) -> bool {
    match v {
        Some(x) => rowna_py(x, wzor),
        None => rowna_py(&Value::Null, wzor),
    }
}

fn parsuj_wiadomosc(wiadomosc: &[u8]) -> Result<Value, Blad> {
    let tekst = match std::str::from_utf8(wiadomosc) {
        Ok(t) => t,
        Err(e) => {
            let blad = Blad::utf8(wiadomosc, e);
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, blad.to_string()));
        }
    };
    serde_json::from_str::<Value>(tekst)
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))
}

struct Cdp<'a> {
    potok: &'a mut Potok,
    bufor: Vec<u8>,
    numer: u64,
    start: Instant,
    limit: f64,
}

impl<'a> Cdp<'a> {
    fn nowy(potok: &'a mut Potok, limit: f64) -> Self {
        Self {
            potok,
            bufor: Vec::new(),
            numer: 0,
            start: Instant::now(),
            limit,
        }
    }

    fn czytaj(&mut self) -> Result<Value, Blad> {
        loop {
            let pozycja = self.bufor.iter().position(|&b| b == 0);
            if let Some(i) = pozycja {
                let wiadomosc: Vec<u8> = self.bufor.drain(..=i).collect();
                return parsuj_wiadomosc(&wiadomosc[..wiadomosc.len() - 1]);
            }
            let zostalo = self.limit - self.start.elapsed().as_secs_f64();
            if zostalo <= 0.0 {
                return Err(Blad::komunikat(
                    Rodzaj::Runtime,
                    format!("brak odpowiedzi w {} s", format_g(self.limit)),
                ));
            }
            match self.potok.kawalek(zostalo)? {
                None => continue,
                Some(dane) if dane.is_empty() => {
                    let kod = self.potok.poll();
                    let opis = match kod {
                        Some(k) => k.to_string(),
                        None => "None".to_owned(),
                    };
                    return Err(Blad::komunikat(
                        Rodzaj::Runtime,
                        format!("przeglądarka zakończyła pracę (kod {opis})"),
                    ));
                }
                Some(dane) => self.bufor.extend_from_slice(&dane),
            }
        }
    }

    fn wyslij(
        &mut self,
        metoda: &str,
        sesja: Option<&Value>,
        params: Vec<(&str, Value)>,
    ) -> Result<u64, Blad> {
        self.numer += 1;
        let numer = self.numer;
        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), Value::from(numer));
        mapa.insert("method".to_owned(), Value::String(metoda.to_owned()));
        let mut obiekt_params = Map::new();
        for (klucz, wartosc) in params {
            obiekt_params.insert(klucz.to_owned(), wartosc);
        }
        mapa.insert("params".to_owned(), Value::Object(obiekt_params));
        if let Some(s) = sesja
            && prawdziwa(s)
        {
            mapa.insert("sessionId".to_owned(), s.clone());
        }
        let tekst = dumps(&Value::Object(mapa), true, false, None);
        let mut dane = tekst.into_bytes();
        dane.push(0);
        self.potok.pisz(&dane)?;
        Ok(numer)
    }

    fn wywolaj(
        &mut self,
        metoda: &str,
        sesja: Option<&Value>,
        params: Vec<(&str, Value)>,
    ) -> Result<Value, Blad> {
        let nr = self.wyslij(metoda, sesja, params)?;
        loop {
            let m = self.czytaj()?;
            let mapa = jako_obiekt(&m)?;
            if id_rowne(mapa.get("id"), nr) {
                if mapa.contains_key("error") {
                    let blad = mapa.get("error").cloned().unwrap_or(Value::Null);
                    let komunikat = pole_obiektu(&blad, "message")?
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "None".to_owned());
                    return Err(Blad::komunikat(
                        Rodzaj::Runtime,
                        format!("{metoda}: {komunikat}"),
                    ));
                }
                return Ok(mapa
                    .get("result")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new())));
            }
        }
    }
}

fn wykonaj_cdp(
    potok: &mut Potok,
    url: &str,
    w: u32,
    h: u32,
    limit: f64,
) -> Result<Vec<u8>, Blad> {
    let mut cdp = Cdp::nowy(potok, limit);
    let cel_wynik = cdp.wywolaj(
        "Target.createTarget",
        None,
        vec![("url", Value::String("about:blank".to_owned()))],
    )?;
    let cel = indeksuj(&cel_wynik, "targetId")?;
    let sesja_wynik = cdp.wywolaj(
        "Target.attachToTarget",
        None,
        vec![("targetId", cel), ("flatten", Value::Bool(true))],
    )?;
    let sesja = indeksuj(&sesja_wynik, "sessionId")?;
    cdp.wywolaj("Page.enable", Some(&sesja), Vec::new())?;
    cdp.wywolaj(
        "Emulation.setDeviceMetricsOverride",
        Some(&sesja),
        vec![
            ("width", Value::from(w)),
            ("height", Value::from(h)),
            ("deviceScaleFactor", Value::from(2u32)),
            ("mobile", Value::Bool(false)),
        ],
    )?;
    let nr = cdp.wyslij(
        "Page.navigate",
        Some(&sesja),
        vec![("url", Value::String(url.to_owned()))],
    )?;
    let mut zaladowana = false;
    let mut odpowiedz = false;
    while !(zaladowana && odpowiedz) {
        let m = cdp.czytaj()?;
        let mapa = jako_obiekt(&m)?;
        if id_rowne(mapa.get("id"), nr) {
            let ma_blad = mapa.contains_key("error");
            let warunek = if ma_blad {
                true
            } else {
                let res = mapa
                    .get("result")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let res_obj = jako_obiekt(&res)?;
                let et = res_obj
                    .get("errorText")
                    .cloned()
                    .unwrap_or(Value::Null);
                prawdziwa(&et)
            };
            if warunek {
                let blad_val = mapa.get("error").cloned().unwrap_or(Value::Null);
                let wybor = if prawdziwa(&blad_val) {
                    blad_val
                } else {
                    let res = indeksuj(&m, "result")?;
                    indeksuj(&res, "errorText")?
                };
                return Err(Blad::komunikat(
                    Rodzaj::Runtime,
                    format!("Page.navigate: {}", tekst_pythona(&wybor)),
                ));
            }
            odpowiedz = true;
        } else if mapa
            .get("method")
            .is_some_and(|v| matches!(v, Value::String(s) if s.as_str() == "Page.loadEventFired"))
            && rowna_opcja(mapa.get("sessionId"), &sesja)
        {
            zaladowana = true;
        }
    }
    let zrzut = cdp.wywolaj(
        "Page.captureScreenshot",
        Some(&sesja),
        vec![("format", Value::String("png".to_owned()))],
    )?;
    let dane = indeksuj(&zrzut, "data")?;
    let _ = cdp.wyslij("Browser.close", None, Vec::new());
    dekoduj_base64(&dane)
}

fn zrzut_cdp(
    przegladarka: &str,
    url: &str,
    w: u32,
    h: u32,
    profil: &str,
    err: &File,
    limit: f64,
) -> Result<Vec<u8>, Blad> {
    let mut argv: Vec<String> = vec![
        przegladarka.to_owned(),
        "--headless=new".to_owned(),
        "--remote-debugging-pipe".to_owned(),
    ];
    if !WINDOWS {
        argv.push("--no-sandbox".to_owned());
    }
    argv.extend([
        "--disable-gpu".to_owned(),
        "--hide-scrollbars".to_owned(),
        "--no-first-run".to_owned(),
        "--disable-extensions".to_owned(),
        "--disable-background-networking".to_owned(),
        "--disable-component-update".to_owned(),
        "--disable-sync".to_owned(),
        format!("--window-size={w},{h}"),
        format!("--user-data-dir={profil}"),
        "about:blank".to_owned(),
    ]);
    let mut potok = Potok::nowy(&argv, err)?;
    let wynik = wykonaj_cdp(&mut potok, url, w, h, limit);
    let zamkniecie = potok.zamknij();
    match zamkniecie {
        Err(e) => Err(e),
        Ok(()) => wynik,
    }
}

fn czytaj_bledy(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let surowe = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&surowe);
    let przyciete = system::py_strip(&tekst);
    let znaki: Vec<char> = przyciete.chars().collect();
    let start = znaki.len().saturating_sub(300);
    Ok(znaki[start..].iter().copied().collect())
}

fn lapany_renderuj(e: &Blad) -> bool {
    match e {
        Blad::System { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::Runtime
                | Rodzaj::BrakDomu
                | Rodzaj::ZlaWartosc
                | Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
        ),
        _ => false,
    }
}

fn lapany_obsluz(e: &Blad) -> bool {
    match e {
        Blad::System { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::Runtime
                | Rodzaj::BrakDomu
                | Rodzaj::Timeout
                | Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
        ),
        _ => false,
    }
}

/// Renderuje SVG do PNG i zwraca ścieżkę pliku (jak `renderuj` z oryginału).
pub fn renderuj(
    svg: &str,
    tytul: &str,
    katalog: &Path,
    przegladarka: Option<&str>,
) -> Result<PathBuf, Blad> {
    let przegladarka = match przegladarka {
        Some(p) if !p.is_empty() => p.to_owned(),
        _ => match chromium() {
            Some(p) => p,
            None => {
                let komunikat = match std::env::var_os("JARVO_CHROME_BRAK") {
                    Some(v) if !v.is_empty() => v.to_string_lossy().into_owned(),
                    _ => {
                        if WINDOWS {
                            "brak Chrome ani Edge (ustaw JARVO_CHROMIUM)".to_owned()
                        } else {
                            "brak Chromium w kontenerze".to_owned()
                        }
                    }
                };
                return Err(Blad::komunikat(Rodzaj::Runtime, komunikat));
            }
        },
    };
    let (w, h) = wymiary(svg)?;
    let katalog = system::pathlib(katalog.as_os_str());
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let czas = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let nazwa = format!("{czas}-{}.png", slug(tytul));
    let out = system::pathlib(katalog.join(&nazwa).as_os_str());
    let png = {
        let tmp = KatalogTymczasowy::nowy()?;
        let tmp_tekst = system::pathlib(tmp.sciezka.as_os_str())
            .to_string_lossy()
            .into_owned();
        let src = system::pathlib(tmp.sciezka.join("schemat.html").as_os_str());
        let html = strona(svg, w, h)?;
        fs::write(&src, html.as_bytes()).map_err(|e| Blad::systemu(e, &src))?;
        let bledy = system::pathlib(tmp.sciezka.join("stderr.txt").as_os_str());
        let profil = format!("{tmp_tekst}/profil");
        let wynik = (|| -> Result<Vec<u8>, Blad> {
            let err = File::create(&bledy).map_err(|e| Blad::systemu(e, &bledy))?;
            let url = as_uri(&src)?;
            zrzut_cdp(&przegladarka, &url, w, h, &profil, &err, 60.0)
        })();
        match wynik {
            Ok(png) => png,
            Err(e) if lapany_renderuj(&e) => {
                let ogon = czytaj_bledy(&bledy)?;
                return Err(Blad::komunikat(
                    Rodzaj::Runtime,
                    format!("Chromium nie zrobił zrzutu: {e}; {ogon}"),
                ));
            }
            Err(e) => return Err(e),
        }
    };
    fs::write(&out, &png).map_err(|e| Blad::systemu(e, &out))?;
    if !pelny_png(&out) {
        match fs::remove_file(&out) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Blad::systemu(e, &out)),
        }
        return Err(Blad::komunikat(
            Rodzaj::Runtime,
            "Chromium nie zrobił zrzutu: niepełny PNG",
        ));
    }
    Ok(out)
}

fn obiekt_bledu(tresc: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("error".to_owned(), Value::String(tresc.to_owned()));
    Value::Object(mapa)
}

/// Handler narzędzia: walidacja, render, wynik JSON z linią MEDIA:.
pub fn obsluz(args: &Value, hermes_home: Option<&Path>) -> Result<Value, Blad> {
    let mapa = if prawdziwa(args) {
        match args {
            Value::Object(m) => Some(m),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                ));
            }
        }
    } else {
        None
    };
    let svg = match mapa.and_then(|m| m.get("svg")) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let tytul_tekst = match mapa.and_then(|m| m.get("tytul")) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "schemat".to_owned(),
    };
    let tytul = system::py_strip(&tytul_tekst).to_owned();
    if !zawiera_svg(&svg) {
        return Ok(obiekt_bledu("Podaj kod SVG (element <svg> … </svg>)."));
    }
    let dlugosc = svg.chars().count();
    if dlugosc > MAX_ZNAKOW {
        return Ok(obiekt_bledu(&format!(
            "SVG ma {dlugosc} znaków (maks. {MAX_ZNAKOW}): uprość rysunek."
        )));
    }
    let render = (|| -> Result<PathBuf, Blad> {
        let katalog = katalog_schematow(hermes_home)?;
        renderuj(&svg, &tytul, &katalog, None)
    })();
    let png = match render {
        Ok(p) => p,
        Err(e) if lapany_obsluz(&e) => {
            return Ok(obiekt_bledu(&format!(
                "Nie udało się narysować schematu: {e}"
            )));
        }
        Err(e) => return Err(e),
    };
    let sciezka = as_posix(&png);
    let (w, h) = wymiary(&svg)?;
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("plik".to_owned(), Value::String(sciezka.clone()));
    wynik.insert("rozmiar".to_owned(), Value::String(format!("{w}×{h}")));
    wynik.insert(
        "media".to_owned(),
        Value::String(format!("MEDIA:{sciezka}")),
    );
    wynik.insert(
        "dalej".to_owned(),
        Value::String(format!(
            "Wklej do odpowiedzi linię MEDIA:{sciezka} i jedno zdanie, co pokazuje „{tytul}”. Popraw rysunek, jeśli tekst wychodzi poza ramki."
        )),
    );
    Ok(Value::Object(wynik))
}

/// `obsluz` z katalogiem HERMES_HOME podanym przez wtyczkę (pusta ścieżka = HERMES_HOME procesu).
pub fn schemat(home: &Path, args: &Value) -> Result<Value, Blad> {
    let hermes_home = if home.as_os_str().is_empty() {
        None
    } else {
        Some(home)
    };
    obsluz(args, hermes_home)
}
