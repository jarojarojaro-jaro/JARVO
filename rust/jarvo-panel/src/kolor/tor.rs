//! Biblioteka looków, sprawdzenie grade'u i przybliżenie koloru dla podglądu w edytorze filmu. Obliczenia
//! toru koloru są w `jarvo_wideo::edytor`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use jarvo_fundament::json::{prawdziwa, tekst_pythona, zaokraglij};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::wspolne::jako_posix;
use jarvo_wideo::edytor::{self, Kontekst, Lut3D};
use jarvo_wideo::tor::{kolor_look_domyslne, kolor_lut, kolor_norm};
use serde_json::{Map, Value};

use super::proces;
use super::py::{self, max_f64, min_f64};
use crate::eksport::util::stem_py;

pub(super) fn kolor_looki_wlasne(jarvo_dir: &Path) -> PathBuf {
    let baza = match proces::var_os_niepuste("JARVO_WIDEO_CACHE") {
        Some(v) => system::pathlib(&v),
        None => zlacz_wiele(jarvo_dir, &["cache", "wideo"]),
    };
    zlacz(&baza, "looki")
}

/// Ścieżka po rozwinięciu dowiązań; gdy się nie da, ta sama.
pub(super) fn rozwinieta(p: &Path) -> PathBuf {
    system::pathlib(system::realpath(p.as_os_str()).as_deref().unwrap_or(p).as_os_str())
}

pub(super) fn kolor_looki(ctx: &Kontekst, jarvo_dir: &Path) -> Vec<Value> {
    let wlasne = kolor_looki_wlasne(jarvo_dir);
    let mut out = Vec::new();
    let mut byly: HashSet<PathBuf> = HashSet::new();
    let mut dirs = edytor::kolor_looki_katalogi(ctx);
    dirs.push(wlasne.clone());
    for d in dirs {
        let mut pliki: Vec<PathBuf> = std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
            .map(|e| e.path())
            .collect();
        pliki.sort();
        for p in pliki {
            if !byly.insert(rozwinieta(&p)) {
                continue;
            }
            let Ok(tekst) = std::fs::read_to_string(&p) else {
                continue;
            };
            let Some(Value::Object(rec)) = py::json_z_tekstu(&tekst) else {
                continue;
            };
            if !matches!(rec.get("grade"), Some(Value::Object(_))) {
                continue;
            }
            let stem = stem_py(&p);
            let nazwa = if edytor::kolor_look_plik(&stem, ctx).as_deref() == Some(p.as_path()) {
                stem.clone()
            } else {
                jako_posix(&p)
            };
            let do_czego = match rec.get("do_czego") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let dom = kolor_look_domyslne(&nazwa, ctx);
            let mut wpis = Map::new();
            wpis.insert("nazwa".to_owned(), Value::String(nazwa));
            wpis.insert("etykieta".to_owned(), Value::String(stem));
            wpis.insert("do_czego".to_owned(), Value::String(do_czego));
            wpis.extend(dom);
            wpis.insert(
                "wlasny".to_owned(),
                Value::Bool(system::pathlib(d.as_os_str()) == system::pathlib(wlasne.as_os_str())),
            );
            out.push(Value::Object(wpis));
        }
    }
    out
}

fn nazwa_looku(g: &Map<String, Value>) -> Option<&str> {
    g.get("look")?.as_object()?.get("nazwa")?.as_str()
}

/// Grade z żądania. Look podany ścieżką zostaje tylko z katalogów looków.
pub(super) fn kolor_grade(raw: Option<&Value>, ctx: &Kontekst, jarvo_dir: &Path) -> Option<Map<String, Value>> {
    let mut g = kolor_norm(&py::skonczone(raw?.clone()))?;
    if let Some(nazwa) = nazwa_looku(&g)
        && system::isabs(OsStr::new(nazwa))
    {
        let mut dozwolone = edytor::kolor_looki_katalogi(ctx);
        dozwolone.push(kolor_looki_wlasne(jarvo_dir));
        let ok = edytor::kolor_look_plik(nazwa, ctx)
            .and_then(|p| system::realpath(p.as_os_str()).ok())
            .is_some_and(|p| {
                let katalog = rodzic_pathlib(&system::pathlib(p.as_os_str()));
                dozwolone.iter().any(|d| d.is_dir() && rozwinieta(d) == katalog)
            });
        if !ok {
            let _ = g.remove("look");
        }
    }
    (!g.is_empty()).then_some(g)
}

/// Czy plik looku z grade'u da się wczytać. Tor koloru zepsuty look pomija, edytor ma go pokazać jako błąd.
pub(super) fn sprawdz_look(raw: &Value, ctx: &Kontekst) -> Result<(), ()> {
    let g = kolor_norm(raw).unwrap_or_default();
    match nazwa_looku(&g) {
        Some(n) => match edytor::kolor_look_plik(n, ctx) {
            Some(p) if edytor::_look_fn(n, ctx).is_none() || !ksztalt_looku(&p) => Err(()),
            _ => Ok(()),
        },
        None => Ok(()),
    }
}

/// Przepis looku i jego niepusty `grade` są obiektami.
fn ksztalt_looku(p: &Path) -> bool {
    if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("json")) {
        return true;
    }
    let rec = std::fs::read_to_string(p).ok().and_then(|t| py::json_z_tekstu(&t));
    rec.as_ref()
        .and_then(Value::as_object)
        .is_some_and(|r| r.get("grade").is_none_or(|g| g.is_object() || !prawdziwa(g)))
}

pub(super) fn kolor_przyblizenie(raw: &Value, ctx: &Kontekst) -> Result<Option<Value>, ()> {
    const N: usize = 9;
    sprawdz_look(raw, ctx)?;
    let Some(lut) = kolor_lut(raw, N, ctx) else {
        return Ok(None);
    };
    let os_: Lut3D = (0..N).map(|i| lut[i + N * i + N * N * i]).collect();
    let kr: Vec<Vec<f64>> = (0..3)
        .map(|q| {
            os_.iter()
                .map(|p| {
                    let v = match q {
                        0 => p.0,
                        1 => p.1,
                        _ => p.2,
                    };
                    zaokraglij(v, 4)
                })
                .collect()
        })
        .collect();
    let krzywa = |tab: &[f64], v: f64| -> f64 {
        let x = v * (N - 1) as f64;
        let i = (x as usize).min(N - 2);
        tab[i] + (tab[i + 1] - tab[i]) * (x - i as f64)
    };
    let mut licz = 0.0;
    let mut mian = 0.0;
    for b in 0..N {
        for g in 0..N {
            for r in 0..N {
                let wartosci = [r, g, b];
                let mut c = [0.0; 3];
                for q in 0..3 {
                    c[q] = krzywa(&kr[q], wartosci[q] as f64 / (N - 1) as f64);
                }
                let y = 0.213 * c[0] + 0.715 * c[1] + 0.072 * c[2];
                let cel = lut[r + N * g + N * N * b];
                let cele = [cel.0, cel.1, cel.2];
                let mut suma_licz = 0.0;
                let mut suma_mian = 0.0;
                for q in 0..3 {
                    suma_licz += (cele[q] - y) * (c[q] - y);
                    suma_mian += (c[q] - y) * (c[q] - y);
                }
                licz += suma_licz;
                mian += suma_mian;
            }
        }
    }
    let s = if mian > 1e-9 {
        min_f64(2.5, max_f64(0.0, licz / mian))
    } else {
        1.0
    };
    let tab = |q: usize| -> Value {
        Value::Array(
            kr[q]
                .iter()
                .map(|x| serde_json::Number::from_f64(*x).map_or(Value::Null, Value::Number))
                .collect(),
        )
    };
    let mut out = Map::new();
    out.insert("r".to_owned(), tab(0));
    out.insert("g".to_owned(), tab(1));
    out.insert("b".to_owned(), tab(2));
    out.insert(
        "s".to_owned(),
        serde_json::Number::from_f64(zaokraglij(s, 4)).map_or(Value::Null, Value::Number),
    );
    Ok(Some(Value::Object(out)))
}
