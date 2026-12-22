//! `zywy_schemat.py`: żywy schemat z pliku JSON (strona samodzielna, sprawdzanie układu, film z cichą ścieżką AAC,
//! formaty i motywy). Port 1:1 bez Pythona i PyO3; szablon live-panel z profilu, kroje z `edytor::kroje_css`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::html_wideo;
use crate::przegladarka::{OpcjeStrony, Przegladarka};
use crate::wideo_lib as wl;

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

struct Format {
    klucz: &'static str,
    w: i64,
    h: i64,
    gdzie: &'static str,
}

const FORMATY: [Format; 5] = [
    Format {
        klucz: "x",
        w: 1200,
        h: 1500,
        gdzie: "X (4:5, jak oryginał live-panel)",
    },
    Format {
        klucz: "ig",
        w: 1080,
        h: 1350,
        gdzie: "Instagram, Facebook, LinkedIn: post w siatce (4:5)",
    },
    Format {
        klucz: "pion",
        w: 1080,
        h: 1920,
        gdzie: "Reels, TikTok, Shorts, relacja (9:16; dół i prawy bok pod UI platformy)",
    },
    Format {
        klucz: "kwadrat",
        w: 1080,
        h: 1080,
        gdzie: "post kwadratowy (1:1)",
    },
    Format {
        klucz: "poziom",
        w: 1920,
        h: 1080,
        gdzie: "YouTube, prezentacja, strona (16:9)",
    },
];

struct Motyw {
    klucz: &'static str,
    preset: &'static str,
    font: &'static str,
    opis: &'static str,
    colors: &'static [(&'static str, &'static str)],
}

const MOTYWY: [Motyw; 2] = [
    Motyw {
        klucz: "jarvo-jasny",
        preset: "light-pastel",
        font: "\"Inter\", \"DejaVu Sans\", sans-serif",
        opis: "białe tło, pastelowe ramki, Inter; kropki i akcent w czerwieni Jarva",
        colors: &[
            ("fg", "#1B1D22"),
            ("ink", "#1B1D22"),
            ("dim", "#5B6270"),
            ("line", "#1B1D22"),
            ("blt", "#2A5AAE"),
            ("ort", "#A04E0C"),
            ("rdt", "#B51A33"),
            ("pk", "#D4213D"),
            ("ak", "#D4213D"),
            ("akf", "#FDECEF"),
        ],
    },
    Motyw {
        klucz: "jarvo-ciemny",
        preset: "terminal-dark",
        font: "\"JetBrains Mono\", \"DejaVu Sans Mono\", monospace",
        opis: "ciemny terminal, JetBrains Mono, segmentowe ramki (styl oryginału)",
        colors: &[("ak", "#FF4D6A")],
    },
];

static RE_LIVE_CONFIG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script id="live-config" type="application/json">(.*?)</script>"#)
        .expect("wzorzec configu live-panel")
});
static RE_FONT_FAMILY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"font-family: "([^"]+)""#).expect("wzorzec font-family"));
static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/zywy_schemat.json")).expect("schemat zywy_schemat.json"));

fn katalog_skryptow() -> PathBuf {
    html_wideo::katalog_skryptow()
}

fn szablon_domyslny() -> PathBuf {
    katalog_skryptow()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("skills")
        .join("video")
        .join("live-panel")
        .join("assets")
        .join("template.html")
}

fn czytaj_tekst_py(p: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)
}

fn zapisz_tekst_py(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let dane = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(p, dane).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))
}

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn skroc_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn rodziny(stos: &str) -> Vec<String> {
    stos.split(',')
        .filter(|r| !r.trim().is_empty())
        .map(|r| r.trim().trim_matches(|c| c == '\'' || c == '"').to_owned())
        .collect()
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
                            if !GENERYCZNE.contains(&r.to_lowercase().as_str()) {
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

fn motyw_po_kluczu(klucz: &str) -> Option<&'static Motyw> {
    MOTYWY.iter().find(|m| m.klucz == klucz)
}

fn format_po_kluczu(klucz: &str) -> Option<&'static Format> {
    FORMATY.iter().find(|f| f.klucz == klucz)
}

fn rozwin(cfg: &Value) -> Result<(Value, Vec<String>), BladSkryptu> {
    let mut cfg = cfg.clone();
    let mut uwagi: Vec<String> = Vec::new();
    if !cfg.is_object() {
        let typ = fjson::typ_pythona(&cfg);
        return Err(traceback(
            "AttributeError",
            format!("'{typ}' object has no attribute 'setdefault'"),
        ));
    }
    {
        let obj = match cfg.as_object_mut() {
            Some(o) => o,
            None => return Err(traceback("TypeError", "cfg nie jest obiektem")),
        };
        if !obj.contains_key("canvas") {
            obj.insert("canvas".to_owned(), Value::Object(Map::new()));
        }
        let cv = match obj.get_mut("canvas") {
            Some(v) => v,
            None => return Err(traceback("KeyError", "'canvas'")),
        };
        if !cv.is_object() {
            let typ = fjson::typ_pythona(cv);
            return Err(traceback(
                "AttributeError",
                format!("'{typ}' object has no attribute 'get'"),
            ));
        }
        let cv_obj = match cv.as_object_mut() {
            Some(o) => o,
            None => return Err(traceback("TypeError", "canvas nie jest obiektem")),
        };
        if let Some(preset_v) = cv_obj.get("preset").and_then(Value::as_str)
            && let Some(f) = format_po_kluczu(preset_v)
        {
            let w = f.w;
            let h = f.h;
            cv_obj.remove("preset");
            cv_obj
                .entry("width".to_owned())
                .or_insert_with(|| Value::from(w));
            cv_obj
                .entry("height".to_owned())
                .or_insert_with(|| Value::from(h));
        }
        let th = match obj.get("theme") {
            Some(v) if fjson::prawdziwa(v) => v.clone(),
            _ => Value::Object(Map::new()),
        };
        if fjson::prawdziwa(&th)
            && !th.is_object()
        {
            let typ = fjson::typ_pythona(&th);
            return Err(traceback(
                "AttributeError",
                format!("'{typ}' object has no attribute 'get'"),
            ));
        }
        if let Some(preset_v) = th.get("preset").and_then(Value::as_str)
            && let Some(baza) = motyw_po_kluczu(preset_v)
        {
            let mut nowy = Map::new();
            nowy.insert("preset".to_owned(), Value::String(baza.preset.to_owned()));
            nowy.insert("font".to_owned(), Value::String(baza.font.to_owned()));
            let mut colors = Map::new();
            for (k, v) in baza.colors {
                colors.insert((*k).to_owned(), Value::String((*v).to_owned()));
            }
            nowy.insert("colors".to_owned(), Value::Object(colors));
            if let Some(th_obj) = th.as_object() {
                for (k, v) in th_obj {
                    if k != "preset" && k != "colors" {
                        nowy.insert(k.clone(), v.clone());
                    }
                }
                if let Some(Value::Object(th_colors)) = th.get("colors") {
                    let mut scalone = match nowy.get("colors") {
                        Some(Value::Object(m)) => m.clone(),
                        _ => Map::new(),
                    };
                    for (k, v) in th_colors {
                        scalone.insert(k.clone(), v.clone());
                    }
                    nowy.insert("colors".to_owned(), Value::Object(scalone));
                } else if th.get("colors").is_some_and(fjson::prawdziwa) {
                    // nie-obiektowe kolory: zostaw bazę (bez wyjątku na niepoprawnym configu)
                }
            }
            obj.insert("theme".to_owned(), Value::Object(nowy));
        }
        if !obj.contains_key("meta") {
            obj.insert("meta".to_owned(), Value::Object(Map::new()));
        }
        let meta = match obj.get_mut("meta") {
            Some(v) => v,
            None => return Err(traceback("KeyError", "'meta'")),
        };
        if !meta.is_object() {
            let typ = fjson::typ_pythona(meta);
            return Err(traceback(
                "AttributeError",
                format!("'{typ}' object has no attribute 'setdefault'"),
            ));
        }
        let meta_obj = match meta.as_object_mut() {
            Some(o) => o,
            None => return Err(traceback("TypeError", "meta nie jest obiektem")),
        };
        meta_obj
            .entry("lang".to_owned())
            .or_insert_with(|| Value::String("pl".to_owned()));
    }
    if !cfg.get("credit").is_some_and(fjson::prawdziwa) {
        uwagi.push(
            "brak linii `credit` na dole: źródło liczb albo „liczby poglądowe”, autor przerabianego obrazka"
                .to_owned(),
        );
    }
    if cfg.get("machines").is_some_and(fjson::prawdziwa) {
        let dump = fjson::dumps(&cfg, false, false, None).to_lowercase();
        let credit_text = match cfg.get("credit") {
            Some(v) if fjson::prawdziwa(v) => match v {
                Value::Object(m) => m
                    .get("text")
                    .map(fjson::tekst_pythona)
                    .unwrap_or_default(),
                _ => {
                    return Err(traceback(
                        "AttributeError",
                        format!("'{}' object has no attribute 'get'", fjson::typ_pythona(v)),
                    ));
                }
            },
            _ => String::new(),
        };
        if !dump.contains("poglądow") && !credit_text.to_lowercase().contains("źródło") {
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
    let domyslny = szablon_domyslny();
    let szablon = szablon.unwrap_or(domyslny.as_path());
    if !szablon.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "brak szablonu live-panel: {} (skill zewnętrzny video/live-panel; przebuduj profil)",
            edytor::tekst_sciezki(szablon)
        )));
    }
    let mut html = czytaj_tekst_py(szablon)?;
    if !html.contains(ZNACZNIK) || !html.contains("</head>") {
        return Err(BladSkryptu::SystemExit(format!(
            "szablon {} bez {ZNACZNIK} albo </head>: inna wersja live-panel?",
            edytor::tekst_sciezki(szablon)
        )));
    }
    let (cfg2, mut uwagi) = rozwin(cfg)?;
    let mut styl = String::new();
    if let Some(kroje_dir) = kroje_dir {
        let rodziny = kroje_w_configu(&cfg2);
        styl = edytor::kroje_css(Some(kroje_dir), Some(&rodziny)).map_err(BladSkryptu::from)?;
        let css = czytaj_tekst_py(&kroje_dir.join("kroje.css"))?;
        let znane: HashSet<String> = RE_FONT_FAMILY
            .captures_iter(&css)
            .filter_map(|m| m.get(1).map(|x| x.as_str().to_owned()))
            .collect();
        let mut brak: Vec<String> = rodziny
            .into_iter()
            .filter(|r| !znane.contains(r) && r != "DejaVu Sans" && r != "DejaVu Sans Mono")
            .collect();
        brak.sort();
        if !brak.is_empty() {
            uwagi.push(format!(
                "kroje spoza zestawu Jarva (strona użyje zastępczych): {}",
                brak.join(", ")
            ));
        }
    }
    let blob = fjson::dumps(&cfg2, false, false, None).replace("</", "<\\/");
    html = html.replacen(
        ZNACZNIK,
        &format!("<script id=\"live-config\" type=\"application/json\">{blob}</script>"),
        1,
    );
    if !styl.is_empty() {
        html = html.replacen("</head>", &format!("<style>{styl}</style></head>"), 1);
    }
    Ok((html, uwagi))
}

fn config_strony(plik: &Path) -> Result<Value, BladSkryptu> {
    let tekst = czytaj_tekst_py(plik)?;
    let m = RE_LIVE_CONFIG.captures(&tekst).ok_or_else(|| {
        BladSkryptu::SystemExit(format!(
            "{}: brak configu live-panel (strona nie z `zywy_schemat.py strona`?)",
            edytor::tekst_sciezki(plik)
        ))
    })?;
    let tekst_cfg = m.get(1).map(|x| x.as_str()).unwrap_or("");
    parsuj_json(tekst_cfg).map_err(BladSkryptu::from)
}

fn film(plik: &Path, wyjscie: &Path, audio: bool) -> Result<i32, BladSkryptu> {
    let cfg = config_strony(plik)?;
    let cv_val = match cfg.get("canvas") {
        Some(v) if fjson::prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let cv = cv_val.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(&cv_val)),
        )
    })?;
    if let Some(parent) = wyjscie.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let surowy = if audio {
        edytor::z_nazwa(
            wyjscie,
            &format!("{}.bez-audio.mp4", edytor::rdzen_sciezki(wyjscie)),
        )
    } else {
        wyjscie.to_path_buf()
    };
    let dlugosc = cv
        .get("duration")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "30".to_owned());
    let fps = cv
        .get("fps")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "30".to_owned());
    let argv: Vec<String> = vec![
        "wideo".to_owned(),
        edytor::tekst_sciezki(plik),
        "--preset".to_owned(),
        "livepanel".to_owned(),
        "--dlugosc".to_owned(),
        dlugosc,
        "--fps".to_owned(),
        fps,
        "-o".to_owned(),
        edytor::tekst_sciezki(&surowy),
    ];
    let kod = html_wideo::uruchom(&argv);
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
        let kod_bledu = status.code().unwrap_or(1);
        let lista = args
            .iter()
            .map(|a| system::repr_napisu(a))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(traceback(
            "subprocess.CalledProcessError",
            format!("Command '[{lista}]' returned non-zero exit status {kod_bledu}."),
        ));
    }
    fs::remove_file(&surowy).map_err(|e| BladSkryptu::from(Blad::systemu(e, &surowy)))?;
    println!("✓ {} (cicha ścieżka AAC)", edytor::tekst_sciezki(wyjscie));
    Ok(0)
}

fn python_mod(a: f64, b: f64) -> Result<f64, BladSkryptu> {
    if b == 0.0 {
        return Err(traceback("ZeroDivisionError", "float modulo"));
    }
    let r = a % b;
    if r != 0.0 && (r < 0.0) != (b < 0.0) {
        Ok(r + b)
    } else {
        Ok(r)
    }
}

fn sprawdz(plik: &Path, probki: i64) -> Result<Value, BladSkryptu> {
    let mut page = Przegladarka::start()?;
    page.nowa_strona(&OpcjeStrony {
        szer: 1200,
        wys: 1500,
        skala: 1.0,
        timeout_ms: html_wideo::TIMEOUT_MS,
    })?;
    let url = format!(
        "{}?manual=1",
        html_wideo::sciezka_do_uri(&edytor::resolve_sciezki(plik))
    );
    if let Some(msg) = page.goto(&url, "load", None)? {
        return Err(traceback("playwright._impl._errors.Error", msg));
    }
    if !page.wait_for_function(
        "window.__ready === true || !!window.__error",
        html_wideo::TIMEOUT_MS,
    )? {
        return Err(traceback(
            "playwright._impl._errors.TimeoutError",
            format!("Page.wait_for_function: Timeout {}ms exceeded.", html_wideo::TIMEOUT_MS),
        ));
    }
    page.evaluate(html_wideo::FONTS, Value::Null)?;
    let dane = page.evaluate(
        "() => { const s = document.getElementById('stage'); \
const c = JSON.parse(document.getElementById('live-config').textContent).canvas || {}; \
return [parseInt(s.style.width) || 1200, parseInt(s.style.height) || 1500, c.duration || 30]; }",
        Value::Null,
    )?;
    let arr = dane.as_array().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("cannot unpack non-iterable {} object", fjson::typ_pythona(&dane)),
        )
    })?;
    if arr.len() < 3 {
        return Err(traceback(
            "ValueError",
            format!("not enough values to unpack (expected 3, got {})", arr.len()),
        ));
    }
    if arr.len() > 3 {
        return Err(traceback(
            "ValueError",
            "too many values to unpack (expected 3)".to_owned(),
        ));
    }
    let w = arr[0]
        .as_i64()
        .or_else(|| arr[0].as_f64().map(|f| f as i64))
        .unwrap_or(1200);
    let h = arr[1]
        .as_i64()
        .or_else(|| arr[1].as_f64().map(|f| f as i64))
        .unwrap_or(1500);
    let dlugosc_val = arr[2].clone();
    let dlugosc = dlugosc_val.as_f64().unwrap_or(30.0);
    page.set_viewport(w, h)?;
    page.evaluate(
        "() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))",
        Value::Null,
    )?;
    let mut problemy: IndexMap<String, Vec<f64>> = IndexMap::new();
    let mut bledy: Vec<String> = Vec::new();
    for i in 0..probki {
        let t = python_mod(
            edytor::zaokraglij(dlugosc * i as f64 / probki as f64 + 0.013 * i as f64, 3),
            dlugosc,
        )?;
        page.evaluate("t => window.seek(t)", f64_value(t))?;
        let lista = page.evaluate("() => window.__check()", Value::Null)?;
        if let Some(arr) = lista.as_array() {
            for pr in arr {
                let key = match pr {
                    Value::String(s) => s.clone(),
                    inne => fjson::tekst_pythona(inne),
                };
                problemy.entry(key).or_default().push(t);
            }
        }
    }
    let err = page.evaluate("() => window.__error || ''", Value::Null)?;
    if fjson::prawdziwa(&err) {
        let tekst = match &err {
            Value::String(s) => s.trim().to_owned(),
            inne => fjson::tekst_pythona(inne).trim().to_owned(),
        };
        bledy.push(tekst);
    }
    let bledy_dedup: Vec<Value> = {
        let mut widziane = HashSet::new();
        let mut out = Vec::new();
        for b in bledy {
            if widziane.insert(b.clone()) {
                out.push(Value::String(b));
            }
        }
        out
    };
    page.zamknij();
    let problemy_val: Vec<Value> = problemy
        .into_iter()
        .map(|(k, v)| {
            let mut m = Map::new();
            m.insert("problem".to_owned(), Value::String(k));
            m.insert(
                "pierwszy_t".to_owned(),
                v.first().copied().map_or(Value::Null, f64_value),
            );
            m.insert("probek".to_owned(), Value::from(v.len() as i64));
            Value::Object(m)
        })
        .collect();
    let mut wynik = Map::new();
    wynik.insert(
        "rozmiar".to_owned(),
        Value::Array(vec![Value::from(w), Value::from(h)]),
    );
    wynik.insert("dlugosc".to_owned(), dlugosc_val);
    wynik.insert("probek".to_owned(), Value::from(probki));
    wynik.insert("bledy".to_owned(), Value::Array(bledy_dedup));
    wynik.insert("problemy".to_owned(), Value::Array(problemy_val));
    Ok(Value::Object(wynik))
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "formaty" {
        for f in &FORMATY {
            println!("canvas.preset {:<8} {}×{}  {}", f.klucz, f.w, f.h, f.gdzie);
        }
        for m in &MOTYWY {
            println!("theme.preset  {:<13} {}", m.klucz, m.opis);
        }
        return Ok(0);
    }
    if cmd == "strona" {
        let src = PathBuf::from(
            pola.get("config")
                .and_then(Value::as_str)
                .ok_or_else(|| traceback("KeyError", system::repr_napisu("config")))?,
        );
        let bajty = match fs::read(&src) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("✗ {}: {}", edytor::tekst_sciezki(&src), Blad::systemu(e, &src));
                return Ok(2);
            }
        };
        let tekst = match std::str::from_utf8(&bajty) {
            Ok(t) => przenosne::nowe_linie(t).into_owned(),
            Err(e) => return Err(Blad::utf8(&bajty, e).into()),
        };
        let cfg = match parsuj_json(&tekst) {
            Ok(v) => v,
            Err(blad) => {
                eprintln!("✗ {}: {}", edytor::tekst_sciezki(&src), blad);
                return Ok(2);
            }
        };
        let szablon = pola
            .get("szablon")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let kroje = html_wideo::katalog_krojow();
        let (html, uwagi) = strona(&cfg, szablon.as_deref(), kroje.as_deref())?;
        let out = match pola.get("wyjscie").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(w) => PathBuf::from(w),
            None => edytor::z_nazwa(&src, &format!("{}.html", edytor::rdzen_sciezki(&src))),
        };
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
        }
        zapisz_tekst_py(&out, &html)?;
        for u in uwagi {
            println!("  ! {u}");
        }
        println!("✓ {} ({} kB)", edytor::tekst_sciezki(&out), html.chars().count() / 1024);
        return Ok(0);
    }
    if cmd == "film" {
        let strona_p = pola
            .get("strona")
            .and_then(Value::as_str)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("strona")))?;
        let wyjscie = pola
            .get("wyjscie")
            .and_then(Value::as_str)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("wyjscie")))?;
        let bez_audio = pola.get("bez_audio").is_some_and(fjson::prawdziwa);
        return film(Path::new(strona_p), Path::new(wyjscie), !bez_audio);
    }
    if cmd == "sprawdz" {
        let strona_s = pola
            .get("strona")
            .and_then(Value::as_str)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("strona")))?
            .to_owned();
        let probki = pola.get("probki").and_then(Value::as_i64).unwrap_or(120);
        let json_flag = pola.get("json").is_some_and(fjson::prawdziwa);
        html_wideo::ensure_playwright()?;
        let wynik = sprawdz(Path::new(&strona_s), probki)?;
        if json_flag {
            println!("{}", fjson::dumps(&wynik, false, false, Some(1)));
        } else {
            let bledy = wynik
                .get("bledy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let problemy = wynik
                .get("problemy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for e in &bledy {
                println!("  ✗ błąd strony: {}", skroc_znaki(&fjson::tekst_pythona(e), 300));
            }
            for pr in &problemy {
                let problem = pr.get("problem").map(fjson::tekst_pythona).unwrap_or_default();
                let pierwszy = pr.get("pierwszy_t").map(fjson::tekst_pythona).unwrap_or_default();
                let n = pr.get("probek").map(fjson::tekst_pythona).unwrap_or_default();
                println!(
                    "  ✗ {problem} (od t={pierwszy} s, {n} z {} próbek)",
                    wynik.get("probek").map(fjson::tekst_pythona).unwrap_or_default()
                );
            }
            let rozmiar = wynik
                .get("rozmiar")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let w = rozmiar.first().map(fjson::tekst_pythona).unwrap_or_default();
            let h = rozmiar.get(1).map(fjson::tekst_pythona).unwrap_or_default();
            let dlugosc = wynik.get("dlugosc").map(fjson::tekst_pythona).unwrap_or_default();
            let probek_s = wynik.get("probek").map(fjson::tekst_pythona).unwrap_or_default();
            let znak = if bledy.is_empty() && problemy.is_empty() { "✓" } else { "✗" };
            println!(
                "{znak} {strona_s}: {w}×{h}, {dlugosc} s, {probek_s} próbek, problemów: {}",
                problemy.len() + bledy.len()
            );
        }
        let zle = !wynik
            .get("bledy")
            .and_then(Value::as_array)
            .map(|a| a.is_empty())
            .unwrap_or(true)
            || !wynik
                .get("problemy")
                .and_then(Value::as_array)
                .map(|a| a.is_empty())
                .unwrap_or(true);
        return Ok(if zle { 1 } else { 0 });
    }
    Err(traceback("KeyError", system::repr_napisu(cmd)))
}

/// Uruchamia `zywy_schemat.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
