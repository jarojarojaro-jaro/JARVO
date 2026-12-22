//! Natywne wejście `cad_model.py`: budowa modelu build123d i eksport STEP/STL/GLB/3MF.
//!
//! Cała logika raportu, nazw części, uwag, walidacji, eksportu i formatowania błędów jest tutaj.
//! Jedyne wywołanie biblioteki CAD jest w cienkim pliku `cad_model_biblioteka.py` obok oryginału:
//! uruchamia go ten moduł w venvie CAD (JARVO_CAD_PYTHON) i wymienia protokołem JSON Lines.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value, json};

use jarvo_rdzen::blad::Blad as BladR;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, wczytaj_json, zaokraglij};
use jarvo_rdzen::fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

use crate::cad::{BladSkryptu, cad_python};

static RE_CZESC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^A-Za-z0-9_-]+").expect("wzorzec nazwy części"));

#[derive(Debug)]
struct BladP {
    typ: String,
    tekst: String,
}

impl BladP {
    fn nowy(typ: &str, tekst: impl Into<String>) -> Self {
        BladP {
            typ: typ.to_owned(),
            tekst: tekst.into(),
        }
    }
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

fn zrealizuj(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| system::pathlib(p.as_os_str()))
}

fn sciezka_z(tekst: &str) -> PathBuf {
    system::pathlib(OsStr::new(tekst))
}

fn rozwiaz(p: &Path) -> PathBuf {
    zrealizuj(p)
}

fn f64_z(v: Option<&Value>) -> f64 {
    v.and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_i64().map(|i| i as f64))
            .or_else(|| x.as_u64().map(|u| u as f64))
    })
    .unwrap_or(0.0)
}

fn i64_z(v: Option<&Value>) -> i64 {
    v.and_then(|x| {
        x.as_i64()
            .or_else(|| x.as_u64().map(|u| u as i64))
            .or_else(|| x.as_f64().map(|f| f as i64))
    })
    .unwrap_or(0)
}

fn r_round(x: f64, n: usize) -> Value {
    Number::from_f64(zaokraglij(x, n))
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn lista_round(v: Option<&Value>, n: usize) -> Value {
    let lista: Vec<Value> = v
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|x| r_round(f64_z(Some(x)), n)).collect())
        .unwrap_or_default();
    Value::Array(lista)
}

fn nazwy_czesci(labels: &[String]) -> Vec<String> {
    let mut nazwy: Vec<String> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let zamienione = RE_CZESC.replace_all(label, "-");
            let przyciete = zamienione.trim_matches('-');
            let krotkie: String = przyciete.chars().take(40).collect();
            if krotkie.is_empty() {
                format!("czesc{}", i + 1)
            } else {
                krotkie
            }
        })
        .collect();
    let ma_duplikaty = {
        let unikalne: HashSet<&str> = nazwy.iter().map(String::as_str).collect();
        unikalne.len() < nazwy.len()
    };
    if ma_duplikaty {
        nazwy = nazwy
            .into_iter()
            .enumerate()
            .map(|(i, n)| format!("{n}-{}", i + 1))
            .collect();
    }
    nazwy
}

fn zbuduj_raport(
    model: &str,
    metryki: &Value,
    dzieci: &[Value],
    gestosc: &Value,
) -> Result<Map<String, Value>, BladP> {
    let gestosc_f = gestosc
        .as_f64()
        .or_else(|| gestosc.as_i64().map(|i| i as f64))
        .ok_or_else(|| BladP::nowy("TypeError", "can't multiply sequence by non-int of type 'float'"))?;
    let objetosc = f64_z(metryki.get("objetosc_mm3"));
    let bryly = i64_z(metryki.get("bryly"));
    let mut r = Map::new();
    r.insert("model".to_owned(), Value::String(model.to_owned()));
    r.insert("bledy".to_owned(), json!([]));
    r.insert("ostrzezenia".to_owned(), json!([]));
    r.insert("wymiary_mm".to_owned(), lista_round(metryki.get("wymiary_mm"), 2));
    r.insert("min_mm".to_owned(), lista_round(metryki.get("min_mm"), 2));
    r.insert("max_mm".to_owned(), lista_round(metryki.get("max_mm"), 2));
    r.insert("objetosc_mm3".to_owned(), r_round(objetosc, 1));
    r.insert("pole_mm2".to_owned(), r_round(f64_z(metryki.get("pole_mm2")), 1));
    r.insert("bryly".to_owned(), json!(bryly));
    r.insert("sciany".to_owned(), json!(i64_z(metryki.get("sciany"))));
    r.insert("krawedzie".to_owned(), json!(i64_z(metryki.get("krawedzie"))));
    r.insert(
        "poprawny".to_owned(),
        Value::Bool(metryki.get("poprawny").map(prawdziwa).unwrap_or(false)),
    );
    r.insert("masa_g".to_owned(), r_round(objetosc / 1000.0 * gestosc_f, 1));
    r.insert("gestosc_g_cm3".to_owned(), gestosc.clone());
    if bryly != 0 {
        if let Some(srodek) = metryki.get("srodek_masy_mm") {
            r.insert("srodek_masy_mm".to_owned(), lista_round(Some(srodek), 2));
        }
    }
    if dzieci.len() > 1 {
        let labels: Vec<String> = dzieci
            .iter()
            .map(|d| d.get("label").map(tekst_pythona).unwrap_or_default())
            .collect();
        let nazwy = nazwy_czesci(&labels);
        let null = Value::Null;
        let mut lista = Vec::new();
        for (d, nazwa) in dzieci.iter().zip(nazwy) {
            let met = d.get("metryki").unwrap_or(&null);
            let vol = f64_z(met.get("objetosc_mm3"));
            let mut czesc = Map::new();
            czesc.insert("nazwa".to_owned(), Value::String(nazwa));
            czesc.insert("wymiary_mm".to_owned(), lista_round(met.get("wymiary_mm"), 2));
            czesc.insert("objetosc_mm3".to_owned(), r_round(vol, 1));
            czesc.insert("masa_g".to_owned(), r_round(vol / 1000.0 * gestosc_f, 1));
            czesc.insert("bryly".to_owned(), json!(i64_z(met.get("bryly"))));
            czesc.insert(
                "poprawny".to_owned(),
                Value::Bool(met.get("poprawny").map(prawdziwa).unwrap_or(false)),
            );
            lista.push(Value::Object(czesc));
        }
        r.insert("czesci".to_owned(), Value::Array(lista));
    }
    Ok(r)
}

fn uwagi(r: &Map<String, Value>) -> Result<(Vec<String>, Vec<String>), BladP> {
    let mut bledy = Vec::new();
    let mut ostrzezenia = Vec::new();
    if !r.get("poprawny").map(prawdziwa).unwrap_or(false) {
        bledy.push(
            "kształt niepoprawny (BRepCheck): popraw model, zanim pójdzie do druku albo klienta".to_owned(),
        );
    }
    let bryly = i64_z(r.get("bryly"));
    if bryly == 0 {
        bledy.push(
            "brak bryły (same powierzchnie albo szkic): do druku i STL potrzebna bryła".to_owned(),
        );
    } else if f64_z(r.get("objetosc_mm3")) <= 0.0 {
        bledy.push("objętość ≤ 0: bryła odwrócona albo pusta".to_owned());
    }
    if bryly > 1 && !r.get("czesci").map(prawdziwa).unwrap_or(false) {
        ostrzezenia.push(format!(
            "{bryly} osobne bryły: przy jednej części to zwykle zapomniane połączenie (fuzja +)"
        ));
    }
    let wym = r
        .get("wymiary_mm")
        .and_then(Value::as_array)
        .ok_or_else(|| BladP::nowy("ValueError", "max() arg is an empty sequence"))?;
    if wym.is_empty() {
        return Err(BladP::nowy("ValueError", "max() arg is an empty sequence"));
    }
    let najw = wym.iter().map(|x| f64_z(Some(x))).fold(f64::NEG_INFINITY, f64::max);
    if bryly != 0 && najw < 0.5 {
        ostrzezenia.push(format!(
            "największy wymiar {} mm: czy model jest w milimetrach?",
            jarvo_rdzen::fundament::json::repr_float(najw)
        ));
    }
    if najw > 5000.0 {
        ostrzezenia.push(format!(
            "największy wymiar {} mm (> 5 m): czy model jest w milimetrach?",
            jarvo_rdzen::fundament::json::repr_float(najw)
        ));
    }
    Ok((bledy, ostrzezenia))
}

struct ZadaniaEksportu {
    wszystkie: Vec<Value>,
    glowne: Vec<(String, PathBuf)>,
    czesci: Vec<(String, PathBuf)>,
}

fn zadania_eksportu(
    z: &Value,
    out: &Path,
    dzieci: &[Value],
) -> Result<ZadaniaEksportu, BladP> {
    let formaty = z
        .get("formaty")
        .ok_or_else(|| BladP::nowy("KeyError", "'formaty'"))?;
    let formaty = formaty
        .as_array()
        .ok_or_else(|| BladP::nowy("TypeError", "formaty nie jest listą"))?;
    let nazwa_val = z
        .get("nazwa")
        .cloned()
        .ok_or_else(|| BladP::nowy("KeyError", "'nazwa'"))?;
    let nazwa = tekst_pythona(&nazwa_val);
    let dokl = z.get("dokladnosc").cloned().unwrap_or(json!(0.05));
    let kat = z.get("katowa").cloned().unwrap_or(json!(0.2));
    let mut wszystkie = Vec::new();
    let mut glowne: Vec<(String, PathBuf)> = Vec::new();
    for f_val in formaty {
        let f = tekst_pythona(f_val);
        let p = zlacz(out, &format!("{nazwa}.{f}"));
        let mut zad = Map::new();
        zad.insert("format".to_owned(), Value::String(f.clone()));
        zad.insert("path".to_owned(), Value::String(as_posix(&p)));
        zad.insert("part".to_owned(), Value::Null);
        zad.insert("tolerance".to_owned(), dokl.clone());
        zad.insert("angular".to_owned(), kat.clone());
        wszystkie.push(Value::Object(zad));
        glowne.push((f, p));
    }
    let ma_stl = glowne.iter().any(|(f, _)| f.as_str() == "stl");
    let mut czesci = Vec::new();
    if ma_stl && dzieci.len() > 1 {
        let labels: Vec<String> = dzieci
            .iter()
            .map(|d| d.get("label").map(tekst_pythona).unwrap_or_default())
            .collect();
        for (i, nazwa_czesci) in nazwy_czesci(&labels).into_iter().enumerate() {
            let p = zlacz(out, &format!("{nazwa}-{nazwa_czesci}.stl"));
            let mut zad = Map::new();
            zad.insert("format".to_owned(), Value::String("stl".to_owned()));
            zad.insert("path".to_owned(), Value::String(as_posix(&p)));
            zad.insert("part".to_owned(), json!(i));
            zad.insert("tolerance".to_owned(), dokl.clone());
            zad.insert("angular".to_owned(), kat.clone());
            wszystkie.push(Value::Object(zad));
            czesci.push((format!("stl:{nazwa_czesci}"), p));
        }
    }
    Ok(ZadaniaEksportu {
        wszystkie,
        glowne,
        czesci,
    })
}

fn pliki_po_eksporcie(
    glowne: &[(String, PathBuf)],
    czesci: &[(String, PathBuf)],
) -> Result<Map<String, Value>, BladP> {
    let mut pliki = Map::new();
    for (f, p) in glowne {
        let bajty = fs::metadata(p)
            .map_err(|e| BladP::nowy("OSError", e.to_string()))?
            .len();
        let mut wpis = Map::new();
        wpis.insert("plik".to_owned(), Value::String(as_posix(p)));
        wpis.insert("bajty".to_owned(), json!(bajty));
        pliki.insert(f.clone(), Value::Object(wpis));
    }
    let stl_bajty = pliki
        .get("stl")
        .and_then(|v| v.get("bajty"))
        .and_then(Value::as_i64);
    if let Some(bajty) = stl_bajty {
        let trojkaty = (bajty - 84).div_euclid(50).max(0);
        if let Some(Value::Object(wpis)) = pliki.get_mut("stl") {
            wpis.insert("trojkaty".to_owned(), json!(trojkaty));
        }
    }
    for (klucz, p) in czesci {
        let bajty = fs::metadata(p)
            .map_err(|e| BladP::nowy("OSError", e.to_string()))?
            .len();
        let mut wpis = Map::new();
        wpis.insert("plik".to_owned(), Value::String(as_posix(p)));
        wpis.insert("bajty".to_owned(), json!(bajty));
        pliki.insert(klucz.clone(), Value::Object(wpis));
    }
    Ok(pliki)
}

fn czas_s(shape: &Value, done: &Value) -> Value {
    let times = shape.get("times");
    let import = f64_z(times.and_then(|t| t.get("import")));
    let model = f64_z(times.and_then(|t| t.get("model")));
    let eksport = f64_z(done.get("export_time"));
    let mut m = Map::new();
    m.insert("import".to_owned(), r_round(import, 2));
    m.insert("model".to_owned(), r_round(model, 2));
    m.insert("eksport".to_owned(), r_round(eksport, 2));
    Value::Object(m)
}

fn katalog_bridge() -> Option<PathBuf> {
    let plik = "cad_model_biblioteka.py";
    let dodaj = |k: &Path| {
        k.join("shared")
            .join("skills")
            .join("warsztat-3d")
            .join("scripts")
    };
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(dodaj(&PathBuf::from(repo)));
    }
    if let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        let cur = wczytaj_json(&PathBuf::from(root).join("program").join("current.json"));
        if let Some(app) = cur.get("app").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            kandydaci.push(dodaj(&PathBuf::from(app)));
        }
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        kandydaci.push(
            PathBuf::from(home)
                .join("skills")
                .join("design")
                .join("warsztat-3d")
                .join("scripts"),
        );
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            kandydaci.push(dodaj(korzen));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            kandydaci.push(dodaj(korzen));
        }
    }
    for k in kandydaci {
        if k.join(plik).is_file() {
            return Some(zrealizuj(&k));
        }
    }
    None
}

fn losowy_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    if getrandom::getrandom(&mut b).is_err() {
        let pid = std::process::id();
        for (i, x) in b.iter_mut().enumerate() {
            *x = (pid >> ((i % 4) * 8)) as u8;
        }
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sciezka_polecenia() -> PathBuf {
    let katalog = std::env::temp_dir();
    for _ in 0..100 {
        let p = katalog.join(format!("jarvo-cad-komenda-{}-{}.json", std::process::id(), losowy_hex(8)));
        if !p.exists() {
            return p;
        }
    }
    katalog.join(format!("jarvo-cad-komenda-{}.json", std::process::id()))
}

struct Sprzatacz {
    sciezka: PathBuf,
}

impl Drop for Sprzatacz {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sciezka);
    }
}

fn zapisz_komende(sciezka: &Path, wartosc: &Value) -> Result<(), BladP> {
    let tmp = sciezka.with_extension("tmp");
    fs::write(&tmp, dumps(wartosc, false, false, None))
        .map_err(|e| BladP::nowy("OSError", e.to_string()))?;
    match przenosne::zamien(&tmp, sciezka) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(BladP::nowy("OSError", e.to_string()))
        }
    }
}

fn czytaj_stage(
    reader: &mut BufReader<ChildStdout>,
    stdout_capture: &mut String,
) -> Result<Option<Value>, BladP> {
    loop {
        let mut buf = Vec::new();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| BladP::nowy("OSError", e.to_string()))?;
        if n == 0 {
            return Ok(None);
        }
        let tekst = String::from_utf8_lossy(&buf).into_owned();
        let obciete = tekst.trim();
        if let Ok(v) = serde_json::from_str::<Value>(obciete) {
            if v.get("stage").and_then(Value::as_str).is_some() {
                return Ok(Some(v));
            }
        }
        stdout_capture.push_str(&tekst);
    }
}

fn do_stdout(msg: &Value, stdout_capture: &mut String) {
    if let Some(s) = msg.get("stdout").and_then(Value::as_str) {
        stdout_capture.push_str(s);
    }
}

fn blad_z_wiadomosci(msg: &Value) -> String {
    let tekst = msg.get("text").and_then(Value::as_str).unwrap_or("");
    if msg.get("network").and_then(Value::as_bool) == Some(true) {
        return tekst.to_owned();
    }
    let typ = msg.get("type").and_then(Value::as_str).unwrap_or("Exception");
    let linia = msg.get("line").filter(|v| !v.is_null());
    if let Some(linia) = linia {
        let kod = msg.get("code").and_then(Value::as_str).unwrap_or("");
        format!("{typ}: {tekst} (linia {}: {kod})", tekst_pythona(linia))
    } else {
        format!("{typ}: {tekst}")
    }
}

fn push_blad(raport: &mut Map<String, Value>, tekst: &str) {
    if let Some(Value::Array(lista)) = raport.get_mut("bledy") {
        lista.push(Value::String(tekst.to_owned()));
    } else {
        raport.insert("bledy".to_owned(), json!([tekst]));
    }
}

fn wypisz_wynik(stdout_capture: &str, raport: &Value) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(stdout_capture.as_bytes());
    let _ = out.write_all(dumps(raport, false, false, None).as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn wypisz_tylko_stdout(stdout_capture: &str) {
    if stdout_capture.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(stdout_capture.as_bytes());
    let _ = out.flush();
}

fn uruchom_zadanie(argv: &[String]) -> Result<i32, BladP> {
    let plik = argv
        .first()
        .ok_or_else(|| BladP::nowy("IndexError", "list index out of range"))?;
    let tekst = fs::read_to_string(plik).map_err(|e| {
        let blad = BladR::systemu(e, &sciezka_z(plik));
        BladP::nowy(&nazwa_wyjatku_rdzenia(&blad), blad.to_string())
    })?;
    let z = serde_json::from_str::<Value>(&tekst)
        .map_err(|e| BladP::nowy("JSONDecodeError", e.to_string()))?;
    let model_str = z
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| BladP::nowy("KeyError", "'model'"))?;
    let out_str = z
        .get("out")
        .and_then(Value::as_str)
        .ok_or_else(|| BladP::nowy("KeyError", "'out'"))?;
    let model = rozwiaz(&sciezka_z(model_str));
    let out = rozwiaz(&sciezka_z(out_str));
    fs::create_dir_all(&out).map_err(|e| BladP::nowy("OSError", e.to_string()))?;
    let py = match cad_python(false) {
        Ok(p) => p,
        Err(BladSkryptu::Blad(m)) => return Err(BladP::nowy("Blad", m)),
        Err(BladSkryptu::Inny { typ, tekst }) => return Err(BladP::nowy(&typ, tekst)),
    };
    let bridge = katalog_bridge().ok_or_else(|| {
        BladP::nowy(
            "FileNotFoundError",
            "[Errno 2] No such file or directory: 'cad_model_biblioteka.py'",
        )
    })?;
    let sciezka_komendy = sciezka_polecenia();
    let _sprzatacz = Sprzatacz {
        sciezka: sciezka_komendy.clone(),
    };
    let mut cmd = Command::new(&py);
    cmd.arg("-I");
    #[cfg(windows)]
    {
        cmd.arg("-X").arg("utf8");
    }
    cmd.arg(&bridge).arg(&model).arg(&sciezka_komendy);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::inherit());
    cmd.stdin(Stdio::inherit());
    let mut child = cmd.spawn().map_err(|e| BladP::nowy("OSError", e.to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| BladP::nowy("OSError", "brak potoku stdout"))?;
    let mut reader = BufReader::new(stdout);
    let mut stdout_capture = String::new();
    let pierwszy = czytaj_stage(&mut reader, &mut stdout_capture)?;
    let pierwszy = match pierwszy {
        Some(v) => v,
        None => {
            let kod = child.wait().map_err(|e| BladP::nowy("OSError", e.to_string()))?;
            wypisz_tylko_stdout(&stdout_capture);
            return Ok(kod.code().unwrap_or(1));
        }
    };
    do_stdout(&pierwszy, &mut stdout_capture);
    let stage = pierwszy.get("stage").and_then(Value::as_str).unwrap_or("");
    if stage != "shape" {
        let blad = blad_z_wiadomosci(&pierwszy);
        let mut raport = Map::new();
        raport.insert("model".to_owned(), Value::String(as_posix(&model)));
        raport.insert("bledy".to_owned(), json!([blad]));
        raport.insert("ostrzezenia".to_owned(), json!([]));
        let _ = child.wait();
        wypisz_wynik(&stdout_capture, &Value::Object(raport));
        return Ok(1);
    }
    let metryki = pierwszy.get("metrics").cloned().unwrap_or(Value::Null);
    let dzieci = pierwszy
        .get("parts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gestosc = z.get("gestosc").cloned().unwrap_or(json!(1.24));
    let mut raport = match zbuduj_raport(&as_posix(&model), &metryki, &dzieci, &gestosc) {
        Ok(r) => r,
        Err(e) => {
            let _ = zapisz_komende(&sciezka_komendy, &json!({"stop": true}));
            if let Ok(Some(odp)) = czytaj_stage(&mut reader, &mut stdout_capture) {
                do_stdout(&odp, &mut stdout_capture);
            }
            let _ = child.wait();
            let mut r = Map::new();
            r.insert("model".to_owned(), Value::String(as_posix(&model)));
            r.insert("bledy".to_owned(), json!([format!("{}: {}", e.typ, e.tekst)]));
            r.insert("ostrzezenia".to_owned(), json!([]));
            wypisz_wynik(&stdout_capture, &Value::Object(r));
            return Ok(1);
        }
    };
    let mut czas_ok = true;
    let (bledy, ostrzezenia) = match uwagi(&raport) {
        Ok(w) => w,
        Err(e) => {
            czas_ok = false;
            (vec![format!("{}: {}", e.typ, e.tekst)], Vec::new())
        }
    };
    raport.insert(
        "bledy".to_owned(),
        Value::Array(bledy.iter().cloned().map(Value::String).collect()),
    );
    raport.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrzezenia.iter().cloned().map(Value::String).collect()),
    );
    let mimo_bledow = z.get("mimo_bledow").cloned().unwrap_or(Value::Null);
    let eksportuj = czas_ok && (bledy.is_empty() || prawdziwa(&mimo_bledow));
    if eksportuj {
        match zadania_eksportu(&z, &out, &dzieci) {
            Ok(zadania) => {
                let ZadaniaEksportu {
                    wszystkie,
                    glowne,
                    czesci,
                } = zadania;
                let komenda = json!({"export": wszystkie});
                zapisz_komende(&sciezka_komendy, &komenda)?;
                let odp = czytaj_stage(&mut reader, &mut stdout_capture)?;
                let odp = match odp {
                    Some(v) => v,
                    None => {
                        let _ = child.wait();
                        wypisz_wynik(&stdout_capture, &Value::Object(raport));
                        return Ok(1);
                    }
                };
                do_stdout(&odp, &mut stdout_capture);
                let stage_odp = odp.get("stage").and_then(Value::as_str).unwrap_or("");
                if stage_odp == "done" {
                    match pliki_po_eksporcie(&glowne, &czesci) {
                        Ok(pliki) => {
                            raport.insert("pliki".to_owned(), Value::Object(pliki));
                            raport.insert("czas_s".to_owned(), czas_s(&pierwszy, &odp));
                            let _ = child.wait();
                            wypisz_wynik(&stdout_capture, &Value::Object(raport));
                            return Ok(if bledy.is_empty() { 0 } else { 1 });
                        }
                        Err(e) => {
                            push_blad(&mut raport, &format!("{}: {}", e.typ, e.tekst));
                            let _ = child.wait();
                            wypisz_wynik(&stdout_capture, &Value::Object(raport));
                            return Ok(1);
                        }
                    }
                }
                push_blad(&mut raport, &blad_z_wiadomosci(&odp));
                let _ = child.wait();
                wypisz_wynik(&stdout_capture, &Value::Object(raport));
                return Ok(1);
            }
            Err(e) => {
                push_blad(&mut raport, &format!("{}: {}", e.typ, e.tekst));
                let _ = zapisz_komende(&sciezka_komendy, &json!({"stop": true}));
                if let Ok(Some(odp)) = czytaj_stage(&mut reader, &mut stdout_capture) {
                    do_stdout(&odp, &mut stdout_capture);
                }
                let _ = child.wait();
                wypisz_wynik(&stdout_capture, &Value::Object(raport));
                return Ok(1);
            }
        }
    }
    zapisz_komende(&sciezka_komendy, &json!({"stop": true}))?;
    let odp = czytaj_stage(&mut reader, &mut stdout_capture)?;
    let mut koniec_ok = false;
    if let Some(odp) = odp {
        do_stdout(&odp, &mut stdout_capture);
        let stage_odp = odp.get("stage").and_then(Value::as_str).unwrap_or("");
        if stage_odp == "done" {
            koniec_ok = true;
            if czas_ok {
                raport.insert("czas_s".to_owned(), czas_s(&pierwszy, &odp));
            }
        } else {
            push_blad(&mut raport, &blad_z_wiadomosci(&odp));
        }
    }
    let _ = child.wait();
    let _ = koniec_ok;
    let kod = if raport.get("bledy").map(prawdziwa).unwrap_or(false) { 1 } else { 0 };
    wypisz_wynik(&stdout_capture, &Value::Object(raport));
    Ok(kod)
}

/// Uruchamia `cad_model.py` z argumentami bez nazwy programu (argv[0] to plik zadania JSON).
pub fn uruchom(argv: &[String]) -> i32 {
    match uruchom_zadanie(argv) {
        Ok(kod) => kod,
        Err(blad) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "Traceback (most recent call last):");
            let _ = writeln!(err, "  {}: {}", blad.typ, blad.tekst);
            let _ = err.flush();
            1
        }
    }
}
