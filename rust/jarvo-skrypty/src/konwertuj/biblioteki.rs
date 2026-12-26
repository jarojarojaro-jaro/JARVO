//! Zdjęcia (Pillow) i mniejszy PDF (pikepdf): styk bibliotek `konwertuj_model.py` w Pythonie z instalacji.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::formaty::{parse_rozmiar, Opcje, Rozmiar};
use super::narzedzia::{run, Blad};
use crate::ocr::{python_ze_zmiennej, wykonywalny, znajdz_styk};

/// Formaty czytane i zapisywane przez Pillow z pillow-heif (PSD tylko do odczytu, PDF tylko do zapisu).
const ZDJECIA: &[&str] = &[
    "jpg", "png", "webp", "avif", "gif", "tiff", "bmp", "ico", "tga", "ppm", "qoi", "psd", "heic",
];

fn styk() -> Option<PathBuf> {
    znajdz_styk("konwersja-plikow", "konwertuj_model.py")
}

fn python_narzedzi() -> Option<PathBuf> {
    python_ze_zmiennej("JARVO_TOOLS_PYTHON")
}

/// Python z Pillow: venv narzędzi floty, a na lekkiej instalacji bez niego Python Hermesa.
fn python_zdjec() -> Option<PathBuf> {
    let (w_venvie, obok) = if cfg!(windows) {
        ("Scripts/python.exe", "python.exe")
    } else {
        ("bin/python", "python")
    };
    let zmienna = |nazwa: &str| std::env::var_os(nazwa).filter(|v| !v.is_empty()).map(PathBuf::from);
    python_narzedzi()
        .or_else(|| zmienna("HERMES_SRC").map(|p| p.join(".venv").join(w_venvie)).filter(|p| wykonywalny(p)))
        .or_else(|| zmienna("JARVO_HERMES_BIN").map(|p| p.with_file_name(obok)).filter(|p| wykonywalny(p)))
}

fn zadanie(python: Option<PathBuf>, silnik: &str, mut z: Value) -> Result<(), Blad> {
    let (Some(python), Some(styk)) = (python, styk()) else {
        return Err(Blad(dw!("{silnik}: brak Pythona z instalacji Jarva", "{silnik}: Python from the Jarvo installation is missing")));
    };
    z["en"] = Value::Bool(super::narzedzia::angielski());
    let cmd = vec![
        python.to_string_lossy().into_owned(),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        styk.to_string_lossy().into_owned(),
    ];
    let r = run(&cmd, silnik, 1800, None, &[0], Some(&z.to_string()))?;
    let odp: Value = serde_json::from_str(r.stdout.trim())
        .map_err(|_| Blad(dw!("{silnik}: nieczytelna odpowiedź ({})", "{silnik}: unreadable response ({})", r.stdout.trim())))?;
    match odp.get("blad").and_then(Value::as_str) {
        Some(blad) => Err(Blad(format!("{silnik}: {blad}"))),
        None => Ok(()),
    }
}

fn rozmiar(opt: &Opcje) -> Result<Value, Blad> {
    Ok(match parse_rozmiar(opt.rozmiar.as_deref())? {
        None => Value::Null,
        Some(Rozmiar::Dluzszy(n)) => json!(["dluzszy", n]),
        Some(Rozmiar::Krotszy(n)) => json!(["krotszy", n]),
        Some(Rozmiar::Proc(p)) => json!(["proc", p]),
        Some(Rozmiar::Pole(w, h)) => json!(["pole", w, h]),
    })
}

// --------------------------------------------------------------------------- zdjęcia (Pillow)

pub(crate) fn pillow_dostepny() -> bool {
    python_zdjec().is_some() && styk().is_some()
}

pub(crate) fn pillow_otwiera(fmt: &str) -> bool {
    ZDJECIA.contains(&fmt)
}

pub(crate) fn pillow_krawedzie() -> Vec<(String, String, f64)> {
    let mut k = Vec::new();
    for a in ZDJECIA {
        for b in ZDJECIA.iter().filter(|f| **f != "psd").chain(&["pdf"]) {
            k.push(((*a).to_owned(), (*b).to_owned(), 1.0));
        }
    }
    k
}

pub(crate) fn pillow_zamien(src: &Path, dst: &Path, na: &str, opt: &Opcje) -> Result<Vec<PathBuf>, Blad> {
    if na == "pdf" {
        obrazy_do_pdf(&[src.to_path_buf()], dst, opt)?;
    } else {
        let z = json!({
            "zadanie": "obraz",
            "zrodlo": src.to_string_lossy(),
            "cel": dst.to_string_lossy(),
            "na": na,
            "rozmiar": rozmiar(opt)?,
            "jakosc": opt.jakosc.unwrap_or(85),
        });
        zadanie(python_zdjec(), "Pillow", z)?;
    }
    Ok(vec![dst.to_path_buf()])
}

pub(crate) fn obrazy_do_pdf(srcs: &[PathBuf], dst: &Path, opt: &Opcje) -> Result<(), Blad> {
    let zrodla: Vec<_> = srcs.iter().map(|p| p.to_string_lossy()).collect();
    let z = json!({
        "zadanie": "pdf-z-obrazow",
        "zrodla": zrodla,
        "cel": dst.to_string_lossy(),
        "rozmiar": rozmiar(opt)?,
        "dpi": opt.dpi,
    });
    zadanie(python_zdjec(), "Pillow", z)
}

// --------------------------------------------------------------------------- mniejszy PDF (pikepdf)

pub(crate) fn pikepdf_dostepny() -> bool {
    python_narzedzi().is_some() && styk().is_some()
}

pub(crate) fn pikepdf_krawedzie() -> Vec<(String, String, f64)> {
    vec![("pdf".to_owned(), "pdf".to_owned(), 1.0)]
}

pub(crate) fn pikepdf_zamien(src: &Path, dst: &Path, opt: &Opcje) -> Result<Vec<PathBuf>, Blad> {
    let z = json!({
        "zadanie": "mniejszy-pdf",
        "zrodlo": src.to_string_lossy(),
        "cel": dst.to_string_lossy(),
        "jakosc": opt.jakosc.unwrap_or(75),
    });
    zadanie(python_narzedzi(), "pikepdf", z)?;
    Ok(vec![dst.to_path_buf()])
}
