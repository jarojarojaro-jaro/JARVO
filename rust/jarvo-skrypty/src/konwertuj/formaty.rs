//! Formaty, rozmiary, strony i ścieżki wyniku konwertera plików.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use jarvo_fundament::json::parsuj;
use jarvo_fundament::sciezka::{
    nazwa_path, rodzic_pathlib, z_nazwa as z_nazwa_sciezki, zlacz,
};

use super::narzedzia::Blad;

/// (format, grupa, nazwa, opis) w kolejności `FORMATY` z oryginału.
pub(crate) const FORMATY: &[(&str, &str, &str, &str)] = &[
    ("jpg", "obraz", "JPG", "zdjęcia, mały plik"),
    ("png", "obraz", "PNG", "bez strat, przezroczystość"),
    ("webp", "obraz", "WebP", "mały, na strony"),
    ("avif", "obraz", "AVIF", "najmniejszy"),
    ("heic", "obraz", "HEIC", "zdjęcia z iPhone'a"),
    ("gif", "obraz", "GIF", "animacja"),
    ("tiff", "obraz", "TIFF", "do druku"),
    ("bmp", "obraz", "BMP", "bez kompresji"),
    ("ico", "obraz", "ICO", "ikona strony"),
    ("tga", "obraz", "TGA", "grafika gier"),
    ("ppm", "obraz", "PPM", "surowy obraz"),
    ("qoi", "obraz", "QOI", "szybki, bez strat"),
    ("psd", "obraz", "PSD", "Photoshop"),
    ("svg", "obraz", "SVG", "grafika wektorowa"),
    ("mp4", "wideo", "MP4", "działa wszędzie"),
    ("mov", "wideo", "MOV", "Apple"),
    ("webm", "wideo", "WebM", "na strony"),
    ("mkv", "wideo", "MKV", "kontener"),
    ("avi", "wideo", "AVI", "stary format"),
    ("mp3", "audio", "MP3", "działa wszędzie"),
    ("wav", "audio", "WAV", "bez kompresji"),
    ("m4a", "audio", "M4A", "Apple"),
    ("aac", "audio", "AAC", "sam dźwięk AAC"),
    ("ogg", "audio", "OGG", "Vorbis"),
    ("opus", "audio", "Opus", "najmniejszy"),
    ("flac", "audio", "FLAC", "bez strat"),
    ("pdf", "pdf", "PDF", "do druku i wysyłki"),
    ("docx", "dokument", "DOCX", "Word"),
    ("doc", "dokument", "DOC", "stary Word"),
    ("odt", "dokument", "ODT", "LibreOffice"),
    ("rtf", "dokument", "RTF", "prosty edytor"),
    ("epub", "dokument", "EPUB", "e-book"),
    ("md", "tekst", "Markdown", "notatki"),
    ("html", "tekst", "HTML", "strona"),
    ("txt", "tekst", "TXT", "sam tekst"),
    ("xlsx", "arkusz", "XLSX", "Excel"),
    ("xls", "arkusz", "XLS", "stary Excel"),
    ("ods", "arkusz", "ODS", "LibreOffice"),
    ("csv", "arkusz", "CSV", "tabela tekstem"),
    ("pptx", "prezentacja", "PPTX", "PowerPoint"),
    ("ppt", "prezentacja", "PPT", "stary PowerPoint"),
    ("odp", "prezentacja", "ODP", "LibreOffice"),
    ("srt", "napisy", "SRT", "napisy do filmu"),
    ("vtt", "napisy", "VTT", "napisy na strony"),
    ("ass", "napisy", "ASS", "napisy ze stylem"),
    ("glb", "model", "GLB", "model 3D"),
    ("stl", "model", "STL", "druk 3D"),
    ("obj", "model", "OBJ", "programy 3D"),
    ("ttf", "czcionka", "TTF", "czcionka w programach"),
    ("otf", "czcionka", "OTF", "czcionka w programach"),
    ("woff2", "czcionka", "WOFF2", "czcionka na strony"),
    ("woff", "czcionka", "WOFF", "czcionka na stare strony"),
];

pub(crate) const ALIASY: &[(&str, &str)] = &[
    ("jpeg", "jpg"),
    ("jpe", "jpg"),
    ("jfif", "jpg"),
    ("tif", "tiff"),
    ("heif", "heic"),
    ("htm", "html"),
    ("markdown", "md"),
    ("m4v", "mp4"),
    ("text", "txt"),
    ("oga", "ogg"),
    ("psb", "psd"),
];

pub(crate) const GRUPY: &[&str] = &[
    "obraz",
    "wideo",
    "audio",
    "pdf",
    "dokument",
    "tekst",
    "arkusz",
    "prezentacja",
    "napisy",
    "model",
    "czcionka",
];

pub(crate) const PRZEJSCIOWE: &[&str] = &["html", "pdf", "png", "docx"];
pub(crate) const MAX_KROKOW: usize = 3;
pub(crate) const MAX_STRON: i64 = 200;
/// Koniec zakresu `--strony 5-`, gdy liczby stron w PDF nie da się odczytać.
const OSTATNIA_STRONA: i64 = 100_000;
pub(crate) const WIDEO: &[&str] = &["mp4", "mov", "webm", "mkv", "avi"];
pub(crate) const AUDIO: &[&str] = &["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac"];
pub(crate) const FF_BEZ_METADANYCH: &[&str] = &["-map_metadata", "-1", "-map_chapters", "-1", "-fflags", "+bitexact"];

#[derive(Debug, Clone)]
pub(crate) struct Opcje {
    pub jakosc: Option<i64>,
    pub rozmiar: Option<String>,
    pub strony: Option<String>,
    pub dpi: i64,
    pub zasoby: Option<PathBuf>,
}

impl Default for Opcje {
    fn default() -> Self {
        Self::domyslne()
    }
}

impl Opcje {
    pub(crate) fn domyslne() -> Self {
        Self {
            jakosc: None,
            rozmiar: None,
            strony: None,
            dpi: 150,
            zasoby: None,
        }
    }

    pub(crate) fn zmienia(&self) -> bool {
        self.jakosc.is_some() || self.rozmiar.as_deref().is_some_and(|r| !r.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Rozmiar {
    Dluzszy(i64),
    Krotszy(i64),
    Proc(f64),
    Pole(i64, i64),
}

pub(crate) fn format_info(fmt: &str) -> Option<(&'static str, &'static str, &'static str)> {
    FORMATY
        .iter()
        .find(|(f, _, _, _)| *f == fmt)
        .map(|(_, g, n, o)| (*g, *n, *o))
}

pub(crate) fn format_znany(fmt: &str) -> bool {
    FORMATY.iter().any(|(f, _, _, _)| *f == fmt)
}

pub(crate) fn indeks_formatu(fmt: &str) -> Option<usize> {
    FORMATY.iter().position(|(f, _, _, _)| *f == fmt)
}

pub(crate) fn indeks_grupy(grupa: &str) -> Option<usize> {
    GRUPY.iter().position(|g| *g == grupa)
}

pub(crate) fn norm(fmt: &str) -> String {
    let f = fmt.trim().to_lowercase();
    let f = f.trim_start_matches('.');
    ALIASY
        .iter()
        .find(|(a, _)| *a == f)
        .map_or_else(|| f.to_owned(), |(_, b)| (*b).to_owned())
}

pub(crate) fn nazwa_pliku(p: &Path) -> String {
    nazwa_path(p)
}

/// `Path(p).suffix` z pathlib: `.bashrc` bez końcówki, `a.` z końcówką `.`, `a.tar.gz` z `.gz`.
pub(crate) fn sufiks(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    match nazwa.rfind('.') {
        Some(i) if i > 0 => nazwa[i..].to_owned(),
        _ => String::new(),
    }
}

/// `Path(p).stem` z pathlib.
pub(crate) fn rdzen(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    let s = sufiks(p);
    if s.is_empty() {
        nazwa
    } else {
        nazwa[..nazwa.len() - s.len()].to_owned()
    }
}

/// `Path(p).with_suffix(sufiks)`.
pub(crate) fn ze_sufiksem(p: &Path, nowy: &str) -> Result<PathBuf, Blad> {
    let nazwa = nazwa_path(p);
    if nazwa.is_empty() {
        return Err(Blad(format!("{} has an empty name", p.to_string_lossy())));
    }
    let bez = rdzen(p);
    let nowa_nazwa = format!("{bez}{nowy}");
    z_nazwa(p, &nowa_nazwa).map_err(|e| Blad(e.to_string()))
}

pub(crate) fn z_nazwa(p: &Path, nowa: &str) -> Result<PathBuf, Blad> {
    z_nazwa_sciezki(p, nowa).map_err(|e| Blad(e.to_string()))
}

pub(crate) fn format_pliku(p: &Path) -> Result<String, Blad> {
    let s = sufiks(p);
    let f = norm(&s);
    if !format_znany(&f) {
        let opis = if s.is_empty() {
            nazwa_path(p)
        } else {
            s
        };
        return Err(Blad(dw!(
            "Nie znam formatu „{opis}”. Formaty: jarvo skrypt konwertuj --formaty", "Unknown format “{opis}”. Formats: jarvo skrypt konwertuj --formaty"
        )));
    }
    Ok(f)
}

pub(crate) fn format_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    if !x.is_finite() {
        return if x.is_nan() {
            "nan".to_owned()
        } else if x.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    let precyzja: i32 = 6;
    let mut tekst = format!("{x:.5e}");
    // format!("{x:.5e}") daje np. "3.33333e-1" albo "5.00000e-1".
    let (mantysa, wykladnik) = match tekst.split_once('e') {
        Some((m, e)) => (m.to_owned(), e.parse::<i32>().unwrap_or(0)),
        None => (tekst.clone(), 0),
    };
    tekst = mantysa;
    let mantysa = tekst
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned();
    let mantysa = if mantysa.is_empty() || mantysa == "-" {
        "0".to_owned()
    } else {
        mantysa
    };
    if wykladnik < -4 || wykladnik >= precyzja {
        let znak = if wykladnik < 0 { '-' } else { '+' };
        let wartosc = wykladnik.abs();
        format!("{mantysa}e{znak}{wartosc:02}")
    } else {
        let miejsca = (precyzja - 1 - wykladnik).max(0) as usize;
        let zwykly = format!("{:.*}", miejsca, x);
        let zwykly = if miejsca > 0 { zwykly.trim_end_matches('0').trim_end_matches('.') } else { &zwykly };
        if zwykly.is_empty() || zwykly == "-0" {
            "0".to_owned()
        } else {
            zwykly.to_owned()
        }
    }
}

static RE_CALOSC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,5}$").unwrap());
static RE_P: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,5}p$").unwrap());
static RE_PROC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,3}(?:[.,]\d+)?%$").unwrap());
static RE_POLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,5})x(\d{1,5})$").unwrap());
static RE_STRONA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)(?:-(\d*))?$").unwrap());
static RE_BAZA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^krok\d+-\d+-").unwrap());

pub(crate) fn parse_rozmiar(s: Option<&str>) -> Result<Option<Rozmiar>, Blad> {
    let Some(s) = s else {
        return Ok(None);
    };
    if s.is_empty() {
        return Ok(None);
    }
    let t = s
        .trim()
        .to_lowercase()
        .replace(' ', "")
        .replace('×', "x");
    if RE_CALOSC.is_match(&t) {
        let n = parsuj::<i64>(&t)
            .ok_or_else(|| Blad(dw!("Zły --rozmiar „{s}”: 1080 (dłuższy bok), 720p (krótszy bok), 50% albo 1920x1080.", "Wrong --rozmiar “{s}”: use 1080 (longer side), 720p (shorter side), 50% or 1920x1080.")))?;
        return Ok(Some(Rozmiar::Dluzszy(n)));
    }
    if RE_P.is_match(&t) {
        let n = parsuj::<i64>(&t[..t.len() - 1])
            .ok_or_else(|| Blad(dw!("Zły --rozmiar „{s}”: 1080 (dłuższy bok), 720p (krótszy bok), 50% albo 1920x1080.", "Wrong --rozmiar “{s}”: use 1080 (longer side), 720p (shorter side), 50% or 1920x1080.")))?;
        return Ok(Some(Rozmiar::Krotszy(n)));
    }
    if RE_PROC.is_match(&t) {
        let liczba = t[..t.len() - 1].replace(',', ".");
        let v: f64 = parsuj::<f64>(&liczba)
            .ok_or_else(|| Blad(dw!("Zły --rozmiar „{s}”: 1080 (dłuższy bok), 720p (krótszy bok), 50% albo 1920x1080.", "Wrong --rozmiar “{s}”: use 1080 (longer side), 720p (shorter side), 50% or 1920x1080.")))?;
        return Ok(Some(Rozmiar::Proc(v.min(100.0))));
    }
    if let Some(m) = RE_POLE.captures(&t) {
        let w = parsuj::<i64>(&m[1]).unwrap_or(0);
        let h = parsuj::<i64>(&m[2]).unwrap_or(0);
        return Ok(Some(Rozmiar::Pole(w, h)));
    }
    Err(Blad(dw!(
        "Zły --rozmiar „{s}”: 1080 (dłuższy bok), 720p (krótszy bok), 50% albo 1920x1080.", "Wrong --rozmiar “{s}”: use 1080 (longer side), 720p (shorter side), 50% or 1920x1080."
    )))
}

pub(crate) fn nowy_rozmiar(w: i64, h: i64, spec: Option<Rozmiar>) -> (i64, i64) {
    let Some(spec) = spec else {
        return (w, h);
    };
    if w <= 0 || h <= 0 {
        return (w, h);
    }
    let wf = w as f64;
    let hf = h as f64;
    let k = match spec {
        Rozmiar::Dluzszy(n) => n as f64 / wf.max(hf),
        Rozmiar::Krotszy(n) => n as f64 / wf.min(hf),
        Rozmiar::Proc(p) => p / 100.0,
        Rozmiar::Pole(sw, sh) => (sw as f64 / wf).min(sh as f64 / hf),
    };
    let k = k.min(1.0);
    (
        (wf * k).round_ties_even().max(1.0) as i64,
        (hf * k).round_ties_even().max(1.0) as i64,
    )
}

pub(crate) fn skala_ffmpeg(spec: Option<Rozmiar>, parzyste: bool) -> String {
    let ev = |e: String| -> String {
        if parzyste {
            format!("trunc(({e})/2)*2")
        } else {
            e
        }
    };
    let Some(spec) = spec else {
        return if parzyste {
            "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned()
        } else {
            String::new()
        };
    };
    match spec {
        Rozmiar::Dluzszy(n) => {
            let lewy = ev(format!("min({n},iw)"));
            let prawy = ev(format!("min({n},ih)"));
            format!(
                "scale='if(gte(iw,ih),{lewy},-2)':'if(gte(iw,ih),-2,{prawy})':flags=lanczos"
            )
        }
        Rozmiar::Krotszy(n) => {
            let lewy = ev(format!("min({n},iw)"));
            let prawy = ev(format!("min({n},ih)"));
            format!(
                "scale='if(gte(iw,ih),-2,{lewy})':'if(gte(iw,ih),{prawy},-2)':flags=lanczos"
            )
        }
        Rozmiar::Proc(p) => {
            let p = p / 100.0;
            let p = format_g(p);
            format!(
                "scale='{}':'{}':flags=lanczos",
                ev(format!("iw*{p}")),
                ev(format!("ih*{p}"))
            )
        }
        Rozmiar::Pole(w, h) => {
            let div = if parzyste {
                ":force_divisible_by=2"
            } else {
                ""
            };
            format!(
                "scale='min({w},iw)':'min({h},ih)':force_original_aspect_ratio=decrease{div}:flags=lanczos"
            )
        }
    }
}

pub(crate) fn strony_lista(spec: Option<&str>, liczba: Option<i64>) -> Result<Option<Vec<i64>>, Blad> {
    let Some(spec) = spec else {
        return Ok(None);
    };
    if spec.is_empty() {
        return Ok(None);
    }
    let liczba = liczba.filter(|&l| l != 0);
    let mut out: Vec<i64> = Vec::new();
    for part in spec.replace(' ', "").split(',') {
        if part.is_empty() {
            continue;
        }
        let Some(m) = RE_STRONA.captures(part) else {
            return Err(Blad(dw!(
                "Złe --strony „{spec}”: np. 1-3,5 albo 4-", "Wrong --strony “{spec}”: e.g. 1-3,5 or 4-"
            )));
        };
        let a = parsuj::<i64>(&m[1])
            .ok_or_else(|| Blad(dw!("Złe --strony „{spec}”: np. 1-3,5 albo 4-", "Wrong --strony “{spec}”: e.g. 1-3,5 or 4-")))?;
        let b = match m.get(2) {
            None => a,
            Some(x) if x.as_str().is_empty() => a.max(liczba.unwrap_or(a)),
            Some(x) => parsuj::<i64>(x.as_str())
                .ok_or_else(|| Blad(dw!("Złe --strony „{spec}”: np. 1-3,5 albo 4-", "Wrong --strony “{spec}”: e.g. 1-3,5 or 4-")))?,
        };
        if a < 1 || b < a {
            return Err(Blad(dw!(
                "Złe --strony „{part}”: od 1, koniec nie przed początkiem", "Wrong --strony “{part}”: from 1, the end not before the start"
            )));
        }
        out.extend(a..=b.min(liczba.unwrap_or(OSTATNIA_STRONA.max(a))));
    }
    if let Some(liczba) = liczba {
        out.retain(|&x| x <= liczba);
        if out.is_empty() {
            return Err(Blad(dw!(
                "PDF ma {liczba} stron: --strony {spec} nie wybiera żadnej", "The PDF has {liczba} pages: --strony {spec} selects none"
            )));
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(Some(out))
}

pub(crate) fn wolna_sciezka(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let nazwa = nazwa_path(p);
    let stary = sufiks(p);
    let bez = if stary.is_empty() {
        nazwa.as_str()
    } else {
        &nazwa[..nazwa.len() - stary.len()]
    };
    let rodzic = rodzic_pathlib(p);
    let mut n = 2u64;
    loop {
        let nowa = format!("{bez}-{n}{stary}");
        let q = zlacz(&rodzic, &nowa);
        if !q.exists() {
            return q;
        }
        n += 1;
    }
}

pub(crate) fn cel_sciezka(
    src: &Path,
    na: &str,
    dst: Option<&Path>,
    katalog: Option<&Path>,
) -> Result<PathBuf, Blad> {
    if let Some(dst) = dst {
        let d = if norm(&sufiks(dst)) == na {
            dst.to_path_buf()
        } else {
            ze_sufiksem(dst, &format!(".{na}"))?
        };
        return Ok(wolna_sciezka(&d));
    }
    let katalog = katalog.map_or_else(|| rodzic_pathlib(src), Path::to_path_buf);
    let nazwa = format!("{}.{na}", rdzen(src));
    Ok(wolna_sciezka(&zlacz(&katalog, &nazwa)))
}

pub(crate) fn baza_kroku(p: &Path) -> String {
    RE_BAZA.replace(&rdzen(p), "").into_owned()
}

pub(crate) fn rozmiar_plikow(pliki: &[PathBuf]) -> i64 {
    pliki
        .iter()
        .filter(|p| p.exists())
        .map(|p| std::fs::metadata(p).map_or(0, |m| m.len() as i64))
        .sum()
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn okragle_liczby_zachowuja_zera() {
        for (x, tekst) in [
            (100_000.0, "100000"),
            (250_000.0, "250000"),
            (120.0, "120"),
            (2.5, "2.5"),
            (0.5, "0.5"),
            (1_000_000.0, "1e+06"),
            (-300_000.0, "-300000"),
        ] {
            assert_eq!(format_g(x), tekst);
        }
    }

    #[test]
    fn zakres_stron_konczy_sie_na_ostatniej_stronie() {
        assert_eq!(strony_lista(Some("1-9999999999"), Some(3)).unwrap(), Some(vec![1, 2, 3]));
        assert_eq!(strony_lista(Some("2-9999999999,1"), Some(3)).unwrap(), Some(vec![1, 2, 3]));
        assert!(strony_lista(Some("7-9999999999"), Some(3)).is_err());
        // liczba stron nieznana (nie ma czym jej odczytać)
        assert_eq!(strony_lista(Some("1-9999999999"), None).unwrap().unwrap().len(), 100_000);
        assert_eq!(strony_lista(Some("250000-9999999999"), None).unwrap(), Some(vec![250_000]));
    }
}
