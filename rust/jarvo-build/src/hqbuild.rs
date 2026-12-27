//! `jarvo skrypt hqbuild`: plugin dashboardu Hermesa (Jarvo HQ) budowany bez Pythona.
//!
//! Skleja `hq/web/src/*.js` w pakiety na żądanie, style w pakiety CSS, kompresuje zasoby gzipem z `mtime=0`
//! i składa `dist/index.js`, `fleet.json`, stronę logowania panelu w sieci oraz kopiuje pliki wtyczki.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;

use crate::fleet::{self, Fleet};
use crate::util::{
    self, BladBudowy, Env, Wynik, base64, czytaj_tekst, fnmatchcase, gzip_dane, jako_tekst, pole, prawda,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct PakietDef {
    pub nazwa: &'static str,
    pub pliki: &'static [&'static str],
    pub zalezy: &'static [&'static str],
}

pub(crate) const PAKIETY: [PakietDef; 15] = [
    PakietDef {
        nazwa: "edytor",
        pliki: &[
            "43-*.js", "44-*.js", "45-*.js", "46-*.js", "47-*.js", "48-*.js", "49-*.js",
        ],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "poznajmy",
        pliki: &["36-glos.js", "37-poznajmy.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "budynek",
        pliki: &[
            "37-budynek.js",
            "37-budynek-pokaz.js",
            "37-budynek-postac.js",
            "37-budynek-rekwizyty.js",
        ],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "ustawienia",
        pliki: &["62-ustawienia.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "mozg",
        pliki: &["63-mozg-neuron.js", "63-mozg.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "raporty",
        pliki: &["64-raporty.js", "64-brief.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "osfloty",
        pliki: &["65-os-floty.js", "65-os-teraz.js"],
        zalezy: &["raporty"],
    },
    PakietDef {
        nazwa: "stopka",
        pliki: &["33-stopka.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "kluczomp",
        pliki: &["33-klucz-omp.js", "33-model-lokalny.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "podglad",
        pliki: &["42-podglad.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "krok",
        pliki: &["32-krok-szczegoly.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "plik",
        pliki: &["34-plik-podglad.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "podagenci",
        pliki: &["37-podagenci-pasek.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "reaktor",
        pliki: &["42-reaktor.js"],
        zalezy: &[],
    },
    PakietDef {
        nazwa: "aplikacje",
        pliki: &["66-aplikacje.js"],
        zalezy: &[],
    },
];

pub(crate) const BUDZET_GZIP: [(&str, i64); 3] = [
    ("app-rdzen.js", 107 * 1024),
    ("app-rdzen.css", 18 * 1024),
    ("mozg.js", 27 * 1024),
];
pub(crate) const ZAPAS_GZIP: f64 = 1.02;
pub(crate) const ZNACZNIK_PAKIETOW: &str = "\"@@PAKIETY@@\"";
/// Miejsce w pakiecie „poznajmy” na mapę gotowych nagrań głosu Jarva (hq/web/glos/<język>/<kwestia>.mp3).
pub(crate) const ZNACZNIK_NAGRAN: &str = "\"@@NAGRANIA@@\"";
pub(crate) const LOADER_MAX: usize = 4096;
/// Widok z adresu (`#/<widok>`) i jego pakiet: lekki start pobiera go razem z rdzeniem. `en` to angielski słownik.
const PAKIETY_STARTU: [(&str, &str); 10] = [
    ("start", "stopka"),
    ("nowa", "stopka"),
    ("o", "stopka"),
    ("r", "stopka"),
    ("os", "osfloty"),
    ("aktualizacje", "raporty"),
    ("mozg", "mozg"),
    ("ustawienia", "ustawienia"),
    ("app", "aplikacje"),
    ("en", "en"),
];
const ZASOBY_STATYCZNE: &str = "/dashboard-plugins/jarvo-hq/dist/zasoby/";
pub(crate) const LOGOWANIE_SIECI: &str = "logowanie.html";
type Kroje = HashMap<String, String>;

static ZNACZNIK_CSS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^/\* @@pakiet (\w+) \*/$").expect("wzorzec znacznika CSS"));
static IMPORT_CSS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^@import [^\n]*;[ \t]*$\n?").expect("wzorzec @import"));
static DEKLARACJA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(?:async\s+)?(?:function\*?\s+([A-Za-z_$][\w$]*)|class\s+([A-Za-z_$][\w$]*)|(?:const|let|var)\s+(\{[^}]*\}|[A-Za-z_$][\w$]*[^\n]*))",
    )
    .expect("wzorzec deklaracji JS")
});
static RE_NAPISY_JS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`[^`]*`"#).expect("wzorzec napisów JS"));
static RE_KOMENTARZ_CSS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").expect("wzorzec komentarza CSS"));
static RE_BIALE_CSS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("wzorzec białych znaków CSS"));
static RE_NAWIASY_CSS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" ?([{};]) ?").expect("wzorzec nawiasów CSS"));
static RE_KOMENTARZ_HTML: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("wzorzec komentarza HTML"));
static RE_BLOK_STARTU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<((style|script)[^>]*)>(.*?)</(?:style|script)>").expect("wzorzec bloku startu"));
static RE_KROJ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:fonts/)?(?:kroje/)?([\w.-]+\.woff2|kroje\.css)"#).expect("wzorzec adresu kroju"));
static RE_FONT_FACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@font-face\s*\{[^}]*\}").expect("wzorzec @font-face"));
static RE_FONT_PLIK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"url\((['"]?)(assets/fonts/[\w.-]+\.woff2)(['"]?)\)"#).expect("wzorzec pliku fontu"));
static RE_OSOBOWOSC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## Osobowość\s*\n(?:Parametry:\s*)?([^\n]+)").expect("wzorzec osobowości"));
static RE_OSOBOWOSC_PARA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\p{L}\p{M}]+)\s+(\d{1,3})%").expect("wzorzec cechy osobowości"));

const TRAITS_EN: [(&str, &str); 8] = [
    ("Szczerość", "Honesty"),
    ("Humor", "Humor"),
    ("Zwięzłość", "Brevity"),
    ("Ciekawość", "Curiosity"),
    ("Ostrożność", "Caution"),
    ("Kreatywność", "Creativity"),
    ("Dokładność", "Precision"),
    ("Empatia", "Empathy"),
];

const LOADER: &str = r##"/* Jarvo: loader zakładki /jarvo. Plik generowany przez scripts/hqbuild.py. */
(function () {
  var SDK = window.__HERMES_PLUGIN_SDK__, R = SDK.React, h = R.createElement, d = document.documentElement;
  var B = (window.__HERMES_BASE_PATH__ || "").replace(/\/+$/, "");
  var Z = B + (window.__HERMES_AUTH_REQUIRED__ === false ? "/dashboard-plugins/jarvo-hq/dist/zasoby/" : "/api/plugins/jarvo-hq/zasoby/");
  var JS = Z + "@@JS@@", CSS = Z + "@@CSS@@", obietnica = null;
  var pl = true;
  try { pl = /^pl/i.test(localStorage.getItem("hermes-locale") || "pl"); } catch (e) {}
  function T(a, b) { return pl ? a : b; }
  function laduj() {
    if (obietnica) return obietnica;
    var l = document.createElement("link"), s = document.createElement("script");
    obietnica = Promise.all([new Promise(function (ok) {
      l.rel = "stylesheet"; l.href = CSS;
      l.onload = l.onerror = function () { ok(); };
      setTimeout(ok, 3000);
      document.head.appendChild(l);
    }), new Promise(function (ok, nie) {
      s.src = JS; s.async = true;
      s.onload = function () { window.__JARVO_APP__ ? ok() : nie(new Error("brak __JARVO_APP__")); };
      s.onerror = function () { nie(new Error("nie wczytano " + JS)); };
      document.body.appendChild(s);
    })]).catch(function (e) { obietnica = null; l.remove(); s.remove(); throw e; });
    return obietnica;
  }
  function gotowe() {
    d.setAttribute("data-jarvo-gotowe", "");
    setTimeout(function () { if (d.hasAttribute("data-jarvo-gotowe")) d.removeAttribute("data-jarvo-wstepnie"); }, 200);
  }
  function sprzatnij() { ["data-jarvo-app", "data-jarvo-wstepnie", "data-jarvo-gotowe"].forEach(function (a) { d.removeAttribute(a); }); }
  function Blad() {
    R.useEffect(gotowe, []);
    return h("div", {className: "jarvo-blad-ladowania", role: "alert", style: {padding: "2rem 1.5rem", maxWidth: "40rem", lineHeight: 1.5}},
      h("p", {style: {fontSize: "1.1rem", margin: "0 0 .75rem"}}, T("Coś poszło nie tak przy otwieraniu Jarva.", "Something went wrong while opening Jarvo.")),
      h("p", {style: {margin: 0}},
        h("a", {href: location.href, onClick: function (e) { e.preventDefault(); location.reload(); }}, T("Odśwież", "Reload")), " · ",
        h("a", {href: B + "/sessions"}, T("Otwórz klasyczny panel", "Open the classic dashboard"))));
  }
  function Oslona(p) { R.Component.call(this, p); this.state = {blad: false}; }
  Oslona.prototype = Object.create(R.Component.prototype);
  Oslona.prototype.constructor = Oslona;
  Oslona.getDerivedStateFromError = function () { return {blad: true}; };
  Oslona.prototype.componentDidCatch = function (e) { d.removeAttribute("data-jarvo-app"); console.error("Jarvo:", e); };
  Oslona.prototype.render = function () { return this.state.blad ? h(Blad) : this.props.children; };
  function Jarvo(props) {
    var osadzony = d.hasAttribute("data-jarvo-embed");
    var st = R.useState(window.__JARVO_APP__ ? 1 : 0), stan = st[0], ustaw = st[1];
    R.useEffect(function () {
      var t = setTimeout(function () { ustaw(function (x) { return x || 2; }); }, 7000);
      if (!stan && !osadzony) laduj().then(function () { ustaw(1); }, function (e) { console.error("Jarvo:", e); ustaw(2); });
      return function () { clearTimeout(t); sprzatnij(); };
    }, []);
    if (osadzony) return h("p", {style: {padding: "1.5rem"}}, T("Jarvo jest otwarty w głównym oknie.", "Jarvo is open in the main window."));
    if (stan === 1) return h(Oslona, null, h(window.__JARVO_APP__.App, props));
    if (stan === 2) return h(Blad);
    return h("div", {className: "jarvo-splash", role: "status", "aria-label": "Jarvo"});
  }
  window.__HERMES_PLUGINS__.register("jarvo-hq", Jarvo);
})();
"##;

fn pakiet_pliku(nazwa: &str) -> String {
    for p in PAKIETY {
        if p.pliki.iter().any(|w| fnmatchcase(nazwa, w)) {
            return p.nazwa.to_owned();
        }
    }
    "rdzen".to_owned()
}

fn ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn ident_cont(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn nazwy_globalne(kod: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for cap in DEKLARACJA.captures_iter(kod) {
        if let Some(g) = cap.get(1).or_else(|| cap.get(2)) {
            let nazwa = g.as_str().to_owned();
            if !out.contains(&nazwa) {
                out.push(nazwa);
            }
            continue;
        }
        let Some(g) = cap.get(3).map(|m| m.as_str()) else {
            continue;
        };
        if let Some(wnetrze) = g.strip_prefix('{') {
            let wnetrze = wnetrze.trim_end_matches('}').trim_matches(' ');
            for n in wnetrze.split(',') {
                if n.trim().is_empty() {
                    continue;
                }
                let nazwa = n.split(':').next_back().unwrap_or("").trim().to_owned();
                if !out.contains(&nazwa) {
                    out.push(nazwa);
                }
            }
        } else {
            let znaki: Vec<char> = g.chars().collect();
            let mut k = 0;
            if k < znaki.len() && ident_start(znaki[k]) {
                let start = k;
                k += 1;
                while k < znaki.len() && ident_cont(znaki[k]) {
                    k += 1;
                }
                let nazwa: String = znaki[start..k].iter().collect();
                if !out.contains(&nazwa) {
                    out.push(nazwa);
                }
            }
            let linia = RE_NAPISY_JS.replace_all(g, "\"\"").into_owned();
            let lznaki: Vec<char> = linia.chars().collect();
            let mut glebokosc = 0i32;
            let mut i = 0usize;
            while i < lznaki.len() {
                let c = lznaki[i];
                if c == '(' || c == '[' || c == '{' {
                    glebokosc += 1;
                } else if c == ')' || c == ']' || c == '}' {
                    glebokosc -= 1;
                }
                if c == ',' && glebokosc == 0 {
                    let mut j = i + 1;
                    while j < lznaki.len() && system::py_isspace(lznaki[j]) {
                        j += 1;
                    }
                    let start = j;
                    if j < lznaki.len() && ident_start(lznaki[j]) {
                        j += 1;
                        while j < lznaki.len() && ident_cont(lznaki[j]) {
                            j += 1;
                        }
                        let nazwa: String = lznaki[start..j].iter().collect();
                        while j < lznaki.len() && system::py_isspace(lznaki[j]) {
                            j += 1;
                        }
                        if j < lznaki.len() && lznaki[j] == '=' && !out.contains(&nazwa) {
                            out.push(nazwa);
                        }
                    }
                }
                i += 1;
            }
        }
    }
    out
}

fn uzyte(kod: &str, nazwy: &[String]) -> Vec<String> {
    let znaki: Vec<char> = kod.chars().collect();
    let mut slowa: HashSet<String> = HashSet::new();
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            let przed = if start == 0 { None } else { Some(znaki[start - 1]) };
            i += 1;
            while i < znaki.len() && ident_cont(znaki[i]) {
                i += 1;
            }
            let zle = przed.is_some_and(|p| p == '.' || p == '$' || p.is_alphanumeric() || p == '_');
            if !zle {
                let token: String = znaki[start..i].iter().collect();
                slowa.insert(token);
            }
        } else {
            i += 1;
        }
    }
    nazwy.iter().filter(|n| slowa.contains(n.as_str())).cloned().collect()
}

fn zwiez_js(kod: &str) -> String {
    let znaki: Vec<char> = kod.chars().collect();
    let n = znaki.len();
    let mut out: Vec<char> = Vec::new();
    let mut stos: Vec<char> = Vec::new();
    let mut i = 0usize;
    let mut ostatni = String::new();
    let przed_regexem: [&str; 13] = [
        "return", "typeof", "case", "do", "else", "in", "of", "new", "delete", "void", "throw", "yield", "await",
    ];
    let znaki_regexu = "(,=:[!&|?{};+-*%<>~^\n";
    let nowa_linia = |out: &mut Vec<char>| {
        while matches!(out.last().copied(), Some(' ' | '\t')) {
            out.pop();
        }
        if !out.is_empty() && out.last() != Some(&'\n') {
            out.push('\n');
        }
    };
    while i < n {
        let c = znaki[i];
        if let Some(&ostatni_stos) = stos.last()
            && (ostatni_stos == '`' || ostatni_stos == 'h')
        {
            if c == '\\' {
                out.push(c);
                if i + 1 < n {
                    out.push(znaki[i + 1]);
                }
                i += 2;
                continue;
            }
            if c == '`' {
                stos.pop();
                out.push(c);
                i += 1;
                ostatni = "`".to_owned();
                continue;
            }
            if c == '$' && i + 1 < n && znaki[i + 1] == '{' {
                stos.push('$');
                out.push('$');
                out.push('{');
                i += 2;
                ostatni = "{".to_owned();
                continue;
            }
            if c == '\n' && ostatni_stos == 'h' {
                out.push(c);
                i += 1;
                while i < n && (znaki[i] == ' ' || znaki[i] == '\t') {
                    i += 1;
                }
                continue;
            }
            out.push(c);
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            let mut j = i + 1;
            while j < n && znaki[j] != c {
                j += if znaki[j] == '\\' { 2 } else { 1 };
            }
            let koniec = (j + 1).min(n);
            out.extend_from_slice(&znaki[i..koniec]);
            i = j + 1;
            ostatni = c.to_string();
            continue;
        }
        if c == '`' {
            stos.push(if ostatni == "html" { 'h' } else { '`' });
            out.push(c);
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < n && znaki[i + 1] == '/' {
            let mut j = i;
            while j < n && znaki[j] != '\n' {
                j += 1;
            }
            i = if j < n { j } else { n };
            continue;
        }
        if c == '/' && i + 1 < n && znaki[i + 1] == '*' {
            let mut j = i + 2;
            let mut znaleziono = None;
            while j + 1 < n {
                if znaki[j] == '*' && znaki[j + 1] == '/' {
                    znaleziono = Some(j);
                    break;
                }
                j += 1;
            }
            let Some(j) = znaleziono else {
                break;
            };
            let tresc: Vec<char> = znaki[i..j + 2].to_vec();
            i = j + 2;
            if tresc.contains(&'\n') {
                nowa_linia(&mut out);
            } else if !out.is_empty() && !matches!(out.last().copied(), Some(' ' | '\n')) {
                out.push(' ');
            }
            continue;
        }
        if c == '/' {
            let ostatni_znak = if ostatni.chars().count() == 1 {
                ostatni.chars().next()
            } else {
                None
            };
            let regex = ostatni.is_empty()
                || przed_regexem.contains(&ostatni.as_str())
                || ostatni_znak.is_some_and(|z| znaki_regexu.contains(z));
            if regex {
                let mut j = i + 1;
                let mut klasa = false;
                while j < n {
                    if znaki[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    if znaki[j] == '[' {
                        klasa = true;
                    } else if znaki[j] == ']' {
                        klasa = false;
                    } else if znaki[j] == '/' && !klasa {
                        break;
                    }
                    j += 1;
                }
                j += 1;
                while j < n && znaki[j].is_alphanumeric() {
                    j += 1;
                }
                let koniec = j.min(n);
                out.extend_from_slice(&znaki[i..koniec]);
                i = j;
                ostatni = "/r".to_owned();
                continue;
            }
        }
        if c == '\n' {
            nowa_linia(&mut out);
            i += 1;
            while i < n && (znaki[i] == ' ' || znaki[i] == '\t') {
                i += 1;
            }
            continue;
        }
        if c == ' ' || c == '\t' {
            if !out.is_empty() && !matches!(out.last().copied(), Some(' ' | '\n')) {
                out.push(' ');
            }
            i += 1;
            continue;
        }
        if c == '{' {
            stos.push('{');
        } else if c == '}' && !stos.is_empty() && stos.pop() == Some('$') {
            out.push(c);
            i += 1;
            ostatni = "}".to_owned();
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' || c.is_ascii_digit() {
            let start = i;
            if c.is_ascii_digit() {
                i += 1;
                while i < n && (ident_cont(znaki[i]) || znaki[i] == '.') {
                    i += 1;
                }
            } else {
                i += 1;
                while i < n && ident_cont(znaki[i]) {
                    i += 1;
                }
            }
            let token: String = znaki[start..i].iter().collect();
            out.extend(token.chars());
            ostatni = token;
            continue;
        }
        out.push(c);
        i += 1;
        ostatni = c.to_string();
    }
    let tekst: String = out.into_iter().collect();
    format!("{}\n", tekst.trim_matches(system::py_isspace))
}

fn htm_lines(app: &Path) -> Wynik<Vec<String>> {
    let htm = czytaj_tekst(&app.join("hq").join("web").join("vendor").join("htm.umd.js"))?;
    let htm = system::py_strip(&htm);
    Ok(vec![
        "/* htm 3.1.1 (c) Jason Miller, Apache-2.0: https://github.com/developit/htm */".to_owned(),
        "var htm = (function () { var module = { exports: {} }; var exports = module.exports;".to_owned(),
        htm.to_owned(),
        "return module.exports; })();".to_owned(),
    ])
}

fn podziel_i18n(kod: &str) -> Wynik<(String, String)> {
    let Some(start) = kod.find("\n  en: {\n") else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "04-i18n.js: brak sekcji en",
        )));
    };
    let poczatek = start + "\n  en: ".len();
    let Some(koniec_rel) = kod[poczatek..].find("\n  },\n};\n") else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "04-i18n.js: brak końca sekcji en",
        )));
    };
    let koniec = poczatek + koniec_rel + "\n  }".len();
    let mutowany = format!("{}{{}}{}", &kod[..poczatek], &kod[koniec..]);
    Ok((mutowany, kod[poczatek..koniec].to_owned()))
}

/// Mapa pakietów w kolejności wstawiania (jak `dict` w Pythonie); `serde_json::Map` przyjmuje tylko `Value`.
#[derive(Debug, Default)]
struct MapaPakietow {
    wpisy: Vec<(String, String)>,
}

impl MapaPakietow {
    fn new() -> Self {
        Self::default()
    }

    fn insert(&mut self, klucz: String, wartosc: String) {
        let indeks = self.wpisy.iter().position(|(k, _)| k.as_str() == klucz.as_str());
        if let Some(i) = indeks {
            self.wpisy[i].1 = wartosc;
        } else {
            self.wpisy.push((klucz, wartosc));
        }
    }

    fn get(&self, klucz: &str) -> Option<&String> {
        self.wpisy.iter().find(|(k, _)| k.as_str() == klucz).map(|(_, v)| v)
    }

    fn contains_key(&self, klucz: &str) -> bool {
        self.wpisy.iter().any(|(k, _)| k.as_str() == klucz)
    }
}

fn pakiety_js(app: &Path) -> Wynik<MapaPakietow> {
    let src_dir = app.join("hq").join("web").join("src");
    let mut zrodla: Vec<(String, Vec<(String, String)>)> = vec![("rdzen".to_owned(), Vec::new())];
    for p in PAKIETY {
        zrodla.push((p.nazwa.to_owned(), Vec::new()));
    }
    let mut pliki: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&src_dir) {
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            if p.extension().and_then(|e| e.to_str()) == Some("js") && p.is_file() {
                let nazwa = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                pliki.push((nazwa, p));
            }
        }
    }
    pliki.sort_by(|a, b| a.0.cmp(&b.0));
    let mut en = String::new();
    for (nazwa, sciezka) in pliki {
        let mut kod = czytaj_tekst(&sciezka)?;
        if nazwa == "04-i18n.js" {
            let (nowy, nowe_en) = podziel_i18n(&kod)?;
            kod = nowy;
            en = nowe_en;
        }
        let p = pakiet_pliku(&nazwa);
        if let Some((_, lista)) = zrodla.iter_mut().find(|(n, _)| n.as_str() == p.as_str()) {
            lista.push((nazwa, kod));
        }
    }
    let mut kody: Vec<(String, String)> = Vec::new();
    for (p, lista) in &zrodla {
        let tekst = lista
            .iter()
            .map(|(n, k)| format!("// ---- {n}\n{k}"))
            .collect::<Vec<_>>()
            .join("\n");
        kody.push((p.clone(), tekst));
    }
    kody.push(("en".to_owned(), format!("Object.assign(SLOWNIK.en, {en});\n")));
    let globalne: Vec<(String, Vec<String>)> = kody.iter().map(|(p, k)| (p.clone(), nazwy_globalne(k))).collect();
    let rdzen_nazwy = globalne
        .iter()
        .find(|(p, _)| p.as_str() == "rdzen")
        .map(|(_, n)| n.clone())
        .unwrap_or_default();
    let mut eksport: HashSet<String> = HashSet::new();
    let mut out = MapaPakietow::new();
    let mut kolejnosc: Vec<String> = PAKIETY.iter().map(|p| p.nazwa.to_owned()).collect();
    kolejnosc.push("en".to_owned());
    for p in kolejnosc {
        if p != "en" {
            let Some((_, lista)) = zrodla.iter().find(|(n, _)| n == &p) else {
                continue;
            };
            if lista.is_empty() {
                continue;
            }
        }
        let kod = kody
            .iter()
            .find(|(n, _)| n == &p)
            .map(|(_, k)| k.clone())
            .unwrap_or_default();
        let wlasne: HashSet<String> = globalne
            .iter()
            .find(|(n, _)| n == &p)
            .map(|(_, g)| g.iter().cloned().collect())
            .unwrap_or_default();
        let z_rdzenia: Vec<String> = uzyte(&kod, &rdzen_nazwy)
            .into_iter()
            .filter(|x| !wlasne.contains(x.as_str()))
            .collect();
        let mut obce_set: BTreeSet<String> = BTreeSet::new();
        for q in PAKIETY {
            if q.nazwa == p.as_str() {
                continue;
            }
            if let Some((_, gq)) = globalne.iter().find(|(n, _)| n.as_str() == q.nazwa) {
                for x in uzyte(&kod, gq) {
                    if !wlasne.contains(&x) {
                        obce_set.insert(x);
                    }
                }
            }
        }
        let obce: Vec<String> = obce_set.into_iter().collect();
        for x in &z_rdzenia {
            eksport.insert(x.clone());
        }
        let mut czesci: Vec<String> = vec![
            format!("/* Jarvo HQ: pakiet „{p}” (na żądanie). Plik generowany przez scripts/hqbuild.py. */"),
            "(function () {".to_owned(),
            "\"use strict\";".to_owned(),
            "var __W = window.__JARVO_W__;".to_owned(),
        ];
        if !z_rdzenia.is_empty() {
            czesci.push(format!("var {{ {} }} = __W;", z_rdzenia.join(", ")));
        }
        if !obce.is_empty() {
            czesci.push(format!("var {};", obce.join(", ")));
        }
        czesci.push(kod);
        let uzup = obce
            .iter()
            .map(|x| format!("{x} = __W.{x}"))
            .collect::<Vec<_>>()
            .join("; ");
        let globalne_p = globalne
            .iter()
            .find(|(n, _)| n == &p)
            .map(|(_, g)| g.join(", "))
            .unwrap_or_default();
        czesci.push(format!(
            "__W.__pakiet(\"{p}\", {{ {globalne_p} }}, function () {{ {uzup} }});"
        ));
        czesci.push("})();".to_owned());
        out.insert(p, zwiez_js(&czesci.join("\n")));
    }
    let htm = htm_lines(app)?;
    let mut rdzen = vec![
        "/* Jarvo HQ: rdzeń aplikacji. Plik generowany przez scripts/hqbuild.py z hq/web/src/. */".to_owned(),
        "(function () {".to_owned(),
    ];
    rdzen.extend(htm);
    rdzen.push("\"use strict\";".to_owned());
    rdzen.push(
        kody.iter()
            .find(|(n, _)| n.as_str() == "rdzen")
            .map(|(_, k)| k.clone())
            .unwrap_or_default(),
    );
    let eksportowane: Vec<String> = rdzen_nazwy.iter().filter(|x| eksport.contains(*x)).cloned().collect();
    rdzen.push(format!(
        "Object.assign(window.__JARVO_W__, {{ {} }});",
        eksportowane.join(", ")
    ));
    rdzen.push("})();".to_owned());
    out.insert("rdzen".to_owned(), zwiez_js(&rdzen.join("\n")));
    Ok(out)
}

fn sprawdz_css(pakiet: &str, css: &str) -> Wynik<()> {
    let znaki: Vec<char> = css.chars().collect();
    let n = znaki.len();
    let mut glebokosc = 0i64;
    let mut i = 0usize;
    while i < n {
        let c = znaki[i];
        if c == '"' || c == '\'' {
            let mut j = i + 1;
            while j < n && znaki[j] != c && znaki[j] != '\n' {
                j += if znaki[j] == '\\' { 2 } else { 1 };
            }
            if j >= n || znaki[j] != c {
                let od = i.saturating_sub(40);
                let koniec = (i + 40).min(n);
                let wycinek: String = znaki[od..koniec].iter().collect();
                return wyjscie(format!(
                    "CSS pakietu {pakiet}: niedomknięty napis od znaku {i}: {}",
                    system::repr_napisu(&wycinek)
                ));
            }
            i = j + 1;
            continue;
        }
        if c == '{' {
            glebokosc += 1;
        } else if c == '}' {
            glebokosc -= 1;
            if glebokosc < 0 {
                let od = i.saturating_sub(40);
                let koniec = (i + 10).min(n);
                let wycinek: String = znaki[od..koniec].iter().collect();
                return wyjscie(format!(
                    "CSS pakietu {pakiet}: nadmiarowy nawias zamykający przy znaku {i}: {}",
                    system::repr_napisu(&wycinek)
                ));
            }
        }
        i += 1;
    }
    if glebokosc != 0 {
        return wyjscie(format!(
            "CSS pakietu {pakiet}: {glebokosc} niezamkniętych nawiasów klamrowych"
        ));
    }
    Ok(())
}

fn zwiez_css(css: &str) -> String {
    let bez = RE_KOMENTARZ_CSS.replace_all(css, "");
    let biale = RE_BIALE_CSS.replace_all(&bez, " ");
    let nawiasy = RE_NAWIASY_CSS.replace_all(&biale, "${1}");
    let tekst = nawiasy.replace(";}", "}");
    format!("{}\n", system::py_strip(&tekst))
}

fn pakiety_css(css: &str) -> Wynik<MapaPakietow> {
    let mut czesci: Vec<(String, Vec<String>)> = Vec::new();
    let mut pakiet = "rdzen".to_owned();
    let mut poz = 0usize;
    for cap in ZNACZNIK_CSS.captures_iter(css) {
        let caly = cap.get(0).expect("znacznik CSS");
        if let Some((_, lista)) = czesci.iter_mut().find(|(n, _)| n.as_str() == pakiet.as_str()) {
            lista.push(css[poz..caly.start()].to_owned());
        } else {
            czesci.push((pakiet.clone(), vec![css[poz..caly.start()].to_owned()]));
        }
        pakiet = cap[1].to_owned();
        poz = caly.end();
    }
    if let Some((_, lista)) = czesci.iter_mut().find(|(n, _)| n.as_str() == pakiet.as_str()) {
        lista.push(css[poz..].to_owned());
    } else {
        czesci.push((pakiet.clone(), vec![css[poz..].to_owned()]));
    }
    let mut out = MapaPakietow::new();
    for (p, kawalki) in czesci {
        let tekst = kawalki.concat();
        let importy: Vec<String> = IMPORT_CSS
            .find_iter(&tekst)
            .map(|m| system::py_strip(m.as_str()).to_owned())
            .collect();
        let bez_importow = IMPORT_CSS.replace_all(&tekst, "");
        let wynik = zwiez_css(&format!("{}\n{}", importy.join("\n"), bez_importow));
        sprawdz_css(&p, &wynik)?;
        out.insert(p, wynik);
    }
    Ok(out)
}

/// Kroje mają wspólny adres dla panelu, pierwszego spotkania, edytora i motywu Hermesa. Najpierw zapisujemy
/// fonty, następnie arkusz edytora z ich nowymi nazwami. Zmiana fontu zmienia również skrót arkusza i pakietu.
fn kroje_aplikacji(app: &Path, cel: &Path) -> Wynik<Kroje> {
    let fonty = app.join("hq/web/fonts");
    let mut kroje = Kroje::new();
    for dir in [
        fonty.clone(),
        fonty.join("tars"),
        fonty.join("kroje"),
        app.join("branding/fonts"),
    ] {
        let pliki = fs::read_dir(&dir).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &dir)))?;
        for wpis in pliki {
            let plik = wpis.map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &dir)))?.path();
            if plik.extension().is_none_or(|e| e != "woff2") {
                continue;
            }
            let dane = fs::read(&plik).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &plik)))?;
            let rdzen = plik.file_stem().unwrap().to_string_lossy();
            let nowa = format!("{rdzen}-{}.woff2", &sha256_hex(&dane)[..12]);
            if kroje.insert(format!("{rdzen}.woff2"), nowa.clone()).is_some() {
                return wyjscie(format!("Powtórzona nazwa kroju: {rdzen}"));
            }
            let cel = cel.join(nowa);
            fs::write(&cel, dane).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &cel)))?;
        }
    }
    let styl = czytaj_tekst(&fonty.join("kroje/kroje.css"))?;
    let css = z_krojami(&styl, &kroje, "");
    // Stałą nazwę czyta lokalny podgląd /_lib/kroje/ (linki.rs), nie trasa z roczną pamięcią.
    util::zapisz(&cel.join("kroje.css"), &css)?;
    kroje.insert("kroje.css".into(), zasob(cel, "kroje", css.as_bytes(), "css")?);
    Ok(kroje)
}

fn z_krojami(tekst: &str, kroje: &Kroje, prefiks: &str) -> String {
    RE_KROJ
        .replace_all(tekst, |c: &Captures| match kroje.get(&c[1]) {
            Some(nazwa) => format!("{prefiks}{nazwa}"),
            None => c[0].to_owned(),
        })
        .into_owned()
}

fn loader_js(js: &str, css: &str) -> Wynik<String> {
    let out = LOADER.replace("@@JS@@", js).replace("@@CSS@@", css);
    let dlugosc = out.len();
    if dlugosc > LOADER_MAX {
        return wyjscie(format!(
            "loader dist/index.js ma {dlugosc} B, limit {LOADER_MAX} B (każda strona dashboardu go pobiera)"
        ));
    }
    Ok(out)
}

fn zasob(katalog: &Path, prefiks: &str, dane: &[u8], rozszerzenie: &str) -> Wynik<String> {
    let nazwa = format!("{prefiks}-{}.{rozszerzenie}", &sha256_hex(dane)[..12]);
    let plik = katalog.join(&nazwa);
    fs::write(&plik, dane).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &plik)))?;
    let gz = gzip_dane(dane, 9)?;
    let plik_gz = katalog.join(format!("{nazwa}.gz"));
    fs::write(&plik_gz, gz).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &plik_gz)))?;
    Ok(nazwa)
}

/// Gotowe nagrania stałych kwestii Jarva: hq/web/glos/<pl|en>/<kwestia>.mp3 → zasoby/glos-<język>-<kwestia>-<hash>.mp3.
/// Zwraca mapę JSON {język: {kwestia: plik}}; bez katalogu mapa jest pusta i mówi lektor.
fn nagrania(app: &Path, zasoby: &Path) -> Wynik<String> {
    let mut mapa = Map::new();
    for jezyk in ["pl", "en"] {
        let katalog = app.join("hq").join("web").join("glos").join(jezyk);
        let mut wpisy = Map::new();
        let mut pliki: Vec<PathBuf> = fs::read_dir(&katalog)
            .map(|d| d.flatten().map(|w| w.path()).collect())
            .unwrap_or_default();
        pliki.sort();
        for plik in pliki {
            if plik.extension().and_then(|e| e.to_str()) != Some("mp3") {
                continue;
            }
            let kwestia = plik
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if kwestia.is_empty() || !kwestia.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                return wyjscie(format!(
                    "hq/web/glos/{jezyk}/{kwestia}.mp3: nazwa kwestii to małe litery i „_”"
                ));
            }
            let dane = fs::read(&plik).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &plik)))?;
            let nazwa = format!("glos-{jezyk}-{kwestia}-{}.mp3", &sha256_hex(&dane)[..12]);
            let cel = zasoby.join(&nazwa);
            fs::write(&cel, &dane).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &cel)))?;
            wpisy.insert(kwestia, Value::String(nazwa));
        }
        mapa.insert(jezyk.to_owned(), Value::Object(wpisy));
    }
    serde_json::to_string(&Value::Object(mapa))
        .map_err(|e| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, format!("mapa nagrań: {e}"))))
}

fn gzip_rozmiar(dane: &[u8]) -> Wynik<usize> {
    Ok(gzip_dane(dane, 9)?.len())
}

fn zapisz_pakiety(app: &Path, zasoby: &Path, kroje: &Kroje) -> Wynik<(String, String, Map<String, Value>)> {
    let js = pakiety_js(app)?;
    let styl = czytaj_tekst(&app.join("hq").join("web").join("style.css"))?;
    let css = pakiety_css(&z_krojami(&styl, kroje, "kroje/"))?;
    let prefiks = |p: &str| {
        if p == "mozg" {
            "mozg".to_owned()
        } else {
            format!("app-{p}")
        }
    };
    let mapa_nagran = nagrania(app, zasoby)?;
    let mut mapa = Map::new();
    let mut kolejnosc: Vec<String> = Vec::new();
    for (k, _) in &js.wpisy {
        if k.as_str() != "rdzen" {
            kolejnosc.push(k.clone());
        }
    }
    for (k, _) in &css.wpisy {
        if !js.contains_key(k) && k.as_str() != "rdzen" {
            kolejnosc.push(k.clone());
        }
    }
    for p in kolejnosc {
        let zalezy: Vec<Value> = PAKIETY
            .iter()
            .find(|d| d.nazwa == p.as_str())
            .map(|d| d.zalezy.iter().map(|z| Value::String((*z).to_owned())).collect())
            .unwrap_or_default();
        let mut wpis = Map::new();
        wpis.insert("zalezy".to_owned(), Value::Array(zalezy));
        if let Some(kod) = js.get(&p) {
            let kod = kod.replacen(ZNACZNIK_NAGRAN, &mapa_nagran, 1);
            let nazwa = zasob(zasoby, &prefiks(&p), kod.as_bytes(), "js")?;
            wpis.insert("js".to_owned(), Value::String(nazwa));
        }
        if let Some(kod) = css.get(&p) {
            let nazwa = zasob(zasoby, &prefiks(&p), kod.as_bytes(), "css")?;
            wpis.insert("css".to_owned(), Value::String(nazwa));
        }
        mapa.insert(p, Value::Object(wpis));
    }
    let Some(rdzen_js) = js.get("rdzen") else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "rdzen")));
    };
    if !rdzen_js.contains(ZNACZNIK_PAKIETOW) {
        return wyjscie(format!(
            "hq/web/src/00-base.js: brak znacznika {ZNACZNIK_PAKIETOW} (mapa pakietów na żądanie)"
        ));
    }
    let mapa_json = json_tekst(&mapa, "mapa pakietów")?;
    let rdzen = rdzen_js.replacen(ZNACZNIK_PAKIETOW, &mapa_json, 1);
    let mut pliki: Vec<(&str, Vec<u8>)> = vec![
        ("app-rdzen.js", rdzen.into_bytes()),
        (
            "app-rdzen.css",
            css.get("rdzen").map(|s| s.as_bytes().to_vec()).unwrap_or_default(),
        ),
    ];
    if let Some(mozg) = js.get("mozg") {
        pliki.push(("mozg.js", mozg.as_bytes().to_vec()));
    }
    for (nazwa, dane) in &pliki {
        if let Some(uwaga) = ponad_budzet(nazwa, gzip_rozmiar(dane)?) {
            eprintln!("⚠️ {uwaga}");
        }
    }
    let js_nazwa = zasob(zasoby, "app-rdzen", &pliki[0].1, "js")?;
    let css_nazwa = zasob(zasoby, "app-rdzen", &pliki[1].1, "css")?;
    Ok((js_nazwa, css_nazwa, mapa))
}

fn json_tekst(mapa: &Map<String, Value>, co: &str) -> Wynik<String> {
    serde_json::to_string(mapa)
        .map_err(|e| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, format!("{co}: {e}"))))
}

/// `dist/start.html`: wstawka lekkiego startu `/jarvo` (`hq/web/start.html`) z nazwami zasobów. Panel wkleja ją
/// w miejsce pakietu dashboardu Hermesa i sam uzupełnia adres Reacta (`@@REACT@@`), bo zna go dopiero ze strony Hermesa.
fn start_html(app: &Path, js: &str, css: &str, mapa: &Map<String, Value>, kroje: &Kroje) -> Wynik<String> {
    let szablon = czytaj_tekst(&app.join("hq").join("web").join("start.html"))?;
    let mut widoki = Map::new();
    for (widok, pakiet) in PAKIETY_STARTU {
        let mut kolejka = vec![pakiet];
        kolejka.extend(PAKIETY.iter().filter(|d| d.nazwa == pakiet).flat_map(|d| d.zalezy));
        let pliki: Vec<Value> = kolejka
            .iter()
            .filter_map(|p| mapa.get(*p))
            .flat_map(|w| ["js", "css"].into_iter().filter_map(|k| w.get(k).cloned()))
            .collect();
        if pliki.is_empty() {
            return wyjscie(format!("hq/web/start.html: brak pakietu {pakiet} dla widoku {widok}"));
        }
        widoki.insert(widok.to_owned(), Value::Array(pliki));
    }
    let widoki = json_tekst(&widoki, "pakiety startu")?;
    let bez_opisu = RE_KOMENTARZ_HTML.replace_all(&szablon, "");
    let zwiezle = RE_BLOK_STARTU.replace_all(&bez_opisu, |c: &Captures<'_>| {
        let tresc = if &c[2] == "style" {
            zwiez_css(&c[3])
        } else {
            zwiez_js(&c[3])
        };
        format!("<{}>{}</{}>", &c[1], tresc.trim(), &c[2])
    });
    let html = z_krojami(&zwiezle, kroje, "kroje/")
        .replace("\"@@START_PAKIETY@@\"", &widoki)
        .replace("@@ZASOBY@@", ZASOBY_STATYCZNE)
        .replace("@@JS@@", js)
        .replace("@@CSS@@", css);
    let zostalo = html.replace("@@REACT@@", "");
    if zostalo == html || zostalo.contains("@@") {
        return wyjscie("hq/web/start.html: brak znacznika @@REACT@@ albo nieznany znacznik @@…@@");
    }
    Ok(html.trim_start().to_owned())
}

/// Rozmiar ponad budżet to ostrzeżenie: panel i tak się buduje i instaluje (decyzja właściciela z 25.12).
fn ponad_budzet(nazwa: &str, rozmiar: usize) -> Option<String> {
    let (_, budzet) = BUDZET_GZIP.iter().find(|(n, _)| *n == nazwa)?;
    (rozmiar as f64 > *budzet as f64 * ZAPAS_GZIP)
        .then(|| format!("{nazwa}: {rozmiar} B gzip, budżet {budzet} B (docs/HQ.md §2f)"))
}

fn capitalize(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(p) => {
            let mut out: String = p.to_uppercase().collect();
            out.push_str(&znaki.as_str().to_lowercase());
            out
        }
        None => String::new(),
    }
}

fn personality(soul: &str) -> Vec<Value> {
    let Some(m) = RE_OSOBOWOSC.captures(soul) else {
        return Vec::new();
    };
    let pierwsza = m[1].split('.').next().unwrap_or("");
    let mut out = Vec::new();
    for cap in RE_OSOBOWOSC_PARA.captures_iter(pierwsza) {
        let nazwa = capitalize(system::py_strip(&cap[1]));
        let wartosc: i64 = cap[2].parse().unwrap_or(0);
        out.push(Value::Array(vec![Value::String(nazwa), Value::Number(wartosc.into())]));
    }
    out
}

fn cecha_en(nazwa: &str) -> String {
    TRAITS_EN
        .iter()
        .find(|(k, _)| *k == nazwa)
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

fn en_tekst(mapa: &Map<String, Value>, klucz: &str) -> Option<String> {
    mapa.get(klucz).filter(|v| prawda(v)).map(jako_tekst)
}

fn fleet_json(app: &Path, env: &Env, fleet: &Fleet) -> Wynik<Value> {
    let lock = fleet::load_lock(app, env, None)?;
    let mut agents = Vec::new();
    for a in fleet.aktywni() {
        let soul_p = a.dir().join("SOUL.md");
        let soul = if soul_p.exists() {
            czytaj_tekst(&soul_p)?
        } else {
            String::new()
        };
        let (_, model) = fleet.model_agenta(&a)?;
        let mut skills_posortowane: Vec<String> = fleet::skill_names(&a.dir().join("skills"))?
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        skills_posortowane.sort();
        let osobowosc = personality(&soul);
        let en_osobowosc: Vec<Value> = osobowosc
            .iter()
            .filter_map(|para| {
                let arr = para.as_array()?;
                let k = arr.first()?.as_str()?;
                let v = arr.get(1)?.clone();
                Some(Value::Array(vec![Value::String(cecha_en(k)), v]))
            })
            .collect();
        let mut en = Map::new();
        en.insert(
            "title".to_owned(),
            Value::String(en_tekst(&a.en, "title").unwrap_or_else(|| a.title.clone())),
        );
        en.insert(
            "label".to_owned(),
            Value::String(
                en_tekst(&a.en, "hq_label")
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        if a.hq_label.is_empty() {
                            None
                        } else {
                            Some(a.hq_label.clone())
                        }
                    })
                    .unwrap_or_else(|| a.title.clone()),
            ),
        );
        en.insert(
            "description".to_owned(),
            Value::String(en_tekst(&a.en, "description").unwrap_or_else(|| a.description.clone())),
        );
        en.insert(
            "rola".to_owned(),
            Value::String(en_tekst(&a.en, "rola").unwrap_or_else(|| a.rola.clone())),
        );
        en.insert("personality".to_owned(), Value::Array(en_osobowosc));
        let mut m = Map::new();
        m.insert("name".to_owned(), Value::String(a.name.clone()));
        m.insert("title".to_owned(), Value::String(a.title.clone()));
        m.insert("emoji".to_owned(), Value::String(a.emoji.clone()));
        m.insert("kind".to_owned(), Value::String(a.kind.clone()));
        m.insert("room".to_owned(), Value::String(a.hq_room.clone()));
        m.insert(
            "label".to_owned(),
            Value::String(if a.hq_label.is_empty() {
                a.title.clone()
            } else {
                a.hq_label.clone()
            }),
        );
        m.insert("short".to_owned(), Value::String(a.hq_short.clone()));
        m.insert("rola".to_owned(), Value::String(a.rola.clone()));
        m.insert("handle".to_owned(), Value::String(a.handle.clone()));
        m.insert(
            "aliasy".to_owned(),
            Value::Array(a.aliasy().into_iter().map(Value::String).collect()),
        );
        m.insert("description".to_owned(), Value::String(a.description.clone()));
        m.insert("model_tier".to_owned(), Value::String(a.model_tier.clone()));
        m.insert("model".to_owned(), Value::String(model));
        m.insert("delegation_tier".to_owned(), Value::String(a.delegation_tier.clone()));
        m.insert("autonomy_max".to_owned(), Value::String(a.autonomy_max.clone()));
        m.insert("wlasny".to_owned(), Value::Bool(a.wlasny));
        m.insert("marka".to_owned(), Value::String(a.marka.clone()));
        m.insert("prywatny".to_owned(), Value::Bool(a.root.is_some()));
        m.insert(
            "skills".to_owned(),
            Value::Array(skills_posortowane.into_iter().map(Value::String).collect()),
        );
        m.insert(
            "vendored".to_owned(),
            Value::Number((fleet::skille_z_locka(&lock, &a.name).len() as u64).into()),
        );
        m.insert("personality".to_owned(), Value::Array(osobowosc));
        m.insert("en".to_owned(), Value::Object(en));
        agents.push(Value::Object(m));
    }
    let Some(models) = pole(&fleet.raw, "models").and_then(Value::as_object) else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "models")));
    };
    let provider = models.get("provider").map(jako_tekst).unwrap_or_default();
    let tiers = models
        .get("tiers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut zestawy = Map::new();
    zestawy.insert(provider.clone(), Value::Object(tiers));
    if let Some(Value::Object(presets)) = models.get("presets") {
        for (k, v) in presets {
            if let Some(obj) = v.as_object() {
                zestawy.insert(k.clone(), Value::Object(obj.clone()));
            }
        }
    }
    let mut zapasowe = Map::new();
    if let Some(Value::Object(fb)) = models.get("fallback") {
        for (k, v) in fb {
            if let Some(obj) = v.as_object() {
                zapasowe.insert(k.clone(), Value::Object(obj.clone()));
            }
        }
    }
    let mut modele = Map::new();
    modele.insert("domyslny".to_owned(), Value::String(provider));
    modele.insert("zestawy".to_owned(), Value::Object(zestawy));
    modele.insert("zapasowe".to_owned(), Value::Object(zapasowe));
    let mut wynik = Map::new();
    wynik.insert("orchestrator".to_owned(), Value::String(fleet.orchestrator()));
    wynik.insert("agents".to_owned(), Value::Array(agents));
    wynik.insert("modele".to_owned(), Value::Object(modele));
    Ok(Value::Object(wynik))
}

fn strona_logowania_sieci(app: &Path) -> Wynik<Vec<u8>> {
    let site = app.join("site");
    let css = czytaj_tekst(&site.join("style.css"))?;
    let mut fonty = Vec::new();
    for blok_m in RE_FONT_FACE.find_iter(&css) {
        let blok = blok_m.as_str();
        let Some(cap) = RE_FONT_PLIK.captures(blok) else {
            return wyjscie(format!(
                "site/style.css: @font-face bez pliku woff2 z assets/fonts/: {}",
                blok.chars().take(80).collect::<String>()
            ));
        };
        let otw = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let plik = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let zam = cap.get(3).map(|m| m.as_str()).unwrap_or("");
        if otw != zam {
            return wyjscie(format!(
                "site/style.css: @font-face bez pliku woff2 z assets/fonts/: {}",
                blok.chars().take(80).collect::<String>()
            ));
        }
        let dane = fs::read(site.join(plik)).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &site.join(plik))))?;
        let b64 = base64(&dane);
        let zamieniony = blok.replace(
            cap.get(0).map(|m| m.as_str()).unwrap_or(""),
            &format!("url(data:font/woff2;base64,{b64})"),
        );
        let zwiniete = zamieniony
            .split(system::py_isspace)
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        fonty.push(zwiniete);
    }
    if fonty.len() < 2 {
        return wyjscie("site/style.css: brak @font-face krojów jarvo.pl (DM Sans, JetBrains Mono)");
    }
    let logo = system::py_strip(&czytaj_tekst(&site.join("assets").join("logo.svg"))?).to_owned();
    let szablon = czytaj_tekst(&app.join("branding").join("panel-siec").join(LOGOWANIE_SIECI))?;
    if szablon.matches("@@FONTY@@").count() != 1 || szablon.matches("@@LOGO@@").count() != 1 {
        return wyjscie("branding/panel-siec/logowanie.html: potrzebne dokładnie jedno @@FONTY@@ i jedno @@LOGO@@");
    }
    let html = szablon
        .replace("@@FONTY@@", &fonty.join("\n"))
        .replace("@@LOGO@@", &logo);
    Ok(html.into_bytes())
}

/// `hqbuild.build_plugin(out, fleet)`: buduje plugin Jarvo HQ.
pub fn build_plugin(app: &Path, env: &Env, out: &Path, fleet: &Fleet) -> Wynik<PathBuf> {
    let dash = out.join("dashboard");
    if out.exists() {
        util::usun_drzewo(out).map_err(BladBudowy::Rdzen)?;
    }
    let zasoby = dash.join("dist").join("zasoby");
    fs::create_dir_all(zasoby.join("kroje")).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &zasoby)))?;
    let hq = app.join("hq");
    util::kopiuj_plik(&hq.join("plugin").join("manifest.json"), &dash.join("manifest.json"))?;
    let kroje = kroje_aplikacji(app, &zasoby.join("kroje"))?;
    let (js, css, mapa) = zapisz_pakiety(app, &zasoby, &kroje)?;
    let loader = loader_js(&js, &css)?;
    util::zapisz(&dash.join("dist").join("index.js"), &loader)?;
    util::zapisz(
        &dash.join("dist").join("start.html"),
        &start_html(app, &js, &css, &mapa, &kroje)?,
    )?;
    util::kopiuj_plik(
        &hq.join("web").join("vendor").join("LICENSE-htm"),
        &dash.join("dist").join("LICENSE-htm"),
    )?;
    let fonty = dash.join("dist/fonts");
    util::kopiuj_drzewo(
        &hq.join("web/fonts"),
        &fonty,
        &|n| n.ends_with(".woff2") || n.ends_with(".css"),
        false,
    )?;
    // Punkt wejścia motywu ma stały adres w konfiguracji Hermesa, tak jak index.js w manifeście wtyczki.
    let fosfor = czytaj_tekst(&app.join("branding/fonts/fosfor.css"))?;
    util::zapisz(
        &fonty.join("fosfor.css"),
        &z_krojami(&fosfor, &kroje, "../zasoby/kroje/"),
    )?;
    util::kopiuj_drzewo(
        &hq.join("web").join("dzwieki"),
        &dash.join("dzwieki"),
        &|_: &str| false,
        false,
    )?;
    let fleet_val = fleet_json(app, env, fleet)?;
    util::write_json(&dash.join("fleet.json"), &fleet_val)?;
    let logowanie = strona_logowania_sieci(app)?;
    fs::write(dash.join(LOGOWANIE_SIECI), logowanie)
        .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &dash.join(LOGOWANIE_SIECI))))?;
    for ikona in ["ikona-180.png", "ikona-512.png"] {
        util::kopiuj_plik(&app.join("branding").join("panel-siec").join(ikona), &dash.join(ikona))?;
    }
    Ok(dash)
}

fn wyjscie<T>(komunikat: impl Into<String>) -> Wynik<T> {
    util::wyjscie(komunikat)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    /// Panel z repo buduje się także ponad budżetem rozmiaru: 25.12 przekroczenie o 88 bajtów zatrzymało instalację
    /// na czystej maszynie, a rozmiar ma tylko ostrzegać.
    #[test]
    fn panel_z_repo_buduje_sie_a_rozmiar_tylko_ostrzega() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let zasoby = Katalog::nowy();
        if let Err(blad) = zapisz_pakiety(&repo, zasoby.sciezka(), &Kroje::new()) {
            panic!("{blad:?}");
        }
        assert_eq!(ponad_budzet("mozg.js", 27 * 1024), None);
        let uwaga = ponad_budzet("mozg.js", 40 * 1024).unwrap();
        assert!(uwaga.contains("mozg.js: 40960 B gzip, budżet 27648 B"), "{uwaga}");
        assert_eq!(ponad_budzet("inny.js", usize::MAX), None);
    }

    /// Zasoby leżą w przeglądarce rok, więc każda nazwa w arkuszu niesie skrót treści i wskazuje plik, który istnieje.
    #[test]
    fn kroje_i_pakiety_startu_maja_skrot_tresci_w_nazwie() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let zasoby = Katalog::nowy();
        let kat = zasoby.sciezka();
        fs::create_dir_all(kat.join("kroje")).unwrap();
        let kroje = kroje_aplikacji(&repo, &kat.join("kroje")).unwrap_or_else(|b| panic!("{b:?}"));
        let (js, css, mapa) = zapisz_pakiety(&repo, kat, &kroje).unwrap_or_else(|b| panic!("{b:?}"));
        let start = start_html(&repo, &js, &css, &mapa, &kroje).unwrap_or_else(|b| panic!("{b:?}"));
        let nazwa = Regex::new(r"(?:kroje/|app-|mozg-)[\w.-]+\.(?:woff2|js|css)").unwrap();
        let skrot = Regex::new(r"-[0-9a-f]{12}\.\w+$").unwrap();
        for tekst in [fs::read_to_string(kat.join(&css)).unwrap(), start.clone()] {
            let uzyte: Vec<&str> = nazwa.find_iter(&tekst).map(|m| m.as_str()).collect();
            assert!(uzyte.len() >= 6, "{uzyte:?}");
            for u in uzyte {
                assert!(skrot.is_match(u) && kat.join(u).is_file(), "{u}");
            }
        }
        for plik in kroje.values() {
            let dane = fs::read(kat.join("kroje").join(plik)).unwrap();
            assert!(plik.contains(&sha256_hex(&dane)[..12]), "{plik}");
        }
        let edytor = fs::read_to_string(kat.join(mapa["edytor"]["css"].as_str().unwrap())).unwrap();
        assert!(edytor.contains(&kroje["kroje.css"]) && !edytor.contains("fonts/"));
        let arkusz = fs::read_to_string(kat.join("kroje").join(&kroje["kroje.css"])).unwrap();
        for c in RE_KROJ.captures_iter(&arkusz) {
            assert!(
                skrot.is_match(&c[1]) && kat.join("kroje").join(&c[1]).is_file(),
                "{}",
                &c[1]
            );
        }
        for w in mapa.values() {
            for plik in ["js", "css"].into_iter().filter_map(|k| w[k].as_str()) {
                let dane = fs::read(kat.join(plik)).unwrap();
                assert!(plik.contains(&sha256_hex(&dane)[..12]), "{plik}");
                if plik.ends_with(".css") {
                    let styl = std::str::from_utf8(&dane).unwrap();
                    for c in RE_KROJ.captures_iter(styl) {
                        assert!(skrot.is_match(&c[1]) && kat.join(&c[0]).is_file(), "{}", &c[0]);
                    }
                }
            }
        }
        // komentarze zostają w źródle, a adres Reacta wstawia dopiero panel
        assert!(
            !start.contains("<!--") && !start.contains("//") && start.contains("@@REACT@@"),
            "{start}"
        );
    }
}
