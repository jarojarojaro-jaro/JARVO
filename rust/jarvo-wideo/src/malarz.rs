//! `malarz.py`: style malarskie (35 kart skillu), sceny-wzory, szkielet filmu (eras.js), wycinanie postaci.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor::{self, py_g};
use crate::krytyka::{self, RgbImage, TekstRys};
use crate::narzedzia as nz;
use crate::pil;
use crate::png;
use crate::wideo_lib as wl;
use jarvo_fundament::wzor_py::wzor_py;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/malarz.json")).expect("schemat malarz.json"));
static TYTUL: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(&wzor_py(r"^# (.+?) \(`(\d{2}_[a-z0-9_]+)`\)\s*$"))
        .multi_line(true)
        .build()
        .expect("regex tytulu karty")
});
static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{2}_[a-z0-9_]+$").expect("regex id stylu"));
static ERA_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(&wzor_py(r"\{\s*id:\s*'(\d{2}_[a-z0-9_]+)'(.*)$"))
        .multi_line(true)
        .build()
        .expect("regex odcinkow")
});
static PRZEJSCIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"transition:\s*\{([^}]*)\}")).expect("regex przejscia"));
static POLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"(\w+):\s*('[^']*'|-?[\d.]+)")).expect("regex pol"));

const W: usize = 1920;
const H: usize = 1080;
const LIBY: [&str; 8] = ["fonts", "util", "paint", "brush", "render", "post", "rig", "kit"];
const CZASY_WZORU: &str = "0.3,0.6,0.9";

const STRONA_WZORU: &str = r#"<!doctype html>
<html lang="pl"><head><meta charset="utf-8"><title>wzór stylu</title>
<!-- malarz.py: scena-wzór huashu-art-motion (MIT) bez tabliczki roku, czas lokalny odcinka -->
<style>html,body{margin:0;background:#000;overflow:hidden}canvas{display:block}#ui{display:none}</style></head>
<body><canvas id="c" width="1920" height="1080"></canvas>
<div id="ui"><input id="scrub" type="range"><span id="tt"></span><button id="play"></button></div>
__BIBLIOTEKI__
<script src="/_lib/jarvo/huashu_pl.js"></script>
<script src="/_lib/huashu/__ERAS__"></script>
<script>for (const e of window.ERAS) delete e.counter; window.SCENE_DIR = '/_lib/huashu/scenes';</script>
<script src="/_lib/huashu/transitions.js"></script>
<script src="/_lib/huashu/scenes/index.js"></script>
<script src="/_lib/huashu/engine.js"></script>
<script>
// jeden styl: t = czas lokalny odcinka; galeria (STYL null): t = numer odcinka + czas lokalny / 10
const STYL = __STYL__;
window.__seek = (t) => {
  if (STYL) return window.renderSolo(STYL, t, { counter: false });
  const i = Math.floor(t + 1e-6);
  return window.renderSolo(window.ERAS[i].id, (t - i) * 10, { counter: false });
};
</script>
</body></html>
"#;

const STRONA_FILMU: &str = r#"<!doctype html>
<html lang="pl"><head><meta charset="utf-8"><title>__TYTUL__</title>
<!-- malarz.py nowy: film w stylach __STYLE__ na silniku huashu-art-motion (MIT); odcinki w eras.js, sceny w sceny/ -->
<style>
html,body{margin:0;background:#111;overflow:hidden}
canvas{display:block;width:100vw;height:auto;max-width:1920px}
#ui{position:fixed;left:8px;bottom:8px;color:#ddd;font:12px monospace}
body.render #ui{display:none}
</style></head>
<body>
<canvas id="c" width="1920" height="1080"></canvas>
<div id="ui"><input id="scrub" type="range" min="0" max="60" step="0.0166667" value="0" style="width:600px"> <span id="tt"></span> <button id="play">play</button></div>
__BIBLIOTEKI__
<script src="/_lib/jarvo/huashu_pl.js"></script>
<script src="eras.js"></script>
<script>window.SCENE_DIR = 'sceny';</script>
<script src="/_lib/huashu/transitions.js"></script>
<script src="/_lib/huashu/scenes/index.js"></script>
<script src="/_lib/huashu/engine.js"></script>
</body></html>
"#;

const ERAS_FILMU: &str = r#"// Tabela odcinków filmu (malarz.py nowy). Kolejność = kolejność w filmie, id = plik sceny sceny/<id>.js.
// Długość: eighths (ósemki przy window.BPM) albo dur (sekundy, np. pod lektora); film trwa tyle, ile suma.
// transition: przejście-podpis WCHODZĄCEGO stylu (karta stylu, przejscia.md); cx, cy ustaw na swój przedmiot w kadrze.
// Tabliczka (opcjonalnie): counter: { mode: 'tag', name: 'Van Gogh', year: 1889, font: 'Poppins-800', size: 96,
//   color: '#fff' } albo licznik roku (engine.js: U.yearCounter); krój z polskimi znakami (nakładka huashu_pl.js).
window.BPM = __BPM__;
window.PUNCH = __PUNCH__;          // uderzenie kamery na wejściu odcinka (0.03); explainer, prezentacja, dane: 0
window.ERAS = [
__ODCINKI__
];
"#;

const NAGLOWEK_SCENY: &str = r#"// Punkt startu: scena-wzór __ID__ z huashu-art-motion (MIT, © alchaincyf, commit __REV__; licencja: $HUASHU/LICENSE).
// Zmieniasz scenę (szkielet, przedmioty, postać, kolory marki), technikę stylu zostawiasz: karta __KARTA__
// w skillu style-malarskie. Kadr 1920×1080, draw(c, lt, t): lt = czas odcinka, t = czas filmu.
"#;

const UWAGA_2026: &str = "// Uwaga: ta scena liczy grę z globalnej klatki filmu-wzoru (FR = t * 60, klatki 657–911 = 10,95–15,18 s);\n// w swoim filmie przesuń ją na czas odcinka, np. const FR = t => (t - T0) * 60 + 657.\n// Podpis w rogu (klatki 842–870): window.SIGNATURE = 'marka' w eras.js albo usuń signature();\n// bez tego scena pisze nazwę modelu z ich filmu.\n";

fn num(x: f64) -> Value {
    Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

fn czysc_sciezke(s: &str) -> String {
    let s = s.replace('\\', "/");
    let absolutna = s.starts_with('/');
    let mut czesci: Vec<&str> = Vec::new();
    for c in s.split('/') {
        match c {
            "" | "." => {}
            inne => czesci.push(inne),
        }
    }
    let polaczone = czesci.join("/");
    if absolutna {
        format!("/{polaczone}")
    } else if polaczone.is_empty() {
        ".".to_owned()
    } else {
        polaczone
    }
}

fn posix(p: &Path) -> String {
    czysc_sciezke(&p.to_string_lossy())
}

fn karty_dir() -> PathBuf {
    crate::util::here()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("skills")
        .join("wideo")
        .join("style-malarskie")
        .join("references")
        .join("style")
}

fn sekcja(tekst: &str, naglowek: &str) -> Vec<String> {
    let linie: Vec<&str> = tekst.lines().collect();
    let szukany = format!("## {naglowek}");
    let mut start = None;
    for (i, l) in linie.iter().enumerate() {
        if l.starts_with("## ") && l.trim_end() == szukany.as_str() {
            start = Some(i + 1);
            break;
        }
    }
    let Some(start) = start else {
        return Vec::new();
    };
    let mut punkty: Vec<String> = Vec::new();
    for l in &linie[start..] {
        if l.starts_with("## ") {
            break;
        }
        if let Some(reszta) = l.strip_prefix("- ") {
            punkty.push(reszta.trim().to_owned());
        } else if l.starts_with("  ") && !punkty.is_empty() && !l.trim().is_empty() {
            let ostatni = punkty.last_mut().unwrap();
            ostatni.push(' ');
            ostatni.push_str(l.trim());
        }
    }
    punkty
}

fn karta(plik: &Path) -> Result<Option<Value>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let Some(m) = TYTUL.captures(&tekst) else {
        return Ok(None);
    };
    let mut mapa = Map::new();
    mapa.insert("id".to_owned(), Value::String(m[2].to_owned()));
    mapa.insert("nazwa".to_owned(), Value::String(m[1].to_owned()));
    mapa.insert(
        "do_czego".to_owned(),
        Value::Array(sekcja(&tekst, "Do czego").into_iter().map(Value::String).collect()),
    );
    mapa.insert(
        "nie_do".to_owned(),
        Value::Array(sekcja(&tekst, "Nie do").into_iter().map(Value::String).collect()),
    );
    mapa.insert(
        "karta".to_owned(),
        Value::String(format!(
            "references/style/{}",
            plik.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        )),
    );
    Ok(Some(Value::Object(mapa)))
}

fn katalog(katalog_kart: &Path) -> Result<Vec<Value>, BladSkryptu> {
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(katalog_kart) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            let p = wpis.path();
            if nazwa.ends_with(".md") && !nazwa.starts_with('.') && p.is_file() {
                pliki.push(p);
            }
        }
    }
    pliki.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    let mut out = Vec::new();
    for p in pliki {
        if let Some(k) = karta(&p)? {
            out.push(k);
        }
    }
    Ok(out)
}

fn styl(id_: &str, katalog_kart: &Path) -> Result<Value, BladSkryptu> {
    for k in katalog(katalog_kart)? {
        if k.get("id").and_then(Value::as_str) == Some(id_) {
            return Ok(k);
        }
    }
    Err(BladSkryptu::SystemExit(format!(
        "✗ nieznany styl {id_} (lista: malarz.py style)"
    )))
}

fn odcinki(js: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for m in ERA_RE.captures_iter(js) {
        let id = m[1].to_owned();
        let reszta = &m[2];
        let mut przejscie: Value = Value::Null;
        if let Some(tr) = PRZEJSCIE_RE.captures(reszta) {
            let mut mapa = Map::new();
            for pm in POLE_RE.captures_iter(&tr[1]) {
                let k = pm[1].to_owned();
                let v = &pm[2];
                let wart = if v.starts_with('\'') {
                    Value::String(v.trim_matches('\'').to_owned())
                } else {
                    let f = v.parse::<f64>().unwrap_or(0.0);
                    if f.fract() == 0.0 && (k == "cx" || k == "cy") {
                        Value::from(f as i64)
                    } else {
                        num(f)
                    }
                };
                mapa.insert(k, wart);
            }
            przejscie = Value::Object(mapa);
        }
        let mut o = Map::new();
        o.insert("id".to_owned(), Value::String(id));
        o.insert("przejscie".to_owned(), przejscie);
        out.push(Value::Object(o));
    }
    out
}

fn silnik() -> Result<PathBuf, BladSkryptu> {
    if !nz::huashu_gotowe()? {
        return Err(BladSkryptu::SystemExit(
            "✗ brak silnika huashu-art-motion: python3 $HERMES_HOME/scripts/narzedzia.py instaluj huashu".to_owned(),
        ));
    }
    Ok(nz::HUASHU.join("scripts").join("engine"))
}

fn biblioteki() -> String {
    LIBY.iter()
        .map(|n| format!(r#"<script src="/_lib/huashu/lib/{n}.js"></script>"#))
        .collect::<Vec<_>>()
        .join("\n")
}

fn strona_wzoru(katalog_strony: &Path, id_: Option<&str>, eras: &str) -> Result<PathBuf, BladSkryptu> {
    let plik = katalog_strony.join("wzor.html");
    let styl_js = match id_ {
        Some(id) => fjson::dumps(&Value::String(id.to_owned()), true, false, None),
        None => "null".to_owned(),
    };
    let html = STRONA_WZORU
        .replace("__BIBLIOTEKI__", &biblioteki())
        .replace("__ERAS__", eras)
        .replace("__STYL__", &styl_js);
    fs::write(&plik, html).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &plik)))?;
    Ok(plik)
}

fn html_wideo(argv: &[String]) -> Result<i32, BladSkryptu> {
    let exe = std::env::current_exe().map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let status = Command::new(exe)
        .arg("skrypt")
        .arg("html_wideo")
        .args(argv)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    Ok(status.code().unwrap_or(1))
}

fn html_wideo_json(argv: &[String]) -> Result<Value, BladSkryptu> {
    let exe = std::env::current_exe().map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let wyjscie = Command::new(exe)
        .arg("skrypt")
        .arg("html_wideo")
        .args(argv)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let stderr = String::from_utf8_lossy(&wyjscie.stderr).into_owned();
    if !stderr.is_empty() {
        eprintln!("{}", stderr.trim_end());
    }
    if !wyjscie.status.success() {
        let kod = wyjscie.status.code().unwrap_or(1);
        return Err(BladSkryptu::SystemExit(format!("✗ html_wideo.py: kod {kod}")));
    }
    let stdout = String::from_utf8_lossy(&wyjscie.stdout).into_owned();
    let ostatnia = stdout.trim().lines().last().unwrap_or("");
    jarvo_narzedzia::profiles_eksperyment::parsuj_json(ostatnia).map_err(BladSkryptu::from)
}

fn pole_str(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn cmd_style(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let karty = karty_dir();
    let mut lista = katalog(&karty)?;
    if let Some(szukaj) = pole_str(pola, "szukaj") {
        let q = szukaj.to_lowercase();
        lista.retain(|k| {
            let id = k.get("id").and_then(Value::as_str).unwrap_or("");
            let nazwa = k.get("nazwa").and_then(Value::as_str).unwrap_or("");
            let do_czego = k
                .get("do_czego")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            format!("{id} {nazwa} {do_czego}").to_lowercase().contains(&q)
        });
    }
    if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
        println!("{}", fjson::dumps(&Value::Array(lista), false, false, Some(1)));
        return Ok(0);
    }
    let wszystkie = katalog(&karty)?;
    for k in &lista {
        let id = k.get("id").and_then(Value::as_str).unwrap_or("");
        let nazwa = k.get("nazwa").and_then(Value::as_str).unwrap_or("");
        let do_czego = k
            .get("do_czego")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("");
        let skrocone: String = do_czego.chars().take(150).collect();
        println!("{id:<18} {nazwa}\n{:<18} {skrocone}", "");
    }
    println!(
        "\n{} z {} stylów · karta: skills/wideo/style-malarskie/references/style/<id>.md",
        lista.len(),
        wszystkie.len()
    );
    Ok(0)
}

fn cmd_wzor(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let id = pole_str(pola, "id").unwrap_or_default();
    styl(&id, &karty_dir())?;
    let eng = silnik()?;
    let eras = if id == "16_2026" { "eras.js" } else { "eras_gallery.js" };
    let eras_p = eng.join(eras);
    let tekst = przenosne::czytaj_tekst(&eras_p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    if !odcinki(&tekst)
        .iter()
        .any(|o| o.get("id").and_then(Value::as_str) == Some(id.as_str()))
    {
        return Err(BladSkryptu::SystemExit(format!("✗ {id} nie ma w {eras} silnika")));
    }
    let arkusz = pole_str(pola, "arkusz").unwrap_or_else(|| format!("out/wideo/wzor-{id}.jpg"));
    let czasy = pole_str(pola, "czasy").unwrap_or_else(|| CZASY_WZORU.to_owned());
    let tmp = wl::katalog_roboczy("jarvo-malarz-").map_err(BladSkryptu::from)?;
    let wynik = (|| -> Result<i32, BladSkryptu> {
        let strona = strona_wzoru(&tmp, Some(&id), eras)?;
        let out = pole_str(pola, "out").unwrap_or_else(|| format!("out/wideo/klatki-wzor-{id}"));
        let argv = vec![
            "klatki".to_owned(),
            posix(&strona),
            "--preset".to_owned(),
            "jarvo".to_owned(),
            "--czasy".to_owned(),
            czasy,
            "--out".to_owned(),
            out,
            "--arkusz".to_owned(),
            arkusz,
        ];
        html_wideo(&argv)
    })();
    let _ = fs::remove_dir_all(&tmp);
    wynik
}

fn klucz_zieleni(rgb: &[f32], soft_f: f64, hard_f: f64) -> (Vec<u8>, Vec<f32>) {
    let n = rgb.len() / 3;
    let mut rgba = vec![0u8; n * 4];
    let mut alfa_out = vec![0f32; n];
    let soft: f32 = soft_f as f32;
    let denom: f32 = (hard_f - soft_f).max(1e-6) as f32;
    for i in 0..n {
        let r = rgb[i * 3];
        let g = rgb[i * 3 + 1];
        let b = rgb[i * 3 + 2];
        let max_rb = r.max(b);
        let nadmiar = g - max_rb;
        let t = ((nadmiar - soft) / denom).clamp(0.0, 1.0);
        let alfa = 1.0 - t;
        let mut g2 = g;
        if nadmiar > 0.0 {
            let nd = nadmiar.clamp(0.0, 30.0);
            g2 = g.min(max_rb + 0.25 * nd);
        }
        rgba[i * 4] = r.clamp(0.0, 255.0) as u8;
        rgba[i * 4 + 1] = g2.clamp(0.0, 255.0) as u8;
        rgba[i * 4 + 2] = b.clamp(0.0, 255.0) as u8;
        rgba[i * 4 + 3] = (alfa * 255.0).clamp(0.0, 255.0) as u8;
        alfa_out[i] = alfa;
    }
    (rgba, alfa_out)
}

fn rgb_f32(path: &Path) -> Result<(usize, usize, Vec<f32>), BladSkryptu> {
    let (w, h, rgb) = crate::html_wideo::wczytaj_rgb(path)?;
    Ok((w, h, rgb.into_iter().map(f32::from).collect()))
}

fn wytnij(pliki: &[PathBuf], out: &Path, soft: f64, hard: f64, pad: i64) -> Result<Value, BladSkryptu> {
    fs::create_dir_all(out).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, out)))?;
    let meta_p = out.join("sprites.json");
    let mut meta: Map<String, Value> = if meta_p.exists() {
        let t = przenosne::czytaj_tekst(&meta_p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        match jarvo_narzedzia::profiles_eksperyment::parsuj_json(&t).map_err(BladSkryptu::from)? {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    } else {
        Map::new()
    };
    for f in pliki {
        let (w, h, rgb) = rgb_f32(f)?;
        let (rgba, alfa) = klucz_zieleni(&rgb, soft, hard);
        let mut min_x = i64::MAX;
        let mut max_x = -1i64;
        let mut min_y = i64::MAX;
        let mut max_y = -1i64;
        for y in 0..h {
            for x in 0..w {
                if alfa[y * w + x] > 0.05 {
                    min_x = min_x.min(x as i64);
                    max_x = max_x.max(x as i64);
                    min_y = min_y.min(y as i64);
                    max_y = max_y.max(y as i64);
                }
            }
        }
        if max_x < 0 {
            eprintln!("⚠ {}: same zielone tło, pomijam", posix(f));
            continue;
        }
        let x0 = (min_x - pad).max(0);
        let y0 = (min_y - pad).max(0);
        let x1 = (max_x + pad + 1).min(w as i64);
        let y1 = (max_y + pad + 1).min(h as i64);
        let ww = (x1 - x0) as usize;
        let hh = (y1 - y0) as usize;
        let mut crop = Vec::with_capacity(ww * hh * 4);
        for y in y0 as usize..y1 as usize {
            let start = (y * w + x0 as usize) * 4;
            crop.extend_from_slice(&rgba[start..start + ww * 4]);
        }
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dest = out.join(format!("{stem}.png"));
        png::zapisz_pil(&dest, ww, hh, 4, &crop)?;
        let mut m = Map::new();
        m.insert("x".to_owned(), Value::from(x0));
        m.insert("y".to_owned(), Value::from(y0));
        m.insert("w".to_owned(), Value::from(x1 - x0));
        m.insert("h".to_owned(), Value::from(y1 - y0));
        m.insert("kadr".to_owned(), Value::Array(vec![Value::from(w), Value::from(h)]));
        meta.insert(stem, Value::Object(m));
    }
    let meta_v = Value::Object(meta);
    fs::write(&meta_p, fjson::dumps(&meta_v, false, false, Some(1)))
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &meta_p)))?;
    Ok(meta_v)
}

fn potnij(plik: &Path, przedrostek: &Path, pick: Option<i64>, biale: bool) -> Result<Vec<Value>, BladSkryptu> {
    let (w, h, rgb) = rgb_f32(plik)?;
    let mut obraz: Vec<u8>;
    let maska: Vec<bool>;
    if biale {
        obraz = vec![0u8; w * h * 3];
        let mut alfa = vec![0f32; w * h];
        for i in 0..w * h {
            let r = rgb[i * 3];
            let g = rgb[i * 3 + 1];
            let b = rgb[i * 3 + 2];
            let min = r.min(g).min(b);
            let max = r.max(g).max(b);
            let t = ((min - 225.0) / 25.0).clamp(0.0, 1.0);
            let mut a = 1.0 - t;
            if max - min > 40.0 {
                a = a.max(1.0);
            }
            alfa[i] = a;
            obraz[i * 3] = r.clamp(0.0, 255.0) as u8;
            obraz[i * 3 + 1] = g.clamp(0.0, 255.0) as u8;
            obraz[i * 3 + 2] = b.clamp(0.0, 255.0) as u8;
        }
        maska = alfa.into_iter().map(|a| a > 0.1).collect();
    } else {
        let (rgba, alfa) = klucz_zieleni(&rgb, 30.0, 100.0);
        obraz = rgba;
        maska = alfa.into_iter().map(|a| a > 0.05).collect();
    }
    let kanaly = if biale { 3usize } else { 4usize };
    let kol: Vec<bool> = (0..w).map(|x| (0..h).any(|y| maska[y * w + x])).collect();
    let mut odcinki_: Vec<(usize, usize)> = Vec::new();
    let mut x = 0usize;
    while x < w {
        if kol[x] {
            let x0 = x;
            while x < w && kol[x..(x + 12).min(w)].iter().any(|&b| b) {
                x += 1;
            }
            if x - x0 > 40 {
                odcinki_.push((x0, x));
            }
        }
        x += 1;
    }
    if let Some(rodzic) = przedrostek.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, rodzic)))?;
    }
    let nazwa_bazowa = przedrostek
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut wynik = Vec::new();
    for (k, (x0, x1)) in odcinki_.iter().enumerate() {
        if let Some(p) = pick
            && k as i64 != p
        {
            continue;
        }
        let mut y0 = usize::MAX;
        let mut y1 = 0usize;
        for y in 0..h {
            if (*x0..*x1).any(|xx| maska[y * w + xx]) {
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
        let nazwa = if pick.is_some() {
            format!("{nazwa_bazowa}.png")
        } else {
            format!("{nazwa_bazowa}_{k}.png")
        };
        let dest = przedrostek.parent().unwrap_or_else(|| Path::new("")).join(&nazwa);
        let ww = *x1 - *x0;
        let hh = y1 - y0;
        let mut crop = Vec::with_capacity(ww * hh * kanaly);
        for y in y0..y1 {
            let start = (y * w + *x0) * kanaly;
            crop.extend_from_slice(&obraz[start..start + ww * kanaly]);
        }
        png::zapisz_pil(&dest, ww, hh, kanaly, &crop)?;
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(posix(&dest)));
        m.insert("x0".to_owned(), Value::from(*x0 as i64));
        m.insert("x1".to_owned(), Value::from(*x1 as i64));
        m.insert("y0".to_owned(), Value::from(y0 as i64));
        m.insert("y1".to_owned(), Value::from(y1 as i64));
        wynik.push(Value::Object(m));
    }
    Ok(wynik)
}

fn arkusz_galerii(
    klatki: &[PathBuf],
    podpisy: &[String],
    out: &Path,
    kolumny: usize,
    szer: usize,
) -> Result<PathBuf, BladSkryptu> {
    let wys = szer * H / W;
    let pas = 26usize;
    let wiersze = klatki.len().div_ceil(kolumny);
    let mut plotno = RgbImage::nowy(szer * kolumny, (wys + pas) * wiersze, [28, 28, 28]);
    let mut teksty: Vec<TekstRys> = Vec::new();
    for (i, (k, podpis)) in klatki.iter().zip(podpisy.iter()).enumerate() {
        let x = (i % kolumny) * szer;
        let y = (i / kolumny) * (wys + pas);
        let (w, h, rgb) = crate::html_wideo::wczytaj_rgb(k)?;
        let zmieniony = krytyka::przeskaluj_kanaly(&rgb, w, h, 3, szer, wys);
        for ry in 0..wys {
            let dst = ((y + pas + ry) * plotno.w + x) * 3;
            let src = ry * szer * 3;
            plotno.data[dst..dst + szer * 3].copy_from_slice(&zmieniony[src..src + szer * 3]);
        }
        let tekst = if podpis.chars().count() <= 46 {
            podpis.clone()
        } else {
            let mut s: String = podpis.chars().take(45).collect();
            s.push('…');
            s
        };
        teksty.push(TekstRys {
            x: (x + 6) as f64,
            y: (y + 5) as f64,
            tekst,
            rozmiar: 15,
            gruby: false,
            kolor: [255, 255, 255],
            tlo: None,
        });
    }
    if let Some(rodzic) = out.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, rodzic)))?;
    }
    if pil::dostepny() {
        let mut img = plotno.clone();
        let mut ok = true;
        for t in &teksty {
            if !pil::rysuj_tekst(&mut img, t) {
                ok = false;
                break;
            }
        }
        if ok && let Some(wynik) = pil::zapisz_jpeg(&img, out, 86) {
            wynik.map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, out)))?;
            return Ok(out.to_path_buf());
        }
    }
    let tmp = krytyka::KatalogTymczasowyGuard::nowy("jarvo-malarz-")?;
    let mut licznik = 0usize;
    krytyka::zapisz_jpeg(&plotno, out, &teksty, 86, &tmp, &mut licznik)?;
    Ok(out.to_path_buf())
}

fn cmd_galeria(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let eng = silnik()?;
    let t = pola.get("t").and_then(Value::as_f64).unwrap_or(0.8);
    if !(0.0..1.1).contains(&t) {
        return Err(BladSkryptu::SystemExit(
            "✗ --t to czas lokalny odcinka galerii: 0–1,1 s".to_owned(),
        ));
    }
    let eras_p = eng.join("eras_gallery.js");
    let tekst = przenosne::czytaj_tekst(&eras_p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let ids: Vec<String> = odcinki(&tekst)
        .iter()
        .filter_map(|o| o.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut nazwy: HashMap<String, String> = HashMap::new();
    for k in katalog(&karty_dir())? {
        if let (Some(id), Some(nazwa)) = (
            k.get("id").and_then(Value::as_str),
            k.get("nazwa").and_then(Value::as_str),
        ) {
            nazwy.insert(id.to_owned(), nazwa.to_owned());
        }
    }
    let czasy: Vec<String> = (0..ids.len()).map(|i| format!("{:.3}", i as f64 + t / 10.0)).collect();
    let out = PathBuf::from(pole_str(pola, "o").unwrap_or_else(|| "out/wideo/galeria-stylow.jpg".to_owned()));
    let katalog_klatek = {
        let nazwa = out
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rodzic = out.parent().unwrap_or_else(|| Path::new("."));
        rodzic.join(format!("klatki-{nazwa}"))
    };
    let tmp = wl::katalog_roboczy("jarvo-malarz-").map_err(BladSkryptu::from)?;
    let wynik = (|| -> Result<(Vec<PathBuf>, Vec<String>), BladSkryptu> {
        let strona = strona_wzoru(&tmp, None, "eras_gallery.js")?;
        let r = html_wideo_json(&[
            "klatki".to_owned(),
            posix(&strona),
            "--preset".to_owned(),
            "jarvo".to_owned(),
            "--czasy".to_owned(),
            czasy.join(","),
            "--out".to_owned(),
            posix(&katalog_klatek),
        ])?;
        let klatki: Vec<PathBuf> = r
            .get("klatki")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| PathBuf::from(czysc_sciezke(s)))
                    .collect()
            })
            .unwrap_or_default();
        let podpisy: Vec<String> = ids
            .iter()
            .map(|i| format!("{i} · {}", nazwy.get(i).map(String::as_str).unwrap_or("?")))
            .collect();
        Ok((klatki, podpisy))
    })();
    let _ = fs::remove_dir_all(&tmp);
    let (klatki, podpisy) = wynik?;
    arkusz_galerii(&klatki, &podpisy, &out, 5, 384)?;
    let lista: Vec<Value> = ids
        .iter()
        .zip(klatki.iter())
        .map(|(i, k)| {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(i.clone()));
            m.insert(
                "nazwa".to_owned(),
                nazwy.get(i).map(|n| Value::String(n.clone())).unwrap_or(Value::Null),
            );
            m.insert("klatka".to_owned(), Value::String(posix(k)));
            Value::Object(m)
        })
        .collect();
    let json_p = out.with_extension("json");
    fs::write(&json_p, fjson::dumps(&Value::Array(lista), false, false, Some(1)))
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &json_p)))?;
    let mut odp = Map::new();
    odp.insert("arkusz".to_owned(), Value::String(posix(&out)));
    odp.insert("stylow".to_owned(), Value::from(ids.len() as u64));
    odp.insert("klatki".to_owned(), Value::String(posix(&katalog_klatek)));
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn nazwa_sciezki(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn cmd_nowy(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let styl_arg = pole_str(pola, "styl").unwrap_or_default();
    let ids: Vec<String> = styl_arg
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let unikalne: HashSet<&String> = ids.iter().collect();
    if ids.is_empty() || unikalne.len() != ids.len() {
        return Err(BladSkryptu::SystemExit(
            "✗ --styl: lista różnych id stylów (ten sam styl drugi raz: skopiuj scenę pod nowym id)".to_owned(),
        ));
    }
    let karty_dir_ = karty_dir();
    let mut karty = Vec::new();
    for i in &ids {
        karty.push(styl(i, &karty_dir_)?);
    }
    let eng = silnik()?;
    let eras_tekst =
        przenosne::czytaj_tekst(&eng.join("eras_gallery.js"), Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let mut podpisy: HashMap<String, Value> = HashMap::new();
    for o in odcinki(&eras_tekst) {
        if let Some(id) = o.get("id").and_then(Value::as_str) {
            podpisy.insert(id.to_owned(), o.get("przejscie").cloned().unwrap_or(Value::Null));
        }
    }
    let kat = PathBuf::from(pole_str(pola, "katalog").unwrap_or_default());
    let mut pliki: Vec<PathBuf> = vec![kat.join("index.html"), kat.join("eras.js")];
    for i in &ids {
        pliki.push(kat.join("sceny").join(format!("{i}.js")));
    }
    let nadpisz = pola.get("nadpisz").and_then(Value::as_bool).unwrap_or(false);
    let zajete: Vec<String> = pliki
        .iter()
        .filter(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !zajete.is_empty() && !nadpisz {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ już jest: {} (--nadpisz)",
            zajete.join(", ")
        )));
    }
    let katalog_scen = kat.join("sceny");
    fs::create_dir_all(&katalog_scen)
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &katalog_scen)))?;
    let osemki = pola.get("osemki").and_then(Value::as_i64).unwrap_or(8);
    let bpm = pola.get("bpm").and_then(Value::as_f64).unwrap_or(128.0);
    let mut wiersze = Vec::new();
    for (n, i) in ids.iter().enumerate() {
        let mut e = Map::new();
        e.insert("id".to_owned(), Value::String(i.clone()));
        e.insert("eighths".to_owned(), Value::from(osemki));
        if n > 0
            && let Some(tr) = podpisy.get(i)
        {
            let puste = matches!(tr, Value::Null) || matches!(tr, Value::Object(o) if o.is_empty());
            if !puste {
                e.insert("transition".to_owned(), tr.clone());
            }
        }
        let tekst = fjson::dumps(&Value::Object(e), false, false, None).replace('"', "'");
        wiersze.push(format!("  {tekst},"));
    }
    let eras_plik = kat.join("eras.js");
    let eras_html = ERAS_FILMU
        .replace("__BPM__", &py_g(bpm))
        .replace("__PUNCH__", if ids.len() > 1 { "0.03" } else { "0" })
        .replace("__ODCINKI__", &wiersze.join("\n"));
    fs::write(&eras_plik, eras_html)
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &eras_plik)))?;
    let index_plik = kat.join("index.html");
    let index_html = STRONA_FILMU
        .replace("__TYTUL__", &nazwa_sciezki(&kat))
        .replace("__STYLE__", &ids.join(", "))
        .replace("__BIBLIOTEKI__", &biblioteki());
    fs::write(&index_plik, index_html)
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &index_plik)))?;
    for (i, k) in ids.iter().zip(karty.iter()) {
        let kod_p = eng.join("scenes").join(format!("{i}.js"));
        let kod = przenosne::czytaj_tekst(&kod_p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let karta_rel = k.get("karta").and_then(Value::as_str).unwrap_or("");
        let glowa = NAGLOWEK_SCENY
            .replace("__ID__", i)
            .replace("__REV__", &nz::HUASHU_REV[..7])
            .replace("__KARTA__", karta_rel);
        let tresc = format!("{glowa}{}{kod}", if i.as_str() == "16_2026" { UWAGA_2026 } else { "" });
        let dest = kat.join("sceny").join(format!("{i}.js"));
        fs::write(&dest, tresc).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &dest)))?;
    }
    let dlugosc = ids.len() as f64 * osemki as f64 * 30.0 / bpm;
    let kat_posix = posix(&kat);
    let kat_nazwa = nazwa_sciezki(&kat);
    let mut odp = Map::new();
    odp.insert("strona".to_owned(), Value::String(posix(&index_plik)));
    odp.insert(
        "odcinki".to_owned(),
        Value::Array(ids.iter().map(|i| Value::String(i.clone())).collect()),
    );
    odp.insert("dlugosc".to_owned(), num(edytor::zaokraglij(dlugosc, 3)));
    odp.insert(
        "dalej".to_owned(),
        Value::Array(vec![
            Value::String(format!(
                "python3 $HERMES_HOME/scripts/html_wideo.py klatki {kat_posix}/index.html --preset jarvo --czasy 0.5,1.5 --arkusz out/wideo/klatki-{kat_nazwa}.jpg"
            )),
            Value::String(format!(
                "python3 $HERMES_HOME/scripts/html_wideo.py wideo {kat_posix}/index.html --preset jarvo --dlugosc {} -o out/wideo/{kat_nazwa}.mp4",
                py_g(dlugosc)
            )),
        ]),
    );
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, Some(1)));
    Ok(0)
}

fn cmd_wytnij(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let pliki: Vec<PathBuf> = pola
        .get("pliki")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
        .unwrap_or_default();
    let brak: Vec<String> = pliki
        .iter()
        .filter(|p| !p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !brak.is_empty() {
        return Err(BladSkryptu::SystemExit(format!("✗ brak plików: {}", brak.join(", "))));
    }
    let out = PathBuf::from(pole_str(pola, "out").unwrap_or_default());
    let soft = pola.get("soft").and_then(Value::as_f64).unwrap_or(30.0);
    let hard = pola.get("hard").and_then(Value::as_f64).unwrap_or(100.0);
    let pad = pola.get("pad").and_then(Value::as_i64).unwrap_or(4);
    let meta = wytnij(&pliki, &out, soft, hard, pad)?;
    let mut odp = Map::new();
    odp.insert("sprites".to_owned(), Value::String(posix(&out.join("sprites.json"))));
    odp.insert("warstwy".to_owned(), meta);
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, Some(1)));
    Ok(0)
}

fn cmd_potnij(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plik = PathBuf::from(pole_str(pola, "plik").unwrap_or_default());
    if !plik.exists() {
        return Err(BladSkryptu::SystemExit(format!("✗ brak pliku {}", posix(&plik))));
    }
    let out = PathBuf::from(pole_str(pola, "out").unwrap_or_default());
    let pick = pola.get("pick").and_then(Value::as_i64);
    let biale = pola.get("white").and_then(Value::as_bool).unwrap_or(false);
    let wynik = potnij(&plik, &out, pick, biale)?;
    let mut odp = Map::new();
    odp.insert("klatki".to_owned(), Value::Array(wynik.clone()));
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, Some(1)));
    Ok(if wynik.is_empty() { 1 } else { 0 })
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    if cmd == "wzor" {
        let id = pole_str(&pola, "id").unwrap_or_default();
        if !ID_RE.is_match(&id) {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ id stylu wygląda jak 09_postimp, nie {id}"
            )));
        }
    }
    if cmd == "nowy" {
        let osemki = pola.get("osemki").and_then(Value::as_i64).unwrap_or(8);
        let bpm = pola.get("bpm").and_then(Value::as_f64).unwrap_or(128.0);
        if osemki < 1 || bpm <= 0.0 {
            return Err(BladSkryptu::SystemExit("✗ --osemki ≥ 1, --bpm > 0".to_owned()));
        }
    }
    match cmd.as_str() {
        "style" => cmd_style(&pola),
        "wzor" => cmd_wzor(&pola),
        "galeria" => cmd_galeria(&pola),
        "nowy" => cmd_nowy(&pola),
        "wytnij" => cmd_wytnij(&pola),
        "potnij" => cmd_potnij(&pola),
        inne => Err(crate::bledy::traceback("KeyError", system::repr_napisu(inne))),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
