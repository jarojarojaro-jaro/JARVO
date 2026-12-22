//! Branding Jarvo w statycznej kopii dashboardu Hermesa (instalacja natywna).
//!
//! Odtwarza `branding/patch_dashboard.py <brand> --web <dist> --natywnie` z commita c69cbc2b bez Pythona:
//! podmienia tytuł karty, favicon, logo, markę, powłokę `/jarvo`, polskie tłumaczenie i stronę sesji w kopii
//! dista, a na końcu zmienia nazwy zmienionych plików JS (cache przeglądarki). Pliki Pythona Hermesa zostają
//! bez zmian (S12), więc checkout Hermesa jest czysty.

mod wzory;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use regex::{Captures, Regex};
use serde_json::Value;
use sha1::{Digest, Sha1};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::skrot::hex;
use jarvo_fundament::system;

use crate::wzory::Wzor;

const MERGE_JS: &str = "((a,b)=>{const m=(x,y)=>{if(!x||typeof x!='object'||Array.isArray(x)||!y||typeof y!='object'||Array.isArray(y))return y??x;const r={...x};for(const[k,v]of Object.entries(y)){if(v!==void 0)r[k]=m(r[k],v)}return r};return m(a,b)})";

const POWLOKA_CSS: &str = "@@APP@@ { display: none !important; }\nhtml[data-jarvo-app], html[data-jarvo-app] body { overflow: hidden; background: #111113; }\n@media (prefers-color-scheme: light) { html[data-jarvo-app], html[data-jarvo-app] body { background: #FBFBFA; } }\nhtml[data-jarvo-wstepnie] body::before { content: \"\"; position: fixed; inset: 0; z-index: 2147483000;\n  background: var(--background-base, #111113); pointer-events: none; transition: opacity .15s; }\nhtml[data-jarvo-wstepnie][data-jarvo-gotowe] body::before { opacity: 0; }\n@@EMBED@@ { display: none !important; }\nhtml[data-jarvo-zablokuj] body { display: none !important; }";

const SESSION_CARD: &str =
    "flex min-w-0 max-w-full flex-col gap-2 border border-border p-3 sm:flex-row sm:items-center sm:justify-between";

const SESSION_LABELS: [(&str, &str); 6] = [
    ("Total", "statTotal"),
    ("Active in store", "statActive"),
    ("Archived", "statArchived"),
    ("Messages", "statMessages"),
    ("Sources", "statSources"),
    ("Import sessions", "importSessions"),
];

fn pisz(tekst: &str, blad: bool) -> Result<(), Blad> {
    let zapis = if blad {
        let mut wyjscie = io::stderr().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    } else {
        let mut wyjscie = io::stdout().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    };
    zapis.map_err(Blad::bez_sciezki)
}

fn stop(msg: &str) -> Blad {
    let tekst = format!(
        "✗ powłoka Jarvo: {msg}\n  Popraw wzory w branding/powloka.json pod nową wersję Hermesa (docs/HQ.md „Powłoka”)."
    );
    let _ = pisz(&tekst, true);
    Blad::komunikat(Rodzaj::Hermes, tekst)
}

/// `Path.read_text(encoding="utf-8")`: UTF-8 i uniwersalne końce linii (`\r\n` i `\r` na `\n`).
fn czytaj_tekst(p: &Path) -> Result<String, Blad> {
    let bajty = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = std::str::from_utf8(&bajty).map_err(|e| Blad::utf8(&bajty, e))?;
    if !tekst.contains('\r') {
        return Ok(tekst.to_owned());
    }
    let mut wynik = String::with_capacity(tekst.len());
    let mut znaki = tekst.chars().peekable();
    while let Some(c) = znaki.next() {
        if c == '\r' {
            if znaki.peek() == Some(&'\n') {
                znaki.next();
            }
            wynik.push('\n');
        } else {
            wynik.push(c);
        }
    }
    Ok(wynik)
}

/// `Path.write_text(..., encoding="utf-8", newline="\n")`.
fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), Blad> {
    fs::write(p, tekst.as_bytes()).map_err(|e| Blad::systemu(e, p))
}

fn kopiuj_plik(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    fs::copy(zrodlo, cel)
        .map(|_| ())
        .map_err(|e| Blad::systemu2(e, zrodlo, cel))
}

/// `sorted((katalog / "assets").glob("*.js"))`; brak katalogu albo błąd czytania to pusta lista jak w pathlib.
fn lista_js(katalog: &Path) -> Result<Vec<PathBuf>, Blad> {
    let wpisy = match fs::read_dir(katalog) {
        Ok(w) => w,
        Err(_) => return Ok(Vec::new()),
    };
    let mut wynik = Vec::new();
    for w in wpisy {
        let Ok(w) = w else {
            continue;
        };
        let nazwa = w.file_name();
        let tekst = nazwa.to_string_lossy();
        let pasuje = if WINDOWS {
            tekst.to_lowercase().ends_with(".js")
        } else {
            tekst.ends_with(".js")
        };
        if pasuje {
            wynik.push(system::pathlib(katalog.join(&nazwa).as_os_str()));
        }
    }
    wynik.sort();
    Ok(wynik)
}

fn policz_podnapis(tekst: &str, podnapis: &str) -> usize {
    if podnapis.is_empty() {
        return tekst.chars().count() + 1;
    }
    tekst.matches(podnapis).count()
}

fn sub_all(
    changed: &mut HashSet<PathBuf>,
    files: &[PathBuf],
    wzor: &str,
    zamiana: &str,
    label: &str,
    dotall: bool,
) -> Result<usize, Blad> {
    let rx = Wzor::nowy(wzor, dotall)?;
    let mut n = 0usize;
    for f in files {
        let tekst = czytaj_tekst(f)?;
        let (nowy, k) = rx.podmien(&tekst, 0, zamiana)?;
        if k > 0 {
            zapisz_tekst(f, &nowy)?;
            changed.insert(f.clone());
            n += k;
        }
    }
    let znak = if n > 0 { '✓' } else { '·' };
    pisz(&format!("  {znak} {label}: {n}"), false)?;
    Ok(n)
}

fn sub_all_funkcja(
    changed: &mut HashSet<PathBuf>,
    files: &[PathBuf],
    wzor: &str,
    dotall: bool,
    label: &str,
    mut zamiana: impl FnMut(&Captures) -> String,
) -> Result<usize, Blad> {
    let rx = Wzor::nowy(wzor, dotall)?;
    let mut n = 0usize;
    for f in files {
        let tekst = czytaj_tekst(f)?;
        let (nowy, k) = rx.podmien_funkcja(&tekst, 0, |caps| zamiana(caps))?;
        if k > 0 {
            zapisz_tekst(f, &nowy)?;
            changed.insert(f.clone());
            n += k;
        }
    }
    let znak = if n > 0 { '✓' } else { '·' };
    pisz(&format!("  {znak} {label}: {n}"), false)?;
    Ok(n)
}

fn sub_exact(
    changed: &mut HashSet<PathBuf>,
    files: &[PathBuf],
    wzor: &str,
    zamiana: &str,
    ile: i64,
    nazwa: &str,
    gotowe: Option<&str>,
) -> Result<i64, Blad> {
    let rx = Wzor::nowy(wzor, false)?;
    let mut teksty: Vec<(PathBuf, String)> = Vec::with_capacity(files.len());
    for f in files {
        teksty.push((f.clone(), czytaj_tekst(f)?));
    }
    let mut n: i64 = 0;
    for (_, t) in &teksty {
        n += rx.policz(t) as i64;
    }
    if n == 0
        && let Some(gotowe) = gotowe
        && !gotowe.is_empty()
    {
        let gr = Wzor::nowy(gotowe, false)?;
        let mut suma: i64 = 0;
        for (_, t) in &teksty {
            suma += gr.policz(t) as i64;
        }
        if suma == ile {
            pisz(&format!("  · {nazwa}: już jest"), false)?;
            return Ok(0);
        }
    }
    if n != ile {
        return Err(stop(&format!("wzór „{nazwa}” trafia {n} raz(y), oczekiwane {ile}")));
    }
    for (f, t) in &teksty {
        let (nowy, k) = rx.podmien(t, 0, zamiana)?;
        if k > 0 {
            zapisz_tekst(f, &nowy)?;
            changed.insert(f.clone());
        }
    }
    pisz(&format!("  ✓ {nazwa}: {n}"), false)?;
    Ok(n)
}

fn zapisz_zamiane(changed: &mut HashSet<PathBuf>, f: &Path, tekst: &str) -> Result<(), Blad> {
    zapisz_tekst(f, tekst)?;
    changed.insert(f.to_path_buf());
    Ok(())
}

fn sub_zakladki_pluginow(changed: &mut HashSet<PathBuf>, assets: &[PathBuf], label: &str) -> Result<usize, Blad> {
    let rx = Wzor::nowy(r"\{path:([\w$]+)\.tab\.path,label:([\w$]+)\.label,", false)?;
    let mut n = 0usize;
    for f in assets {
        let tekst = czytaj_tekst(f)?;
        let (nowy, k) = rx.podmien_filtruj(
            &tekst,
            0,
            |caps| {
                let pierwsza = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let druga = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                Ok::<bool, Blad>(pierwsza == druga)
            },
            |caps| {
                let g = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                Ok::<String, Blad>(format!(
                    "{{path:{g}.tab.path,labelKey:`plugin_`+{g}.name,label:{g}.label,"
                ))
            },
        )?;
        if k > 0 {
            zapisz_zamiane(changed, f, &nowy)?;
            n += k;
        }
    }
    let znak = if n > 0 { '✓' } else { '·' };
    pisz(&format!("  {znak} {label}: {n}"), false)?;
    Ok(n)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    v.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned()))
}

fn tekst_pola<'a>(v: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    pole(v, klucz)?
        .as_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("pole {klucz} nie jest tekstem")))
}

fn tablica<'a>(v: &'a Value, klucz: &str) -> Result<&'a Vec<Value>, Blad> {
    pole(v, klucz)?
        .as_array()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("pole {klucz} nie jest listą")))
}

fn liczba_calkowita(v: &Value) -> Result<i64, Blad> {
    if let Some(i) = v.as_i64() {
        return Ok(i);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).map_err(|_| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu"));
    }
    if let Some(f) = v.as_f64()
        && f.fract() == 0.0
        && f >= i64::MIN as f64
        && f <= i64::MAX as f64
    {
        return Ok(f as i64);
    }
    Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej"))
}

fn powloka_css(css: &[Value]) -> Result<String, Blad> {
    let mut selektory = Vec::with_capacity(css.len());
    for c in css {
        selektory.push(tekst_pola(c, "selektor")?.to_owned());
    }
    let app = selektory
        .iter()
        .map(|s| format!("html[data-jarvo-app] {s}"))
        .collect::<Vec<_>>()
        .join(",\n");
    let embed = selektory
        .iter()
        .map(|s| format!("html[data-jarvo-embed] {s}"))
        .collect::<Vec<_>>()
        .join(",\n");
    Ok(POWLOKA_CSS.replace("@@APP@@", &app).replace("@@EMBED@@", &embed))
}

fn patch_powloka(changed: &mut HashSet<PathBuf>, assets: &[PathBuf], index: &Path, brand: &Path) -> Result<(), Blad> {
    let dane_tekst = czytaj_tekst(&zlacz(brand, "powloka.json"))?;
    let dane: Value =
        serde_json::from_str(&dane_tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("json: {e}")))?;
    if !dane.is_object() {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "powloka.json: oczekiwano obiektu"));
    }
    let js = tablica(&dane, "js")?;
    let mut wpisy: Vec<&Value> = js.iter().collect();
    if let Some(natywnie) = dane.get("natywnie")
        && prawdziwa(natywnie)
    {
        let lista = natywnie
            .as_array()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "powloka.json: natywnie nie jest listą"))?;
        wpisy.extend(lista.iter());
    }
    for w in wpisy {
        let wzor = tekst_pola(w, "wzor")?;
        let zamiana = tekst_pola(w, "zamiana")?;
        let ile = liczba_calkowita(pole(w, "ile")?)?;
        let nazwa = tekst_pola(w, "nazwa")?;
        let gotowe = match w.get("gotowe") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        };
        sub_exact(
            changed,
            assets,
            wzor,
            zamiana,
            ile,
            &format!("powłoka: {nazwa}"),
            gotowe,
        )?;
    }
    let teksty: Vec<String> = assets.iter().map(|f| czytaj_tekst(f)).collect::<Result<_, _>>()?;
    let css = tablica(&dane, "css")?;
    for c in css {
        let nazwa = tekst_pola(c, "nazwa")?;
        let selektor = tekst_pola(c, "selektor")?;
        let dowod = tekst_pola(c, "dowod")?;
        let ile = liczba_calkowita(pole(c, "ile")?)?;
        let k: i64 = teksty.iter().map(|t| policz_podnapis(t, dowod) as i64).sum();
        if k != ile {
            return Err(stop(&format!(
                "element „{nazwa}” ({selektor}): dowód „{dowod}” jest {k} raz(y), oczekiwane {ile}"
            )));
        }
    }
    pisz(
        &format!("  ✓ powłoka: elementy do ukrycia w dist: {}", css.len()),
        false,
    )?;
    let mut html = czytaj_tekst(index)?;
    if !html.contains("id=\"jarvo-powloka\"") {
        if !html.contains("</head>") {
            return Err(stop("index.html bez </head>"));
        }
        let css_tekst = powloka_css(css)?;
        let wstawka = format!("<style id=\"jarvo-powloka\">\n{css_tekst}\n</style>\n  </head>");
        html = html.replacen("</head>", &wstawka, 1);
    }
    if !html.contains("id=\"jarvo-powloka-js\"") {
        let js_plik = czytaj_tekst(&zlacz(brand, "powloka.js"))?;
        let js = system::py_strip(&js_plik);
        let rx_body = Regex::new(r"<body[^>]*>").expect("wzorzec <body>");
        let koniec = match rx_body.find(&html) {
            Some(m) if !js.to_lowercase().contains("</script") => m.end(),
            _ => return Err(stop("index.html bez <body> albo skrypt powłoki z </script>")),
        };
        html = format!(
            "{}\n    <script id=\"jarvo-powloka-js\">\n{js}\n</script>{}",
            &html[..koniec],
            &html[koniec..]
        );
    }
    zapisz_tekst(index, &html)?;
    pisz("  ✓ powłoka: CSS i skrypt w index.html", false)?;
    Ok(())
}

fn json_kompaktowy(v: &Value) -> String {
    let mut out = String::new();
    pisz_json(v, &mut out);
    out
}

fn pisz_json(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => out.push_str(&tekst_pythona(v)),
        Value::String(s) => napisz_json(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                pisz_json(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                napisz_json(k, out);
                out.push(':');
                pisz_json(x, out);
            }
            out.push('}');
        }
    }
}

fn napisz_json(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn add_polish(changed: &mut HashSet<PathBuf>, assets: &[PathBuf], index: &Path, pl_json: &Path) -> Result<usize, Blad> {
    if !pl_json.is_file() {
        pisz("  · polski: brak pl.json", false)?;
        return Ok(0);
    }
    let pl_tekst = czytaj_tekst(pl_json)?;
    let pl_val: Value =
        serde_json::from_str(&pl_tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("json: {e}")))?;
    let data = json_kompaktowy(&pl_val);
    let rx_pl = Wzor::nowy(r"([\w$]+)=\{en:([\w$]+),zh:", false)?;
    let rx_af = Wzor::nowy(r"=\{af:`Afrikaans`,", false)?;
    let rx_dom = Wzor::nowy(
        r"(localStorage\.getItem\([\w$]+\);if\([\w$]+&&[\w$]+\([\w$]+\)\)return [\w$]+\}catch\{\}return)`en`",
        false,
    )?;
    let mut done = 0usize;
    for f in assets {
        let tekst = czytaj_tekst(f)?;
        if !tekst.contains("hermes-locale") || !tekst.contains("Afrikaans") {
            continue;
        }
        if tekst.contains(",pl:") && tekst.contains("Polski") {
            pisz("  · polski: już jest", false)?;
            return Ok(0);
        }
        let (nowy1, k1) = rx_pl.podmien_funkcja(&tekst, 1, |m| {
            let g1 = m.get(1).map(|x| x.as_str()).unwrap_or("");
            let g2 = m.get(2).map(|x| x.as_str()).unwrap_or("");
            format!("{g1}={{en:{g2},pl:{MERGE_JS}({g2},{data}),zh:")
        })?;
        let (nowy2, k2) = rx_af.podmien(&nowy1, 1, "={af:`Afrikaans`,pl:`Polski`,")?;
        let (nowy3, k3) = rx_dom.podmien(&nowy2, 1, r"\1`pl`")?;
        if k1 == 0 || k2 == 0 {
            pisz(
                &format!("  · polski: nie rozpoznano układu pliku języków (mapa {k1}, nazwy {k2})"),
                false,
            )?;
            return Ok(0);
        }
        zapisz_zamiane(changed, f, &nowy3)?;
        done = 1;
        pisz(
            &format!(
                "  ✓ polski: tłumaczenie, przełącznik, domyślny ({})",
                if k3 > 0 { "tak" } else { "nie znaleziono" }
            ),
            false,
        )?;
        break;
    }
    if done > 0 {
        let index_buf = index.to_path_buf();
        sub_all(
            changed,
            std::slice::from_ref(&index_buf),
            r#"<html lang="en""#,
            r#"<html lang="pl""#,
            "język strony",
            false,
        )?;
        sub_all(
            changed,
            assets,
            r"path:`/(files|mcp|channels|webhooks|pairing|system)`,label:",
            r"path:`/\1`,labelKey:`\1`,label:",
            "menu: klucze tłumaczeń",
            false,
        )?;
        sub_zakladki_pluginow(changed, assets, "menu: zakładki pluginów")?;
    }
    Ok(done)
}

fn patch_sessions(changed: &mut HashSet<PathBuf>, assets: &[PathBuf]) -> Result<usize, Blad> {
    let mut files = Vec::new();
    for f in assets {
        let tekst = czytaj_tekst(f)?;
        if tekst.contains("Active in store") {
            files.push(f.clone());
        }
    }
    if files.is_empty() {
        pisz("  · sesje: nie znaleziono strony sesji", false)?;
        return Ok(0);
    }
    let mut n = sub_all(
        changed,
        &files,
        r"useState\)\(`overview`\)(,\[[\w$]+,[\w$]+\]=\(0,[\w$]+\.useState\)\(`chats`\))",
        r"useState)(`list`)\1",
        "sesje: domyślnie Historia",
        false,
    )?;
    let mut wzor_sesje = String::from(
        r"children:([\w$]+)\.status\.recentSessions(.{0,400}?)children:([\w$]+)\.map\(([\w$]+)=>\(0,([\w$]+)\.jsxs\)\(`div`,\{className:`",
    );
    wzor_sesje.push_str(&regex::escape(SESSION_CARD));
    wzor_sesje.push('`');
    n += sub_all_funkcja(
        changed,
        &files,
        &wzor_sesje,
        true,
        "sesje: klikalne karty ostatnich sesji",
        |m| {
            let g1 = m.get(1).map(|x| x.as_str()).unwrap_or("");
            let g2 = m.get(2).map(|x| x.as_str()).unwrap_or("");
            let g3 = m.get(3).map(|x| x.as_str()).unwrap_or("");
            let g4 = m.get(4).map(|x| x.as_str()).unwrap_or("");
            let g5 = m.get(5).map(|x| x.as_str()).unwrap_or("");
            format!(
                "children:{g1}.status.recentSessions{g2}children:{g3}.map({g4}=>(0,{g5}.jsxs)(`div`,{{role:`button`,tabIndex:0,title:{g1}.sessions.resumeInChat,onClick:()=>location.assign(`/chat?resume=${{encodeURIComponent({g4}.id)}}`),onKeyDown:k=>{{k.key===`Enter`&&location.assign(`/chat?resume=${{encodeURIComponent({g4}.id)}}`)}},className:`cursor-pointer transition-colors hover:bg-muted/40 {SESSION_CARD}`"
            )
        },
    )?;
    let rx_overview = Wzor::nowy(r"label:([\w$]+)\.sessions\.overview", false)?;
    for f in &files {
        let tekst = czytaj_tekst(f)?;
        let Some(t) = rx_overview.pierwsza_grupa(&tekst, 1) else {
            continue;
        };
        for (en, key) in SESSION_LABELS {
            let wzor = format!("children:`{}`", regex::escape(en));
            let zamiana = format!("children:{t}.sessions.{key}??`{en}`");
            n += sub_all(
                changed,
                std::slice::from_ref(f),
                &wzor,
                &zamiana,
                &format!("sesje: „{en}”"),
                false,
            )?;
        }
        n += sub_all(
            changed,
            std::slice::from_ref(f),
            r"\?`Any chat source`:",
            &format!("?({t}.sessions.anyChatSource??`Any chat source`):"),
            "sesje: „Any chat source”",
            false,
        )?;
    }
    Ok(n)
}

fn bust_cache(changed: &HashSet<PathBuf>, assets_dir: &Path, index: &Path) -> Result<usize, Blad> {
    let files = lista_js(assets_dir)?;
    let mut zmienione: Vec<PathBuf> = changed
        .iter()
        .filter(|f| f.parent() == Some(assets_dir))
        .cloned()
        .collect();
    if zmienione.is_empty() {
        return Ok(0);
    }
    zmienione.sort();
    let mut hasher = Sha1::new();
    for f in &zmienione {
        let bajty = fs::read(f).map_err(|e| Blad::systemu(e, f))?;
        hasher.update(&bajty);
    }
    let pelny = hex(&hasher.finalize());
    let digest = &pelny[..6];
    let mut teksty: Vec<(PathBuf, String)> = Vec::with_capacity(files.len());
    for f in &files {
        teksty.push((f.clone(), czytaj_tekst(f)?));
    }
    let mut names: HashSet<String> = zmienione
        .iter()
        .filter_map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let mut roslo = true;
    while roslo {
        roslo = false;
        for (f, tekst) in &teksty {
            let nazwa = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if names.contains(&nazwa) {
                continue;
            }
            if names.iter().any(|n| tekst.contains(n.as_str())) {
                names.insert(nazwa);
                roslo = true;
            }
        }
    }
    let mut rename: HashMap<String, String> = HashMap::new();
    for nazwa in &names {
        let rdzen = match nazwa.strip_suffix(".js") {
            Some(r) => r.to_owned(),
            None => {
                let mut znaki: Vec<char> = nazwa.chars().collect();
                if znaki.len() >= 3 {
                    znaki.truncate(znaki.len() - 3);
                }
                znaki.into_iter().collect()
            }
        };
        rename.insert(nazwa.clone(), format!("{rdzen}-t{digest}.js"));
    }
    let mut lista_nazw: Vec<&String> = rename.keys().collect();
    lista_nazw.sort_by_key(|a| std::cmp::Reverse(a.chars().count()));
    let wzor_nazw = lista_nazw
        .iter()
        .map(|n| regex::escape(n.as_str()))
        .collect::<Vec<_>>()
        .join("|");
    let rx_nazw = Regex::new(&wzor_nazw).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("re.error: {e}")))?;
    let zamien_nazwy = |tekst: &str| -> String {
        rx_nazw
            .replace_all(tekst, |caps: &Captures| {
                let m = caps.get(0).map(|x| x.as_str()).unwrap_or("");
                rename.get(m).cloned().unwrap_or_default()
            })
            .into_owned()
    };
    for (f, tekst) in &teksty {
        let nowy = zamien_nazwy(tekst.as_str());
        let nazwa = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cel_nazwa = rename.get(&nazwa).map(|s| s.as_str()).unwrap_or(nazwa.as_str());
        let cel = zlacz(assets_dir, cel_nazwa);
        zapisz_tekst(&cel, &nowy)?;
        if cel.as_path() != f.as_path() {
            fs::remove_file(f).map_err(|e| Blad::systemu(e, f))?;
        }
    }
    let html = czytaj_tekst(index)?;
    let nowy_html = zamien_nazwy(html.as_str());
    zapisz_tekst(index, &nowy_html)?;
    pisz(
        &format!(
            "  ✓ nowe nazwy plików (bez starej wersji w cache przeglądarki): {}",
            rename.len()
        ),
        false,
    )?;
    Ok(rename.len())
}

/// `branding/patch_dashboard.py <brand> --web <dist> --natywnie` z c69cbc2b bez Pythona.
///
/// `dist` to kopia frontu dashboardu Hermesa (np. `<program>/web-dist/<skrót>.new`), `brand` katalog brandingu
/// (powloka.json, powloka.js, i18n/pl.json, favicon.ico, favicon.svg). `app` nie jest potrzebny w ścieżce
/// `--web`: pliki Pythona Hermesa i checkout zostają bez zmian.
pub fn patch(
    app: &std::path::Path,
    dist: &std::path::Path,
    brand: &std::path::Path,
) -> Result<(), jarvo_fundament::Blad> {
    let _ = app;
    let web = system::pathlib(dist.as_os_str());
    let brand = system::pathlib(brand.as_os_str());
    let index = zlacz(&web, "index.html");
    if !index.is_file() {
        let tekst = format!("Nie ma {} (zbuduj front dashboardu)", tekst_sciezki(&index));
        let _ = pisz(&tekst, true);
        return Err(Blad::komunikat(Rodzaj::Hermes, tekst));
    }
    if web.is_dir() {
        for nazwa in ["favicon.ico", "favicon.svg"] {
            let zrodlo = zlacz(&brand, nazwa);
            let cel = zlacz(&web, nazwa);
            kopiuj_plik(&zrodlo, &cel)?;
        }
    }
    let assets_dir = zlacz(&web, "assets");
    let assets = lista_js(&assets_dir)?;
    let mut changed: HashSet<PathBuf> = HashSet::new();
    pisz("Branding Jarvo w dashboardzie: (instalacja natywna)", false)?;
    let tytul = sub_all(
        &mut changed,
        std::slice::from_ref(&index),
        r"<title>[^<]*</title>",
        "<title>Jarvo</title>",
        "tytuł karty",
        false,
    )?;
    if tytul == 0 {
        let tekst = "Nie znaleziono <title> w index.html".to_owned();
        let _ = pisz(&tekst, true);
        return Err(Blad::komunikat(Rodzaj::Hermes, tekst));
    }
    sub_all(
        &mut changed,
        std::slice::from_ref(&index),
        r#"<link rel="icon"[^>]*>"#,
        r#"<link rel="icon" href="/favicon.ico" />"#,
        "favicon",
        false,
    )?;
    sub_all(
        &mut changed,
        &assets,
        r"children:\[`Hermes`,(\(0,[\w$]+\.jsx\)\(`br`,\{\}\)),`Agent`\]",
        r"children:[`Jarvo`]",
        "logo w menu",
        false,
    )?;
    patch_powloka(&mut changed, &assets, &index, &brand)?;
    sub_all(
        &mut changed,
        &assets,
        r"brand:`Hermes Agent`,brandShort:`HA`",
        r"brand:`Jarvo`,brandShort:`J`",
        "nazwa marki (i18n)",
        false,
    )?;
    sub_all(
        &mut changed,
        &assets,
        r"label:`Hermes Teal",
        r"label:`Jarvo Teal",
        "etykiety motywów",
        false,
    )?;
    sub_all(
        &mut changed,
        &assets,
        r"footer:\{org:`Nous Research`\}",
        r"footer:{org:`Jarvo · Hermes Agent`}",
        "stopka menu",
        false,
    )?;
    add_polish(&mut changed, &assets, &index, &zlacz(&brand, "i18n/pl.json"))?;
    patch_sessions(&mut changed, &assets)?;
    bust_cache(&changed, &assets_dir, &index)?;
    Ok(())
}
