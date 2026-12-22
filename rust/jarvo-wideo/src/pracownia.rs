//! `jarvo skrypt pracownia`: pracownia malarza (silnikjava, MIT) — strona z obraz.json, stopklatki, film z projektu edytora.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use base64::Engine as _;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, py_g, zaokraglij};
use crate::narzedzia as nz;
use crate::przegladarka::{OpcjeStrony, Przegladarka};

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/pracownia.json")).expect("schemat pracownia.json"));

const SR_SZELESTU: u32 = 44100;
const HZ_RUCHU: i64 = 240;

const STRONA: &str = r#"<!doctype html>
<html lang="pl"><head><meta charset="utf-8"><title>Pracownia</title>
<!-- jarvo skrypt pracownia: film z pracowni malarza silnikjava (MIT) w kontrakcie jarvo (jarvo skrypt html_wideo --preset jarvo) -->
<style>html,body{margin:0;background:#0d0b0a;overflow:hidden}canvas{display:block}</style></head>
<body><canvas id="kadr"></canvas>
<script>
// ustawienia filmu (pracownia czyta je z adresu strony); przy renderze (?render=1) bez pętli podglądu
{ const q = new URLSearchParams(location.search), u = __USTAWIENIA__;
  for (const [k, v] of Object.entries(u)) if (!q.has(k)) q.set(k, v);
  if (q.has('render')) q.set('film', '1');
  history.replaceState(null, '', location.pathname + '?' + q); }
</script>
<script type="module" src="/_lib/malarz/pracownia/pracownia.js"></script>
<script type="module">
const p = await window.__malarz.gotowy;
Object.assign(window, { __W: p.canvas.width, __H: p.canvas.height, __DUR: p.czas });
window.__seek = (t) => { p.klatka(t); };
await document.fonts.ready;
p.klatka(0);
window.__ready = true;
</script></body></html>
"#;

const SZELEST_JS: &str = r#"async (hz) => {
  const { szelest } = await import('/_lib/malarz/lib/dzwiek.js');
  const s = szelest(window.__malarz.ruch(hz), hz);
  const b = new Uint8Array(s.length * 2), v = new DataView(b.buffer);
  for (let i = 0; i < s.length; i++) v.setInt16(i * 2, Math.round(Math.max(-1, Math.min(1, s[i])) * 32767), true);
  let bin = '';
  for (let i = 0; i < b.length; i += 0x8000) bin += String.fromCharCode.apply(null, b.subarray(i, i + 0x8000));
  return btoa(bin);
}"#;

fn strona(czas: f64, koniec: f64, uklad: Option<&str>, plik: &str) -> String {
    let mut u = Map::new();
    u.insert("obraz".to_owned(), Value::String(plik.to_owned()));
    u.insert("czas".to_owned(), Value::String(py_g(czas)));
    u.insert("koniec".to_owned(), Value::String(py_g(koniec)));
    u.insert("jakosc".to_owned(), Value::String("2".to_owned()));
    if let Some(uk) = uklad.filter(|s| !s.is_empty()) {
        u.insert("uklad".to_owned(), Value::String(uk.to_owned()));
    }
    STRONA.replace("__USTAWIENIA__", &fjson::dumps(&Value::Object(u), true, false, None))
}

fn zapisz_szelest(probki_b64: &str, plik: &Path) -> Result<PathBuf, BladSkryptu> {
    let dane = base64::engine::general_purpose::STANDARD
        .decode(probki_b64.trim())
        .map_err(|e| traceback("binascii.Error", e.to_string()))?;
    let mut out = Vec::with_capacity(44 + dane.len());
    let rozmiar = 36u32 + dane.len() as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&rozmiar.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SR_SZELESTU.to_le_bytes());
    out.extend_from_slice(&(SR_SZELESTU * 2).to_le_bytes());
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

struct Argumenty {
    obraz: String,
    czas: f64,
    koniec: f64,
    uklad: Option<String>,
    czasy: Option<String>,
    arkusz: Option<String>,
    o: Option<String>,
    fps: i64,
    dzwiek: bool,
}

fn z_pola(pola: &Map<String, Value>) -> Argumenty {
    let liczba = |klucz: &str, dom: f64| match pola.get(klucz) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(dom),
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(dom),
        _ => dom,
    };
    Argumenty {
        obraz: pola.get("obraz").and_then(Value::as_str).unwrap_or("").to_owned(),
        czas: liczba("czas", 30.0),
        koniec: liczba("koniec", 3.5),
        uklad: pola.get("uklad").and_then(Value::as_str).map(str::to_owned),
        czasy: pola.get("czasy").and_then(Value::as_str).map(str::to_owned),
        arkusz: pola.get("arkusz").and_then(Value::as_str).map(str::to_owned),
        o: pola.get("o").and_then(Value::as_str).map(str::to_owned),
        fps: pola.get("fps").and_then(Value::as_i64).unwrap_or(30),
        dzwiek: pola.get("dzwiek").and_then(Value::as_bool).unwrap_or(false),
    }
}

fn przygotuj(obraz: &Path, a: &Argumenty) -> Result<PathBuf, BladSkryptu> {
    if !nz::silnikjava_gotowe()? {
        return Err(BladSkryptu::SystemExit(
            "✗ brak silnikjava: jarvo skrypt narzedzia instaluj silnikjava".to_owned(),
        ));
    }
    if !obraz.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ brak {} (najpierw maluj.mjs malarza)",
            obraz.display()
        )));
    }
    let html = obraz
        .parent()
        .map(|p| p.join("pracownia.html"))
        .unwrap_or_else(|| PathBuf::from("pracownia.html"));
    let plik = obraz
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    fs::write(&html, strona(a.czas, a.koniec, a.uklad.as_deref(), &plik))
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, &html)))?;
    Ok(html)
}

fn html_wideo(argv: &[String]) -> Result<String, BladSkryptu> {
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
            "✗ jarvo skrypt html_wideo {}: kod {kod}",
            argv.first().map(String::as_str).unwrap_or("")
        )));
    }
    Ok(stdout.trim().to_owned())
}

fn w_stronie(html: &Path, js: &str, arg: Value) -> Result<Value, BladSkryptu> {
    let rodzic = edytor::resolve_sciezki(html.parent().unwrap_or_else(|| Path::new(".")));
    let serwer = crate::html_wideo::serve(rodzic, true, Vec::new())?;
    let mut page = Przegladarka::start()?;
    page.nowa_strona(&OpcjeStrony {
        szer: 1080,
        wys: 1920,
        skala: 1.0,
        timeout_ms: crate::html_wideo::TIMEOUT_MS,
    })?;
    let nazwa = html
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let url = format!("http://127.0.0.1:{}/{nazwa}?render=1", serwer.port());
    if let Some(msg) = page.goto(&url, "load", None)? {
        return Err(traceback("playwright._impl._errors.Error", msg));
    }
    crate::html_wideo::czekaj_gotowe(&mut page, "window.__ready === true", None)?;
    let wynik = page.evaluate(js, arg)?;
    page.zamknij();
    Ok(wynik)
}

fn czas_filmu(html: &Path) -> Result<f64, BladSkryptu> {
    let v = w_stronie(html, "() => window.__DUR", Value::Null)?;
    Ok(v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)).unwrap_or(0.0))
}

fn cmd_klatki(a: &Argumenty) -> Result<i32, BladSkryptu> {
    nz::wymagaj_playwright("", "JARVO_PRACOWNIA_REEXEC", "brak Playwrighta", "")?;
    let html = przygotuj(Path::new(&a.obraz), a)?;
    let czasy = match &a.czasy {
        Some(c) if !c.is_empty() => c.clone(),
        _ => {
            let dl = czas_filmu(&html)?;
            [0.03, 0.12, 0.3, 0.55, 0.8, 0.99]
                .iter()
                .map(|f| format!("{:.2}", dl * *f))
                .collect::<Vec<_>>()
                .join(",")
        }
    };
    let out = html.parent().unwrap_or_else(|| Path::new(".")).join("klatki");
    let argv: Vec<String> = vec![
        "klatki".to_owned(),
        html.to_string_lossy().into_owned(),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--czasy".to_owned(),
        czasy,
        "--out".to_owned(),
        out.to_string_lossy().into_owned(),
        "--arkusz".to_owned(),
        a.arkusz.clone().unwrap_or_default(),
    ];
    println!("{}", html_wideo(&argv)?);
    Ok(0)
}

fn cmd_film(a: &Argumenty, z_kodu: &[String]) -> Result<i32, BladSkryptu> {
    nz::wymagaj_playwright("", "JARVO_PRACOWNIA_REEXEC", "brak Playwrighta", "")?;
    let html = przygotuj(Path::new(&a.obraz), a)?;
    let dl = czas_filmu(&html)?;
    let obraz_mp4 = html.parent().unwrap_or_else(|| Path::new(".")).join("pracownia.mp4");
    eprintln!("▶ pracownia: {:.1} s", dl);
    let mut argv: Vec<String> = vec![
        "wideo".to_owned(),
        html.to_string_lossy().into_owned(),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--dlugosc".to_owned(),
        format!("{:.3}", dl),
        "--fps".to_owned(),
        a.fps.to_string(),
        "-o".to_owned(),
        obraz_mp4.to_string_lossy().into_owned(),
    ];
    if let Some(ark) = a.arkusz.as_ref().filter(|s| !s.is_empty()) {
        argv.push("--arkusz".to_owned());
        argv.push(ark.clone());
    }
    html_wideo(&argv)?;
    let o = a.o.clone().unwrap_or_default();
    let mut cmd: Vec<String> = vec![
        "z-kodu".to_owned(),
        o.clone(),
        "--obraz".to_owned(),
        obraz_mp4.to_string_lossy().into_owned(),
    ];
    if a.dzwiek {
        let probki = w_stronie(&html, SZELEST_JS, Value::Number(Number::from(HZ_RUCHU)))?;
        let b64 = probki.as_str().unwrap_or("").to_owned();
        let szelest = html.parent().unwrap_or_else(|| Path::new(".")).join("szelest.wav");
        let szelest = zapisz_szelest(&b64, &szelest)?;
        cmd.push("--efekty".to_owned());
        cmd.push(szelest.to_string_lossy().into_owned());
    }
    cmd.extend(z_kodu.iter().cloned());
    cmd.push("--render".to_owned());
    let projekt_py = crate::util::here().join("projekt.py");
    let mut pokaz = vec![projekt_py.to_string_lossy().replace('\\', "/")];
    pokaz.extend(cmd.iter().cloned());
    eprintln!("▶ projekt edytora: {}", pokaz.join(" "));
    if crate::projekt::uruchom(&cmd) != 0 {
        return Ok(1);
    }
    let mut odp = Map::new();
    odp.insert("film".to_owned(), Value::String(o.clone()));
    odp.insert(
        "projekt".to_owned(),
        Value::String(zmien_rozszerzenie(&o, ".edycja.json")),
    );
    odp.insert(
        "obraz".to_owned(),
        Value::String(obraz_mp4.to_string_lossy().replace('\\', "/")),
    );
    odp.insert(
        "dlugosc_s".to_owned(),
        Value::Number(Number::from_f64(zaokraglij(dl, 2)).unwrap_or_else(|| Number::from(0i64))),
    );
    odp.insert("szelest".to_owned(), Value::Bool(a.dzwiek));
    if let Some(ark) = a.arkusz.as_ref().filter(|s| !s.is_empty()) {
        odp.insert("arkusz".to_owned(), Value::String(ark.clone()));
    }
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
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
            "opcje po `--` tylko przy `film` (idą do jarvo skrypt projekt z-kodu)".to_owned(),
        ));
    }
    let a = z_pola(&pola);
    if cmd == "film" {
        cmd_film(&a, &z_kodu)
    } else {
        cmd_klatki(&a)
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
