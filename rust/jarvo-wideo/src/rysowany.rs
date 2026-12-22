//! `rysowany.py`: film rysowany (silnikjava, MIT) — style, wzór, nowy katalog sceny, głos lektora, sprawdz, film.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, py_g, zaokraglij, zaokraglij_do_int};
use crate::narzedzia as nz;
use crate::przegladarka::{OpcjeStrony, Przegladarka};
use crate::wideo_lib as wl;
use jarvo_fundament::wzor_py::wzor_py;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/rysowany.json")).expect("schemat rysowany.json"));
static KONIEC_ZDANIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?…]+["'”»)]*$"#).expect("regex konca zdania"));
static GLOS_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"^const GLOS = .*?;")
        .multi_line(true)
        .build()
        .expect("regex GLOS")
});
static STYLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(
        r"\{ id: '([a-z0-9-]+)', name: '([^']+)', build: (\w+), about: '((?:[^'\\]|\\.)*)' \}",
    ))
    .expect("regex stylow")
});

const SR: i64 = 48000;
const PRZED: f64 = 0.12;
const PO: f64 = 0.2;
const FPS_AUDYTU: i64 = 30;
const SKOK_PX: i64 = 70;
const BUDZET_MS: f64 = 33.0;

const STRONA: &str = r#"<!doctype html>
<html lang="pl"><head><meta charset="utf-8"><title>__TYTUL__</title>
<!-- rysowany.py: film rysowany silnikjava (MIT) w kontrakcie jarvo (html_wideo.py --preset jarvo) -->
<link rel="stylesheet" href="/_lib/silnikjava/kroje/fonts.css">
<style>html,body{margin:0;background:#000;overflow:hidden}canvas{display:block}</style></head>
<body><canvas id="c"></canvas>
<script type="module">
import { Player, Sketch, Voice, loadFonts } from '/_lib/silnikjava/src/index.js';
__IMPORT__
const GLOS = __GLOS__;   // czasy słów lektora (rysowany.py glos); null = film bez lektora

const glos = GLOS ? await Voice.load(GLOS) : null;
// napisy rolki silnika wyłączone: napisy lektora idą do projektu edytora jako tekst (karaoke)
const zbudujBezNapisow = () => { const s = zbuduj(glos); s.captions = null; return s; };
const sb = zbudujBezNapisow();
const scene = sb.scene();
const W = scene.h > scene.w ? 1080 : 1920, H = Math.round(W * scene.h / scene.w), DUR = scene.duration + 1;
Object.assign(window, { __W: W, __H: H, __DUR: DUR });
const c = document.getElementById('c');
c.style.width = W + 'px'; c.style.height = H + 'px';
const player = new Player(c, scene, { trigger: 'manual', audio: false });
window.__player = player;
window.__silnik = { zbuduj: zbudujBezNapisow, Sketch, loadFonts };
window.__seek = (t) => { player.seek(t); };
// oś filmu dla rysowany.py film: gdzie silnik postawił zdania lektora i gdzie ściera tablicę
window.__os = () => ({
  dlugosc: DUR, w: W, h: H, format: sb.format, styl: sb.theme ?? 'paper',
  zdania: sb.audio.map((a) => {
    const moje = sb.items.filter((it) => it.beat === a.id).map((it) => it.seg.start);
    return { id: a.id, start: a.start, dur: a.dur, czeka: a.wait ?? 0,
             rysunek_od: moje.length ? Math.min(...moje) : a.start, rysunek_do: a.drawEnd ?? a.start + a.dur };
  }),
  scieranie: sb.clears.map((k) => k.item.seg.start),
});
await player.loaded;
player.seek(0);
window.__ready = true;
if (!new URLSearchParams(location.search).has('render')) player.play();   // podgląd dla człowieka (bez dźwięku)
</script></body></html>
"#;

const SCENA: &str = r#"// Scena filmu rysowanego (silnikjava, MIT): punkt startu z rysowany.py nowy, przerób ją na swój temat.
// Zasady rysownika: skill film-rysowany, references/zasady-rysownika.md (kopia docs/ZASADY.md silnika).
// Kadr sceny __W__×__H__ jednostek (render __RW__×__RH__ px)__STREFA__. Czas wynika z ręki i lektora, nie z wpisanych sekund:
// obiekt w całości (kontur → kolor → detale → podpis), potem następny; kotwica `cue` na pierwszym kroku obiektu.
import { Storyboard, rect, line } from '/_lib/silnikjava/src/index.js';

export function zbuduj(glos) {
  const sb = new Storyboard({ theme: '__STYL__'__FORMAT__ });
  const tytul = () => {
    sb.write(__TYTULJS__, __CX__, __TY__, { size: __TS__, font: 'title', align: 'center', keep: true });
    sb.pen(line(__UX0__, __UY__, __UX1__, __UY__, { seed: 2 }), { color: 'teal', w: 4, keep: true });
  };
  // jeden obiekt na zdanie: ramka, kolor, podpis (kolejne miejsca w siatce; co __NA_TABLICY__ zdania ścieranie tablicy)
  const obiekt = (i, cue) => {
    const k = i % __NA_TABLICY__, x = __X0__ + k * __DX__, y = __Y0__ + k * __DY__;
    sb.pen(rect(x, y, __BW__, __BH__, { seed: 10 + i }), { color: 'ink', w: 3, seed: 10 + i, cue });
    sb.crayon([[x + 6, y + 6], [x + __BW__ - 6, y + 6], [x + __BW__ - 6, y + __BH__ - 6], [x + 6, y + __BH__ - 6]],
              { color: ['sky', 'coral', 'ochre', 'teal'][i % 4], seed: 20 + i });
    sb.write(String(i + 1), x + __BW__ / 2, y + __BH__ / 2 + 18, { size: 56, align: 'center' });
  };
  if (!glos) {                       // bez lektora: tempo ręki, na końcu chwila na obejrzenie
    tytul();
    for (let i = 0; i < 3; i++) obiekt(i);
    sb.wait(1);
    return sb;
  }
  sb.say(glos.beat(1), tytul);       // zdanie 1: tytuł (ręka rusza 0,3 s przed głosem)
  glos.beats.slice(1).forEach((b, i) => {
    if (i > 0 && i % __NA_TABLICY__ === 0) sb.clear();
    sb.say(b, () => obiekt(i, b.words[0]?.w));
  });
  sb.wait(0.8);
  return sb;
}
"#;

const LINT_JS: &str = r#"async () => {
  // jak tools/lint.mjs silnikjava: świeży scenariusz, Sketch z prawdziwymi krojami stylu, sb.lint(sk)
  const S = window.__silnik, sb = S.zbuduj();
  const sk = new S.Sketch(window.__player.ctx, { theme: sb.theme ?? 'paper' });
  await S.loadFonts(sk.fonts);
  const problemy = sb.lint(sk).map((i) => ({ poziom: i.level === 'warn' ? 'uwaga' : 'blad', t: +i.time.toFixed(2),
                                             nazwa: i.name, problem: i.problem }));
  const kroki = [...sb.items].sort((a, b) => a.seg.start - b.seg.start).map((i) => ({ start: +i.seg.start.toFixed(2),
    dur: +i.seg.dur.toFixed(2), nazwa: i.name, zdanie: i.beat ?? null,
    kotwica: i.cue ? { slowo: i.cue.word, t: +i.cue.target.toFixed(2) } : null }));
  return { dlugosc: sb.duration, krokow: sb.items.length, problemy, kroki };
}"#;

const AUDYT_JS: &str = r#"({ fps, jumpPx, width }) => {
  // jak tools/audit.mjs silnikjava (sizeCanvas na szerokość `width`, rozgrzewka, render każdej klatki,
  // pozycja ręki z sk.tool w jednostkach sceny)
  const pl = window.__player, c = pl.canvas;
  Object.assign(c.style, { position: 'fixed', left: '0', top: '0', maxWidth: 'none' });
  c.style.width = `${width}px`; c.style.height = `${Math.round((width * pl.scene.h) / pl.scene.w)}px`;
  pl.pause(); pl.resize();
  const sk = pl.sk, sc = pl.scene.w / (sk.ctx.canvas.width || pl.scene.w);
  let pos = null;
  const orig = sk.tool.bind(sk);
  sk.tool = (x, y, o) => {
    const m = sk.ctx.getTransform();
    pos = { x: (m.a * x + m.c * y + m.e) * sc, y: (m.b * x + m.d * y + m.f) * sc };
    return orig(x, y, o);
  };
  for (let i = 0; i < 10; i++) pl.renderAt(i / fps);
  const times = [], track = [], n = Math.ceil(pl.duration * fps);
  for (let i = 0; i <= n; i++) {
    const t = i / fps; pos = null;
    const t0 = performance.now(); pl.renderAt(t); times.push(performance.now() - t0);
    track.push(pos && { t, ...pos });
  }
  sk.tool = orig;
  const step = track.map((q, i) => (i && q && track[i - 1] ? Math.hypot(q.x - track[i - 1].x, q.y - track[i - 1].y) : 0));
  const jumps = []; let visible = 0, maxSpeed = 0;
  for (let i = 0; i < track.length; i++) {
    if (track[i]) visible++;
    maxSpeed = Math.max(maxSpeed, step[i] * fps);
    const around = Math.max(step[i - 1] ?? 0, step[i + 1] ?? 0);
    if (step[i] > jumpPx && step[i] > 2.5 * around) jumps.push({ t: +track[i].t.toFixed(2), px: Math.round(step[i]) });
  }
  const sorted = [...times].sort((a, b) => a - b);
  const q = (k) => sorted[Math.min(sorted.length - 1, Math.floor(k * sorted.length))];
  return { klatek: times.length, sr_ms: times.reduce((a, b) => a + b, 0) / times.length, p95_ms: q(0.95),
           max_ms: sorted[sorted.length - 1], reka_proc: (100 * visible) / track.length, vmax: maxSpeed, skoki: jumps };
}"#;

fn num(x: f64) -> Value {
    Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

fn zaokraglij_wartosc(v: &Value, n: usize) -> Value {
    match v {
        Value::Number(liczba) => {
            let s = liczba.to_string();
            if s.contains(['.', 'e', 'E']) {
                num(zaokraglij(v.as_f64().unwrap_or(0.0), n))
            } else {
                v.clone()
            }
        }
        _ => v.clone(),
    }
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

fn sciezka_posix(p: &Path) -> String {
    czysc_sciezke(&p.to_string_lossy())
}

fn klucz_czasu(x: f64) -> i64 {
    (zaokraglij(x, 3) * 1000.0).round() as i64
}

fn f64_z(v: &Value) -> Result<f64, BladSkryptu> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| traceback("OverflowError", "int too large to convert to float")),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| {
            traceback(
                "ValueError",
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(traceback(
            "TypeError",
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_py(inne)
            ),
        )),
    }
}

fn typ_py(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn pole_str(v: &Value, klucz: &str) -> Result<String, BladSkryptu> {
    let x = v
        .get(klucz)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu(klucz)))?;
    match x {
        Value::String(s) => Ok(s.clone()),
        inne => Ok(fjson::tekst_pythona(inne)),
    }
}

fn pole_f64(v: &Value, klucz: &str) -> Result<f64, BladSkryptu> {
    let x = v
        .get(klucz)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu(klucz)))?;
    f64_z(x)
}

fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

#[derive(Clone)]
struct Slowo {
    tekst: String,
    start: f64,
    koniec: f64,
}

#[derive(Clone)]
struct Zdanie {
    tekst: String,
    start: f64,
    koniec: f64,
    ujecie: Value,
    slowa: Vec<Slowo>,
}

fn str_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => fjson::tekst_pythona(inne),
    }
}

fn zdania_z_osi(os_: &Value) -> Result<Vec<Zdanie>, BladSkryptu> {
    let mut out = Vec::new();
    let Some(lista) = os_.get("zdania").and_then(Value::as_array) else {
        return Ok(out);
    };
    for z in lista {
        let mut slowa = Vec::new();
        if let Some(arr) = z.get("slowa").and_then(Value::as_array) {
            for w in arr {
                slowa.push(Slowo {
                    tekst: pole_str(w, "tekst")?,
                    start: pole_f64(w, "start")?,
                    koniec: pole_f64(w, "koniec")?,
                });
            }
        }
        out.push(Zdanie {
            tekst: pole_str(z, "tekst")?,
            start: pole_f64(z, "start")?,
            koniec: pole_f64(z, "koniec")?,
            ujecie: z.get("ujecie").cloned().unwrap_or(Value::Null),
            slowa,
        });
    }
    Ok(out)
}

fn zdania_ze_slow(slowa: &[Value]) -> Result<Vec<Zdanie>, BladSkryptu> {
    let mut out: Vec<Zdanie> = Vec::new();
    for w in slowa {
        let tekst = match w.get("text").filter(|v| prawda(Some(*v))) {
            Some(v) => str_wartosci(v),
            None => match w.get("tekst").filter(|v| prawda(Some(*v))) {
                Some(v) => str_wartosci(v),
                None => String::new(),
            },
        };
        let tekst = tekst.trim().to_owned();
        if tekst.is_empty() {
            continue;
        }
        let nowe = match out.last() {
            None => true,
            Some(z) => z
                .slowa
                .last()
                .map(|w| KONIEC_ZDANIA.is_match(&w.tekst))
                .unwrap_or(false),
        };
        if nowe {
            out.push(Zdanie {
                tekst: String::new(),
                start: 0.0,
                koniec: 0.0,
                ujecie: Value::String("u1".to_owned()),
                slowa: Vec::new(),
            });
        }
        let koniec_v = match w.get("end") {
            Some(v) => v,
            None => w.get("koniec").ok_or_else(|| traceback("KeyError", "'koniec'"))?,
        };
        let slowo = Slowo {
            tekst,
            start: f64_z(w.get("start").ok_or_else(|| traceback("KeyError", "'start'"))?)?,
            koniec: f64_z(koniec_v)?,
        };
        out.last_mut().unwrap().slowa.push(slowo);
    }
    for z in &mut out {
        z.tekst = z.slowa.iter().map(|w| w.tekst.clone()).collect::<Vec<_>>().join(" ");
        z.start = z.slowa.first().map(|w| w.start).unwrap_or(0.0);
        z.koniec = z.slowa.last().map(|w| w.koniec).unwrap_or(0.0);
    }
    Ok(out)
}

fn voice_json(zdania: &[Zdanie], lektor: &str, podzialy: Option<&HashSet<i64>>) -> Value {
    let mut beats = Vec::new();
    let mut meta = Vec::new();
    for (i, z) in zdania.iter().enumerate() {
        let nr = i + 1;
        let st = z.start;
        let mut slowa = Vec::new();
        for w in &z.slowa {
            let mut m = Map::new();
            m.insert("w".to_owned(), Value::String(w.tekst.clone()));
            m.insert("s".to_owned(), num(zaokraglij((w.start - st).max(0.0), 3)));
            m.insert("e".to_owned(), num(zaokraglij((w.koniec - st).max(0.0), 3)));
            if let Some(p) = podzialy
                && p.contains(&klucz_czasu(w.start))
            {
                m.insert("p".to_owned(), Value::Bool(true));
            }
            slowa.push(Value::Object(m));
        }
        let mut beat = Map::new();
        beat.insert("id".to_owned(), Value::String(format!("b{nr}")));
        beat.insert("text".to_owned(), Value::String(z.tekst.clone()));
        beat.insert("audio".to_owned(), Value::Null);
        beat.insert("duration".to_owned(), num(zaokraglij(z.koniec - st, 3)));
        beat.insert("ujecie".to_owned(), z.ujecie.clone());
        beat.insert("words".to_owned(), Value::Array(slowa));
        beats.push(Value::Object(beat));
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(format!("b{nr}")));
        m.insert("start".to_owned(), num(zaokraglij(st, 3)));
        m.insert("koniec".to_owned(), num(zaokraglij(z.koniec, 3)));
        meta.push(Value::Object(m));
    }
    let mut top = Map::new();
    top.insert("source".to_owned(), Value::String("jarvo".to_owned()));
    top.insert("lektor".to_owned(), Value::String(lektor.to_owned()));
    top.insert("zdania".to_owned(), Value::Array(meta));
    top.insert("beats".to_owned(), Value::Array(beats));
    Value::Object(top)
}

fn strona(import_sceny: &str, glos: Option<&str>, tytul: &str) -> String {
    let glos_js = match glos {
        Some(g) => fjson::dumps(&Value::String(g.to_owned()), true, false, None),
        None => "null".to_owned(),
    };
    STRONA
        .replace("__TYTUL__", &tytul.replace('<', "&lt;"))
        .replace("__IMPORT__", import_sceny)
        .replace("__GLOS__", &glos_js)
}

fn scena(styl: &str, pion: bool, tytul: &str) -> String {
    let (w, h, rw, rh, cx, ty, ts, ux0, ux1, uy, x0, y0, dx, dy, bw, bh, na_tablicy, strefa) = if pion {
        (
            720,
            1280,
            1080,
            1920,
            338,
            250,
            60,
            120,
            556,
            275,
            168,
            330,
            0,
            180,
            340,
            150,
            3,
            ", strefa bezpieczna rolki x 36 do 640, y 150 do 900",
        )
    } else {
        (
            1280, 720, 1920, 1080, 640, 130, 72, 380, 900, 160, 140, 280, 360, 0, 280, 260, 3, "",
        )
    };
    let format = if pion { ", format: 'reel'" } else { "" };
    let tytul_js = fjson::dumps(&Value::String(tytul.to_owned()), false, false, None);
    SCENA
        .replace("__W__", &w.to_string())
        .replace("__H__", &h.to_string())
        .replace("__RW__", &rw.to_string())
        .replace("__RH__", &rh.to_string())
        .replace("__STREFA__", strefa)
        .replace("__STYL__", styl)
        .replace("__FORMAT__", format)
        .replace("__TYTULJS__", &tytul_js)
        .replace("__CX__", &cx.to_string())
        .replace("__TY__", &ty.to_string())
        .replace("__TS__", &ts.to_string())
        .replace("__UX0__", &ux0.to_string())
        .replace("__UX1__", &ux1.to_string())
        .replace("__UY__", &uy.to_string())
        .replace("__X0__", &x0.to_string())
        .replace("__Y0__", &y0.to_string())
        .replace("__DX__", &dx.to_string())
        .replace("__DY__", &dy.to_string())
        .replace("__BW__", &bw.to_string())
        .replace("__BH__", &bh.to_string())
        .replace("__NA_TABLICY__", &na_tablicy.to_string())
}

fn silnik() -> Result<PathBuf, BladSkryptu> {
    if !nz::silnikjava_gotowe()? {
        return Err(BladSkryptu::SystemExit(
            "✗ brak silnikjava: python3 $HERMES_HOME/scripts/narzedzia.py instaluj silnikjava".to_owned(),
        ));
    }
    Ok(nz::SILNIKJAVA.clone())
}

fn style(sj: &Path) -> Result<Vec<Value>, BladSkryptu> {
    let plik = sj.join("examples").join("scenes").join("styles").join("index.js");
    let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let mut out = Vec::new();
    for m in STYLE_RE.captures_iter(&tekst) {
        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), Value::String(m[1].to_owned()));
        mapa.insert("nazwa".to_owned(), Value::String(m[2].to_owned()));
        mapa.insert("wzor".to_owned(), Value::String(m[3].to_owned()));
        mapa.insert("opis".to_owned(), Value::String(m[4].replace("\\\\", "\\")));
        out.push(Value::Object(mapa));
    }
    Ok(out)
}

fn sciezka_lektora(p: &str, bazy: &[PathBuf]) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let mut kandydaci: Vec<PathBuf> = vec![cwd];
    kandydaci.extend(bazy.iter().cloned());
    let pp = Path::new(p);
    for baza in kandydaci {
        let q = if pp.is_absolute() {
            pp.to_path_buf()
        } else {
            baza.join(pp)
        };
        if q.is_file() {
            return Some(edytor::resolve_sciezki(&q));
        }
    }
    None
}

fn czytaj_pcm(plik: &Path) -> Result<Vec<i16>, BladSkryptu> {
    let args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        plik.to_string_lossy().into_owned(),
        "-f".to_owned(),
        "s16le".to_owned(),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        SR.to_string(),
        "-".to_owned(),
    ];
    let wyjscie = Command::new("ffmpeg")
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    if !wyjscie.status.success() {
        let stderr = String::from_utf8_lossy(&wyjscie.stderr).into_owned();
        let ogon: String = stderr
            .chars()
            .rev()
            .take(300)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(BladSkryptu::SystemExit(format!(
            "✗ ffmpeg nie odczytał {}: {ogon}",
            plik.display()
        )));
    }
    let bajty = &wyjscie.stdout[..wyjscie.stdout.len() / 2 * 2];
    Ok(bajty
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect())
}

fn uloz_lektor(pcm: &[i16], glos: &Value, os_: &Value) -> (Vec<i16>, Vec<Value>) {
    let mut start_silnika: HashMap<String, f64> = HashMap::new();
    if let Some(zdania) = os_.get("zdania").and_then(Value::as_array) {
        for z in zdania {
            let id = z.get("id").map(str_wartosci).unwrap_or_default();
            let start = z.get("start").and_then(Value::as_f64).unwrap_or(0.0);
            start_silnika.insert(id, start);
        }
    }
    let zdania = glos
        .get("zdania")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let beats = glos.get("beats").and_then(Value::as_array).cloned().unwrap_or_default();
    let dlugosc = os_.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0);
    let n = zaokraglij_do_int(dlugosc * SR as f64).max(0) as usize;
    let mut out = vec![0i16; n];
    let mut slowa_out: Vec<Value> = Vec::new();
    for (i, (z, beat)) in zdania.iter().zip(beats.iter()).enumerate() {
        let id = z.get("id").map(str_wartosci).unwrap_or_default();
        let Some(&t_start) = start_silnika.get(&id) else {
            continue;
        };
        let z_start = z.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let z_koniec = z.get("koniec").and_then(Value::as_f64).unwrap_or(0.0);
        let przed = if i > 0 {
            let poprz = zdania[i - 1].get("koniec").and_then(Value::as_f64).unwrap_or(0.0);
            PRZED.min((z_start - poprz) / 2.0)
        } else {
            PRZED.min(z_start)
        };
        let po = if i + 1 < zdania.len() {
            let nast = zdania[i + 1].get("start").and_then(Value::as_f64).unwrap_or(0.0);
            PO.min((nast - z_koniec) / 2.0)
        } else {
            PO
        };
        let a = zaokraglij_do_int((z_start - przed) * SR as f64);
        let b = (pcm.len() as i64).min(zaokraglij_do_int((z_koniec + po) * SR as f64));
        let na = zaokraglij_do_int((t_start - przed) * SR as f64);
        let a_idx = a.max(0) as usize;
        let b_idx = b.max(0).min(pcm.len() as i64) as usize;
        if a_idx < b_idx {
            for (offset, v) in pcm[a_idx..b_idx].iter().enumerate() {
                let k = na + offset as i64;
                if k >= 0 && (k as usize) < out.len() {
                    let suma = out[k as usize] as i32 + *v as i32;
                    out[k as usize] = suma.clamp(-32768, 32767) as i16;
                }
            }
        }
        if let Some(words) = beat.get("words").and_then(Value::as_array) {
            for w in words {
                let mut m = Map::new();
                let s = w.get("s").and_then(Value::as_f64).unwrap_or(0.0);
                let e = w.get("e").and_then(Value::as_f64).unwrap_or(0.0);
                m.insert("start".to_owned(), num(zaokraglij(t_start + s, 3)));
                m.insert("end".to_owned(), num(zaokraglij(t_start + e, 3)));
                m.insert(
                    "text".to_owned(),
                    Value::String(w.get("w").map(str_wartosci).unwrap_or_default()),
                );
                if prawda(w.get("p")) {
                    m.insert("podzial".to_owned(), Value::Bool(true));
                }
                slowa_out.push(Value::Object(m));
            }
        }
    }
    (out, slowa_out)
}

fn zapisz_wav(pcm: &[i16], plik: &Path) -> Result<PathBuf, BladSkryptu> {
    let mut dane = Vec::with_capacity(pcm.len() * 2);
    for v in pcm {
        dane.extend_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::with_capacity(44 + dane.len());
    let sr = SR as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + dane.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(dane.len() as u32).to_le_bytes());
    out.extend_from_slice(&dane);
    let mut f = fs::File::create(plik).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, plik)))?;
    f.write_all(&out)
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, plik)))?;
    Ok(plik.to_path_buf())
}

fn ciecia(os_: &Value, glos: Option<&Value>) -> Vec<f64> {
    let scieranie: Vec<f64> = os_
        .get("scieranie")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let zdania = os_.get("zdania").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(glos) = glos.filter(|_| !zdania.is_empty()) else {
        let mut out: Vec<f64> = scieranie.into_iter().map(|t| zaokraglij(t, 3)).collect();
        out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        return out;
    };
    let mut ujecie: HashMap<String, Value> = HashMap::new();
    if let Some(beats) = glos.get("beats").and_then(Value::as_array) {
        for b in beats {
            let id = b.get("id").map(str_wartosci).unwrap_or_default();
            ujecie.insert(id, b.get("ujecie").cloned().unwrap_or(Value::Null));
        }
    }
    let mut out = Vec::new();
    for para in zdania.windows(2) {
        let (prev, z) = (&para[0], &para[1]);
        let id_z = z.get("id").map(str_wartosci).unwrap_or_default();
        let id_p = prev.get("id").map(str_wartosci).unwrap_or_default();
        let uj_z = ujecie.get(&id_z).cloned().unwrap_or(Value::Null);
        let uj_p = ujecie.get(&id_p).cloned().unwrap_or(Value::Null);
        if uj_z == uj_p {
            continue;
        }
        let t = z.get("rysunek_od").and_then(Value::as_f64).unwrap_or(0.0);
        let rys_do = prev.get("rysunek_do").and_then(Value::as_f64).unwrap_or(0.0);
        let mut kandydaci = vec![t];
        for &s in &scieranie {
            if rys_do - 1e-6 <= s && s <= t {
                kandydaci.push(s);
            }
        }
        let min = kandydaci.into_iter().reduce(f64::min).unwrap_or(t);
        out.push(zaokraglij(min, 3));
    }
    out
}

fn w_przegladarce(
    strona_html: &Path,
    zadania: &[(String, Option<Value>)],
) -> Result<(Vec<Value>, Vec<String>), BladSkryptu> {
    let rodzic = edytor::resolve_sciezki(strona_html.parent().unwrap_or_else(|| Path::new(".")));
    let serwer = crate::html_wideo::serve(rodzic, true, Vec::new())?;
    let mut page = Przegladarka::start()?;
    page.nowa_strona(&OpcjeStrony {
        szer: 1920,
        wys: 1080,
        skala: 1.0,
        timeout_ms: crate::html_wideo::TIMEOUT_MS,
    })?;
    let nazwa = strona_html
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let url = format!("http://127.0.0.1:{}/{nazwa}?render=1", serwer.port());
    if let Some(msg) = page.goto(&url, "load", None)? {
        return Err(traceback("playwright._impl._errors.Error", msg));
    }
    crate::html_wideo::czekaj_gotowe(&mut page, "window.__ready === true", None)?;
    let mut wyniki = Vec::new();
    for (js, arg) in zadania {
        let v = match arg {
            Some(a) => page.evaluate(js, a.clone())?,
            None => page.evaluate(js, Value::Null)?,
        };
        wyniki.push(v);
    }
    let bledy = page.bledy().to_vec();
    page.zamknij();
    Ok((wyniki, bledy))
}

fn ocena(lint: &Value, audyt: Option<&Value>, budzet: f64) -> Value {
    let problemy = lint
        .get("problemy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut bledy = Vec::new();
    let mut uwagi = Vec::new();
    for p in problemy {
        let poziom = p.get("poziom").and_then(Value::as_str).unwrap_or("");
        if poziom == "blad" {
            bledy.push(p);
        } else {
            uwagi.push(p);
        }
    }
    let ok_lint = bledy.is_empty();
    let mut lint_w = Map::new();
    lint_w.insert(
        "krokow".to_owned(),
        lint.get("krokow").cloned().unwrap_or(Value::from(0)),
    );
    let dl_val = lint.get("dlugosc").cloned().unwrap_or(Value::from(0));
    lint_w.insert("dlugosc_s".to_owned(), zaokraglij_wartosc(&dl_val, 2));
    lint_w.insert("bledy".to_owned(), Value::Array(bledy));
    lint_w.insert("uwagi".to_owned(), Value::Array(uwagi));
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(ok_lint));
    wynik.insert("lint".to_owned(), Value::Object(lint_w));
    if let Some(a) = audyt {
        let mut au = Map::new();
        if let Some(obj) = a.as_object() {
            for (k, v) in obj {
                au.insert(k.clone(), zaokraglij_wartosc(v, 1));
            }
        }
        let p95 = au.get("p95_ms").and_then(Value::as_f64).unwrap_or(0.0);
        let w_budzecie = p95 <= budzet;
        au.insert("w_budzecie".to_owned(), Value::Bool(w_budzecie));
        let skoki_puste = au
            .get("skoki")
            .and_then(Value::as_array)
            .map(|s| s.is_empty())
            .unwrap_or(true);
        let ok = wynik.get("ok").and_then(Value::as_bool).unwrap_or(false) && skoki_puste && w_budzecie;
        wynik.insert("ok".to_owned(), Value::Bool(ok));
        wynik.insert("audyt".to_owned(), Value::Object(au));
    }
    Value::Object(wynik)
}

fn html_wideo(argv: &[String]) -> Result<(), BladSkryptu> {
    let exe = std::env::current_exe().map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let wyjscie = Command::new(exe)
        .arg("skrypt")
        .arg("html_wideo")
        .args(argv)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let stdout = String::from_utf8_lossy(&wyjscie.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&wyjscie.stderr).into_owned();
    for linia in stderr.lines() {
        if !linia.starts_with("⚠ pomiar animacji") {
            eprintln!("{linia}");
        }
    }
    if !wyjscie.status.success() {
        let kod = wyjscie.status.code().unwrap_or(1);
        return Err(BladSkryptu::SystemExit(format!(
            "✗ html_wideo.py {}: kod {kod}",
            argv.first().map(String::as_str).unwrap_or("")
        )));
    }
    eprintln!("{}", stdout.trim());
    Ok(())
}

fn zmien_rozszerzenie(sciezka: &str, nowe: &str) -> String {
    let p = Path::new(sciezka);
    match p.file_stem() {
        Some(s) => {
            let rodzic = p.parent().map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
            let nazwa = format!("{}{}", s.to_string_lossy(), nowe);
            if rodzic.is_empty() {
                nazwa
            } else {
                format!("{rodzic}/{nazwa}")
            }
        }
        None => format!("{sciezka}{nowe}"),
    }
}

fn pole_tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn cmd_glos(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let katalog = PathBuf::from(pole_tekst(pola, "katalog").unwrap_or_default());
    let zrodlo = PathBuf::from(pole_tekst(pola, "zrodlo").unwrap_or_default());
    let index = katalog.join("index.html");
    if !index.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ brak {}/index.html (najpierw rysowany.py nowy)",
            sciezka_posix(&katalog)
        )));
    }
    let tekst = przenosne::czytaj_tekst(&zrodlo, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let d = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let lektor_cli = pole_tekst(pola, "lektor");
    let (zdania, lektor) = if d.is_object() && d.get("zdania").is_some() {
        let z = zdania_z_osi(&d)?;
        let l = match lektor_cli {
            Some(s) => Some(Value::String(s)),
            None => d.get("lektor").cloned(),
        };
        (z, l)
    } else {
        let slowa: Vec<Value> = if let Some(arr) = d.as_array() {
            arr.clone()
        } else if let Some(arr) = d.get("words").filter(|v| prawda(Some(*v))).and_then(Value::as_array) {
            arr.clone()
        } else {
            Vec::new()
        };
        let z = zdania_ze_slow(&slowa)?;
        (z, lektor_cli.map(Value::String))
    };
    if zdania.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ {}: brak zdań ze słowami",
            sciezka_posix(&zrodlo)
        )));
    }
    let plik = match lektor.as_ref().filter(|v| prawda(Some(*v))) {
        Some(v) => {
            let p = str_wartosci(v);
            let rodzic = edytor::resolve_sciezki(&zrodlo)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            sciezka_lektora(&p, &[rodzic])
        }
        None => None,
    };
    let Some(plik) = plik else {
        let repr = match &lektor {
            Some(Value::String(s)) => system::repr_napisu(s),
            Some(Value::Null) | None => "None".to_owned(),
            Some(inne) => fjson::tekst_pythona(inne),
        };
        return Err(BladSkryptu::SystemExit(format!(
            "✗ nie znajduję nagrania lektora ({repr}): podaj --lektor plik"
        )));
    };
    let mut podzialy: Option<HashSet<i64>> = None;
    let slowa_lektora = plik.with_extension("slowa.json");
    if slowa_lektora.is_file() {
        let t = przenosne::czytaj_tekst(&slowa_lektora, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let lista = parsuj_json(&t).map_err(BladSkryptu::from)?;
        let mut zbior: HashSet<i64> = HashSet::new();
        if let Some(arr) = lista.as_array() {
            for w in arr {
                if w.is_object()
                    && prawda(w.get("podzial"))
                    && let Some(s) = w.get("start")
                {
                    zbior.insert(klucz_czasu(f64_z(s)?));
                }
            }
        }
        podzialy = Some(zbior);
    }
    let glos_dir = katalog.join("glos");
    fs::create_dir_all(&glos_dir).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &glos_dir)))?;
    let voice_path = glos_dir.join("voice.json");
    let voice = voice_json(&zdania, &sciezka_posix(&plik), podzialy.as_ref());
    wl::write_json(&voice_path, &voice).map_err(BladSkryptu::from)?;
    let html = przenosne::czytaj_tekst(&index, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let nowy_html = GLOS_RE.replacen(&html, 1, r#"const GLOS = "glos/voice.json";"#);
    fs::write(&index, nowy_html.as_ref())
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &index)))?;
    let liczba_slow: usize = zdania.iter().map(|z| z.slowa.len()).sum();
    let mut odp = Map::new();
    odp.insert("glos".to_owned(), Value::String(sciezka_posix(&voice_path)));
    odp.insert("zdania".to_owned(), Value::from(zdania.len() as u64));
    odp.insert("slowa".to_owned(), Value::from(liczba_slow));
    odp.insert("lektor".to_owned(), Value::String(sciezka_posix(&plik)));
    odp.insert(
        "uzycie".to_owned(),
        Value::String("scena.js: sb.say(glos.beat(N), () => { … cue: 'słowo' … })".to_owned()),
    );
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn cmd_sprawdz(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    silnik()?;
    nz::wymagaj_playwright("", "JARVO_RYSOWANY_REEXEC", "brak playwright w Pythonie", "")?;
    let katalog = PathBuf::from(pole_tekst(pola, "katalog").unwrap_or_default());
    let strona_html = katalog.join("index.html");
    if !strona_html.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ brak {}",
            sciezka_posix(&strona_html)
        )));
    }
    let skok = pola.get("skok").and_then(Value::as_i64).unwrap_or(SKOK_PX);
    let budzet = pola.get("budzet").and_then(Value::as_f64).unwrap_or(BUDZET_MS);
    let bez_audytu = pola.get("bez_audytu").and_then(Value::as_bool).unwrap_or(false);
    let mut zadania: Vec<(String, Option<Value>)> = vec![(LINT_JS.to_owned(), None)];
    if !bez_audytu {
        let mut arg = Map::new();
        arg.insert("fps".to_owned(), Value::from(FPS_AUDYTU));
        arg.insert("jumpPx".to_owned(), Value::from(skok));
        arg.insert("width".to_owned(), Value::from(1280));
        zadania.push((AUDYT_JS.to_owned(), Some(Value::Object(arg))));
    }
    let (wyniki, bledy_strony) = w_przegladarce(&strona_html, &zadania)?;
    let mut w = ocena(&wyniki[0], wyniki.get(1), budzet);
    if !bledy_strony.is_empty() {
        let mut unikalne: Vec<Value> = Vec::new();
        let mut widziane: HashSet<String> = HashSet::new();
        for b in &bledy_strony {
            if widziane.insert(b.clone()) {
                unikalne.push(Value::String(b.clone()));
            }
        }
        if let Some(obj) = w.as_object_mut() {
            obj.insert("bledy_strony".to_owned(), Value::Array(unikalne));
            obj.insert("ok".to_owned(), Value::Bool(false));
        }
    }
    let ok = w.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let mut do_pliku = w.as_object().cloned().unwrap_or_default();
    do_pliku.insert(
        "kroki".to_owned(),
        wyniki[0].get("kroki").cloned().unwrap_or(Value::Null),
    );
    wl::write_json(&katalog.join("sprawdzenie.json"), &Value::Object(do_pliku)).map_err(BladSkryptu::from)?;
    if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
        println!("{}", fjson::dumps(&w, false, false, Some(1)));
    } else {
        let li = w.get("lint").cloned().unwrap_or(Value::Null);
        let krokow = li.get("krokow").and_then(Value::as_i64).unwrap_or(0);
        let bledy = li.get("bledy").and_then(Value::as_array).cloned().unwrap_or_default();
        let uwagi = li.get("uwagi").and_then(Value::as_array).cloned().unwrap_or_default();
        let dlugosc_tekst = fjson::tekst_pythona(&li.get("dlugosc_s").cloned().unwrap_or(Value::Null));
        println!(
            "lint: {} kroków, {} s, {} błędów, {} uwag",
            krokow,
            dlugosc_tekst,
            bledy.len(),
            uwagi.len()
        );
        for p in bledy.iter().chain(uwagi.iter()) {
            let poziom = p.get("poziom").and_then(Value::as_str).unwrap_or("");
            let t = p.get("t").and_then(Value::as_f64).unwrap_or(0.0);
            let nazwa = p.get("nazwa").and_then(Value::as_str).unwrap_or("");
            let problem = p.get("problem").and_then(Value::as_str).unwrap_or("");
            println!(
                "  {}  {:6.2} s  {}: {}",
                if poziom == "blad" { "BŁĄD " } else { "uwaga" },
                t,
                nazwa,
                problem
            );
        }
        if let Some(au) = w.get("audyt") {
            let klatek = au.get("klatek").and_then(Value::as_i64).unwrap_or(0);
            let p95 = fjson::tekst_pythona(&au.get("p95_ms").cloned().unwrap_or(Value::Null));
            let reka = fjson::tekst_pythona(&au.get("reka_proc").cloned().unwrap_or(Value::Null));
            let vmax = au.get("vmax").and_then(Value::as_f64).unwrap_or(0.0);
            let skoki: Vec<String> = au
                .get("skoki")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .take(5)
                        .map(|s| {
                            format!(
                                "{}s:{}px",
                                fjson::tekst_pythona(s.get("t").unwrap_or(&Value::Null)),
                                fjson::tekst_pythona(s.get("px").unwrap_or(&Value::Null))
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            println!(
                "audyt: {} klatek, p95 {} ms (budżet {}), ręka {}%, vmax {} px/s{}",
                klatek,
                p95,
                py_g(budzet),
                reka,
                py_g(zaokraglij(vmax, 0)),
                if skoki.is_empty() {
                    ", bez skoków".to_owned()
                } else {
                    format!(", skoki: {}", skoki.join(" "))
                }
            );
        }
        if let Some(arr) = w.get("bledy_strony").and_then(Value::as_array) {
            for b in arr {
                let s = b.as_str().unwrap_or("");
                let przyciete: String = s.chars().take(300).collect();
                println!("  ! strona: {przyciete}");
            }
        }
        println!(
            "{}",
            if ok {
                "✓ zasady rysownika i płynność OK"
            } else {
                "✗ do poprawy (scena.js), potem sprawdz od nowa"
            }
        );
    }
    Ok(if ok { 0 } else { 1 })
}

fn cmd_film(pola: &Map<String, Value>, z_kodu: &[String]) -> Result<i32, BladSkryptu> {
    silnik()?;
    nz::wymagaj_playwright("", "JARVO_RYSOWANY_REEXEC", "brak playwright w Pythonie", "")?;
    let katalog = PathBuf::from(pole_tekst(pola, "katalog").unwrap_or_default());
    let strona_html = katalog.join("index.html");
    if !strona_html.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ brak {}",
            sciezka_posix(&strona_html)
        )));
    }
    let (wyniki, bledy) = w_przegladarce(&strona_html, &[("() => window.__os()".to_owned(), None)])?;
    if !bledy.is_empty() {
        let mut unikalne: Vec<String> = Vec::new();
        for b in &bledy {
            if !unikalne.contains(b) {
                unikalne.push(b.clone());
            }
        }
        let tekst: String = unikalne.join("; ").chars().take(600).collect();
        return Err(BladSkryptu::SystemExit(format!("✗ strona z błędami: {tekst}")));
    }
    let os_ = wyniki.first().cloned().unwrap_or(Value::Null);
    let obraz = katalog.join("obraz.mp4");
    let w = os_.get("w").and_then(Value::as_i64).unwrap_or(0);
    let h = os_.get("h").and_then(Value::as_i64).unwrap_or(0);
    let dlugosc = os_.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0);
    let styl = os_.get("styl").and_then(Value::as_str).unwrap_or("");
    eprintln!("▶ render {}×{}, {:.1} s ({})", w, h, dlugosc, styl);
    let fps = pola.get("fps").and_then(Value::as_i64).unwrap_or(30);
    let mut argv: Vec<String> = vec![
        "wideo".to_owned(),
        sciezka_posix(&strona_html),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--dlugosc".to_owned(),
        format!("{:.3}", dlugosc),
        "--fps".to_owned(),
        fps.to_string(),
        "-o".to_owned(),
        sciezka_posix(&obraz),
    ];
    if let Some(ark) = pole_tekst(pola, "arkusz") {
        argv.push("--arkusz".to_owned());
        argv.push(ark);
    }
    html_wideo(&argv)?;
    let glos_plik = katalog.join("glos").join("voice.json");
    let zdania_puste = os_
        .get("zdania")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let glos: Option<Value> = if glos_plik.is_file() && !zdania_puste {
        let t = przenosne::czytaj_tekst(&glos_plik, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        Some(parsuj_json(&t).map_err(BladSkryptu::from)?)
    } else {
        None
    };
    let o = pole_tekst(pola, "o").unwrap_or_default();
    let mut cmd: Vec<String> = vec![
        "z-kodu".to_owned(),
        o.clone(),
        "--obraz".to_owned(),
        sciezka_posix(&obraz),
        "--strona".to_owned(),
        sciezka_posix(&strona_html),
    ];
    let tn = ciecia(&os_, glos.as_ref());
    if !tn.is_empty() {
        let cpath = katalog.join("ciecia.json");
        let arr: Vec<Value> = tn.iter().map(|t| num(*t)).collect();
        wl::write_json(&cpath, &Value::Array(arr)).map_err(BladSkryptu::from)?;
        cmd.push("--ciecia".to_owned());
        cmd.push(sciezka_posix(&cpath));
    }
    if let Some(g) = &glos {
        let lektor = g.get("lektor").and_then(Value::as_str).unwrap_or("");
        let pcm = czytaj_pcm(Path::new(lektor))?;
        let (pcm_out, slowa) = uloz_lektor(&pcm, g, &os_);
        let glos_wav = katalog.join("glos.wav");
        zapisz_wav(&pcm_out, &glos_wav)?;
        let slowa_path = katalog.join("glos.slowa.json");
        wl::write_json(&slowa_path, &Value::Array(slowa)).map_err(BladSkryptu::from)?;
        cmd.push("--glos".to_owned());
        cmd.push(sciezka_posix(&glos_wav));
        cmd.push("--slowa".to_owned());
        cmd.push(sciezka_posix(&slowa_path));
        cmd.push("--karaoke".to_owned());
    }
    cmd.extend(z_kodu.iter().cloned());
    cmd.push("--render".to_owned());
    let projekt_py = crate::util::here().join("projekt.py");
    let mut pokaz = vec![sciezka_posix(&projekt_py)];
    pokaz.extend(cmd.iter().cloned());
    eprintln!("▶ projekt edytora: {}", pokaz.join(" "));
    if crate::projekt::uruchom(&cmd) != 0 {
        return Ok(1);
    }
    let mut wynik = Map::new();
    wynik.insert("film".to_owned(), Value::String(o.clone()));
    wynik.insert(
        "projekt".to_owned(),
        Value::String(zmien_rozszerzenie(&o, ".edycja.json")),
    );
    wynik.insert("obraz".to_owned(), Value::String(sciezka_posix(&obraz)));
    wynik.insert(
        "dlugosc_s".to_owned(),
        zaokraglij_wartosc(os_.get("dlugosc").unwrap_or(&Value::Null), 2),
    );
    wynik.insert("ciecia".to_owned(), Value::Array(tn.iter().map(|t| num(*t)).collect()));
    wynik.insert("lektor".to_owned(), Value::Bool(glos.is_some()));
    let mut wszystkie_int = true;
    let mut suma = 0.0;
    let mut suma_i = 0i64;
    if let Some(zdania) = os_.get("zdania").and_then(Value::as_array) {
        for z in zdania {
            if let Some(c) = z.get("czeka") {
                if let Some(i) = c.as_i64() {
                    suma_i += i;
                    suma += i as f64;
                } else if let Some(f) = c.as_f64() {
                    wszystkie_int = false;
                    suma += f;
                }
            }
        }
    }
    let czeka = if wszystkie_int {
        Value::from(suma_i)
    } else {
        num(zaokraglij(suma, 2))
    };
    wynik.insert("czeka_na_reke_s".to_owned(), czeka);
    if let Some(ark) = pole_tekst(pola, "arkusz") {
        wynik.insert("arkusz".to_owned(), Value::String(ark));
    }
    println!("{}", fjson::dumps(&Value::Object(wynik), false, false, None));
    Ok(0)
}

fn cmd_style(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let sj = silnik()?;
    let lista = style(&sj)?;
    if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
        println!("{}", fjson::dumps(&Value::Array(lista), false, false, Some(1)));
        return Ok(0);
    }
    for s in &lista {
        let id = s.get("id").and_then(Value::as_str).unwrap_or("");
        let nazwa = s.get("nazwa").and_then(Value::as_str).unwrap_or("");
        let opis = s.get("opis").and_then(Value::as_str).unwrap_or("");
        println!("{id:<11} {nazwa:<20} {opis}");
    }
    println!("paper       Papier (domyślny)    pióro na kremowym papierze (bez filmu-wzoru)");
    Ok(0)
}

fn cmd_wzor(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let sj = silnik()?;
    nz::wymagaj_playwright("", "JARVO_RYSOWANY_REEXEC", "brak playwright w Pythonie", "")?;
    let styl_arg = pole_tekst(pola, "styl").unwrap_or_default();
    let lista = style(&sj)?;
    if !lista
        .iter()
        .any(|s| s.get("id").and_then(Value::as_str) == Some(styl_arg.as_str()))
    {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ nieznany styl {} (lista: rysowany.py style)",
            system::repr_napisu(&styl_arg)
        )));
    }
    let katalog = wl::katalog_roboczy("jarvo-rysowany-wzor-").map_err(BladSkryptu::from)?;
    let imp = format!(
        "import {{ STYLES }} from '/_lib/silnikjava/examples/scenes/styles/index.js';\nconst zbuduj = (glos) => STYLES.find((s) => s.id === {}).build(glos);",
        fjson::dumps(&Value::String(styl_arg.clone()), true, false, None)
    );
    let html = strona(
        &imp,
        Some(&format!("/_lib/silnikjava/examples/voice/{styl_arg}/voice.json")),
        &format!("wzór {styl_arg}"),
    );
    let index = katalog.join("index.html");
    fs::write(&index, html).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &index)))?;
    let arkusz = pole_tekst(pola, "arkusz").unwrap_or_else(|| format!("out/wideo/wzor-{styl_arg}.jpg"));
    let wynik = (|| -> Result<(), BladSkryptu> {
        let czasy = match pole_tekst(pola, "czasy") {
            Some(c) => c,
            None => {
                let (wyniki, _) = w_przegladarce(&index, &[("() => window.__DUR".to_owned(), None)])?;
                let dl = wyniki
                    .first()
                    .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)))
                    .unwrap_or(0.0);
                (1..9)
                    .map(|k| format!("{:.1}", dl * k as f64 / 9.0))
                    .collect::<Vec<_>>()
                    .join(",")
            }
        };
        let argv: Vec<String> = vec![
            "klatki".to_owned(),
            sciezka_posix(&index),
            "--preset".to_owned(),
            "jarvo".to_owned(),
            "--czasy".to_owned(),
            czasy,
            "--out".to_owned(),
            sciezka_posix(&katalog.join("klatki")),
            "--arkusz".to_owned(),
            arkusz.clone(),
        ];
        html_wideo(&argv)
    })();
    let _ = fs::remove_dir_all(&katalog);
    wynik?;
    let mut odp = Map::new();
    odp.insert("styl".to_owned(), Value::String(styl_arg.clone()));
    odp.insert("arkusz".to_owned(), Value::String(arkusz));
    odp.insert(
        "scena_wzoru".to_owned(),
        Value::String(format!("$SILNIKJAVA/examples/scenes/styles/{styl_arg}.js")),
    );
    odp.insert(
        "tekst_lektora_wzoru".to_owned(),
        Value::String(format!("$SILNIKJAVA/examples/voice/{styl_arg}/script.md")),
    );
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn cmd_nowy(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let sj = silnik()?;
    let styl = pole_tekst(pola, "styl").unwrap_or_else(|| "paper".to_owned());
    if styl != "paper" {
        let lista = style(&sj)?;
        if !lista
            .iter()
            .any(|s| s.get("id").and_then(Value::as_str) == Some(styl.as_str()))
        {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ nieznany styl {} (lista: rysowany.py style)",
                system::repr_napisu(&styl)
            )));
        }
    }
    let katalog = PathBuf::from(pole_tekst(pola, "katalog").unwrap_or_default());
    fs::create_dir_all(&katalog).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &katalog)))?;
    let nadpisz = pola.get("nadpisz").and_then(Value::as_bool).unwrap_or(false);
    for plik in ["index.html", "scena.js"] {
        let p = katalog.join(plik);
        if p.exists() && !nadpisz {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ {} już jest (--nadpisz, gdy od nowa)",
                sciezka_posix(&p)
            )));
        }
    }
    let tytul = pole_tekst(pola, "tytul").unwrap_or_else(|| "Jak to działa?".to_owned());
    let pion = pola.get("pion").and_then(Value::as_bool).unwrap_or(false);
    let index = katalog.join("index.html");
    fs::write(&index, strona("import { zbuduj } from './scena.js';", None, &tytul))
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &index)))?;
    let scena_p = katalog.join("scena.js");
    fs::write(&scena_p, scena(&styl, pion, &tytul))
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &scena_p)))?;
    let kat_posix = sciezka_posix(&katalog);
    let mut odp = Map::new();
    odp.insert("strona".to_owned(), Value::String(sciezka_posix(&index)));
    odp.insert("scena".to_owned(), Value::String(sciezka_posix(&scena_p)));
    odp.insert("styl".to_owned(), Value::String(styl));
    odp.insert(
        "format".to_owned(),
        Value::String(if pion {
            "pion 1080x1920".to_owned()
        } else {
            "poziom 1920x1080".to_owned()
        }),
    );
    odp.insert(
        "dalej".to_owned(),
        Value::Array(vec![
            Value::String(format!("rysowany.py glos {kat_posix} <os_czasu.json>")),
            Value::String(format!("rysowany.py sprawdz {kat_posix}")),
            Value::String(format!("rysowany.py film {kat_posix} -o out/wideo/<film>.mp4")),
        ]),
    );
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let mut args: Vec<String> = argv.to_vec();
    let mut z_kodu: Vec<String> = Vec::new();
    if let Some(i) = args.iter().position(|a| a == "--") {
        z_kodu = args[i + 1..].to_vec();
        args.truncate(i);
    }
    let pola = match parsuj_skrypt(&SCHEMAT, &args) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    if cmd != "film" && !z_kodu.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "opcje po `--` tylko przy `film` (idą do projekt.py z-kodu)".to_owned(),
        ));
    }
    match cmd.as_str() {
        "style" => cmd_style(&pola),
        "wzor" => cmd_wzor(&pola),
        "nowy" => cmd_nowy(&pola),
        "glos" => cmd_glos(&pola),
        "sprawdz" => cmd_sprawdz(&pola),
        "film" => cmd_film(&pola, &z_kodu),
        inne => Err(traceback("KeyError", system::repr_napisu(inne))),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
