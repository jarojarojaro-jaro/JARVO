//! `zywy_schemat.py`: żywy schemat — architektura, flota, przepływ zlecenia z jednego pliku JSON (szablon
//! zewnętrznego skilla live-panel + formaty i motywy Jarva + kroje OFL wstawione w stronę), kontrola układu
//! w wielu chwilach i film MP4 z cichą ścieżką AAC. Port 1:1 bez Pythona i PyO3.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::html_wideo;
use crate::util;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/zywy_schemat.json")).expect("schemat zywy_schemat.json"));
static RE_KROJ_CSS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"font-family: "([^"]+)""#).expect("regex font-family"));
static RE_CONFIG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script id="live-config" type="application/json">(.*?)</script>"#)
        .expect("regex live-config")
});

const ZNACZNIK: &str = "<!--LIVE_CONFIG-->";
const GENERYCZNE: [&str; 8] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-monospace",
    "ui-sans-serif",
];

const FORMATY: [(&str, i64, i64, &str); 5] = [
    ("x", 1200, 1500, "X (4:5, jak oryginał live-panel)"),
    ("ig", 1080, 1350, "Instagram, Facebook, LinkedIn: post w siatce (4:5)"),
    ("pion", 1080, 1920, "Reels, TikTok, Shorts, relacja (9:16; dół i prawy bok pod UI platformy)"),
    ("kwadrat", 1080, 1080, "post kwadratowy (1:1)"),
    ("poziom", 1920, 1080, "YouTube, prezentacja, strona (16:9)"),
];

fn motywy() -> Value {
    json!({
        "jarvo-jasny": {
            "preset": "light-pastel",
            "font": "\"Inter\", \"DejaVu Sans\", sans-serif",
            "opis": "białe tło, pastelowe ramki, Inter; kropki i akcent w czerwieni Jarva",
            "colors": {
                "fg": "#1B1D22", "ink": "#1B1D22", "dim": "#5B6270", "line": "#1B1D22",
                "blt": "#2A5AAE", "ort": "#A04E0C", "rdt": "#B51A33",
                "pk": "#D4213D", "ak": "#D4213D", "akf": "#FDECEF"
            }
        },
        "jarvo-ciemny": {
            "preset": "terminal-dark",
            "font": "\"JetBrains Mono\", \"DejaVu Sans Mono\", monospace",
            "opis": "ciemny terminal, JetBrains Mono, segmentowe ramki (styl oryginału)",
            "colors": {"ak": "#FF4D6A"}
        }
    })
}

fn szablon_domyslny() -> PathBuf {
    util::here()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("skills")
        .join("video")
        .join("live-panel")
        .join("assets")
        .join("template.html")
}

fn rodziny(stos: &str) -> Vec<String> {
    let mut out = Vec::new();
    for czesc in stos.split(',') {
        let t = czesc.trim();
        if !t.is_empty() {
            out.push(t.trim_matches(|c| c == '\'' || c == '"').to_owned());
        }
    }
    out
}

fn kroje_w_configu(cfg: &Value) -> HashSet<String> {
    let mut out = HashSet::new();
    fn idz(v: &Value, out: &mut HashSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if k == "font"
                        && let Some(s) = x.as_str()
                    {
                        for r in rodziny(s) {
                            if !GENERYCZNE.iter().any(|g| *g == r.to_lowercase()) {
                                out.insert(r);
                            }
                        }
                    } else {
                        idz(x, out);
                    }
                }
            }
            Value::Array(a) => {
                for x in a {
                    idz(x, out);
                }
            }
            _ => {}
        }
    }
    idz(cfg, &mut out);
    out
}

fn mapa_mut<'a>(v: &'a mut Value) -> Result<&'a mut Map<String, Value>, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'setdefault'",
                match inne {
                    Value::Array(_) => "list",
                    Value::String(_) => "str",
                    Value::Number(_) => "int",
                    Value::Bool(_) => "bool",
                    Value::Null => "NoneType",
                    _ => "object",
                }
            ),
        )),
    }
}

fn rozwin(cfg: &Value) -> Result<(Value, Vec<String>), BladSkryptu> {
    let mut cfg = cfg.clone();
    let mut uwagi: Vec<String> = Vec::new();
    {
        let m = mapa_mut(&mut cfg)?;
        if !m.contains_key("canvas") {
            m.insert("canvas".to_owned(), Value::Object(Map::new()));
        }
    }
    if let Some(cv) = cfg.get_mut("canvas").and_then(Value::as_object_mut) {
        let preset = cv.get("preset").and_then(Value::as_str).map(str::to_owned);
        if let Some(p) = preset
            && let Some((_, w, h, _)) = FORMATY.iter().find(|(k, _, _, _)| *k == p)
        {
            cv.remove("preset");
            cv.entry("width".to_owned()).or_insert_with(|| Value::from(*w));
            cv.entry("height".to_owned()).or_insert_with(|| Value::from(*h));
        }
    }
    let motywy_v = motywy();
    let th = cfg.get("theme").cloned().unwrap_or(Value::Null);
    let th = if fjson::prawdziwa(&th) { th } else { Value::Object(Map::new()) };
    let preset_motywu = th.get("preset").and_then(Value::as_str).map(str::to_owned);
    if let Some(p) = preset_motywu
        && let Some(baza) = motywy_v.get(&p).and_then(Value::as_object)
    {
        let mut nowy = Map::new();
        for (k, v) in baza {
            if k != "opis" {
                nowy.insert(k.clone(), v.clone());
            }
        }
        if let Some(th_obj) = th.as_object() {
            for (k, v) in th_obj {
                if k != "preset" && k != "colors" {
                    nowy.insert(k.clone(), v.clone());
                }
            }
        }
        let mut kolory = baza
            .get("colors")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(th_kolory) = th.get("colors").filter(|v| fjson::prawdziwa(v)).and_then(Value::as_object) {
            for (k, v) in th_kolory {
                kolory.insert(k.clone(), v.clone());
            }
        }
        nowy.insert("colors".to_owned(), Value::Object(kolory));
        if let Some(m) = cfg.as_object_mut() {
            m.insert("theme".to_owned(), Value::Object(nowy));
        }
    }
    if let Some(m) = cfg.as_object_mut() {
        let meta = m
            .entry("meta".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(mm) = meta.as_object_mut() {
            mm.entry("lang".to_owned()).or_insert_with(|| Value::String("pl".to_owned()));
        }
    }
    if !cfg.get("credit").is_some_and(fjson::prawdziwa) {
        uwagi.push(
            "brak linii `credit` na dole: źródło liczb albo „liczby poglądowe”, autor przerabianego obrazka".to_owned(),
        );
    }
    let ma_maszyny = cfg.get("machines").is_some_and(fjson::prawdziwa);
    if ma_maszyny {
        let zrzut = fjson::dumps(&cfg, false, false, None).to_lowercase();
        let credit_tekst = cfg
            .get("credit")
            .filter(|v| fjson::prawdziwa(v))
            .and_then(|v| v.get("text"))
            .map(fjson::tekst_pythona)
            .unwrap_or_default()
            .to_lowercase();
        if !zrzut.contains("poglądow") && !credit_tekst.contains("źródło") {
            uwagi.push(
                "liczniki i log bez podpisu „poglądowo” ani źródła w `credit`: liczba bez źródła to liczba poglądowa"
                    .to_owned(),
            );
        }
    }
    Ok((cfg, uwagi))
}

fn strona(
    cfg: &Value,
    szablon: Option<&Path>,
    kroje_dir: Option<&Path>,
) -> Result<(String, Vec<String>), BladSkryptu> {
    let dom = szablon_domyslny();
    let szablon = szablon.map(Path::to_path_buf).unwrap_or(dom);
    if !szablon.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "brak szablonu live-panel: {} (skill zewnętrzny video/live-panel; przebuduj profil)",
            edytor::tekst_sciezki(&szablon)
        )));
    }
    let mut html = przenosne::czytaj_tekst(&szablon, Kodowanie::Utf8, 10)?;
    if !html.contains(ZNACZNIK) || !html.contains("</head>") {
        return Err(BladSkryptu::SystemExit(format!(
            "szablon {} bez {ZNACZNIK} albo </head>: inna wersja live-panel?",
            edytor::tekst_sciezki(&szablon)
        )));
    }
    let (cfg, mut uwagi) = rozwin(cfg)?;
    let mut styl = String::new();
    if let Some(kd) = kroje_dir {
        let rodziny_set = kroje_w_configu(&cfg);
        styl = edytor::kroje_css(Some(kd), Some(&rodziny_set)).map_err(BladSkryptu::from)?;
        let css = przenosne::czytaj_tekst(&kd.join("kroje.css"), Kodowanie::Utf8, 10)?;
        let znane: HashSet<String> = RE_KROJ_CSS
            .captures_iter(&css)
            .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
            .collect();
        let mut brak: Vec<String> = rodziny_set
            .iter()
            .filter(|r| !znane.contains(*r) && *r != "DejaVu Sans" && *r != "DejaVu Sans Mono")
            .cloned()
            .collect();
        brak.sort();
        if !brak.is_empty() {
            uwagi.push(format!(
                "kroje spoza zestawu Jarva (strona użyje zastępczych): {}",
                brak.join(", ")
            ));
        }
    }
    let blob = fjson::dumps(&cfg, false, false, None).replace("</", "<\\/");
    html = html.replacen(
        ZNACZNIK,
        &format!(r#"<script id="live-config" type="application/json">{blob}</script>"#),
        1,
    );
    if !styl.is_empty() {
        html = html.replacen("</head>", &format!("<style>{styl}</style></head>"), 1);
    }
    Ok((html, uwagi))
}

fn config_strony(plik: &Path) -> Result<Value, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let Some(caps) = RE_CONFIG.captures(&tekst) else {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: brak configu live-panel (strona nie z `zywy_schemat.py strona`?)",
            edytor::tekst_sciezki(plik)
        )));
    };
    let dane = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    Ok(parsuj_json(dane)?)
}

fn film(plik: &Path, wyjscie: &Path, audio: bool) -> Result<i32, BladSkryptu> {
    let cfg = config_strony(plik)?;
    let cv = cfg
        .get("canvas")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(par) = wyjscie.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    let surowy = if audio {
        let stem = wyjscie
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        wyjscie.with_file_name(format!("{stem}.bez-audio.mp4"))
    } else {
        wyjscie.to_path_buf()
    };
    let dlugosc = cv.get("duration").cloned().unwrap_or_else(|| Value::from(30));
    let fps = cv.get("fps").cloned().unwrap_or_else(|| Value::from(30));
    let exe = std::env::current_exe()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("jarvo"))))?;
    let dlugosc_s = fjson::tekst_pythona(&dlugosc);
    let fps_s = fjson::tekst_pythona(&fps);
    let status = Command::new(exe)
        .args(["skrypt", "html_wideo", "wideo"])
        .arg(edytor::tekst_sciezki(plik))
        .args([
            "--preset",
            "livepanel",
            "--dlugosc",
            dlugosc_s.as_str(),
            "--fps",
            fps_s.as_str(),
            "-o",
        ])
        .arg(edytor::tekst_sciezki(&surowy))
        .status()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("jarvo"))))?;
    let kod = status.code().unwrap_or(1);
    if kod != 0 || !audio {
        return Ok(kod);
    }
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let args: Vec<String> = vec![
        "-y".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&surowy),
        "-f".to_owned(),
        "lavfi".to_owned(),
        "-i".to_owned(),
        "anullsrc=r=48000:cl=stereo".to_owned(),
        "-map".to_owned(),
        "0:v".to_owned(),
        "-map".to_owned(),
        "1:a".to_owned(),
        "-shortest".to_owned(),
        "-c:v".to_owned(),
        "copy".to_owned(),
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "32k".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        edytor::tekst_sciezki(wyjscie),
    ];
    let status = Command::new(&ffmpeg)
        .args(&args)
        .status()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    if !status.success() {
        return Err(traceback(
            "subprocess.CalledProcessError",
            format!(
                "Command '{:?}' returned non-zero exit status {}.",
                std::iter::once(ffmpeg.clone()).chain(args.iter().cloned()).collect::<Vec<_>>(),
                status.code().unwrap_or(1)
            ),
        ));
    }
    let _ = fs::remove_file(&surowy);
    println!("✓ {} (cicha ścieżka AAC)", edytor::tekst_sciezki(wyjscie));
    Ok(0)
}

fn sprawdz(plik: &Path, probki: i64) -> Result<Value, BladSkryptu> {
    let mut bledy: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut sesja = html_wideo::otworz_sesje()?;
    sesja.nowa_strona(1200, 1500, 1.0, html_wideo::TIMEOUT_MS, false)?;
    let resolved = html_wideo::resolve_path(&edytor::tekst_sciezki(plik));
    let url = format!("{}?manual=1", html_wideo::path_to_uri(&resolved));
    sesja.idz(&url)?;
    if !sesja.czekaj_funkcje("window.__ready === true || !!window.__error", html_wideo::TIMEOUT_MS)? {
        return Err(traceback(
            "TimeoutError",
            format!("Timeout {}ms exceeded.", html_wideo::TIMEOUT_MS),
        ));
    }
    html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
    sesja.ocen(html_wideo::FONTS, Value::Null)?;
    html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
    let info = sesja.ocen(
        "() => { const s = document.getElementById('stage');\n            const c = JSON.parse(document.getElementById('live-config').textContent).canvas || {};\n            return [parseInt(s.style.width) || 1200, parseInt(s.style.height) || 1500, c.duration || 30]; }",
        Value::Null,
    )?;
    let arr = info.as_array().cloned().unwrap_or_default();
    let w_v = arr.first().cloned().unwrap_or(Value::from(0));
    let h_v = arr.get(1).cloned().unwrap_or(Value::from(0));
    let dlugosc_v = arr.get(2).cloned().unwrap_or(Value::from(0));
    let w = w_v.as_f64().unwrap_or(0.0);
    let h = h_v.as_f64().unwrap_or(0.0);
    let dlugosc = dlugosc_v.as_f64().unwrap_or(0.0);
    sesja.ustaw_viewport(w as i64, h as i64)?;
    sesja.ocen(html_wideo::RAF2, Value::Null)?;
    html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
    let mut problemy: Vec<(String, Vec<f64>)> = Vec::new();
    for i in 0..probki {
        let t = edytor::zaokraglij(dlugosc * i as f64 / probki as f64 + 0.013 * i as f64, 3) % dlugosc;
        sesja.ocen("t => window.seek(t)", json!(t))?;
        html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
        let lista = sesja.ocen("() => window.__check()", Value::Null)?;
        html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
        if let Some(items) = lista.as_array() {
            for pr in items {
                let nazwa = fjson::tekst_pythona(pr);
                if let Some(para) = problemy.iter_mut().find(|(k, _)| *k == nazwa) {
                    para.1.push(t);
                } else {
                    problemy.push((nazwa, vec![t]));
                }
            }
        }
    }
    let err = sesja.ocen("() => window.__error || ''", Value::Null)?;
    html_wideo::oproznij_zdarzenia(&mut sesja, &mut bledy, &mut failed, false);
    if fjson::prawdziwa(&err) {
        let tekst = fjson::tekst_pythona(&err);
        bledy.push(system::py_strip(&tekst).to_owned());
    }
    sesja.zamknij();
    let mut unikalne: Vec<String> = Vec::new();
    for b in bledy {
        if !unikalne.contains(&b) {
            unikalne.push(b);
        }
    }
    let problemy_v: Vec<Value> = problemy
        .into_iter()
        .map(|(k, v)| {
            let mut m = Map::new();
            m.insert("problem".to_owned(), Value::String(k));
            m.insert(
                "pierwszy_t".to_owned(),
                v.first()
                    .and_then(|x| serde_json::Number::from_f64(*x))
                    .map_or(Value::Null, Value::Number),
            );
            m.insert("probek".to_owned(), Value::from(v.len() as i64));
            Value::Object(m)
        })
        .collect();
    let mut wynik = Map::new();
    wynik.insert("rozmiar".to_owned(), Value::Array(vec![w_v, h_v]));
    wynik.insert("dlugosc".to_owned(), dlugosc_v);
    wynik.insert("probek".to_owned(), Value::from(probki));
    wynik.insert(
        "bledy".to_owned(),
        Value::Array(unikalne.into_iter().map(Value::String).collect()),
    );
    wynik.insert("problemy".to_owned(), Value::Array(problemy_v));
    Ok(Value::Object(wynik))
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'cmd'"))?
        .to_owned();
    let arg_str = |k: &str| pola.get(k).and_then(Value::as_str).map(str::to_owned);
    match cmd.as_str() {
        "formaty" => {
            for (k, w, h, gdzie) in FORMATY {
                println!("canvas.preset {k:<8} {w}×{h}  {gdzie}");
            }
            let m = motywy();
            if let Some(obj) = m.as_object() {
                for (k, v) in obj {
                    println!(
                        "theme.preset  {k:<13} {}",
                        v.get("opis").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
            Ok(0)
        }
        "strona" => {
            let src = PathBuf::from(arg_str("config").unwrap_or_default());
            let cfg = match przenosne::czytaj_tekst(&src, Kodowanie::Utf8, 10)
                .map_err(BladSkryptu::from)
                .and_then(|t| parsuj_json(&t).map_err(BladSkryptu::from))
            {
                Ok(v) => v,
                Err(BladSkryptu::Traceback { tekst, .. }) => {
                    eprintln!("✗ {}: {tekst}", edytor::tekst_sciezki(&src));
                    return Ok(2);
                }
                Err(BladSkryptu::SystemExit(tekst)) => {
                    eprintln!("✗ {}: {tekst}", edytor::tekst_sciezki(&src));
                    return Ok(2);
                }
                Err(inne) => return Err(inne),
            };
            let szablon_arg = arg_str("szablon").map(PathBuf::from);
            let kroje = util::kroje_dir();
            let (html, uwagi) = strona(&cfg, szablon_arg.as_deref(), kroje.as_deref())?;
            let out = match arg_str("wyjscie").filter(|s| !s.is_empty()) {
                Some(w) => PathBuf::from(w),
                None => src.with_extension("html"),
            };
            if let Some(par) = out.parent()
                && !par.as_os_str().is_empty()
            {
                fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
            }
            fs::write(&out, html.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &out)))?;
            for u in &uwagi {
                println!("  ! {u}");
            }
            println!(
                "✓ {} ({} kB)",
                edytor::tekst_sciezki(&out),
                html.chars().count() / 1024
            );
            Ok(0)
        }
        "film" => {
            let plik = PathBuf::from(arg_str("strona").unwrap_or_default());
            let wyjscie = PathBuf::from(arg_str("wyjscie").unwrap_or_default());
            film(&plik, &wyjscie, !pola.get("bez_audio").is_some_and(fjson::prawdziwa))
        }
        "sprawdz" => {
            html_wideo::ensure_playwright()?;
            let plik = PathBuf::from(arg_str("strona").unwrap_or_default());
            let probki = pola.get("probek").and_then(Value::as_i64).unwrap_or(120);
            let wynik = sprawdz(&plik, probki)?;
            let json_out = pola.get("json").is_some_and(fjson::prawdziwa);
            let problemy = wynik.get("problemy").and_then(Value::as_array).cloned().unwrap_or_default();
            let bledy = wynik.get("bledy").and_then(Value::as_array).cloned().unwrap_or_default();
            if json_out {
                println!("{}", fjson::dumps(&wynik, false, false, Some(1)));
            } else {
                for e in &bledy {
                    println!(
                        "  ✗ błąd strony: {}",
                        fjson::tekst_pythona(e).chars().take(300).collect::<String>()
                    );
                }
                for pr in &problemy {
                    println!(
                        "  ✗ {} (od t={} s, {} z {} próbek)",
                        pr.get("problem").map(fjson::tekst_pythona).unwrap_or_default(),
                        pr.get("pierwszy_t").map(fjson::tekst_pythona).unwrap_or_default(),
                        pr.get("probek").map(fjson::tekst_pythona).unwrap_or_default(),
                        wynik.get("probek").map(fjson::tekst_pythona).unwrap_or_default()
                    );
                }
                let rozmiar = wynik.get("rozmiar").and_then(Value::as_array).cloned().unwrap_or_default();
                let w = rozmiar.first().map(fjson::tekst_pythona).unwrap_or_default();
                let h = rozmiar.get(1).map(fjson::tekst_pythona).unwrap_or_default();
                println!(
                    "{} {}: {w}×{h}, {} s, {} próbek, problemów: {}",
                    if bledy.is_empty() && problemy.is_empty() { "✓" } else { "✗" },
                    arg_str("strona").unwrap_or_default(),
                    wynik.get("dlugosc").map(fjson::tekst_pythona).unwrap_or_default(),
                    wynik.get("probek").map(fjson::tekst_pythona).unwrap_or_default(),
                    problemy.len() + bledy.len()
                );
            }
            Ok(if bledy.is_empty() && problemy.is_empty() { 0 } else { 1 })
        }
        inne => Err(traceback("KeyError", format!("'{inne}'"))),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
