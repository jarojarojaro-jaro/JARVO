//! Natywne wejście `iso.py`: figury izometryczne ze świeceniem (iso-glow) po polsku.
//!
//! Budowa strony z szablonu `iso-glow`, kontrola figur, kolory marki, figura floty z `fleet.yaml`,
//! polecenia PNG (`iso_render.cjs` przez `node`) i filmu (delegacja do `jarvo skrypt html_wideo`).
//! Logika, teksty, pliki i kody wyjścia są takie same jak w oryginale; parser argumentów pochodzi
//! z `jarvo_argumenty::parsuj_skrypt`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use regex::Regex;

use crate::granice::WzorzecGranic;
use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::Blad;
use jarvo_fundament::json::{
    dumps, prawdziwa, repr_float, repr_wartosci, tekst_pythona, typ_pythona, wartosc_cyfry, zaokraglij,
};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, z_nazwa, zlacz, zlacz_wiele};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

const OPIS: &str = r##"Figury izometryczne ze świeceniem (iso-glow) po polsku: strona HTML, kontrola, PNG i film.

    python3 iso.py zbuduj fig.js [fig2.js …] -o strona.html [--tytul "Ekspres"] [--paleta ember|city]
                          [--akcent "#E4572E" | --akcent "Marka=#E4572E,#FFB27A" …] [--motyw auto|ciemny|jasny]
                          [--kadr] [--podpis] [--demo] [--bez-stopki] [--kroj osadz|systemowy]
    python3 iso.py sprawdz fig.js|strona.html [--przegladarka [--czas 3]] [--json]
    python3 iso.py figury strona.html
    python3 iso.py png strona.html -o fig.png [--figura ID | --wszystkie] [--czas 1.5] [--rozmiar 1600x1200]
                       [--skala 2] [--motyw ciemny] [--akcent NAZWA] [--przezroczyste] [--podpis]
    python3 iso.py wideo strona.html -o film.mp4 [--figura ID] [--dlugosc 6] [--fps 30] [--rozmiar 1920x1080]
                         [--motyw ciemny] [--podpis] [--rownolegle N]
    python3 iso.py flota -o flota.html|flota.js [--fleet fleet.yaml] [--przyklad sherlock,web,studio]
                         [opcje jak w zbuduj]   # wieża floty z fleet.yaml: „jak działa usługa”

Szablon i kernel: iso-glow (April Zhu) na iso-figure (Tolga Cohce), MIT, kopia w assets/iso-glow. Nakładka Jarva:
polskie napisy, krój OFL z obrazu zamiast Google Fonts (JetBrains Mono, polskie znaki), paleta z koloru marki,
tryb kadru (sama figura: osadzenie na stronie, PNG, film), zegar wirtualny (iso_jarvo.js: api.after/every/loop
i demo() po czasie strony, więc PNG w chwili t i film są zawsze takie same) i kontrola figur (kolory tylko
z tokenów, bez zewnętrznych skryptów i adresów, czas z api). PNG i `sprawdz --przegladarka` robi
iso_render.cjs (Chromium z obrazu), film html_wideo.py Wideografa (--preset jarvo).
Figura floty (`flota`, szablon iso_flota.js): mostek szefa, pokoje agentów z fleet.yaml, demo = droga zlecenia
przez flotę; tę samą figurę z fleet.json pokazuje Centrala HQ (Jak działa usługa).
Stopka „Made with ISO-GLOW”: zostaje na naszych materiałach, --bez-stopki na pracach dla klientów (atrybucja
licencji jest w docs/SOURCES.md i w LICENSE skilla).
"##;

const KADR_CSS: &str = r#"
  /* Jarvo: kadr (?kadr, render) = sama figura na całej stronie; ?podpis = z podpisem; ?tlo=0 = przezroczyste tło */
  :root[data-kadr] body { padding:0; overflow:hidden; }
  :root[data-kadr] .wrap { max-width:none; height:100vh; display:block; }
  :root[data-kadr] .wrap > .top, :root[data-kadr] .layout > nav, :root[data-kadr] .credit, :root[data-kadr] .made-with { display:none; }
  :root[data-kadr] .layout { display:block; height:100%; }
  :root[data-kadr] figure { height:100%; display:flex; flex-direction:column; gap:1.2vmin; padding:4vmin;
    border:0; border-radius:0; background:transparent; font-size:max(13px, 1.7vmin); }
  :root[data-kadr]:not([data-podpis]) .cap { display:none; }
  :root[data-kadr] #hint { display:none; }   /* podpis w kadrze = „Rys. N · nazwa” i odczyt; podpowiedź tylko na stronie */
  :root[data-kadr] #stageHolder { aspect-ratio:auto; flex:1; min-height:0; }
  :root[data-tlo="0"] { color-scheme:normal; }
  :root[data-tlo="0"], :root[data-tlo="0"] body { background:transparent; }
"#;

const STOPKA: &str = r#"  <!-- Made-with credit: keep by default; delete this footer if you don't want it. -->
  <footer class="made-with"><a href="https://iso-glow.vercel.app" target="_blank" rel="noopener">Made with ISO-GLOW ↗</a></footer>
"#;

const GOOGLE_FONTS: &str =
    r#"<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=DM+Mono:wght@400;500&display=swap">"#;

const FIGURY_OD: &str = "<!-- FIGURES:";
const FIGURY_DO: &str = "<!-- CORE:";
const MIN_TEKST_PX: f64 = 8.0;
const ROLA_MAX: usize = 22;
const PALETY: [&str; 2] = ["ember", "city"];
const MOTYWY: [&str; 3] = ["auto", "ciemny", "jasny"];
const KROJ: [&str; 2] = [
    "jetbrains-mono-latin-wght-normal.woff2",
    "jetbrains-mono-latin-ext-wght-normal.woff2",
];
const ZAKRESY: [&str; 2] = [
    "U+0000-00FF, U+0131, U+0152-0153, U+02BB-02BC, U+02C6, U+02DA, U+02DC, U+2000-206F, U+20AC, U+2122, U+2191, U+2193, U+2212, U+2215, U+FEFF, U+FFFD",
    "U+0100-02BA, U+02BD-02C5, U+02C7-02CC, U+02CE-02D7, U+02DD-02FF, U+1E00-1E9F, U+2020, U+20A0-20AB, U+20AD-20C0, U+2C60-2C7F, U+A720-A7FF",
];
const ZAMIANY_STALE: &[(&str, &str)] = &[
    (r#"<html lang="en">"#, r#"<html lang="pl">"#),
    (r#"--mono:"DM Mono","#, r#"--mono:"JetBrains Mono","DM Mono","#),
    (r#"aria-label="Glow colour""#, r#"aria-label="Kolor poświaty""#),
    (
        r#"<button id="prev" aria-label="Previous figure">← Prev</button>"#,
        r#"<button id="prev" aria-label="Poprzednia figura">← Wstecz</button>"#,
    ),
    (
        r#"<button id="next" aria-label="Next figure">Next →</button>"#,
        r#"<button id="next" aria-label="Następna figura">Dalej →</button>"#,
    ),
    (r#"<nav id="nav" aria-label="Figures">"#, r#"<nav id="nav" aria-label="Figury">"#),
    (
        r#"<span class="hi" id="fignum">Fig 1</span>"#,
        r#"<span class="hi" id="fignum">Rys. 1</span>"#,
    ),
    (
        r#"numEl.textContent = `Fig ${idx + 1}`;"#,
        r#"numEl.textContent = `Rys. ${idx + 1}`;"#,
    ),
    (
        r#"document.title = `Fig ${idx + 1} · ${active.name}`;"#,
        r#"document.title = `Rys. ${idx + 1} · ${active.name}`;"#,
    ),
    (r#"No figures yet</p>"#, r#"Brak figur</p>"#),
    (r#"numEl.textContent = 'Fig —';"#, r#"numEl.textContent = 'Rys. —';"#),
    (
        r#"after: (ms, fn) => { const t = setTimeout(fn, ms);"#,
        r#"after: (ms, fn) => { const t = __isoCzas.after(fn, ms);"#,
    ),
    (
        r#"every: (ms, fn) => { const t = setInterval(fn, ms);"#,
        r#"every: (ms, fn) => { const t = __isoCzas.every(fn, ms);"#,
    ),
    (
        r#"fn(ts); requestAnimationFrame(f); };
      requestAnimationFrame(f);"#,
        r#"fn(ts); __isoCzas.raf(f); };
      __isoCzas.raf(f);"#,
    ),
    (
        r#"clearTimeout(el._f1); clearTimeout(el._f2);
      el._f1 = setTimeout(() => el.classList.remove('down'), 110); el._f2 = setTimeout(() => el.classList.remove('lit'), ms); },"#,
        r#"__isoCzas.clear(el._f1); __isoCzas.clear(el._f2);
      el._f1 = __isoCzas.after(() => el.classList.remove('down'), 110); el._f2 = __isoCzas.after(() => el.classList.remove('lit'), ms); },"#,
    ),
    (
        r#"power: on => { holder.classList.toggle('glow', !!on); },"#,
        r#"power: on => { holder.classList.toggle('glow', !!on); },
    now: () => __isoCzas.now(),                 // Jarvo: czas strony w ms (w renderze wirtualny)
    clear: id => __isoCzas.clear(id),           // Jarvo: zdejmij uchwyt z after / every"#,
    ),
    (
        r#"timers.forEach(t => { clearTimeout(t); clearInterval(t); }); timers = [];"#,
        r#"timers.forEach(t => __isoCzas.clear(t)); timers = [];"#,
    ),
    (
        r#"if (runDemo && handle.demo) setTimeout(() => handle.demo(), 120);"#,
        r#"if (runDemo && handle.demo) api.after(120, () => handle.demo());"#,
    ),
    (
        r#"let saved = null; try { saved = localStorage.getItem("#,
        r#"let saved = window.ISO_JARVO.akcent ? String(window.ISO_JARVO.akcent).toLowerCase() : null; if (!saved) try { saved = localStorage.getItem("#,
    ),
    (
        r#"const start = FIGS.findIndex(f => f.id === location.hash.slice(1));"#,
        r#"const start = FIGS.findIndex(f => f.id === (location.hash.slice(1) || window.ISO_JARVO.figura));
  window.__isoMount = () => mount(idx);
  window.__isoFigury = () => FIGS.map(f => ({ id: f.id, name: f.name }));"#,
    ),
];

static RE_HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A#?([0-9a-fA-F]{6}|[0-9a-fA-F]{3})\z").expect("wzorzec koloru"));
static RE_NAZWA_KOLORU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"\A[\w ąćęłńóśźżĄĆĘŁŃÓŚŹŻ-]{1,24}\z")).expect("wzorzec nazwy koloru")
});
static RE_SKRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</script").expect("wzorzec skryptu"));
static RE_SIEC: LazyLock<WzorzecGranic> = LazyLock::new(|| {
    WzorzecGranic::nowy(r"\b(fetch|XMLHttpRequest|WebSocket|EventSource|importScripts)\b|\bimport\s*\(")
});
static RE_EVAL: LazyLock<WzorzecGranic> = LazyLock::new(|| {
    WzorzecGranic::nowy(r"\beval\s*\(|\bnew\s+Function\s*\(|document\.write")
});
static RE_KOLOR_ALT2: LazyLock<WzorzecGranic> = LazyLock::new(|| {
    WzorzecGranic::nowy(r"\b(?:rgba?|hsla?|oklch|oklab|lab|lch)\s*\(")
});
static RE_CZAS: LazyLock<WzorzecGranic> = LazyLock::new(|| {
    WzorzecGranic::nowy(
        r"\b(setTimeout|setInterval|requestAnimationFrame)\s*\(|\b(performance|Date)\.now\s*\(|\bnew\s+Date\s*\(",
    )
});
static RE_LOSOWOSC: LazyLock<WzorzecGranic> =
    LazyLock::new(|| WzorzecGranic::nowy(r"\bMath\.random\s*\("));
static RE_PAMIEC: LazyLock<WzorzecGranic> = LazyLock::new(|| {
    WzorzecGranic::nowy(r"\b(localStorage|sessionStorage|indexedDB|document\.cookie)\b")
});
static RE_ID_FIGURY: LazyLock<WzorzecGranic> =
    LazyLock::new(|| WzorzecGranic::nowy(r#"\bid\s*:\s*['"]([^'"]+)['"]"#));
static RE_NAZWA_FIGURY: LazyLock<WzorzecGranic> =
    LazyLock::new(|| WzorzecGranic::nowy(r#"\bname\s*:\s*['"]([^'"]+)['"]"#));
static RE_DEMO: LazyLock<WzorzecGranic> = LazyLock::new(|| WzorzecGranic::nowy(r"\bdemo\s*[\(:]"));
static RE_SCRIPT_W_STRONIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<script>(.*?)</script>").expect("wzorzec skryptu strony"));
static RE_ZNACZNIK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*ISO_JARVO\*/(.*?)/\*ISO_JARVO\*/").expect("wzorzec znacznika"));
static RE_ZNACZNIK_FLOTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*FLOTA\*/(.*?)/\*FLOTA\*/").expect("wzorzec znacznika floty"));
static RE_ROZMIAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d{2,5})x(\d{2,5})\z").expect("wzorzec rozmiaru"));

#[derive(Debug)]
enum BladIso {
    /// Wyjątek `Blad` z oryginału: main wypisuje `iso: komunikat` na stderr i zwraca 1.
    Zwykly(String),
    /// Nieoczekiwany wyjątek Pythona: uproszczony ślad stosu i kod 1.
    Traceback { typ: String, tekst: String },
}

impl BladIso {
    fn nowy(tekst: impl Into<String>) -> Self {
        BladIso::Zwykly(tekst.into())
    }
}

impl From<Blad> for BladIso {
    fn from(blad: Blad) -> Self {
        BladIso::Traceback {
            typ: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }
}

fn wypisz_stdout(tekst: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &BladIso) {
    match blad {
        BladIso::Zwykly(tekst) => wypisz_stderr(&format!("iso: {tekst}\n")),
        BladIso::Traceback { typ, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
        }
    }
}

struct IsoCtx {
    scripts: PathBuf,
    szablon: PathBuf,
    glowa_js: PathBuf,
    render_js: PathBuf,
    flota_js: PathBuf,
    repo: Option<PathBuf>,
}

fn kontekst() -> IsoCtx {
    let mut wybrany: Option<PathBuf> = None;
    let mut z_env: Option<PathBuf> = None;
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let kandydat = zlacz_wiele(&system::pathlib(&repo), &["shared", "skills", "izometria", "scripts"]);
        if kandydat.is_dir() {
            wybrany = Some(kandydat.clone());
        }
        z_env = Some(kandydat);
    }
    if wybrany.is_none() {
        let mut korzenie: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            korzenie.extend(exe.ancestors().map(Path::to_path_buf));
        }
        if let Ok(cwd) = std::env::current_dir() {
            korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
        }
        for korzen in korzenie {
            let kandydat = zlacz_wiele(&korzen, &["shared", "skills", "izometria", "scripts"]);
            if kandydat.is_dir() {
                wybrany = Some(kandydat);
                break;
            }
        }
    }
    let scripts = match wybrany.or(z_env) {
        Some(p) => system::realpath(p.as_os_str()).unwrap_or(p),
        None => system::pathlib(Path::new("shared/skills/izometria/scripts").as_os_str()),
    };
    let skill = rodzic_pathlib(&scripts);
    let szablon = zlacz_wiele(&skill, &["assets", "iso-glow", "assets", "gallery.html"]);
    let glowa_js = zlacz(&scripts, "iso_jarvo.js");
    let render_js = zlacz(&scripts, "iso_render.cjs");
    let flota_js = zlacz(&scripts, "iso_flota.js");
    let mut repo = None;
    for przodek in scripts.ancestors().skip(1) {
        if zlacz(przodek, "fleet.yaml").exists() {
            repo = Some(przodek.to_path_buf());
            break;
        }
    }
    IsoCtx {
        scripts,
        szablon,
        glowa_js,
        render_js,
        flota_js,
        repo,
    }
}

// ---------------------------------------------------------------- kolory

fn hex_do_rgb(s: &str) -> Result<[f64; 3], BladIso> {
    let tekst = system::py_strip(s);
    let Some(caps) = RE_HEX.captures(tekst) else {
        return Err(BladIso::nowy(format!(
            "kolor {}: podaj #RRGGBB",
            system::repr_napisu(s)
        )));
    };
    let h = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let h: String = if h.len() == 3 {
        h.chars().flat_map(|c| [c, c]).collect()
    } else {
        h.to_owned()
    };
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0) as f64;
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0) as f64;
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0) as f64;
    Ok([r, g, b])
}

fn rgb_str(rgb: [f64; 3]) -> String {
    let mut wynik = String::from("#");
    for c in rgb {
        let zaokr = c.round_ties_even();
        let v = zaokr.clamp(0.0, 255.0) as i64;
        wynik.push_str(&format!("{v:02x}"));
    }
    wynik
}

fn miks(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn luminancja(rgb: [f64; 3]) -> f64 {
    let kanal = |c: f64| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = kanal(rgb[0]);
    let g = kanal(rgb[1]);
    let b = kanal(rgb[2]);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn kontrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let la = luminancja(a);
    let lb = luminancja(b);
    let (wysoka, niska) = if la >= lb { (la, lb) } else { (lb, la) };
    (wysoka + 0.05) / (niska + 0.05)
}

fn do_kontrastu(kolor: [f64; 3], tlo: [f64; 3], cel: f64, ku: [f64; 3]) -> [f64; 3] {
    for i in 0..=20 {
        let k = miks(kolor, ku, i as f64 / 20.0);
        if kontrast(k, tlo) >= cel {
            return k;
        }
    }
    ku
}

fn akcent_marki(spec: &str, nr: i64) -> Result<Vec<String>, BladIso> {
    let (nazwa_raw, kolory) = match spec.rfind('=') {
        Some(i) => (&spec[..i], &spec[i + 1..]),
        None => ("", spec),
    };
    let nazwa_strip = system::py_strip(nazwa_raw);
    let nazwa = if nazwa_strip.is_empty() {
        if nr == 1 {
            "Marka".to_owned()
        } else {
            format!("Marka {nr}")
        }
    } else {
        nazwa_strip.to_owned()
    };
    if !RE_NAZWA_KOLORU.is_match(&nazwa) {
        return Err(BladIso::nowy(format!(
            "nazwa koloru {}: litery, cyfry, spacje (do 24)",
            system::repr_napisu(&nazwa)
        )));
    }
    let czesci: Vec<&str> = kolory
        .split(',')
        .filter(|c| !system::py_strip(c).is_empty())
        .collect();
    if !(1..=2).contains(&czesci.len()) {
        return Err(BladIso::nowy(format!(
            "akcent {}: jeden albo dwa kolory (#akcent,#jaśniejszy)",
            system::repr_napisu(spec)
        )));
    }
    let a = hex_do_rgb(czesci[0])?;
    let biel = [255.0, 255.0, 255.0];
    let czern = [0.0, 0.0, 0.0];
    let ciemny = do_kontrastu(a, hex_do_rgb("#141516")?, 3.0, biel);
    let ciemny_hi = if czesci.len() == 2 {
        hex_do_rgb(czesci[1])?
    } else {
        miks(ciemny, biel, 0.45)
    };
    let jasny = do_kontrastu(a, hex_do_rgb("#f6f6f5")?, 3.0, czern);
    let jasny_hi = miks(jasny, biel, 0.18);
    Ok(vec![
        nazwa,
        rgb_str(ciemny),
        rgb_str(ciemny_hi),
        rgb_str(jasny),
        rgb_str(jasny_hi),
    ])
}

// ---------------------------------------------------------------- kontrola figur

fn bez_komentarzy(js: &str) -> String {
    let znaki: Vec<char> = js.chars().collect();
    let n = znaki.len();
    let mut out = String::with_capacity(js.len());
    let mut i = 0usize;
    while i < n {
        let c = znaki[i];
        if c == '\'' || c == '"' || c == '`' {
            let mut j = i + 1;
            while j < n && znaki[j] != c {
                j += if znaki[j] == '\\' { 2 } else { 1 };
            }
            let koniec = (j + 1).min(n);
            for &z in &znaki[i..koniec] {
                out.push(z);
            }
            i = koniec;
        } else if c == '/' && i + 1 < n && znaki[i + 1] == '*' {
            let mut k = i + 2;
            let mut koniec = n;
            while k + 1 < n {
                if znaki[k] == '*' && znaki[k + 1] == '/' {
                    koniec = k + 2;
                    break;
                }
                k += 1;
            }
            for &z in &znaki[i..koniec] {
                out.push(if z == '\n' { '\n' } else { ' ' });
            }
            i = koniec;
        } else if c == '/' && i + 1 < n && znaki[i + 1] == '/' && (i == 0 || znaki[i - 1] != ':') {
            let mut j = i;
            while j < n && znaki[j] != '\n' {
                j += 1;
            }
            for _ in i..j {
                out.push(' ');
            }
            i = j;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn jest_slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn dopasowania_adres(kod: &str) -> Vec<(usize, usize)> {
    let mut wynik = Vec::new();
    let mut i = 0usize;
    while i < kod.len() {
        let reszta = &kod[i..];
        let scheme = if reszta_starts(reszta, "https://") {
            Some("https://")
        } else if reszta_starts(reszta, "http://") {
            Some("http://")
        } else {
            None
        };
        if let Some(scheme) = scheme {
            let po = &reszta[scheme.len()..];
            if !po.starts_with("www.w3.org/") {
                let mut j = scheme.len();
                let mut ile = 0usize;
                for c in reszta[scheme.len()..].chars() {
                    if system::py_isspace(c) || matches!(c, '\'' | '"' | '`' | ')') {
                        break;
                    }
                    j += c.len_utf8();
                    ile += 1;
                }
                if ile > 0 {
                    wynik.push((i, i + j));
                    i += j;
                    continue;
                }
            }
        }
        let c = kod[i..].chars().next().unwrap_or('\0');
        i += c.len_utf8();
    }
    wynik
}

fn reszta_starts(s: &str, igla: &str) -> bool {
    s.starts_with(igla)
}

fn dopasowania_kolor(kod: &str) -> Vec<(usize, usize)> {
    let mut wynik = Vec::new();
    let bajty = kod.as_bytes();
    let mut poprzedni: Option<char> = None;
    let mut i = 0usize;
    while i < kod.len() {
        let c = kod[i..].chars().next().unwrap_or('\0');
        if c == '#' {
            let ok_prev = poprzedni.is_none_or(|p| !(jest_slowo(p) || p == '&'));
            if ok_prev {
                let mut j = i + 1;
                while j < bajty.len() && (bajty[j] as char).is_ascii_hexdigit() {
                    j += 1;
                }
                let ile = j - (i + 1);
                if matches!(ile, 3 | 4 | 6 | 8) {
                    let nastepny = kod[j..].chars().next();
                    let ok_next = nastepny.is_none_or(|n| !(jest_slowo(n) || n == '-'));
                    if ok_next {
                        wynik.push((i, j));
                        poprzedni = kod[i..j].chars().last();
                        i = j;
                        continue;
                    }
                }
            }
        }
        poprzedni = Some(c);
        i += c.len_utf8();
    }
    for m in RE_KOLOR_ALT2.wszystkie(kod) {
        wynik.push((m.start(), m.end()));
    }
    wynik.sort_by_key(|&(start, _)| start);
    wynik
}

fn wpis_kontroli(kod: &str, plik: &str, start: usize, koniec: usize, k: &str, opis: &str) -> Value {
    let linia = kod[..start].matches('\n').count() + 1;
    let fragment: String = kod[start..koniec].chars().take(40).collect();
    let mut m = Map::new();
    m.insert("kod".into(), Value::String(k.to_owned()));
    m.insert("plik".into(), Value::String(plik.to_owned()));
    m.insert("linia".into(), Value::Number((linia as i64).into()));
    m.insert("opis".into(), Value::String(opis.to_owned()));
    m.insert("fragment".into(), Value::String(fragment));
    Value::Object(m)
}

fn dodaj_re(kod: &str, plik: &str, k: &str, opis: &str, re: &Regex, cel: &mut Vec<Value>) {
    for m in re.find_iter(kod) {
        cel.push(wpis_kontroli(kod, plik, m.start(), m.end(), k, opis));
    }
}

fn dodaj_granice(
    kod: &str,
    plik: &str,
    k: &str,
    opis: &str,
    re: &WzorzecGranic,
    cel: &mut Vec<Value>,
) {
    for m in re.wszystkie(kod) {
        cel.push(wpis_kontroli(kod, plik, m.start(), m.end(), k, opis));
    }
}

fn dodaj_zakresy(kod: &str, plik: &str, k: &str, opis: &str, zakresy: &[(usize, usize)], cel: &mut Vec<Value>) {
    for &(start, koniec) in zakresy {
        cel.push(wpis_kontroli(kod, plik, start, koniec, k, opis));
    }
}

fn figury_w_kodzie(js: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for kawalek in js.split("FIGS.push(").skip(1) {
        let id = match RE_ID_FIGURY.captures(kawalek) {
            Some(caps) => caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default(),
            None => String::new(),
        };
        let nazwa = match RE_NAZWA_FIGURY.captures(kawalek) {
            Some(caps) => caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default(),
            None => String::new(),
        };
        let mut m = Map::new();
        m.insert("id".into(), Value::String(id));
        m.insert("nazwa".into(), Value::String(nazwa));
        out.push(Value::Object(m));
    }
    out
}

fn kontrola(js: &str, plik: &str) -> Value {
    let kod = bez_komentarzy(js);
    let mut bledy: Vec<Value> = Vec::new();
    let mut uwagi: Vec<Value> = Vec::new();
    if !kod.contains("FIGS.push(") {
        let mut m = Map::new();
        m.insert("kod".into(), Value::String("brak-figury".into()));
        m.insert("plik".into(), Value::String(plik.to_owned()));
        m.insert("linia".into(), Value::Number(1.into()));
        m.insert(
            "opis".into(),
            Value::String("brak FIGS.push({...}): to nie jest figura".into()),
        );
        bledy.push(Value::Object(m));
    }
    dodaj_re(
        &kod,
        plik,
        "skrypt",
        "„</script” w kodzie figury zamyka stronę; rozbij napis ('<' + '/script')",
        &RE_SKRIPT,
        &mut bledy,
    );
    let adresy = dopasowania_adres(&kod);
    dodaj_zakresy(
        &kod,
        plik,
        "adres",
        "zewnętrzny adres: strona ma działać z dysku, bez sieci",
        &adresy,
        &mut bledy,
    );
    dodaj_granice(
        &kod,
        plik,
        "siec",
        "pobieranie z sieci w figurze",
        &RE_SIEC,
        &mut bledy,
    );
    dodaj_granice(
        &kod,
        plik,
        "eval",
        "eval / new Function / document.write",
        &RE_EVAL,
        &mut bledy,
    );
    let kolory = dopasowania_kolor(&kod);
    dodaj_zakresy(
        &kod,
        plik,
        "kolor",
        "kolor wpisany na sztywno: tylko tokeny (var(--accent), var(--line)…), inaczej paleta marki i jasny motyw się sypią",
        &kolory,
        &mut bledy,
    );
    dodaj_granice(
        &kod,
        plik,
        "czas",
        "czas spoza api: PNG i film tego nie przewiną; użyj api.after / api.every / api.loop(ts) / api.now()",
        &RE_CZAS,
        &mut uwagi,
    );
    dodaj_granice(
        &kod,
        plik,
        "losowosc",
        "Math.random: każdy render inny; weź stały wzór albo ziarno",
        &RE_LOSOWOSC,
        &mut uwagi,
    );
    dodaj_granice(
        &kod,
        plik,
        "pamiec",
        "figura nie zapisuje nic w przeglądarce",
        &RE_PAMIEC,
        &mut uwagi,
    );
    let ile_figur = kod.matches("FIGS.push(").count();
    if ile_figur > 0 && kod.matches("aria:").count() < ile_figur {
        let mut m = Map::new();
        m.insert("kod".into(), Value::String("aria".into()));
        m.insert("plik".into(), Value::String(plik.to_owned()));
        m.insert("linia".into(), Value::Number(1.into()));
        m.insert(
            "opis".into(),
            Value::String("figura bez aria: opisz, co to jest i jak tego użyć".into()),
        );
        uwagi.push(Value::Object(m));
    }
    if ile_figur > 0 && RE_DEMO.wszystkie(&kod).count() < ile_figur {
        let mut m = Map::new();
        m.insert("kod".into(), Value::String("demo".into()));
        m.insert("plik".into(), Value::String(plik.to_owned()));
        m.insert("linia".into(), Value::Number(1.into()));
        m.insert(
            "opis".into(),
            Value::String("figura bez demo(): film i PNG pokażą ją bez ruchu, a strona nie otworzy się zapalona".into()),
        );
        uwagi.push(Value::Object(m));
    }
    let mut raport = Map::new();
    raport.insert("bledy".into(), Value::Array(bledy));
    raport.insert("uwagi".into(), Value::Array(uwagi));
    raport.insert("figury".into(), Value::Array(figury_w_kodzie(&kod)));
    Value::Object(raport)
}

fn znajdz_ciag(znaki: &[char], igla: &str, od: usize) -> Option<usize> {
    let igla: Vec<char> = igla.chars().collect();
    if igla.is_empty() {
        return Some(od.min(znaki.len()));
    }
    if od > znaki.len() {
        return None;
    }
    let n = znaki.len();
    let m = igla.len();
    let mut i = od;
    while i + m <= n {
        if znaki[i..i + m] == igla[..] {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn figury_ze_strony(strona: &str) -> Result<String, BladIso> {
    let znaki: Vec<char> = strona.chars().collect();
    let a = znajdz_ciag(&znaki, FIGURY_OD, 0);
    let b = znajdz_ciag(&znaki, FIGURY_DO, 0);
    let (Some(a), Some(b)) = (a, b) else {
        return Err(BladIso::nowy(
            "to nie jest strona z iso.py zbuduj (brak znaczników FIGURES / CORE szablonu)",
        ));
    };
    let a = match znajdz_ciag(&znaki, "-->", a) {
        Some(pos) => pos + 3,
        None => 2,
    };
    let n = znaki.len();
    let start = a.min(n);
    let end = b.min(n);
    let kawalek: String = if start < end {
        znaki[start..end].iter().collect()
    } else {
        String::new()
    };
    let mut wynik = Vec::new();
    for caps in RE_SCRIPT_W_STRONIE.captures_iter(&kawalek) {
        if let Some(g) = caps.get(1) {
            wynik.push(g.as_str().to_owned());
        }
    }
    Ok(wynik.join("\n"))
}

// ---------------------------------------------------------------- budowa strony

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('>', "&gt;").replace('<', "&lt;")
}

fn js_json(v: &Value) -> String {
    dumps(v, false, false, None).replace("</", "<\\/")
}

fn podmien_pierwszy(re: &Regex, tekst: &str, zamiana: &str) -> String {
    if let Some(m) = re.find(tekst) {
        let mut wynik = String::with_capacity(tekst.len() + zamiana.len());
        wynik.push_str(&tekst[..m.start()]);
        wynik.push_str(zamiana);
        wynik.push_str(&tekst[m.end()..]);
        wynik
    } else {
        tekst.to_owned()
    }
}

fn kroj_css(ctx: &IsoCtx) -> Result<String, BladIso> {
    let mut katalogi = vec![zlacz(&ctx.scripts, "kroje")];
    if let Some(repo) = &ctx.repo {
        katalogi.push(zlacz_wiele(repo, &["hq", "web", "fonts", "kroje"]));
    }
    for d in katalogi {
        let lacinka_p = zlacz(&d, KROJ[0]);
        let ext_p = zlacz(&d, KROJ[1]);
        if lacinka_p.exists() && ext_p.exists() {
            let lacinka = przenosne::czytaj(&lacinka_p, 10)?;
            let ext = przenosne::czytaj(&ext_p, 10)?;
            let mut css = String::new();
            for (b, z) in [(&lacinka, ZAKRESY[0]), (&ext, ZAKRESY[1])] {
                css.push_str(&format!(
                    "@font-face{{font-family:\"JetBrains Mono\";font-style:normal;font-weight:100 800;font-display:swap;src:url(data:font/woff2;base64,{}) format(\"woff2\");unicode-range:{z}}}",
                    STANDARD.encode(b)
                ));
            }
            return Ok(format!(
                "<style>/* JetBrains Mono, SIL OFL 1.1 (JetBrains) */{css}</style>"
            ));
        }
    }
    Err(BladIso::nowy(
        "brak kroju JetBrains Mono (hq/web/fonts/kroje albo scripts/kroje); użyj --kroj systemowy",
    ))
}

struct OpcjeZbuduj {
    kadr: bool,
    podpis: bool,
    demo: bool,
    stopka: bool,
}

fn zbuduj(
    figury: &[(String, String)],
    tytul: &str,
    paleta: &Value,
    motyw: &str,
    opcje: OpcjeZbuduj,
    kroj: &str,
    ctx: &IsoCtx,
) -> Result<(String, Value), BladIso> {
    if figury.is_empty() {
        return Err(BladIso::nowy(
            "podaj co najmniej jeden plik figury (.js z FIGS.push)",
        ));
    }
    let mut raport = Map::new();
    raport.insert("bledy".into(), Value::Array(Vec::new()));
    raport.insert("uwagi".into(), Value::Array(Vec::new()));
    raport.insert("figury".into(), Value::Array(Vec::new()));
    for (plik, js) in figury {
        let k = kontrola(js, plik);
        if let Value::Object(km) = k {
            for klucz in ["bledy", "uwagi", "figury"] {
                if let Some(Value::Array(dodatki)) = km.get(klucz)
                    && let Some(Value::Array(cel)) = raport.get_mut(klucz)
                {
                    cel.extend(dodatki.iter().cloned());
                }
            }
        }
    }
    let ids: Vec<String> = match raport.get("figury") {
        Some(Value::Array(lista)) => lista
            .iter()
            .filter_map(|f| f.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    let mut liczniki: BTreeMap<String, usize> = BTreeMap::new();
    for id in &ids {
        *liczniki.entry(id.clone()).or_insert(0) += 1;
    }
    for (id, ile) in liczniki {
        if ile > 1 {
            let mut m = Map::new();
            m.insert("kod".into(), Value::String("id".into()));
            m.insert("plik".into(), Value::String(String::new()));
            m.insert("linia".into(), Value::Number(0.into()));
            m.insert(
                "opis".into(),
                Value::String(format!(
                    "id figury {} użyte dwa razy",
                    system::repr_napisu(&id)
                )),
            );
            if let Some(Value::Array(bledy)) = raport.get_mut("bledy") {
                bledy.push(Value::Object(m));
            }
        }
    }
    let bledy = raport
        .get("bledy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !bledy.is_empty() {
        let czesci: Vec<String> = bledy
            .iter()
            .take(8)
            .map(|b| {
                let plik = b.get("plik").map(tekst_pythona).unwrap_or_default();
                let linia = b.get("linia").map(tekst_pythona).unwrap_or_default();
                let opis = b.get("opis").map(tekst_pythona).unwrap_or_default();
                format!("{plik}:{linia} {opis}")
            })
            .collect();
        return Err(BladIso::nowy(format!(
            "kontrola figur: {}",
            czesci.join("; ")
        )));
    }
    if !MOTYWY.contains(&motyw) {
        return Err(BladIso::nowy(format!(
            "motyw {} spoza ('auto', 'ciemny', 'jasny')",
            system::repr_napisu(motyw)
        )));
    }
    if let Value::String(p) = paleta
        && !PALETY.contains(&p.as_str())
    {
        return Err(BladIso::nowy(format!(
            "paleta {} spoza ('ember', 'city') (albo --akcent z kolorem marki)",
            system::repr_napisu(p)
        )));
    }
    let mut s = przenosne::czytaj_tekst(&ctx.szablon, Kodowanie::Utf8, 10)?;
    let ustawienia = json!({"kadr": opcje.kadr, "podpis": opcje.podpis, "motyw": motyw});
    let glowa_raw = przenosne::czytaj_tekst(&ctx.glowa_js, Kodowanie::Utf8, 10)?;
    let glowa = podmien_pierwszy(
        &RE_ZNACZNIK,
        &glowa_raw,
        &format!("/*ISO_JARVO*/{}/*ISO_JARVO*/", js_json(&ustawienia)),
    );
    let t = html_escape(tytul);
    let mut zamiany: Vec<(String, String)> = ZAMIANY_STALE
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
    zamiany.push((
        "</style>\n</head>".to_owned(),
        format!("{KADR_CSS}</style>\n</head>"),
    ));
    zamiany.push((
        "<meta charset=\"utf-8\">".to_owned(),
        format!(
            "<meta charset=\"utf-8\">\n<script>\n{}</script>",
            glowa.replace("</", "<\\/")
        ),
    ));
    zamiany.push((
        "<title>Iso Figures</title>".to_owned(),
        format!("<title>{t}</title>"),
    ));
    zamiany.push((
        GOOGLE_FONTS.to_owned(),
        if kroj == "osadz" {
            kroj_css(ctx)?
        } else {
            String::new()
        },
    ));
    zamiany.push(("Iso figures</span>".to_owned(), format!("{t}</span>")));
    zamiany.push((
        "window.GALLERY = { palette: 'ember', autoDemo: false, storageKey: 'iso-glow-accent' };".to_owned(),
        format!(
            "window.GALLERY = {{ palette: {}, autoDemo: {} || !!window.ISO_JARVO.demo, storageKey: 'jarvo-iso-akcent' }};",
            js_json(paleta),
            if opcje.demo { "true" } else { "false" }
        ),
    ));
    let wstawka = figury
        .iter()
        .map(|(p, js)| {
            format!(
                "/* {} */\n{}",
                nazwa_path(Path::new(p.as_str())),
                system::py_strip(js)
            )
        })
        .collect::<Vec<_>>()
        .join("\n</script>\n<script>\n");
    zamiany.push((
        "/* paste figure scripts here (see examples/) */".to_owned(),
        wstawka,
    ));
    if !opcje.stopka {
        zamiany.push((STOPKA.to_owned(), String::new()));
    }
    for (stare, nowe) in zamiany {
        let ile = s.matches(stare.as_str()).count();
        if ile != 1 {
            let kawalek: String = stare.chars().take(60).collect();
            return Err(BladIso::nowy(format!(
                "szablon iso-glow: {} występuje {}× (nowa wersja upstreamu? przejrzyj ZAMIANY w iso.py)",
                system::repr_napisu(&kawalek),
                ile
            )));
        }
        s = s.replacen(stare.as_str(), nowe.as_str(), 1);
    }
    Ok((s, Value::Object(raport)))
}

// ---------------------------------------------------------------- flota

fn plik_floty(podany: Option<&Path>, ctx: &IsoCtx) -> Result<PathBuf, BladIso> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(p) = podany {
        kandydaci.push(p.to_path_buf());
    } else {
        if let Some(repo) = &ctx.repo {
            kandydaci.push(zlacz(repo, "fleet.yaml"));
        }
        if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
            kandydaci.push(zlacz(&system::pathlib(&repo), "fleet.yaml"));
        }
    }
    for k in kandydaci {
        if k.is_file() {
            return Ok(k);
        }
    }
    match podany {
        None => Err(BladIso::nowy("nie ma fleet.yaml (podaj --fleet ścieżka)")),
        Some(p) => Err(BladIso::nowy(format!(
            "brak pliku {}",
            tekst_sciezki(p)
        ))),
    }
}

fn wczytaj_flote(plik: &Path) -> Result<Vec<Value>, BladIso> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let dane = if nazwa_i_suffix(plik).1.as_str() == ".json" {
        serde_json::from_str::<Value>(&tekst).map_err(|e| BladIso::Traceback {
            typ: "json.decoder.JSONDecodeError".into(),
            tekst: e.to_string(),
        })?
    } else {
        jarvo_build::yaml::parsuj(&tekst).map_err(|e| BladIso::Traceback {
            typ: "yaml.YAMLError".into(),
            tekst: e.to_string(),
        })?
    };
    let agenci_val = match &dane {
        Value::Object(m) => m.get("agents").cloned().unwrap_or(Value::Null),
        inne => inne.clone(),
    };
    let lista = match agenci_val {
        Value::Array(lista) if !lista.is_empty() => lista,
        _ => {
            return Err(BladIso::nowy(format!(
                "{}: brak listy agentów",
                nazwa_path(plik)
            )));
        }
    };
    Ok(lista)
}

fn rola_tekst(tytul: &str) -> String {
    let t = system::py_split(tytul).collect::<Vec<_>>().join(" ").to_lowercase();
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() <= ROLA_MAX {
        t
    } else {
        let pierwsze: String = znaki[..ROLA_MAX - 1].iter().collect();
        let obciete = pierwsze.trim_end_matches(system::py_isspace);
        format!("{obciete}…")
    }
}

fn wpis_agenta(agent: &Value) -> Result<Value, BladIso> {
    let Some(m) = agent.as_object() else {
        return Err(BladIso::Traceback {
            typ: "AttributeError".into(),
            tekst: format!("'{}' object has no attribute 'get'", typ_pythona(agent)),
        });
    };
    let id = m
        .get("name")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let mut wybrane: Option<Value> = None;
    for klucz in ["hq_short", "short", "title"] {
        if let Some(v) = m.get(klucz)
            && prawdziwa(v)
        {
            wybrane = Some(v.clone());
            break;
        }
    }
    let nazwa = match wybrane {
        Some(v) => v,
        None => m
            .get("name")
            .cloned()
            .unwrap_or_else(|| Value::String("?".into())),
    };
    let tytul = m
        .get("title")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let rola = rola_tekst(&tytul);
    let mut out = Map::new();
    out.insert("id".into(), id);
    out.insert("nazwa".into(), nazwa);
    out.insert("rola".into(), Value::String(rola));
    Ok(Value::Object(out))
}

fn tekst_obowiazkowy(v: &Value, pole: &str) -> Result<String, BladIso> {
    match v.get(pole) {
        Some(Value::String(s)) => Ok(s.to_owned()),
        Some(inne) => Err(BladIso::Traceback {
            typ: "AttributeError".into(),
            tekst: format!("'{}' object has no attribute 'lower'", typ_pythona(inne)),
        }),
        None => Err(BladIso::Traceback {
            typ: "KeyError".into(),
            tekst: format!("'{pole}'"),
        }),
    }
}

fn dane_floty(agenci: &[Value], przyklad: Option<&[String]>) -> Result<Value, BladIso> {
    if agenci.is_empty() {
        return Err(BladIso::Traceback {
            typ: "IndexError".into(),
            tekst: "list index out of range".into(),
        });
    }
    let mut szef_idx = 0usize;
    for (i, a) in agenci.iter().enumerate() {
        let Some(m) = a.as_object() else {
            return Err(BladIso::Traceback {
                typ: "AttributeError".into(),
                tekst: format!("'{}' object has no attribute 'get'", typ_pythona(a)),
            });
        };
        if matches!(m.get("kind"), Some(Value::String(s)) if s.as_str() == "orchestrator") {
            szef_idx = i;
            break;
        }
    }
    let szef = wpis_agenta(&agenci[szef_idx])?;
    let mut agenci_out: Vec<Value> = Vec::new();
    let mut klucze: Vec<(String, String, String)> = Vec::new();
    let mut ids_agentow: Vec<String> = Vec::new();
    for (i, a) in agenci.iter().enumerate() {
        if i == szef_idx {
            continue;
        }
        let w = wpis_agenta(a)?;
        let id_s = tekst_obowiazkowy(&w, "id")?;
        let nazwa_s = tekst_obowiazkowy(&w, "nazwa")?;
        let idl = id_s.to_lowercase();
        let bez = idl.strip_prefix("jarvo-").unwrap_or(&idl).to_owned();
        let nazwa_l = nazwa_s.to_lowercase();
        klucze.push((idl, bez, nazwa_l));
        ids_agentow.push(id_s);
        agenci_out.push(w);
    }
    let przyklad_val = match przyklad {
        None => Value::Array(
            (0..3.min(klucze.len()))
                .map(|i| Value::Number((i as i64).into()))
                .collect(),
        ),
        Some(lista) => {
            let mut wynik = Vec::new();
            for nazwa in lista {
                let szukana = system::py_strip(nazwa).to_lowercase();
                let nr = klucze
                    .iter()
                    .position(|(a, b, c)| a == &szukana || b == &szukana || c == &szukana);
                match nr {
                    Some(i) => wynik.push(Value::Number((i as i64).into())),
                    None => {
                        return Err(BladIso::nowy(format!(
                            "--przyklad: nie ma agenta {} (są: {})",
                            system::repr_napisu(nazwa),
                            ids_agentow.join(", ")
                        )));
                    }
                }
            }
            Value::Array(wynik)
        }
    };
    let mut out = Map::new();
    out.insert("szef".into(), szef);
    out.insert("agenci".into(), Value::Array(agenci_out));
    out.insert("przyklad".into(), przyklad_val);
    Ok(Value::Object(out))
}

fn figura_floty(dane: &Value, ctx: &IsoCtx) -> Result<String, BladIso> {
    let js = przenosne::czytaj_tekst(&ctx.flota_js, Kodowanie::Utf8, 10)?;
    if RE_ZNACZNIK_FLOTY.find_iter(&js).count() != 1 {
        return Err(BladIso::nowy("iso_flota.js: brak znacznika /*FLOTA*/"));
    }
    Ok(podmien_pierwszy(
        &RE_ZNACZNIK_FLOTY,
        &js,
        &format!("/*FLOTA*/{}/*FLOTA*/", js_json(dane)),
    ))
}

// ---------------------------------------------------------------- przeglądarka i film

fn nazwa_i_suffix(p: &Path) -> (String, String) {
    let nazwa = nazwa_path(p);
    let bez_kropek = nazwa.trim_start_matches('.');
    let suffix = match bez_kropek.rfind('.') {
        Some(i) => bez_kropek[i..].to_owned(),
        None => String::new(),
    };
    let stem = match nazwa.rfind('.') {
        Some(i) => {
            let przed = &nazwa[..i];
            if przed.trim_start_matches('.').is_empty() {
                nazwa.clone()
            } else {
                przed.to_owned()
            }
        }
        None => nazwa.clone(),
    };
    (stem, suffix)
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
    let znak = if x < 0.0 { "-" } else { "" };
    let abs = x.abs();
    let naukowy = format!("{abs:.5e}");
    let (mantysa, wykladnik_txt) = match naukowy.split_once('e') {
        Some((m, e)) => (m, e),
        None => (naukowy.as_str(), "0"),
    };
    let exp: i32 = wykladnik_txt.parse().unwrap_or(0);
    let mut cyfry: String = mantysa.chars().filter(|c| c.is_ascii_digit()).collect();
    while cyfry.len() > 1 && cyfry.ends_with('0') {
        cyfry.pop();
    }
    let wynik = if (-4..6).contains(&exp) {
        if exp >= 0 {
            let calkowite = (exp + 1) as usize;
            if cyfry.len() <= calkowite {
                let mut s = cyfry.clone();
                s.push_str(&"0".repeat(calkowite - cyfry.len()));
                s
            } else {
                let mut s = String::new();
                s.push_str(&cyfry[..calkowite]);
                s.push('.');
                s.push_str(&cyfry[calkowite..]);
                s
            }
        } else {
            let mut s = String::from("0.");
            s.push_str(&"0".repeat((-exp - 1) as usize));
            s.push_str(&cyfry);
            s
        }
    } else {
        let mut s = String::new();
        s.push(cyfry.chars().next().unwrap_or('0'));
        if cyfry.len() > 1 {
            s.push('.');
            s.push_str(&cyfry[1..]);
        }
        s.push('e');
        if exp >= 0 {
            s.push('+');
        } else {
            s.push('-');
        }
        let abs_exp = exp.abs();
        if abs_exp < 10 {
            s.push('0');
        }
        s.push_str(&abs_exp.to_string());
        s
    };
    format!("{znak}{wynik}")
}

fn parsuj_grupe_cyfr(m: Option<regex::Match<'_>>) -> Option<i64> {
    let mut wynik: i64 = 0;
    for c in m?.as_str().chars() {
        let cyfra = wartosc_cyfry(c)?;
        wynik = wynik.checked_mul(10)?.checked_add(i64::from(cyfra))?;
    }
    Some(wynik)
}

fn rozmiar(s: &str) -> Result<(i64, i64), BladIso> {
    let tekst = system::py_strip(s).to_lowercase();
    let Some(caps) = RE_ROZMIAR.captures(&tekst) else {
        return Err(BladIso::nowy(format!(
            "rozmiar {}: SZERxWYS, np. 1600x1200",
            system::repr_napisu(s)
        )));
    };
    let a = parsuj_grupe_cyfr(caps.get(1));
    let b = parsuj_grupe_cyfr(caps.get(2));
    match (a, b) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(BladIso::nowy(format!(
            "rozmiar {}: SZERxWYS, np. 1600x1200",
            system::repr_napisu(s)
        ))),
    }
}

fn koduj_procentowo(dane: &[u8], plus: bool, slash_safe: bool) -> String {
    let mut out = String::with_capacity(dane.len());
    for &b in dane {
        let bezpieczny =
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') || (slash_safe && b == b'/');
        if bezpieczny {
            out.push(b as char);
        } else if plus && b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn quote_from_bytes(dane: &[u8]) -> String {
    koduj_procentowo(dane, false, true)
}

fn quote_plus(s: &str) -> String {
    koduj_procentowo(s.as_bytes(), true, false)
}

fn urlencode(pary: &[(&str, String)]) -> String {
    pary.iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn as_uri(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    let posix = tekst.replace('\\', "/");
    let (prefiks, sciezka) = if cfg!(windows) {
        let bajty = posix.as_bytes();
        if bajty.len() >= 2 && bajty[0].is_ascii_alphabetic() && bajty[1] == b':' {
            (format!("file:///{}", &posix[..2]), posix[2..].to_owned())
        } else if posix.starts_with("//") {
            ("file:".to_owned(), posix.clone())
        } else {
            ("file://".to_owned(), posix.clone())
        }
    } else {
        ("file://".to_owned(), posix)
    };
    format!("{prefiks}{}", quote_from_bytes(sciezka.as_bytes()))
}

fn zbuduj_url(strona: &Path, pary: &[(&str, Option<String>)]) -> String {
    let rozwiazana =
        system::realpath(strona.as_os_str()).unwrap_or_else(|_| system::pathlib(strona.as_os_str()));
    let mut query: Vec<(&str, String)> = Vec::new();
    for (k, v) in pary {
        if let Some(wartosc) = v
            && !wartosc.is_empty()
        {
            query.push((*k, wartosc.as_str().to_owned()));
        }
    }
    let mut wynik = as_uri(&rozwiazana);
    if !query.is_empty() {
        wynik.push('?');
        wynik.push_str(&urlencode(&query));
    }
    wynik
}

fn liczba_f64(x: f64) -> Value {
    match Number::from_f64(x) {
        Some(n) => Value::Number(n),
        None => Value::String(repr_float(x)),
    }
}

fn ogon(s: &str, max: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= max {
        s.to_owned()
    } else {
        znaki[znaki.len() - max..].iter().collect()
    }
}

fn losowa_nazwa_temp() -> String {
    let mut bajty = [0u8; 8];
    let _ = getrandom::getrandom(&mut bajty);
    const ALFABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    bajty
        .iter()
        .map(|b| ALFABET[(*b as usize) % ALFABET.len()] as char)
        .collect()
}

fn utworz_temp(zadanie: &Value) -> Result<PathBuf, BladIso> {
    let katalog = std::env::temp_dir();
    let dane = dumps(zadanie, true, false, None);
    for _ in 0..100 {
        let nazwa = format!("tmp{}.json", losowa_nazwa_temp());
        let sciezka = katalog.join(&nazwa);
        let mut opcje = fs::OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&sciezka) {
            Ok(mut plik) => {
                plik.write_all(dane.as_bytes()).map_err(|e| BladIso::Traceback {
                    typ: "OSError".into(),
                    tekst: e.to_string(),
                })?;
                return Ok(system::pathlib(sciezka.as_os_str()));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(BladIso::Traceback {
                    typ: "OSError".into(),
                    tekst: e.to_string(),
                });
            }
        }
    }
    Err(BladIso::Traceback {
        typ: "FileExistsError".into(),
        tekst: "[Errno 17] No usable temporary file name found".into(),
    })
}

fn node_uruchom(zadanie: &Value, ctx: &IsoCtx) -> Result<Value, BladIso> {
    let node = system::ktory(OsStr::new("node"), None).ok_or_else(|| {
        BladIso::nowy("brak node (zainstalowany przez Jarva albo w PATH)")
    })?;
    let tmp = utworz_temp(zadanie)?;
    let mut cmd = Command::new(&node);
    cmd.arg(&ctx.render_js).arg(&tmp);
    let mut przerwanie = || Ok::<(), Blad>(());
    let mut sen = |s: f64| proces::spij::<Blad>(s);
    let wynik = proces::wynik::<Blad>(
        &mut cmd,
        Duration::from_secs(600),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    );
    let _ = fs::remove_file(&tmp);
    let out = match wynik {
        Err(blad) => return Err(BladIso::from(blad)),
        Ok(Err(e)) => {
            return Err(BladIso::Traceback {
                typ: "FileNotFoundError".into(),
                tekst: e.to_string(),
            });
        }
        Ok(Ok(None)) => {
            return Err(BladIso::Traceback {
                typ: "subprocess.TimeoutExpired".into(),
                tekst: "iso_render.cjs".into(),
            });
        }
        Ok(Ok(Some(out))) => out,
    };
    let returncode = proces::kod(out.status);
    let stdout = proces::tekst(&out.stdout);
    let stderr = proces::tekst(&out.stderr);
    if returncode != 0 {
        let zrodlo = if !stderr.is_empty() { &stderr } else { &stdout };
        let przyciete = ogon(system::py_strip(zrodlo), 800);
        let komunikat = if przyciete.is_empty() {
            "iso_render.cjs: błąd".to_owned()
        } else {
            przyciete
        };
        return Err(BladIso::nowy(komunikat));
    }
    let przyciete = system::py_strip(&stdout);
    let Some(linia) = przyciete.lines().last() else {
        return Err(BladIso::Traceback {
            typ: "IndexError".into(),
            tekst: "list index out of range".into(),
        });
    };
    serde_json::from_str::<Value>(linia).map_err(|e| BladIso::Traceback {
        typ: "json.decoder.JSONDecodeError".into(),
        tekst: e.to_string(),
    })
}

fn nazwy_png(out: &Path, ids: &[String]) -> Result<Vec<PathBuf>, BladIso> {
    if ids.len() == 1 {
        return Ok(vec![out.to_path_buf()]);
    }
    let (stem, suffix) = nazwa_i_suffix(out);
    let koncowka: &str = if suffix.is_empty() { ".png" } else { suffix.as_str() };
    let mut wynik = Vec::with_capacity(ids.len());
    for id in ids {
        let nazwa = format!("{stem}-{id}{koncowka}");
        wynik.push(z_nazwa(out, &nazwa)?);
    }
    Ok(wynik)
}

#[allow(clippy::too_many_arguments)]
fn png_cmd(
    strona: &Path,
    out: &Path,
    figury: Option<&[String]>,
    czas: f64,
    rozmiar: (i64, i64),
    skala: f64,
    motyw: &str,
    akcent: Option<&str>,
    alfa: bool,
    podpis: bool,
    ctx: &IsoCtx,
) -> Result<Value, BladIso> {
    if !strona.exists() {
        return Err(BladIso::nowy(format!("brak pliku {}", tekst_sciezki(strona))));
    }
    let ids: Vec<String> = match figury {
        Some(lista) if !lista.is_empty() => lista.to_vec(),
        _ => vec![String::new()],
    };
    let nazwy = nazwy_png(out, &ids)?;
    let rodzic = rodzic_pathlib(out);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let akcent_val = akcent.filter(|s| !s.is_empty()).map(str::to_owned);
    let mut zadania = Vec::with_capacity(ids.len());
    for (id, o) in ids.iter().zip(nazwy.iter()) {
        let figura = if id.is_empty() { None } else { Some(id.clone()) };
        let url = zbuduj_url(
            strona,
            &[
                ("render", Some("1".to_owned())),
                ("figura", figura),
                ("motyw", Some(motyw.to_owned())),
                ("akcent", akcent_val.clone()),
                ("tlo", if alfa { Some("0".to_owned()) } else { None }),
                ("podpis", if podpis { Some("1".to_owned()) } else { None }),
                ("demo", if czas > 0.0 { Some("1".to_owned()) } else { None }),
            ],
        );
        let rozwiazana =
            system::realpath(o.as_os_str()).unwrap_or_else(|_| system::pathlib(o.as_os_str()));
        let mut z = Map::new();
        z.insert("url".into(), Value::String(url));
        z.insert("out".into(), Value::String(tekst_sciezki(&rozwiazana)));
        z.insert("w".into(), Value::Number(rozmiar.0.into()));
        z.insert("h".into(), Value::Number(rozmiar.1.into()));
        z.insert("skala".into(), liczba_f64(skala));
        z.insert("czas".into(), liczba_f64(czas));
        z.insert("alfa".into(), Value::Bool(alfa));
        zadania.push(Value::Object(z));
    }
    let mut zadanie = Map::new();
    zadanie.insert("tryb".into(), Value::String("png".into()));
    zadanie.insert("zadania".into(), Value::Array(zadania));
    node_uruchom(&Value::Object(zadanie), ctx)
}

fn lista_figur(strona: &Path) -> Result<Vec<Value>, BladIso> {
    let tekst = przenosne::czytaj_tekst(strona, Kodowanie::Utf8, 10)?;
    let kod = figury_ze_strony(&tekst)?;
    let bez = bez_komentarzy(&kod);
    Ok(figury_w_kodzie(&bez))
}

fn pole_json<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladIso> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| BladIso::Traceback {
            typ: "KeyError".into(),
            tekst: format!("'{klucz}'"),
        }),
        inne => Err(BladIso::Traceback {
            typ: "TypeError".into(),
            tekst: format!("'{}' object is not subscriptable", typ_pythona(inne)),
        }),
    }
}

fn tablica_json<'a>(v: &'a Value, klucz: &str) -> Result<&'a [Value], BladIso> {
    match pole_json(v, klucz)? {
        Value::Array(lista) => Ok(lista),
        inne => Err(BladIso::Traceback {
            typ: "TypeError".into(),
            tekst: format!("'{}' object is not iterable", typ_pythona(inne)),
        }),
    }
}

fn jako_tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

fn pierwsze_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn mniejsza_niz(v: &Value, prog: f64) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|x| x < prog),
        Value::Bool(b) => (if *b { 1.0 } else { 0.0 }) < prog,
        _ => false,
    }
}

fn rowna_zero(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::Bool(b) => !*b,
        _ => false,
    }
}

fn wpis_przegladarki(kod: &str, plik: Value, linia: i64, opis: String) -> Value {
    let mut m = Map::new();
    m.insert("kod".into(), Value::String(kod.to_owned()));
    m.insert("plik".into(), plik);
    m.insert("linia".into(), Value::Number(linia.into()));
    m.insert("opis".into(), Value::String(opis));
    Value::Object(m)
}

fn wypisz_kontrole(r: &Value) {
    if let Some(Value::Array(lista)) = r.get("bledy") {
        for b in lista {
            let linia = format!(
                "✗ {}:{} [{}] {}",
                tekst_pythona(b.get("plik").unwrap_or(&Value::Null)),
                tekst_pythona(b.get("linia").unwrap_or(&Value::Null)),
                tekst_pythona(b.get("kod").unwrap_or(&Value::Null)),
                tekst_pythona(b.get("opis").unwrap_or(&Value::Null))
            );
            if let Some(frag) = b.get("fragment").filter(|v| prawdziwa(v)) {
                wypisz_stdout(&format!("{linia} ({})\n", tekst_pythona(frag)));
            } else {
                wypisz_stdout(&format!("{linia}\n"));
            }
        }
    }
    if let Some(Value::Array(lista)) = r.get("uwagi") {
        for u in lista {
            let linia = format!(
                "! {}:{} [{}] {}",
                tekst_pythona(u.get("plik").unwrap_or(&Value::Null)),
                tekst_pythona(u.get("linia").unwrap_or(&Value::Null)),
                tekst_pythona(u.get("kod").unwrap_or(&Value::Null)),
                tekst_pythona(u.get("opis").unwrap_or(&Value::Null))
            );
            if let Some(frag) = u.get("fragment").filter(|v| prawdziwa(v)) {
                wypisz_stdout(&format!("{linia} ({})\n", tekst_pythona(frag)));
            } else {
                wypisz_stdout(&format!("{linia}\n"));
            }
        }
    }
}

fn sprawdz(
    plik: &Path,
    przegladarka: bool,
    czas: f64,
    json_flag: bool,
    ctx: &IsoCtx,
) -> Result<i32, BladIso> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let nazwa_pliku = nazwa_path(plik);
    let czy_strona = matches!(nazwa_i_suffix(plik).1.to_lowercase().as_str(), ".html" | ".htm");
    let wejscie = if czy_strona {
        figury_ze_strony(&tekst)?
    } else {
        tekst
    };
    let mut r_val = kontrola(&wejscie, &nazwa_pliku);
    if przegladarka {
        if !czy_strona {
            return Err(BladIso::nowy(
                "--przegladarka: podaj zbudowaną stronę (.html z iso.py zbuduj)",
            ));
        }
        let url = zbuduj_url(plik, &[("render", Some("1".to_owned()))]);
        let mut zadanie = Map::new();
        zadanie.insert("tryb".into(), Value::String("sprawdz".into()));
        zadanie.insert("url".into(), Value::String(url));
        zadanie.insert("czas".into(), liczba_f64(czas));
        let wynik = node_uruchom(&Value::Object(zadanie), ctx)?;
        if let Value::Object(m) = &mut r_val {
            m.insert("przegladarka".into(), wynik.clone());
        }
        let figury = tablica_json(&wynik, "figury")?.to_vec();
        let mut nowe_bledy: Vec<Value> = Vec::new();
        let mut nowe_uwagi: Vec<Value> = Vec::new();
        for fig in &figury {
            let id = pole_json(fig, "id")?.clone();
            let fig_bledy = tablica_json(fig, "bledy")?;
            for e in fig_bledy {
                let opis = pierwsze_znaki(&jako_tekst(e), 300);
                nowe_bledy.push(wpis_przegladarki("js", id.clone(), 0, opis));
            }
            let start = pole_json(fig, "start")?;
            let elementow = pole_json(start, "elementow")?;
            if mniejsza_niz(elementow, 5.0) {
                nowe_bledy.push(wpis_przegladarki(
                    "pusta",
                    id.clone(),
                    0,
                    "figura nic nie narysowała".to_owned(),
                ));
            }
            let po_demo = pole_json(fig, "po_demo")?;
            let poza = tablica_json(po_demo, "poza")?;
            for t in poza {
                let opis = format!(
                    "tekst wychodzi poza kadr: {} (dodaj punkt do iso.frame)",
                    repr_wartosci(t)
                );
                nowe_uwagi.push(wpis_przegladarki("poza-kadrem", id.clone(), 0, opis));
            }
            let maly = pole_json(po_demo, "najmniejszy_tekst_px")?;
            if !matches!(maly, Value::Null) && mniejsza_niz(maly, MIN_TEKST_PX) {
                let opis = format!(
                    "najmniejszy tekst {} px przy 1600×1200 (na stronie ~3× mniej): powiększ font-size albo zrezygnuj z napisu",
                    tekst_pythona(maly)
                );
                nowe_uwagi.push(wpis_przegladarki("maly-tekst", id.clone(), 0, opis));
            }
            let swieci = pole_json(po_demo, "swieci")?;
            if rowna_zero(swieci) {
                let opis = format!(
                    "po {} s demo nic nie świeci (.hot/.lit/.latched): film będzie martwy",
                    format_g(czas)
                );
                nowe_uwagi.push(wpis_przegladarki("ciemno", id.clone(), 0, opis));
            }
        }
        let bledy_strony = tablica_json(&wynik, "bledy")?;
        let mut js_strony = Vec::new();
        for e in bledy_strony {
            let opis = pierwsze_znaki(&jako_tekst(e), 300);
            js_strony.push(wpis_przegladarki(
                "js",
                Value::String("strona".into()),
                0,
                opis,
            ));
        }
        if let Value::Object(m) = &mut r_val {
            if let Some(Value::Array(b)) = m.get_mut("bledy") {
                b.extend(nowe_bledy);
                b.extend(js_strony);
            }
            if let Some(Value::Array(u)) = m.get_mut("uwagi") {
                u.extend(nowe_uwagi);
            }
        }
    }
    if json_flag {
        wypisz_stdout(&format!("{}\n", dumps(&r_val, false, false, Some(2))));
    } else {
        if let Some(m) = r_val.as_object()
            && let Some(Value::Object(p)) = m.get("przegladarka")
            && let Some(Value::Array(figury)) = p.get("figury")
        {
            for fig in figury {
                let po = fig.get("po_demo");
                let linia = format!(
                    "  {}: {} elementów, świeci {}, najmniejszy tekst {} px, odczyt „{}”",
                    tekst_pythona(fig.get("id").unwrap_or(&Value::Null)),
                    tekst_pythona(po.and_then(|p| p.get("elementow")).unwrap_or(&Value::Null)),
                    tekst_pythona(po.and_then(|p| p.get("swieci")).unwrap_or(&Value::Null)),
                    tekst_pythona(
                        po.and_then(|p| p.get("najmniejszy_tekst_px"))
                            .unwrap_or(&Value::Null)
                    ),
                    tekst_pythona(po.and_then(|p| p.get("odczyt")).unwrap_or(&Value::Null)),
                );
                wypisz_stdout(&format!("{linia}\n"));
            }
        }
        wypisz_kontrole(&r_val);
        let bledy_n = r_val
            .get("bledy")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let uwagi_n = r_val
            .get("uwagi")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let figury_n = r_val
            .get("figury")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let znak = if bledy_n > 0 { "✗" } else { "✓" };
        wypisz_stdout(&format!(
            "{znak} {nazwa_pliku}: {figury_n} figur, {bledy_n} błędów, {uwagi_n} uwag\n"
        ));
    }
    let ma_bledy = r_val.get("bledy").map(prawdziwa).unwrap_or(false);
    Ok(if ma_bledy { 1 } else { 0 })
}

fn html_wideo(ctx: &IsoCtx) -> Result<PathBuf, BladIso> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(v) = std::env::var_os("JARVO_HTML_WIDEO").filter(|v| !v.is_empty()) {
        kandydaci.push(system::pathlib(&v));
    }
    if let Some(dom) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        kandydaci.push(zlacz_wiele(
            &system::pathlib(&dom),
            &["scripts", "html_wideo.py"],
        ));
    }
    if let Some(repo) = &ctx.repo {
        kandydaci.push(zlacz_wiele(
            repo,
            &["profiles", "jarvo-wideo", "scripts", "html_wideo.py"],
        ));
    }
    for k in kandydaci {
        if k.exists() {
            return Ok(k);
        }
    }
    Err(BladIso::nowy(
        "film robi Wideograf (html_wideo.py): zleć mu `iso.py wideo` z tą stroną",
    ))
}

#[allow(clippy::too_many_arguments)]
fn polecenie_wideo(
    strona: &Path,
    out: &Path,
    figura: Option<&str>,
    dlugosc: f64,
    fps: f64,
    rozmiar: (i64, i64),
    motyw: &str,
    podpis: bool,
    rownolegle: Option<i64>,
) -> Result<Vec<String>, BladIso> {
    let exe = std::env::current_exe().map_err(|e| BladIso::Traceback {
        typ: "OSError".into(),
        tekst: e.to_string(),
    })?;
    let mut q: Vec<(&str, String)> = vec![("demo", "1".to_owned()), ("motyw", motyw.to_owned())];
    if let Some(f) = figura.filter(|f| !f.is_empty()) {
        q.push(("figura", f.to_owned()));
    }
    if podpis {
        q.push(("podpis", "1".to_owned()));
    }
    let mut cmd = vec![
        tekst_sciezki(&exe),
        "skrypt".to_owned(),
        "html_wideo".to_owned(),
        "wideo".to_owned(),
        tekst_sciezki(strona),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--query".to_owned(),
        urlencode(&q),
        "--dlugosc".to_owned(),
        format_g(dlugosc),
        "--fps".to_owned(),
        format_g(fps),
        "--rozmiar".to_owned(),
        format!("{}x{}", rozmiar.0, rozmiar.1),
        "-o".to_owned(),
        tekst_sciezki(out),
    ];
    if let Some(n) = rownolegle
        && n != 0
    {
        cmd.push("--rownolegle".to_owned());
        cmd.push(n.to_string());
    }
    Ok(cmd)
}

// ---------------------------------------------------------------- parser argumentów

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

#[allow(clippy::too_many_arguments)]
fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    wybory: Option<&[&str]>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let nargs = if akcja == "_StoreTrueAction" || akcja == "_HelpAction" {
        Value::String("0".into())
    } else {
        Value::Null
    };
    let wybory_val = match wybory {
        Some(lista) => json!(lista),
        None => Value::Null,
    };
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": wybory_val,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": typ,
        "domyslna": domyslna
    })
}

#[allow(clippy::too_many_arguments)]
fn akcja_opcji_z(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    wybory: Option<&[&str]>,
    domyslna: Value,
    pomoc: Option<&str>,
    wymagane: bool,
) -> Value {
    let mut v = akcja_opcji(flagi, dest, akcja, typ, wybory, domyslna, pomoc);
    if let Value::Object(m) = &mut v {
        m.insert("wymagane".into(), Value::Bool(wymagane));
    }
    v
}

fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    akcja_opcji_z(flagi, dest, "_StoreTrueAction", "str", None, Value::Bool(false), pomoc, false)
}

fn akcja_pozycyjna(dest: &str, nargs: Option<&str>, typ: &str) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": null
    })
}

fn podparser(prog: &str, wykluczenia: Value, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": wykluczenia,
        "grupy": grupy
    })
}

fn opcje_budowy(tytul: &str, paleta: &str) -> Vec<Value> {
    vec![
        akcja_pomocy(),
        akcja_opcji_z(
            &["-o", "--wyjscie"],
            "wyjscie",
            "_StoreAction",
            "Path",
            None,
            Value::Null,
            None,
            true,
        ),
        akcja_opcji_z(
            &["--tytul"],
            "tytul",
            "_StoreAction",
            "str",
            None,
            Value::String(tytul.to_owned()),
            None,
            false,
        ),
        akcja_paleta(paleta),
        akcja_opcji_z(
            &["--akcent"],
            "akcent",
            "_StoreAction",
            "str",
            None,
            json!([]),
            Some("kolor marki: '#E4572E', 'Nazwa=#E4572E[,#jaśniejszy]' (kilka razy = kilka kolorów do wyboru); zastępuje paletę"),
            false,
        ),
        akcja_opcji_z(
            &["--motyw"],
            "motyw",
            "_StoreAction",
            "str",
            Some(&["auto", "ciemny", "jasny"][..]),
            Value::String("auto".into()),
            None,
            false,
        ),
        akcja_flaga(
            &["--kadr"],
            "kadr",
            Some("sama figura na całej stronie (osadzenie w <iframe> na stronie klienta)"),
        ),
        akcja_flaga(&["--podpis"], "podpis", Some("w kadrze także „Rys. N · nazwa” i odczyt")),
        akcja_flaga(&["--demo"], "demo", Some("figura od razu odgrywa demo() (otwiera się zapalona)")),
        akcja_flaga(
            &["--bez-stopki"],
            "bez_stopki",
            Some("bez „Made with ISO-GLOW” (prace dla klientów)"),
        ),
        akcja_opcji_z(
            &["--kroj"],
            "kroj",
            "_StoreAction",
            "str",
            Some(&["osadz", "systemowy"][..]),
            Value::String("osadz".into()),
            Some("osadz = JetBrains Mono w pliku (~75 KB, polskie znaki), systemowy = krój mono systemu"),
            false,
        ),
    ]
}

fn akcja_paleta(domyslna: &str) -> Value {
    akcja_opcji_z(
        &["--paleta"],
        "paleta",
        "_StoreAction",
        "str",
        Some(&["ember", "city"][..]),
        Value::String(domyslna.to_owned()),
        Some("ember (ciepłe, przedmioty) | city (miasto, budynki)"),
        false,
    )
}

fn schemat_argumentow() -> Value {
    let zbuduj = podparser(
        "iso.py zbuduj",
        json!([]),
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("figury", Some("+"), "Path")]
            }),
            json!({
                "tytul": "options",
                "akcje": opcje_budowy("Figury", "ember")
            }),
        ],
    );
    let mut flota_opcje = vec![
        akcja_pomocy(),
        akcja_opcji_z(
            &["--fleet"],
            "fleet",
            "_StoreAction",
            "Path",
            None,
            Value::Null,
            Some("fleet.yaml albo fleet.json HQ (domyślnie z repo albo JARVO_REPO)"),
            false,
        ),
        akcja_opcji_z(
            &["--przyklad"],
            "przyklad",
            "_StoreAction",
            "str",
            None,
            Value::Null,
            Some("kto pracuje w demo, po przecinku (np. sherlock,web,studio); domyślnie pierwszych trzech"),
            false,
        ),
    ];
    let budowa_floty = opcje_budowy("Flota Jarvo", "city");
    flota_opcje.extend(budowa_floty.into_iter().skip(1));
    let flota = podparser(
        "iso.py flota",
        json!([]),
        vec![json!({
            "tytul": "options",
            "akcje": flota_opcje
        })],
    );
    let sprawdz = podparser(
        "iso.py sprawdz",
        json!([]),
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("plik", None, "Path")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_flaga(
                        &["--przegladarka"],
                        "przegladarka",
                        Some("też w Chromium: każda figura, demo, błędy JS, tekst poza kadrem")
                    ),
                    akcja_opcji_z(
                        &["--czas"],
                        "czas",
                        "_StoreAction",
                        "float",
                        None,
                        json!(3.0),
                        Some("sekundy demo w kontroli przeglądarką"),
                        false
                    ),
                    akcja_flaga(&["--json"], "json", None)
                ]
            }),
        ],
    );
    let figury = podparser(
        "iso.py figury",
        json!([]),
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("strona", None, "Path")]
            }),
            json!({
                "tytul": "options",
                "akcje": [akcja_pomocy()]
            }),
        ],
    );
    let png = podparser(
        "iso.py png",
        json!([{"wymagane": false, "flagi": ["--figura", "--wszystkie"]}]),
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("strona", None, "Path")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji_z(
                        &["-o", "--wyjscie"],
                        "wyjscie",
                        "_StoreAction",
                        "Path",
                        None,
                        Value::Null,
                        None,
                        true
                    ),
                    akcja_opcji_z(
                        &["--figura"],
                        "figura",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("id figury (kilka razy = kilka PNG); domyślnie pierwsza"),
                        false
                    ),
                    akcja_flaga(
                        &["--wszystkie"],
                        "wszystkie",
                        Some("każda figura osobno (seria ikon): <nazwa>-<id>.png")
                    ),
                    akcja_opcji_z(
                        &["--czas"],
                        "czas",
                        "_StoreAction",
                        "float",
                        None,
                        json!(0.0),
                        Some("sekunda demo (0 = stan startowy bez demo)"),
                        false
                    ),
                    akcja_opcji_z(
                        &["--rozmiar"],
                        "rozmiar",
                        "_StoreAction",
                        "str",
                        None,
                        Value::String("1600x1200".into()),
                        Some("SZERxWYS: 1080x1080 post, 1080x1350 IG, 1200x630 OG"),
                        false
                    ),
                    akcja_opcji_z(
                        &["--skala"],
                        "skala",
                        "_StoreAction",
                        "float",
                        None,
                        json!(1.0),
                        Some("gęstość pikseli (2 = ostrzej)"),
                        false
                    ),
                    akcja_opcji_z(
                        &["--motyw"],
                        "motyw",
                        "_StoreAction",
                        "str",
                        Some(&["auto", "ciemny", "jasny"][..]),
                        Value::String("ciemny".into()),
                        None,
                        false
                    ),
                    akcja_opcji_z(
                        &["--akcent"],
                        "akcent",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("nazwa koloru z palety strony (np. cyan, marka)"),
                        false
                    ),
                    akcja_flaga(
                        &["--przezroczyste"],
                        "przezroczyste",
                        Some("PNG bez tła (ikony na stronę, nakładki)")
                    ),
                    akcja_flaga(&["--podpis"], "podpis", None)
                ]
            }),
        ],
    );
    let wideo = podparser(
        "iso.py wideo",
        json!([]),
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("strona", None, "Path")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji_z(
                        &["-o", "--wyjscie"],
                        "wyjscie",
                        "_StoreAction",
                        "Path",
                        None,
                        Value::Null,
                        None,
                        true
                    ),
                    akcja_opcji_z(
                        &["--figura"],
                        "figura",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        None,
                        false
                    ),
                    akcja_opcji_z(
                        &["--dlugosc"],
                        "dlugosc",
                        "_StoreAction",
                        "float",
                        None,
                        json!(6.0),
                        None,
                        false
                    ),
                    akcja_opcji_z(
                        &["--fps"],
                        "fps",
                        "_StoreAction",
                        "float",
                        None,
                        json!(30.0),
                        None,
                        false
                    ),
                    akcja_opcji_z(
                        &["--rozmiar"],
                        "rozmiar",
                        "_StoreAction",
                        "str",
                        None,
                        Value::String("1920x1080".into()),
                        Some("1920x1080 poziom, 1080x1920 rolka, 1080x1080 kwadrat"),
                        false
                    ),
                    akcja_opcji_z(
                        &["--motyw"],
                        "motyw",
                        "_StoreAction",
                        "str",
                        Some(&["auto", "ciemny", "jasny"][..]),
                        Value::String("ciemny".into()),
                        None,
                        false
                    ),
                    akcja_flaga(&["--podpis"], "podpis", None),
                    akcja_opcji_z(
                        &["--rownolegle"],
                        "rownolegle",
                        "_StoreAction",
                        "int",
                        None,
                        Value::Null,
                        None,
                        false
                    )
                ]
            }),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "iso.py",
        "opis": OPIS,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "zbuduj", "aliasy": [], "pomoc": "figury .js → jedna strona HTML (działa z dysku, bez sieci)", "parser": zbuduj},
                        {"nazwa": "flota", "aliasy": [], "pomoc": "figura floty z fleet.yaml (.js) albo od razu strona (.html): jak działa usługa", "parser": flota},
                        {"nazwa": "sprawdz", "aliasy": [], "pomoc": "kontrola figur (.js albo zbudowanej strony)", "parser": sprawdz},
                        {"nazwa": "figury", "aliasy": [], "pomoc": "id i nazwy figur na stronie", "parser": figury},
                        {"nazwa": "png", "aliasy": [], "pomoc": "figura → PNG w chwili t (zegar strony)", "parser": png},
                        {"nazwa": "wideo", "aliasy": [], "pomoc": "figura z demo() → film (html_wideo.py Wideografa)", "parser": wideo}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [akcja_pomocy()]
            }
        ]
    })
}

// ---------------------------------------------------------------- opcje z action=append

#[derive(Clone, Copy, PartialEq, Eq)]
enum RodzajOpcji {
    Wartosc,
    Flaga,
    Pomoc,
    Akcent,
    Figura,
}

fn opcje_podpolecenia(cmd: &str) -> Vec<(&'static str, RodzajOpcji)> {
    let mut v = vec![
        ("--help", RodzajOpcji::Pomoc),
        ("--wyjscie", RodzajOpcji::Wartosc),
        ("--tytul", RodzajOpcji::Wartosc),
        ("--paleta", RodzajOpcji::Wartosc),
        ("--motyw", RodzajOpcji::Wartosc),
        ("--kadr", RodzajOpcji::Flaga),
        ("--podpis", RodzajOpcji::Flaga),
        ("--demo", RodzajOpcji::Flaga),
        ("--bez-stopki", RodzajOpcji::Flaga),
        ("--kroj", RodzajOpcji::Wartosc),
    ];
    match cmd {
        "zbuduj" => {
            v.push(("--akcent", RodzajOpcji::Akcent));
        }
        "flota" => {
            v.push(("--fleet", RodzajOpcji::Wartosc));
            v.push(("--przyklad", RodzajOpcji::Wartosc));
            v.push(("--akcent", RodzajOpcji::Akcent));
        }
        "png" => {
            v = vec![
                ("--help", RodzajOpcji::Pomoc),
                ("--wyjscie", RodzajOpcji::Wartosc),
                ("--figura", RodzajOpcji::Figura),
                ("--wszystkie", RodzajOpcji::Flaga),
                ("--czas", RodzajOpcji::Wartosc),
                ("--rozmiar", RodzajOpcji::Wartosc),
                ("--skala", RodzajOpcji::Wartosc),
                ("--motyw", RodzajOpcji::Wartosc),
                ("--akcent", RodzajOpcji::Wartosc),
                ("--przezroczyste", RodzajOpcji::Flaga),
                ("--podpis", RodzajOpcji::Flaga),
            ];
        }
        _ => {}
    }
    v
}

fn wyglada_na_opcje(arg: &str) -> bool {
    if !arg.starts_with('-') || arg == "-" {
        return false;
    }
    let reszta = &arg[1..];
    let same_cyfry = |s: &str| !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some());
    if same_cyfry(reszta) {
        return false;
    }
    if let Some((cala, ulamek)) = reszta.split_once('.') {
        let cala_ok = cala.is_empty() || same_cyfry(cala);
        if cala_ok && same_cyfry(ulamek) {
            return false;
        }
    }
    true
}

struct Przygotowane {
    argv: Vec<String>,
    akcenty: Vec<String>,
    figury: Vec<String>,
}

fn przygotuj_argv(argv: &[String]) -> Przygotowane {
    let mut wynik = Przygotowane {
        argv: Vec::new(),
        akcenty: Vec::new(),
        figury: Vec::new(),
    };
    let mut idx_pod = None;
    let mut i = 0usize;
    let mut po_kresce = false;
    while i < argv.len() {
        let arg = &argv[i];
        if !po_kresce {
            if arg == "--" {
                po_kresce = true;
                i += 1;
                continue;
            }
            if arg == "-h" || arg == "--help" {
                wynik.argv.extend_from_slice(argv);
                return wynik;
            }
            if arg.starts_with("--") {
                let (nazwa, _) = match arg.split_once('=') {
                    Some((a, b)) => (a, Some(b)),
                    None => (arg.as_str(), None),
                };
                if "--help".starts_with(nazwa) && nazwa.len() > 2 {
                    wynik.argv.extend_from_slice(argv);
                    return wynik;
                }
                i += 1;
                continue;
            }
            if arg.starts_with('-') && arg != "-" {
                i += 1;
                continue;
            }
        }
        idx_pod = Some(i);
        break;
    }
    let Some(idx_pod) = idx_pod else {
        wynik.argv.extend_from_slice(argv);
        return wynik;
    };
    let cmd = argv[idx_pod].as_str();
    if !matches!(cmd, "zbuduj" | "flota" | "png") {
        wynik.argv.extend_from_slice(argv);
        return wynik;
    }
    wynik.argv.extend_from_slice(&argv[..=idx_pod]);
    let opcje = opcje_podpolecenia(cmd);
    let reszta = &argv[idx_pod + 1..];
    let mut widziana_akcent = false;
    let mut widziana_figura = false;
    let mut j = 0usize;
    let mut po_kresce = false;
    while j < reszta.len() {
        let token = &reszta[j];
        if po_kresce {
            wynik.argv.push(token.clone());
            j += 1;
            continue;
        }
        if token == "--" {
            po_kresce = true;
            wynik.argv.push(token.clone());
            j += 1;
            continue;
        }
        if token.starts_with("--") {
            let (nazwa, wartosc_w) = match token.split_once('=') {
                Some((a, b)) => (a, Some(b)),
                None => (token.as_str(), None),
            };
            let trafione: Vec<(&'static str, RodzajOpcji)> = opcje
                .iter()
                .copied()
                .filter(|&(flaga, _)| flaga == nazwa || (flaga.len() > 2 && flaga.starts_with(nazwa)))
                .collect();
            let dopasowanie = if let Some(dokladne) = opcje.iter().copied().find(|(f, _)| *f == nazwa) {
                vec![dokladne]
            } else {
                trafione
            };
            if dopasowanie.len() != 1 {
                wynik.argv.extend_from_slice(&reszta[j..]);
                return wynik;
            }
            let (flaga, rodzaj) = dopasowanie[0];
            match rodzaj {
                RodzajOpcji::Pomoc => {
                    wynik.argv.extend_from_slice(&reszta[j..]);
                    return wynik;
                }
                RodzajOpcji::Flaga => {
                    wynik.argv.push(token.clone());
                    j += 1;
                    continue;
                }
                RodzajOpcji::Wartosc => {
                    if wartosc_w.is_some() {
                        wynik.argv.push(token.clone());
                        j += 1;
                    } else if let Some(nastepny) = reszta.get(j + 1).filter(|n| !wyglada_na_opcje(n.as_str())) {
                        wynik.argv.push(token.clone());
                        wynik.argv.push(nastepny.clone());
                        j += 2;
                    } else {
                        wynik.argv.extend_from_slice(&reszta[j..]);
                        return wynik;
                    }
                    continue;
                }
                RodzajOpcji::Akcent | RodzajOpcji::Figura => {
                    let (wartosc, zuzyte) = match wartosc_w {
                        Some(w) => (w.to_owned(), 1usize),
                        None => match reszta.get(j + 1).filter(|n| !wyglada_na_opcje(n.as_str())) {
                            Some(n) => (n.clone(), 2usize),
                            None => {
                                wynik.argv.extend_from_slice(&reszta[j..]);
                                return wynik;
                            }
                        },
                    };
                    let pierwsza = if rodzaj == RodzajOpcji::Akcent {
                        let p = !widziana_akcent;
                        widziana_akcent = true;
                        p
                    } else {
                        let p = !widziana_figura;
                        widziana_figura = true;
                        p
                    };
                    let _ = flaga;
                    if pierwsza {
                        wynik.argv.push(token.clone());
                        if zuzyte == 2
                            && let Some(n) = reszta.get(j + 1) {
                                wynik.argv.push(n.clone());
                            }
                    }
                    if rodzaj == RodzajOpcji::Akcent {
                        wynik.akcenty.push(wartosc);
                    } else {
                        wynik.figury.push(wartosc);
                    }
                    j += zuzyte;
                    continue;
                }
            }
        }
        if token.starts_with('-') && token != "-" {
            if token == "-h" {
                wynik.argv.extend_from_slice(&reszta[j..]);
                return wynik;
            }
            if token == "-o" {
                if let Some(nastepny) = reszta.get(j + 1).filter(|n| !wyglada_na_opcje(n.as_str())) {
                    wynik.argv.push(token.clone());
                    wynik.argv.push(nastepny.clone());
                    j += 2;
                } else {
                    wynik.argv.extend_from_slice(&reszta[j..]);
                    return wynik;
                }
                continue;
            }
            wynik.argv.push(token.clone());
            j += 1;
            continue;
        }
        wynik.argv.push(token.clone());
        j += 1;
    }
    wynik
}

// ---------------------------------------------------------------- CLI

fn sciezka_arg(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn pole_sciezka(pola: &Map<String, Value>, klucz: &str) -> Result<PathBuf, BladIso> {
    match pola.get(klucz) {
        Some(Value::String(s)) => Ok(sciezka_arg(s)),
        _ => Err(BladIso::Traceback {
            typ: "KeyError".into(),
            tekst: format!("'{klucz}'"),
        }),
    }
}

fn pole_tekst(pola: &Map<String, Value>, klucz: &str, domyslna: &str) -> String {
    match pola.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        _ => domyslna.to_owned(),
    }
}

fn pole_flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(prawdziwa)
}

fn pole_f64(pola: &Map<String, Value>, klucz: &str, domyslna: f64) -> f64 {
    match pola.get(klucz) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(domyslna),
        _ => domyslna,
    }
}

fn as_posix(p: &Path) -> String {
    tekst_sciezki(p).replace('\\', "/")
}

fn zapisz_tekst_python(cel: &Path, tekst: &str) -> Result<(), BladIso> {
    przenosne::zapisz_platformowo(cel, tekst).map_err(BladIso::from)
}

fn wykonaj(pola: &Map<String, Value>, akcenty: &[String], figury_png: &[String], ctx: &IsoCtx) -> Result<i32, BladIso> {
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "flota" {
        let fleet_arg = match pola.get("fleet") {
            Some(Value::String(s)) => Some(sciezka_arg(s)),
            _ => None,
        };
        let plik = plik_floty(fleet_arg.as_deref(), ctx)?;
        let agenci = wczytaj_flote(&plik)?;
        let przyklad: Option<Vec<String>> = match pola.get("przyklad") {
            Some(Value::String(s)) if !s.is_empty() => {
                Some(s.split(',').map(str::to_owned).collect())
            }
            _ => None,
        };
        let dane = dane_floty(&agenci, przyklad.as_deref())?;
        let js = figura_floty(&dane, ctx)?;
        let wyjscie = pole_sciezka(pola, "wyjscie")?;
        if nazwa_i_suffix(&wyjscie).1.to_lowercase().as_str() == ".js" {
            let rodzic = rodzic_pathlib(&wyjscie);
            fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
            zapisz_tekst_python(&wyjscie, &js)?;
            let agentow = dane
                .get("agenci")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0)
                + 1;
            let mut wynik = Map::new();
            wynik.insert("figura".into(), Value::String(as_posix(&wyjscie)));
            wynik.insert("agentow".into(), Value::Number((agentow as i64).into()));
            wypisz_stdout(&format!("{}\n", dumps(&Value::Object(wynik), false, false, None)));
            return Ok(0);
        }
        let paleta = paleta_dla(pola, akcenty)?;
        return zbuduj_plik(
            pola,
            vec![("flota.js".to_owned(), js)],
            paleta,
            &wyjscie,
            ctx,
        );
    }
    if cmd == "zbuduj" {
        let wyjscie = pole_sciezka(pola, "wyjscie")?;
        let paleta = paleta_dla(pola, akcenty)?;
        let mut figury: Vec<(String, String)> = Vec::new();
        let lista = match pola.get("figury") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        for v in lista {
            let s = match v {
                Value::String(s) => s,
                _ => continue,
            };
            let p = sciezka_arg(&s);
            if !p.exists() {
                return Err(BladIso::nowy(format!("brak pliku {}", tekst_sciezki(&p))));
            }
            let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
            figury.push((tekst_sciezki(&p), tekst));
        }
        return zbuduj_plik(pola, figury, paleta, &wyjscie, ctx);
    }
    if cmd == "figury" {
        let strona = pole_sciezka(pola, "strona")?;
        let figury = lista_figur(&strona)?;
        wypisz_stdout(&format!(
            "{}\n",
            dumps(&Value::Array(figury), false, false, None)
        ));
        return Ok(0);
    }
    if cmd == "sprawdz" {
        let plik = pole_sciezka(pola, "plik")?;
        let przegladarka = pole_flaga(pola, "przegladarka");
        let czas = pole_f64(pola, "czas", 3.0);
        let json_flag = pole_flaga(pola, "json");
        return sprawdz(&plik, przegladarka, czas, json_flag, ctx);
    }
    if cmd == "png" {
        let strona = pole_sciezka(pola, "strona")?;
        let wyjscie = pole_sciezka(pola, "wyjscie")?;
        let wszystkie = pole_flaga(pola, "wszystkie");
        let ids: Option<Vec<String>> = if wszystkie {
            let lista = lista_figur(&strona)?;
            Some(
                lista
                    .iter()
                    .map(|f| {
                        f.get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned()
                    })
                    .collect(),
            )
        } else if !figury_png.is_empty() {
            Some(figury_png.to_vec())
        } else {
            None
        };
        let czas = pole_f64(pola, "czas", 0.0);
        let rozmiar_txt = pole_tekst(pola, "rozmiar", "1600x1200");
        let rozmiar = rozmiar(&rozmiar_txt)?;
        let skala = pole_f64(pola, "skala", 1.0);
        let motyw = pole_tekst(pola, "motyw", "ciemny");
        let akcent = match pola.get("akcent") {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => None,
        };
        let alfa = pole_flaga(pola, "przezroczyste");
        let podpis = pole_flaga(pola, "podpis");
        let wynik = png_cmd(
            &strona,
            &wyjscie,
            ids.as_deref(),
            czas,
            rozmiar,
            skala,
            &motyw,
            akcent,
            alfa,
            podpis,
            ctx,
        )?;
        let bledy = match wynik.get("bledy") {
            Some(Value::Array(a)) => a.clone(),
            _ => {
                return Err(BladIso::Traceback {
                    typ: "KeyError".into(),
                    tekst: "'bledy'".into(),
                });
            }
        };
        for e in &bledy {
            wypisz_stderr(&format!(
                "! strona: {}\n",
                pierwsze_znaki(&jako_tekst(e), 300)
            ));
        }
        wypisz_stdout(&format!("{}\n", dumps(&wynik, false, false, None)));
        return Ok(if bledy.is_empty() { 0 } else { 1 });
    }
    if cmd == "wideo" {
        let strona = pole_sciezka(pola, "strona")?;
        let out = pole_sciezka(pola, "wyjscie")?;
        let figura = match pola.get("figura") {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => None,
        };
        let dlugosc = pole_f64(pola, "dlugosc", 6.0);
        let fps = pole_f64(pola, "fps", 30.0);
        let rozmiar_txt = pole_tekst(pola, "rozmiar", "1920x1080");
        let rozmiar = rozmiar(&rozmiar_txt)?;
        let motyw = pole_tekst(pola, "motyw", "ciemny");
        let podpis = pole_flaga(pola, "podpis");
        let rownolegle = match pola.get("rownolegle") {
            Some(Value::Number(n)) => n.as_i64(),
            _ => None,
        };
        let _skrypt = html_wideo(ctx)?;
        let cmd_w = polecenie_wideo(
            &strona,
            &out,
            figura,
            dlugosc,
            fps,
            rozmiar,
            &motyw,
            podpis,
            rownolegle,
        )?;
        let status = Command::new(cmd_w[0].as_str())
            .args(&cmd_w[1..])
            .status()
            .map_err(|e| BladIso::Traceback {
                typ: "FileNotFoundError".into(),
                tekst: e.to_string(),
            })?;
        return Ok(proces::kod(status));
    }
    Ok(2)
}

fn paleta_dla(pola: &Map<String, Value>, akcenty: &[String]) -> Result<Value, BladIso> {
    if !akcenty.is_empty() {
        let mut lista = Vec::new();
        for (i, spec) in akcenty.iter().enumerate() {
            lista.push(Value::Array(
                akcent_marki(spec, i as i64 + 1)?
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ));
        }
        Ok(Value::Array(lista))
    } else {
        Ok(Value::String(pole_tekst(pola, "paleta", "ember")))
    }
}

fn zbuduj_plik(
    pola: &Map<String, Value>,
    figury: Vec<(String, String)>,
    paleta: Value,
    wyjscie: &Path,
    ctx: &IsoCtx,
) -> Result<i32, BladIso> {
    let tytul = pole_tekst(pola, "tytul", "Figury");
    let motyw = pole_tekst(pola, "motyw", "auto");
    let kadr = pole_flaga(pola, "kadr");
    let podpis = pole_flaga(pola, "podpis");
    let demo = pole_flaga(pola, "demo");
    let bez_stopki = pole_flaga(pola, "bez_stopki");
    let kroj = pole_tekst(pola, "kroj", "osadz");
    let (strona, raport) = zbuduj(
        &figury,
        &tytul,
        &paleta,
        &motyw,
        OpcjeZbuduj {
            kadr,
            podpis,
            demo,
            stopka: !bez_stopki,
        },
        &kroj,
        ctx,
    )?;
    let rodzic = rodzic_pathlib(wyjscie);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    zapisz_tekst_python(wyjscie, &strona)?;
    wypisz_kontrole(&raport);
    let figury_val = raport
        .get("figury")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let uwag = raport
        .get("uwagi")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let paleta_val = match &paleta {
        Value::String(s) => Value::String(s.clone()),
        Value::Array(lista) => Value::Array(
            lista
                .iter()
                .map(|x| {
                    x.as_array()
                        .and_then(|a| a.first())
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        ),
        inne => inne.clone(),
    };
    let kb = zaokraglij(strona.len() as f64 / 1024.0, 1);
    let mut wynik = Map::new();
    wynik.insert("strona".into(), Value::String(as_posix(wyjscie)));
    wynik.insert("kb".into(), liczba_f64(kb));
    wynik.insert("figury".into(), figury_val);
    wynik.insert("uwag".into(), Value::Number((uwag as i64).into()));
    wynik.insert("paleta".into(), paleta_val);
    wynik.insert("stopka".into(), Value::Bool(!bez_stopki));
    wypisz_stdout(&format!("{}\n", dumps(&Value::Object(wynik), false, false, None)));
    Ok(0)
}

/// Uruchamia `iso.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let przygotowane = przygotuj_argv(argv);
    let schemat = schemat_argumentow();
    let pola = match parsuj_skrypt(&schemat, &przygotowane.argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&BladIso::from(blad));
            return 1;
        }
    };
    let ctx = kontekst();
    match wykonaj(&pola, &przygotowane.akcenty, &przygotowane.figury, &ctx) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
