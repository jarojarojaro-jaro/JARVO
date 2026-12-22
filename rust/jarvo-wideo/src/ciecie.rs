//! `ciecie.py`: cięcie nagrania mowy jako lista decyzji (edl.json) — cisza, duble, wtrącenia, edycja przez tekst,
//! złożenie, projekt edytora i kontrola. Bez Pythona i PyO3.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Instant;

use indexmap::IndexMap;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane, ZasadyNapisy};
use crate::klipy;
use crate::projekt;
use crate::util;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/ciecie.json")).expect("schemat ciecie.json"));

const FADE: f64 = 0.03;
const DRYF_SR: i64 = 8000;
const DRYF_OKNO: f64 = 1.0;
const DRYF_ZAKRES: f64 = 0.2;
const SR: i64 = 48000;
const TRZASK: f64 = 3.0;
const KLATKA_W: i64 = 160;

fn ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

fn probe(path: &Path) -> Result<Value, BladSkryptu> {
    wl::probe(path).map_err(ff)
}

fn duration(path: &Path) -> Result<f64, BladSkryptu> {
    wl::duration(path).map_err(ff)
}

fn sdr(path: &Path) -> Result<String, BladSkryptu> {
    wl::sdr(path).map_err(ff)
}

fn run<S: AsRef<str>>(cmd: &[S], cwd: Option<&Path>, quiet: bool) -> Result<wl::Wynik, BladSkryptu> {
    wl::run(cmd, cwd, quiet).map_err(ff)
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn json_float(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn as_posix(p: &Path) -> String {
    edytor::as_posix(p)
}

fn typ_dane(v: &Dane) -> &'static str {
    match v {
        Dane::Null => "NoneType",
        Dane::Bool(_) => "bool",
        Dane::Int(_) => "int",
        Dane::Float(_) => "float",
        Dane::Str(_) => "str",
        Dane::Path(_) => "PosixPath",
        Dane::List(_) => "list",
        Dane::Tuple(_) => "tuple",
        Dane::Dict(_) => "dict",
    }
}

fn pole<'a>(d: &'a Dane, klucz: &str) -> Result<&'a Dane, BladSkryptu> {
    match d {
        Dane::Dict(m) => m
            .get(klucz)
            .ok_or_else(|| traceback("KeyError", format!("'{klucz}'"))),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_dane(inne)),
        )),
    }
}

fn lista_pole(d: &Dane, klucz: &str) -> Result<Vec<Dane>, BladSkryptu> {
    match pole(d, klucz)? {
        Dane::List(v) | Dane::Tuple(v) => Ok(v.clone()),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_dane(inne)),
        )),
    }
}

fn wartosc_f64(v: &Dane) -> Result<f64, BladSkryptu> {
    edytor::float_z_dane(v).map_err(BladSkryptu::from)
}

fn wartosc_i64(v: &Dane) -> Result<i64, BladSkryptu> {
    edytor::int_z_dane(v).map_err(BladSkryptu::from)
}

fn f64_pole(d: &Dane, klucz: &str) -> Result<f64, BladSkryptu> {
    wartosc_f64(pole(d, klucz)?)
}

fn tekst_pole(d: &Dane, klucz: &str) -> Result<String, BladSkryptu> {
    Ok(pole(d, klucz)?.tekst())
}

fn aktywna(d: &Dane) -> bool {
    d.get("aktywna").is_none_or(Dane::prawda)
}

fn element<'a>(l: &'a [Dane], i: usize) -> Result<&'a Dane, BladSkryptu> {
    l.get(i)
        .ok_or_else(|| traceback("IndexError", "list index out of range"))
}

fn slowo_f64(w: &Dane, idx: usize) -> Result<f64, BladSkryptu> {
    let l = w.as_lista().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_dane(w)),
        )
    })?;
    wartosc_f64(element(l, idx)?)
}

fn slowo_dane(w: &Dane, idx: usize) -> Result<Dane, BladSkryptu> {
    let l = w.as_lista().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_dane(w)),
        )
    })?;
    Ok(element(l, idx)?.clone())
}

fn slowo_tekst(w: &Dane) -> Result<String, BladSkryptu> {
    Ok(slowo_dane(w, 2)?.tekst())
}

fn para_i64(v: &Dane) -> Result<(i64, i64), BladSkryptu> {
    let l = v.as_lista().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("cannot unpack non-iterable {} object", typ_dane(v)),
        )
    })?;
    if l.len() < 2 {
        return Err(traceback(
            "ValueError",
            format!("not enough values to unpack (expected 2, got {})", l.len()),
        ));
    }
    if l.len() > 2 {
        return Err(traceback(
            "ValueError",
            "too many values to unpack (expected 2)",
        ));
    }
    Ok((wartosc_i64(&l[0])?, wartosc_i64(&l[1])?))
}

fn int_py(s: &str) -> Result<i64, BladSkryptu> {
    fjson::parsuj::<i64>(s).ok_or_else(|| {
        traceback(
            "ValueError",
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(s)
            ),
        )
    })
}

fn float_value(v: &Value) -> Result<f64, BladSkryptu> {
    fjson::float_json(v).map_err(BladSkryptu::from)
}

fn tekst_wymagany(pola: &Map<String, Value>, klucz: &str) -> Result<String, BladSkryptu> {
    pola.get(klucz)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
}

fn tekst_opt(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(fjson::prawdziwa)
}

fn flaga_podana(argv: &[String], nazwa: &str) -> bool {
    for a in argv {
        let a = a.as_str();
        if a == "--" {
            break;
        }
        if a == nazwa || a.starts_with(&format!("{nazwa}=")) {
            return true;
        }
        if a.starts_with("--") {
            let klucz = a.split('=').next().unwrap_or(a);
            if klucz_prefix(klucz, nazwa) {
                return true;
            }
        }
    }
    false
}

fn klucz_prefix(klucz: &str, nazwa: &str) -> bool {
    klucz.len() >= 3 && nazwa.starts_with(klucz)
}

fn utworz_rodzica(path: &Path) -> Result<(), BladSkryptu> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    Ok(())
}

fn zapisz_tekst_jak_write_text(path: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let tresc = if cfg!(windows) {
        std::borrow::Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(tekst)
    };
    fs::write(path, tresc.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))
}

fn mmss(t: f64) -> String {
    let min = (t / 60.0).floor() as i64;
    let sek = t.rem_euclid(60.0);
    format!("{}:{:05.2}", min, sek)
}

fn wypisz(d: &Dane, t0: Instant) {
    let mut v = edytor::json_z_dane(d);
    if let Value::Object(m) = &mut v {
        m.insert(
            "czas_s".to_owned(),
            json_float(edytor::zaokraglij(t0.elapsed().as_secs_f64(), 2)),
        );
    }
    println!("{}", fjson::dumps(&v, false, false, None));
}

// ------------------------------------------------------------------ słowa i cisza

pub(crate) fn wczytaj_slowa(plik: &Path) -> Result<Vec<Dane>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let d = parsuj_json(&tekst)?;
    let words_val: Option<&Value> = match &d {
        Value::Object(m) => m.get("words"),
        _ => Some(&d),
    };
    let elems: Vec<Value> = match words_val {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.keys().map(|k| Value::String(k.clone())).collect(),
        Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Some(x) if !fjson::prawdziwa(x) => Vec::new(),
        Some(x) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(x)),
            ));
        }
    };
    let mut out = Vec::new();
    for w in elems {
        if let Value::Object(m) = &w {
            let start_v = m
                .get("start")
                .ok_or_else(|| traceback("KeyError", "'start'"))?;
            let end_v = m.get("end").ok_or_else(|| traceback("KeyError", "'end'"))?;
            let text_v = m
                .get("text")
                .ok_or_else(|| traceback("KeyError", "'text'"))?;
            let start = float_value(start_v)?;
            let end = float_value(end_v)?;
            let text = if let Value::String(s) = text_v {
                s.clone()
            } else {
                fjson::tekst_pythona(text_v)
            };
            out.push(Dane::List(vec![
                Dane::Float(start),
                Dane::Float(end),
                Dane::Str(text),
            ]));
            continue;
        }
        let seq: Vec<Value> = match &w {
            Value::Array(a) => a.clone(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            inne => {
                return Err(traceback(
                    "TypeError",
                    format!("object of type '{}' has no len()", fjson::typ_pythona(inne)),
                ));
            }
        };
        if seq.len() >= 3 {
            let start = float_value(&seq[0])?;
            let end = float_value(&seq[1])?;
            let text = if let Value::String(s) = &seq[2] {
                s.clone()
            } else {
                fjson::tekst_pythona(&seq[2])
            };
            out.push(Dane::List(vec![
                Dane::Float(start),
                Dane::Float(end),
                Dane::Str(text),
            ]));
        }
    }
    Ok(out)
}

pub(crate) fn cisze(src: &Path) -> Result<Vec<Dane>, BladSkryptu> {
    let cmd = edytor::cisze_cmd(src, "ffmpeg");
    let out = run(&cmd, None, false)?;
    let dur = duration(src)?;
    let sil = edytor::parse_silences(&out.stderr, Some(dur));
    Ok(sil
        .into_iter()
        .map(|v| Dane::List(v.into_iter().map(Dane::Float).collect()))
        .collect())
}

pub(crate) fn mowa_nagrania(src: &Path, od_nowa: bool) -> Result<Value, BladSkryptu> {
    let d = klipy::analiza_mowy(src, od_nowa)?;
    let v = match d.get("v").filter(|x| fjson::prawdziwa(x)) {
        Some(x) => edytor::int_z_dane(&edytor::dane_z_json(x)).map_err(BladSkryptu::from)?,
        None => 1,
    };
    if v < 2 {
        let c = cisze(src)?;
        let d_dane = edytor::dane_z_json(&d);
        let nowe = edytor::mowa_v2(&d_dane, &c);
        let nowe_v = edytor::json_z_dane(&nowe);
        let tekst = fjson::dumps(&nowe_v, false, false, None);
        let sp = edytor::speech_path(src);
        zapisz_tekst_jak_write_text(&sp, &tekst)?;
        return Ok(nowe_v);
    }
    Ok(d)
}

// ------------------------------------------------------------------ edl.json

fn segs_dane(segs: &[Vec<f64>]) -> Dane {
    Dane::List(
        segs.iter()
            .map(|s| {
                Dane::List(
                    s.iter()
                        .map(|x| Dane::Float(*x))
                        .collect(),
                )
            })
            .collect(),
    )
}

fn segs_z_dane(v: &Dane) -> Result<Vec<Vec<f64>>, BladSkryptu> {
    let l = v.as_lista().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_dane(v)),
        )
    })?;
    let mut out = Vec::with_capacity(l.len());
    for s in l {
        let para = s.as_lista().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("cannot unpack non-iterable {} object", typ_dane(s)),
            )
        })?;
        if para.len() < 2 {
            return Err(traceback(
                "ValueError",
                format!("not enough values to unpack (expected 2, got {})", para.len()),
            ));
        }
        if para.len() > 2 {
            return Err(traceback(
                "ValueError",
                "too many values to unpack (expected 2)",
            ));
        }
        out.push(vec![wartosc_f64(&para[0])?, wartosc_f64(&para[1])?]);
    }
    Ok(out)
}

fn raw_seg_value(segs_d: &Dane, idx: usize, pos: usize, fallback: f64) -> Dane {
    segs_d
        .as_lista()
        .and_then(|l| l.get(idx))
        .and_then(|s| s.as_lista())
        .and_then(|s| s.get(pos))
        .cloned()
        .unwrap_or(Dane::Float(fallback))
}

pub(crate) fn usuniete(edl: &Dane) -> Result<HashSet<usize>, BladSkryptu> {
    let slowa = lista_pole(edl, "slowa")?;
    let segs = match edl.get("segmenty").filter(|v| v.prawda()) {
        Some(v) => segs_z_dane(v)?,
        None => {
            let dur = f64_pole(edl, "dlugosc")?;
            let decyzje = lista_pole(edl, "decyzje")?;
            edytor::segmenty_ciec(dur, &slowa, &decyzje)
        }
    };
    let mut out = HashSet::new();
    for (i, w) in slowa.iter().enumerate() {
        let s = slowo_f64(w, 0)?;
        let e = slowo_f64(w, 1)?;
        let sr = (s + e) / 2.0;
        let zostaje = segs.iter().any(|seg| {
            let a = seg.first().copied().unwrap_or(0.0);
            let b = seg.get(1).copied().unwrap_or(0.0);
            a <= sr && sr < b
        });
        if !zostaje {
            out.insert(i);
        }
    }
    Ok(out)
}

pub(crate) fn slowa_wyjscia(words: &[Dane], segs: &[Vec<f64>]) -> Result<Vec<Dane>, BladSkryptu> {
    let mut out = Vec::new();
    let mut t = 0.0f64;
    for seg in segs {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        for w in words {
            let s = slowo_f64(w, 0)?;
            let e = slowo_f64(w, 1)?;
            let tekst = slowo_dane(w, 2)?;
            if a <= (s + e) / 2.0 && (s + e) / 2.0 < b {
                out.push(Dane::List(vec![
                    Dane::Float(edytor::zaokraglij(t + f64::max(s, a) - a, 3)),
                    Dane::Float(edytor::zaokraglij(t + f64::min(e, b) - a, 3)),
                    tekst,
                ]));
            }
        }
        t += b - a;
    }
    Ok(out)
}

pub(crate) fn pozycje_ciec(segs: &[Vec<f64>]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut t = 0.0f64;
    for seg in segs.iter().take(segs.len().saturating_sub(1)) {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        t += b - a;
        out.push(edytor::zaokraglij(t, 3));
    }
    out
}

pub(crate) fn segmenty_klatek(segs: &[Vec<f64>], fps: f64, dur: f64) -> Vec<Vec<f64>> {
    let ost = (dur * fps + 1e-6) as i64;
    let mut out = Vec::new();
    for seg in segs {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        let f0 = edytor::zaokraglij_do_int(a * fps);
        let f1 = edytor::zaokraglij_do_int(b * fps).min(ost);
        if f1 > f0 {
            out.push(vec![f0 as f64 / fps, f1 as f64 / fps]);
        }
    }
    out
}

pub(crate) fn przelicz(edl: &mut Dane) -> Result<(), BladSkryptu> {
    let dur = f64_pole(edl, "dlugosc")?;
    let slowa = lista_pole(edl, "slowa")?;
    let decyzje = lista_pole(edl, "decyzje")?;
    let segs = edytor::segmenty_ciec(dur, &slowa, &decyzje);
    let po: f64 = segs.iter().map(|s| s[1] - s[0]).sum();
    edl.set("segmenty", segs_dane(&segs));
    let mut rodzaje: IndexMap<String, i64> = IndexMap::new();
    for d in &decyzje {
        if aktywna(d) {
            let rodzaj = pole(d, "rodzaj")?.tekst();
            *rodzaje.entry(rodzaj).or_insert(0) += 1;
        }
    }
    let segs_pairs: Vec<(f64, f64)> = segs
        .iter()
        .map(|s| {
            (
                s.first().copied().unwrap_or(0.0),
                s.get(1).copied().unwrap_or(0.0),
            )
        })
        .collect();
    let ciasno = decyzje
        .iter()
        .filter(|d| aktywna(d) && d.get("uwaga").is_some_and(Dane::prawda))
        .count();
    let mut wynik = IndexMap::new();
    wynik.insert(
        "przed_s".to_owned(),
        Dane::Float(edytor::zaokraglij(dur, 2)),
    );
    wynik.insert(
        "po_s".to_owned(),
        if segs.is_empty() {
            Dane::Int(0)
        } else {
            Dane::Float(edytor::zaokraglij(po, 2))
        },
    );
    wynik.insert(
        "wyciete_s".to_owned(),
        Dane::Float(edytor::zaokraglij(dur - po, 2)),
    );
    wynik.insert(
        "ciec".to_owned(),
        Dane::Int((segs.len() as i64 - 1).max(0)),
    );
    wynik.insert(
        "decyzje".to_owned(),
        Dane::Dict(
            rodzaje
                .into_iter()
                .map(|(k, v)| (k, Dane::Int(v)))
                .collect(),
        ),
    );
    wynik.insert(
        "krawedzie_w_slowie".to_owned(),
        Dane::Int(edytor::w_slowie(&slowa, &segs, dur).len() as i64),
    );
    wynik.insert("ciasno".to_owned(), Dane::Int(ciasno as i64));
    wynik.insert(
        "audyt".to_owned(),
        Dane::List(edytor::audyt_zlaczy(&slowa, &segs_pairs, dur)),
    );
    edl.set("wynik", Dane::Dict(wynik));
    Ok(())
}

pub(crate) fn nowy_edl(
    src: &str,
    dur: f64,
    fps: Dane,
    words: Vec<Dane>,
    dec: Vec<Dane>,
    ustawienia: Dane,
    cisze_: Option<Vec<Dane>>,
) -> Result<Dane, BladSkryptu> {
    let mut m = IndexMap::new();
    m.insert("v".to_owned(), Dane::Int(1));
    m.insert("zrodlo".to_owned(), Dane::Str(src.to_owned()));
    m.insert(
        "dlugosc".to_owned(),
        Dane::Float(edytor::zaokraglij(dur, 3)),
    );
    m.insert("fps".to_owned(), fps);
    m.insert("ustawienia".to_owned(), ustawienia);
    m.insert("slowa".to_owned(), Dane::List(words));
    m.insert("cisze".to_owned(), Dane::List(cisze_.unwrap_or_default()));
    m.insert("decyzje".to_owned(), Dane::List(dec));
    let mut edl = Dane::Dict(m);
    przelicz(&mut edl)?;
    Ok(edl)
}

// ------------------------------------------------------------------ edycja przez tekst

pub(crate) fn zakresy_slow(spec: &str, n: i64) -> Result<Vec<(i64, i64)>, BladSkryptu> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        if system::py_strip(part).is_empty() {
            continue;
        }
        let (a, b) = match part.find('-') {
            Some(i) => (&part[..i], &part[i + 1..]),
            None => (part, ""),
        };
        let i = int_py(a)?;
        let j = if b.is_empty() { i } else { int_py(b)? };
        if !(0 <= i && i <= j && j < n) {
            return Err(BladSkryptu::SystemExit(format!(
                "Zakres słów {} poza 0…{}",
                system::repr_napisu(part),
                n - 1
            )));
        }
        out.push((i, j));
    }
    Ok(out)
}

fn nastepne_id(decyzje: &[Dane]) -> Result<i64, BladSkryptu> {
    if decyzje.is_empty() {
        return Ok(1);
    }
    let mut max_id: Option<i64> = None;
    for d in decyzje {
        let id = wartosc_i64(pole(d, "id")?)?;
        max_id = Some(match max_id {
            Some(m) => m.max(id),
            None => id,
        });
    }
    Ok(max_id.unwrap_or(0) + 1)
}

pub(crate) fn usun_slowa(
    edl: &mut Dane,
    i: i64,
    j: i64,
    powod: &str,
) -> Result<Dane, BladSkryptu> {
    let words = lista_pole(edl, "slowa")?;
    let dur = f64_pole(edl, "dlugosc")?;
    let powod_eff = if powod.is_empty() {
        "usunięte w tekście"
    } else {
        powod
    };
    let mut d = edytor::decyzja(&words, dur, "reczne", i, j, powod_eff);
    let mut decyzje = lista_pole(edl, "decyzje")?;
    let id = nastepne_id(&decyzje)?;
    d.set("id", Dane::Int(id));
    decyzje.push(d.clone());
    edl.set("decyzje", Dane::List(decyzje));
    Ok(d)
}

pub(crate) fn przywroc_slowa(edl: &mut Dane, i: i64, j: i64) -> Result<Vec<i64>, BladSkryptu> {
    let words = lista_pole(edl, "slowa")?;
    let dur = f64_pole(edl, "dlugosc")?;
    let mut decyzje = lista_pole(edl, "decyzje")?;
    let mut nast = nastepne_id(&decyzje)?;
    let mut zmienione: Vec<i64> = Vec::new();
    let mut nowe: Vec<Dane> = Vec::new();
    for d in decyzje.iter_mut() {
        if !aktywna(d) {
            continue;
        }
        if d.ma_klucz("slowa") {
            let (a, b) = para_i64(pole(d, "slowa")?)?;
            if b < i || a > j {
                continue;
            }
            d.set("aktywna", Dane::Bool(false));
            zmienione.push(wartosc_i64(pole(d, "id")?)?);
            let rodzaj = pole(d, "rodzaj")?.tekst();
            let powod = pole(d, "powod")?.tekst();
            for (x, y) in [(a, i - 1), (j + 1, b)] {
                if x <= y {
                    let mut n = edytor::decyzja(&words, dur, &rodzaj, x, y, &powod);
                    n.set("id", Dane::Int(nast));
                    nast += 1;
                    nowe.push(n);
                }
            }
        } else {
            let po = match d.get("po_slowie") {
                None => -2,
                Some(v) => wartosc_i64(v)?,
            };
            if i <= po && po < j {
                d.set("aktywna", Dane::Bool(false));
                zmienione.push(wartosc_i64(pole(d, "id")?)?);
            }
        }
    }
    decyzje.extend(nowe);
    edl.set("decyzje", Dane::List(decyzje));
    Ok(zmienione)
}

pub(crate) fn przywroc_decyzje(edl: &mut Dane, ids: &[i64]) -> Result<Vec<i64>, BladSkryptu> {
    let mut decyzje = lista_pole(edl, "decyzje")?;
    let mut out = Vec::new();
    for d in decyzje.iter_mut() {
        let id = wartosc_i64(pole(d, "id")?)?;
        if ids.contains(&id) && aktywna(d) {
            d.set("aktywna", Dane::Bool(false));
            out.push(id);
        }
    }
    edl.set("decyzje", Dane::List(decyzje));
    Ok(out)
}

fn zamknij_grupe(parts: &mut Vec<String>, grupa: &mut Vec<String>, gid: &str) {
    if !grupa.is_empty() {
        parts.push(format!("[-{}{} -]", gid, grupa.join(" ")));
        grupa.clear();
    }
}

pub(crate) fn tekst(edl: &Dane) -> Result<String, BladSkryptu> {
    let words = lista_pole(edl, "slowa")?;
    let wyc = usuniete(edl)?;
    let decyzje = lista_pole(edl, "decyzje")?;
    let akt: Vec<&Dane> = decyzje.iter().filter(|d| aktywna(d)).collect();
    let mut po_ciszy: HashMap<i64, &Dane> = HashMap::new();
    for &d in &akt {
        if pole(d, "rodzaj")?.tekst() == "cisza" {
            let k = wartosc_i64(pole(d, "po_slowie")?)?;
            po_ciszy.insert(k, d);
        }
    }
    let mut wstrzymane: HashMap<i64, &Dane> = HashMap::new();
    for d in &decyzje {
        if !aktywna(d) && d.get("wstrzymana").is_some_and(Dane::prawda) && d.ma_klucz("slowa") {
            let (_, b) = para_i64(pole(d, "slowa")?)?;
            wstrzymane.insert(b, d);
        }
    }
    let id_slowa = |i: i64| -> Result<String, BladSkryptu> {
        for &d in &akt {
            if d.ma_klucz("slowa") {
                let (a, b) = para_i64(pole(d, "slowa")?)?;
                if a <= i && i <= b {
                    return Ok(format!(
                        "#{} {} ",
                        pole(d, "id")?.tekst(),
                        pole(d, "rodzaj")?.tekst()
                    ));
                }
            }
        }
        Ok(String::new())
    };
    let mut rows: Vec<String> = Vec::new();
    if let Some(d) = po_ciszy.get(&-1).copied() {
        rows.push(format!(
            "⟨#{} cisza {:.2} s⟩",
            pole(d, "id")?.tekst(),
            f64_pole(d, "sek")?
        ));
    }
    for f in edytor::frazy(&words) {
        let mut parts: Vec<String> = Vec::new();
        let mut grupa: Vec<String> = Vec::new();
        let mut gid = String::new();
        for &i in &f {
            let w_text = slowo_tekst(&words[i])?;
            if wyc.contains(&i) {
                let g = id_slowa(i as i64)?;
                if !grupa.is_empty() && g != gid {
                    zamknij_grupe(&mut parts, &mut grupa, &gid);
                }
                gid = g;
                grupa.push(format!("{i}:{w_text}"));
            } else {
                zamknij_grupe(&mut parts, &mut grupa, &gid);
                parts.push(format!("{i}:{w_text}"));
            }
            if let Some(d) = po_ciszy.get(&(i as i64)).copied() {
                zamknij_grupe(&mut parts, &mut grupa, &gid);
                parts.push(format!(
                    "⟨#{} cisza {:.2} s⟩",
                    pole(d, "id")?.tekst(),
                    f64_pole(d, "sek")?
                ));
            }
            if let Some(d) = wstrzymane.get(&(i as i64)).copied()
                && !wyc.contains(&i)
            {
                zamknij_grupe(&mut parts, &mut grupa, &gid);
                parts.push(format!(
                    "⟨#{} {} wstrzymany: {}⟩",
                    pole(d, "id")?.tekst(),
                    pole(d, "rodzaj")?.tekst(),
                    pole(d, "wstrzymana")?.tekst()
                ));
            }
        }
        zamknij_grupe(&mut parts, &mut grupa, &gid);
        let start = f
            .first()
            .and_then(|&i| words.get(i))
            .map(|w| slowo_f64(w, 0))
            .transpose()?
            .unwrap_or(0.0);
        rows.push(format!("[{}] {}", mmss(start), parts.join(" ")));
    }
    let w = pole(edl, "wynik")?;
    rows.push(format!(
        "\n{} słów, wycięte {}; {} s → {} s, cięć {}, krawędzi w słowie {}",
        words.len(),
        wyc.len(),
        pole(w, "przed_s")?.tekst(),
        pole(w, "po_s")?.tekst(),
        pole(w, "ciec")?.tekst(),
        pole(w, "krawedzie_w_slowie")?.tekst()
    ));
    if let Some(Dane::List(audyt)) = w.get("audyt") {
        for a in audyt {
            rows.push(format!(
                "⚠ [{}] słowo {}: {}",
                mmss(f64_pole(a, "t")?),
                pole(a, "slowo")?.tekst(),
                pole(a, "opis")?.tekst()
            ));
        }
    }
    Ok(format!("{}\n", rows.join("\n")))
}

// ------------------------------------------------------------------ złożenie, projekt, kontrola

pub(crate) fn zapisz(path: &Path, edl: &mut Dane) -> Result<(), BladSkryptu> {
    przelicz(edl)?;
    wl::write_json(path, &edytor::json_z_dane(edl))?;
    Ok(())
}

pub(crate) fn wczytaj(path: &Path) -> Result<Dane, BladSkryptu> {
    if !path.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "Brak pliku: {}",
            edytor::tekst_sciezki(path)
        )));
    }
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    let v = parsuj_json(&tekst)?;
    Ok(edytor::dane_z_json(&v))
}

fn nazwa_ze_stem(out: &Path, sufiks: &str) -> PathBuf {
    edytor::z_nazwa(out, &format!("{}{sufiks}", edytor::rdzen_sciezki(out)))
}

pub(crate) fn zloz(edl: &mut Dane, out: &Path) -> Result<Dane, BladSkryptu> {
    let src_s = tekst_pole(edl, "zrodlo")?;
    let src = sciezka(&src_s);
    let info_v = probe(&src)?;
    let info = edytor::dane_z_json(&info_v);
    if !pole(edl, "segmenty")?.prawda() {
        return Err(BladSkryptu::SystemExit(
            "Nic nie zostaje: wszystkie fragmenty wycięte.".into(),
        ));
    }
    let dur = f64_pole(edl, "dlugosc")?;
    let mut fps_opt: Option<f64> = None;
    if let Some(video) = info.get("video").filter(|v| v.prawda())
        && let Some(v) = video.get("fps").filter(|v| v.prawda())
    {
        fps_opt = Some(wartosc_f64(v)?);
    }
    if fps_opt.is_none()
        && let Some(v) = edl.get("fps").filter(|v| v.prawda())
    {
        fps_opt = Some(wartosc_f64(v)?);
    }
    let fps = fps_opt.unwrap_or(30.0);
    let segs = segmenty_klatek(&segs_z_dane(pole(edl, "segmenty")?)?, fps, dur);
    let video = info.get("video").is_some_and(Dane::prawda);
    let audio = info.get("audio").is_some_and(Dane::prawda);
    let mut fc: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut t_total = 0.0f64;
    for (i, seg) in segs.iter().enumerate() {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        if video {
            fc.push(format!(
                "[0:v]trim=start_frame={}:end_frame={},setpts=PTS-STARTPTS[v{i}]",
                edytor::zaokraglij_do_int(a * fps),
                edytor::zaokraglij_do_int(b * fps)
            ));
            labels.push(format!("[v{i}]"));
        }
        if audio {
            let mut czesci: Vec<String> = vec![
                format!("[0:a]atrim=start={a:.6}:end={b:.6}"),
                "asetpts=PTS-STARTPTS".to_owned(),
            ];
            if a > 0.001 {
                czesci.push(format!("afade=t=in:d={FADE}"));
            }
            if b < dur - 0.001 {
                czesci.push(format!(
                    "afade=t=out:st={:.6}:d={FADE}",
                    f64::max(0.0, b - a - FADE)
                ));
            }
            fc.push(format!("{}[a{i}]", czesci.join(",")));
            labels.push(format!("[a{i}]"));
        }
        t_total += b - a;
    }
    fc.push(format!(
        "{}concat=n={}:v={}:a={}{}{}",
        labels.join(""),
        segs.len(),
        if video { 1 } else { 0 },
        if audio { 1 } else { 0 },
        if video { "[vc]" } else { "" },
        if audio { "[a]" } else { "" }
    ));
    let mut maps: Vec<String> = Vec::new();
    let kod = wl::koder_wideo(19, "medium", true, None)?;
    if video {
        let sdr_chain = sdr(&src)?;
        fc.push(format!(
            "[vc]{}[v]",
            kod.obraz(&wl::z_sdr(&sdr_chain, wl::TV_RANGE))
        ));
        maps.extend(["-map".into(), "[v]".into()]);
    }
    if audio {
        maps.extend(["-map".into(), "[a]".into()]);
    }
    utworz_rodzica(out)?;
    let mut args: Vec<String> = vec![
        "ffmpeg".into(),
        "-y".into(),
        "-threads".into(),
        "2".into(),
    ];
    if video {
        args.extend(kod.wejscie.iter().cloned());
    }
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(&src),
        "-filter_complex".into(),
        fc.join(";"),
    ]);
    args.extend(maps);
    if video {
        args.extend(kod.wyjscie.iter().cloned());
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-ar".into(),
        "48000".into(),
        "-movflags".into(),
        "+faststart".into(),
        edytor::tekst_sciezki(out),
    ]);
    run(&args, None, true)?;
    let slowa = slowa_wyjscia(&lista_pole(edl, "slowa")?, &segs)?;
    let ciecia = pozycje_ciec(&segs);
    let dl = edytor::zaokraglij(t_total, 3);
    let slowa_path = nazwa_ze_stem(out, ".slowa.json");
    let mut slowa_arr = Vec::with_capacity(slowa.len());
    for w in &slowa {
        let l = w.as_lista().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not subscriptable", typ_dane(w)),
            )
        })?;
        let mut m = Map::new();
        m.insert("start".to_owned(), edytor::json_z_dane(element(l, 0)?));
        m.insert("end".to_owned(), edytor::json_z_dane(element(l, 1)?));
        m.insert("text".to_owned(), edytor::json_z_dane(element(l, 2)?));
        slowa_arr.push(Value::Object(m));
    }
    wl::write_json(&slowa_path, &Value::Array(slowa_arr))?;
    let mut przerwy: Vec<Dane> = Vec::new();
    for i in 0..slowa.len().saturating_sub(1) {
        let end_i = slowo_f64(&slowa[i], 1)?;
        let start_next = slowo_f64(&slowa[i + 1], 0)?;
        if start_next - end_i > edytor::SILENCE_MIN {
            przerwy.push(Dane::List(vec![
                Dane::Float(end_i),
                Dane::Float(start_next),
            ]));
        }
    }
    let speech_d = edytor::speech_data(&slowa, &przerwy, Some(dl), None, fps, &ciecia);
    let speech_path = edytor::speech_path(out);
    let speech_tekst = fjson::dumps(&edytor::json_z_dane(&speech_d), false, false, None);
    zapisz_tekst_jak_write_text(&speech_path, &speech_tekst)?;
    let mut wyj = IndexMap::new();
    wyj.insert(
        "plik".to_owned(),
        Dane::Str(as_posix(&edytor::resolve_sciezki(out))),
    );
    wyj.insert("sek".to_owned(), Dane::Float(dl));
    wyj.insert("fps".to_owned(), Dane::Float(fps));
    wyj.insert(
        "segmenty".to_owned(),
        Dane::List(
            segs.iter()
                .map(|s| {
                    Dane::List(vec![
                        Dane::Float(edytor::zaokraglij(s.first().copied().unwrap_or(0.0), 6)),
                        Dane::Float(edytor::zaokraglij(s.get(1).copied().unwrap_or(0.0), 6)),
                    ])
                })
                .collect(),
        ),
    );
    wyj.insert(
        "ciecia".to_owned(),
        Dane::List(ciecia.iter().map(|x| Dane::Float(*x)).collect()),
    );
    edl.set("wyjscie", Dane::Dict(wyj));
    let mut out_d = IndexMap::new();
    out_d.insert("plik".to_owned(), Dane::Str(as_posix(out)));
    out_d.insert(
        "sek".to_owned(),
        Dane::Float(edytor::zaokraglij(duration(out)?, 2)),
    );
    out_d.insert(
        "ciecia".to_owned(),
        Dane::List(ciecia.iter().map(|x| Dane::Float(*x)).collect()),
    );
    out_d.insert(
        "slowa_json".to_owned(),
        Dane::Str(as_posix(&slowa_path)),
    );
    out_d.insert(
        "mowa_json".to_owned(),
        Dane::Str(as_posix(&speech_path)),
    );
    let wynik = pole(edl, "wynik")?.clone();
    for k in ["przed_s", "po_s", "wyciete_s", "ciec"] {
        out_d.insert(k.to_owned(), pole(&wynik, k)?.clone());
    }
    Ok(Dane::Dict(out_d))
}

pub(crate) fn projekt_z_edl(
    edl: &Dane,
    info: &Dane,
    pion: bool,
    x: Option<f64>,
    rozmyte: bool,
    slowa: Option<&[Dane]>,
    platforma: Option<&str>,
) -> Result<Dane, BladSkryptu> {
    let (w, h) = if pion {
        (1080i64, 1920i64)
    } else {
        let w_in = match info.get("w").filter(|v| v.prawda()) {
            Some(v) => wartosc_f64(v)?,
            None => 1920.0,
        };
        let h_in = match info.get("h").filter(|v| v.prawda()) {
            Some(v) => wartosc_f64(v)?,
            None => 1080.0,
        };
        edytor::kadr_eksportu(projekt::even(w_in), projekt::even(h_in))
    };
    let mut fps_opt: Option<f64> = None;
    if let Some(v) = info.get("fps").filter(|v| v.prawda()) {
        fps_opt = Some(wartosc_f64(v)?);
    }
    if fps_opt.is_none()
        && let Some(v) = edl.get("fps").filter(|v| v.prawda())
    {
        fps_opt = Some(wartosc_f64(v)?);
    }
    let fps = fps_opt.unwrap_or(30.0);
    let src = pole(edl, "zrodlo")?.tekst();
    let fit = if pion {
        if rozmyte { "blur" } else { "cover" }
    } else {
        "contain"
    };
    let segs = segmenty_klatek(
        &segs_z_dane(pole(edl, "segmenty")?)?,
        fps,
        f64_pole(edl, "dlugosc")?,
    );
    let mut clips: Vec<Dane> = Vec::with_capacity(segs.len());
    for seg in &segs {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        let mut c = IndexMap::new();
        c.insert("id".to_owned(), Dane::Str(projekt::new_id("c")));
        c.insert("src".to_owned(), Dane::Str(src.clone()));
        c.insert("kind".to_owned(), Dane::Str("video".to_owned()));
        c.insert("in".to_owned(), Dane::Float(a));
        c.insert("out".to_owned(), Dane::Float(b));
        c.insert("speed".to_owned(), Dane::Int(1));
        c.insert("volume".to_owned(), Dane::Int(1));
        c.insert("muted".to_owned(), Dane::Bool(false));
        c.insert("fit".to_owned(), Dane::Str(fit.to_owned()));
        if pion
            && !rozmyte
            && let Some(xv) = x
        {
            c.insert("fx".to_owned(), Dane::Float(xv));
        }
        clips.push(Dane::Dict(c));
    }
    let mut texts: Vec<Dane> = Vec::new();
    if let Some(slowa) = slowa.filter(|s| !s.is_empty()) {
        let mut look = projekt::cap_default();
        look.set("hl", Dane::Str(projekt::KARAOKE_HL.to_owned()));
        let size = f64_pole(&look, "size")?;
        let poz = wl::napisy_w_pionie(w, h, platforma, size);
        if let Value::Object(m) = &poz
            && !m.is_empty()
        {
            if let Some(y) = m.get("y") {
                look.set("y", edytor::dane_z_json(y));
            }
            if let Some(maxw) = m.get("maxw") {
                look.set("maxw", edytor::dane_z_json(maxw));
            }
        }
        let zasady = ZasadyNapisy {
            max_chars: if pion {
                edytor::NAPIS_ZNAKI_PION
            } else {
                edytor::NAPIS_ZNAKI
            },
            fps,
            ciecia: pozycje_ciec(&segs),
            ..Default::default()
        };
        let lines = edytor::lines_from_words(slowa, &zasady);
        for k in lines {
            let mut t = match look.clone() {
                Dane::Dict(m) => m,
                _ => IndexMap::new(),
            };
            t.insert("id".to_owned(), Dane::Str(projekt::new_id("t")));
            t.insert("cap".to_owned(), Dane::Bool(true));
            t.insert("start".to_owned(), pole(&k, "start")?.clone());
            t.insert("end".to_owned(), pole(&k, "end")?.clone());
            t.insert("text".to_owned(), pole(&k, "text")?.clone());
            if let Some(w) = k.get("words").filter(|v| v.prawda()) {
                t.insert("words".to_owned(), w.clone());
            }
            texts.push(Dane::Dict(t));
        }
    }
    let mut best = projekt::FPS[0];
    let mut best_d = (best as f64 - fps).abs();
    for &f in projekt::FPS.iter().skip(1) {
        let d = (f as f64 - fps).abs();
        if d < best_d {
            best = f;
            best_d = d;
        }
    }
    let canvas = Dane::slownik([
        ("w", Dane::Int(w)),
        ("h", Dane::Int(h)),
        ("fps", Dane::Int(best)),
    ]);
    let ciecie = Dane::slownik([(
        "edl",
        edl.get("plik").cloned().unwrap_or(Dane::Str(String::new())),
    )]);
    let mut dec_out = Vec::new();
    for d in lista_pole(edl, "decyzje")? {
        if !matches!(&d, Dane::Dict(_)) {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not a mapping", typ_dane(&d)),
            ));
        }
        let mut copy = d;
        copy.set("src", Dane::Str(src.clone()));
        dec_out.push(copy);
    }
    let proj = Dane::slownik([
        ("version", Dane::Int(1)),
        (
            "format",
            Dane::Str(if pion {
                "9:16".to_owned()
            } else {
                "orig".to_owned()
            }),
        ),
        ("canvas", canvas),
        ("clips", Dane::List(clips)),
        ("texts", Dane::List(texts)),
        ("audio", Dane::List(Vec::new())),
        ("ciecie", ciecie),
        ("ciecia_tekstu", Dane::List(dec_out)),
    ]);
    Ok(proj)
}

// ------------------------------------------------------------------ sprawdz: dryf, dźwięk, obraz

fn dzwiek_pomiaru(plik: &Path) -> Result<Vec<f32>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg")?;
    let args: Vec<String> = vec![
        "-nostdin".into(),
        "-v".into(),
        "error".into(),
        "-threads".into(),
        "2".into(),
        "-i".into(),
        edytor::tekst_sciezki(plik),
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        DRYF_SR.to_string(),
        "-f".into(),
        "f32le".into(),
        "-".into(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let n = out.stdout.len() / 4;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let b = &out.stdout[i * 4..i * 4 + 4];
        v.push(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    }
    Ok(v)
}

fn wycinek(start: i64, end: i64, len: usize) -> (usize, usize) {
    let l = len as i64;
    let s = if start < 0 {
        (l + start).max(0)
    } else {
        start.min(l)
    };
    let e = if end < 0 {
        (l + end).max(0)
    } else {
        end.min(l)
    };
    let e = e.max(s);
    (s as usize, e as usize)
}

pub(crate) fn dryf(src: &Path, film: &Path, segs: &[Vec<f64>]) -> Result<Vec<Option<f64>>, BladSkryptu> {
    let zr = dzwiek_pomiaru(src)?;
    let fm = dzwiek_pomiaru(film)?;
    let sr = DRYF_SR as f64;
    let z = (DRYF_ZAKRES * DRYF_SR as f64) as i64;
    let mut out = Vec::with_capacity(segs.len());
    let mut t = 0.0f64;
    for seg in segs {
        let a = seg.first().copied().unwrap_or(0.0);
        let b = seg.get(1).copied().unwrap_or(0.0);
        let l = b - a;
        let m = 0.1f64.min(l / 4.0);
        let okno = DRYF_OKNO.min(l - 2.0 * m);
        let o0 = edytor::zaokraglij_do_int((t + m) * sr);
        let s0 = edytor::zaokraglij_do_int((a + m) * sr);
        let n = (okno * sr) as i64;
        t += l;
        if (n as f64) < 0.2 * sr {
            out.push(None);
            continue;
        }
        let (ys, ye) = wycinek(o0, o0 + n, fm.len());
        let y = &fm[ys..ye];
        let x_start = (s0 - z).max(0);
        let (xs, xe) = wycinek(x_start, s0 + n + z, zr.len());
        let x = &zr[xs..xe];
        let n_us = n as usize;
        if y.len() < n_us || x.len() < n_us {
            out.push(None);
            continue;
        }
        let mut sy2 = 0.0f64;
        for &v in y {
            let f = v as f64;
            sy2 += f * f;
        }
        if (sy2 / n as f64).sqrt() < 1e-3 {
            out.push(None);
            continue;
        }
        let x64: Vec<f64> = x.iter().map(|&v| v as f64).collect();
        let y64: Vec<f64> = y.iter().map(|&v| v as f64).collect();
        let mut en = vec![0.0f64; x64.len() + 1];
        for i in 0..x64.len() {
            en[i + 1] = en[i] + x64[i] * x64[i];
        }
        let len_kor = x64.len() - n_us + 1;
        let mut best = f64::NEG_INFINITY;
        let mut best_k = 0usize;
        for k in 0..len_kor {
            let mut dot = 0.0f64;
            for j in 0..n_us {
                dot += x64[k + j] * y64[j];
            }
            let energy = (en[k + n_us] - en[k]).max(1e-12);
            let corr = dot / energy.sqrt();
            if corr > best {
                best = corr;
                best_k = k;
            }
        }
        let delta = (x_start + best_k as i64) - s0;
        let raw = if delta == 0 {
            0.0
        } else {
            -(delta as f64) / sr * 1000.0
        };
        out.push(Some(edytor::zaokraglij(raw, 1)));
    }
    Ok(out)
}

fn eval_fps(film: &Path) -> Result<f64, BladSkryptu> {
    let p = probe(film)?;
    let mut fps = 0.0f64;
    if let Some(v) = p.get("video").filter(|v| fjson::prawdziwa(v))
        && let Some(obj) = v.as_object()
        && let Some(fv) = obj.get("fps").filter(|x| fjson::prawdziwa(x))
    {
        fps = float_value(fv)?;
    }
    if fps == 0.0 { Ok(30.0) } else { Ok(fps) }
}

fn pcm(film: &Path) -> Result<Vec<i16>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg")?;
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        edytor::tekst_sciezki(film),
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        SR.to_string(),
        "-f".into(),
        "s16le".into(),
        "-".into(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let n = out.stdout.len() / 2;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let b = &out.stdout[i * 2..i * 2 + 2];
        v.push(i16::from_le_bytes([b[0], b[1]]));
    }
    Ok(v)
}

fn db(a: &[i16], t0: f64, t1: f64) -> f64 {
    let i0 = ((t0 * SR as f64) as i64).max(0);
    let i1 = ((t1 * SR as f64) as i64).min(a.len() as i64);
    if i1 <= i0 {
        return -120.0;
    }
    let mut sum: i128 = 0;
    for &v in &a[i0 as usize..i1 as usize] {
        let x = v as i128;
        sum += x * x;
    }
    let mean = sum as f64 / (i1 - i0) as f64;
    let rms = mean.sqrt();
    let v = (rms / 32768.0).max(1e-6);
    edytor::zaokraglij(20.0 * v.log10(), 1)
}

fn trzask(a: &[i16], t: f64, blisko: f64, okno: f64) -> Dane {
    let c = edytor::zaokraglij_do_int(t * SR as f64);
    let b = (blisko * SR as f64) as i64;
    let w = (okno * SR as f64) as i64;
    let lo = 1i64.max(c - w);
    let hi = (a.len() as i64).min(c + w);
    if hi - lo < 8 * b || !(lo <= c && c <= hi) {
        return Dane::slownik([
            ("skok", Dane::Float(0.0)),
            ("krotnosc", Dane::Float(0.0)),
            ("trzask", Dane::Bool(false)),
        ]);
    }
    let start = lo.max(c - b);
    let end = hi.min(c + b);
    let mut skok = 0i32;
    if start < end {
        for i in start..end {
            let d = (i32::from(a[i as usize]) - i32::from(a[(i - 1) as usize])).abs();
            if d > skok {
                skok = d;
            }
        }
    }
    let mut tlo: Vec<i32> = Vec::new();
    if lo < hi {
        for i in (lo..hi).step_by(2) {
            if (i - c).abs() > 2 * b {
                let d = (i32::from(a[i as usize]) - i32::from(a[(i - 1) as usize])).abs();
                tlo.push(d);
            }
        }
    }
    tlo.sort_unstable();
    let p99 = if tlo.is_empty() {
        0
    } else {
        let idx = (((tlo.len() as f64) * 0.99) as usize).min(tlo.len() - 1);
        tlo[idx]
    };
    let k = skok as f64 / p99.max(30) as f64;
    let skok_f = edytor::zaokraglij(skok as f64 / 32768.0, 3);
    let krot_f = edytor::zaokraglij(k, 1);
    let czy_trzask = k >= TRZASK && skok as f64 >= 0.05 * 32768.0;
    Dane::slownik([
        ("skok", Dane::Float(skok_f)),
        ("krotnosc", Dane::Float(krot_f)),
        ("trzask", Dane::Bool(czy_trzask)),
    ])
}

#[derive(Debug, Clone)]
struct RgbImage {
    w: usize,
    h: usize,
    data: Vec<u8>,
}

fn parsuj_ppm(dane: &[u8]) -> Option<RgbImage> {
    fn skip_ws(d: &[u8], i: &mut usize) {
        while *i < d.len() {
            let c = d[*i];
            if c == b'#' {
                while *i < d.len() && d[*i] != b'\n' && d[*i] != b'\r' {
                    *i += 1;
                }
            } else if c.is_ascii_whitespace() {
                *i += 1;
            } else {
                break;
            }
        }
    }
    fn token(d: &[u8], i: &mut usize) -> Option<String> {
        skip_ws(d, i);
        let start = *i;
        while *i < d.len() && !d[*i].is_ascii_whitespace() && d[*i] != b'#' {
            *i += 1;
        }
        if *i == start {
            return None;
        }
        std::str::from_utf8(&d[start..*i]).ok().map(str::to_owned)
    }
    let mut i = 0usize;
    skip_ws(dane, &mut i);
    if token(dane, &mut i)? != "P6" {
        return None;
    }
    let w: usize = token(dane, &mut i)?.parse().ok()?;
    let h: usize = token(dane, &mut i)?.parse().ok()?;
    let maxval: usize = token(dane, &mut i)?.parse().ok()?;
    if w == 0 || h == 0 || maxval != 255 {
        return None;
    }
    if i >= dane.len() || !dane[i].is_ascii_whitespace() {
        return None;
    }
    if dane[i] == b'\r' && i + 1 < dane.len() && dane[i + 1] == b'\n' {
        i += 2;
    } else {
        i += 1;
    }
    let size = w.checked_mul(h)?.checked_mul(3)?;
    if dane.len().saturating_sub(i) < size {
        return None;
    }
    Some(RgbImage {
        w,
        h,
        data: dane[i..i + size].to_vec(),
    })
}

fn klatka(film: &Path, t: f64, szer: i64) -> Result<Option<RgbImage>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg")?;
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-ss".into(),
        format!("{:.4}", f64::max(0.0, t)),
        "-i".into(),
        edytor::tekst_sciezki(film),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale={szer}:-2"),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "ppm".into(),
        "-".into(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Ok(None);
    }
    match parsuj_ppm(&out.stdout) {
        Some(img) => Ok(Some(img)),
        None => Err(traceback("OSError", "cannot identify image file")),
    }
}

fn na_szary(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.w * img.h);
    for i in 0..img.w * img.h {
        let r = img.data[3 * i] as u32;
        let g = img.data[3 * i + 1] as u32;
        let b = img.data[3 * i + 2] as u32;
        out.push(((r * 19595 + g * 38470 + b * 7471 + 0x8000) >> 16) as u8);
    }
    out
}

fn bicubic(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

#[derive(Debug)]
struct Wspolczynnik {
    xmin: usize,
    ki: Vec<i64>,
}

fn wspolczynniki(in_size: usize, out_size: usize) -> Vec<Wspolczynnik> {
    let scale = in_size as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = 2.0 * filterscale;
    let ss = 1.0 / filterscale;
    let mut out = Vec::with_capacity(out_size);
    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        let mut xmin = (center - support + 0.5) as i64;
        if xmin < 0 {
            xmin = 0;
        }
        if xmin > in_size as i64 {
            xmin = in_size as i64;
        }
        let mut xmax = (center + support + 0.5) as i64;
        if xmax > in_size as i64 {
            xmax = in_size as i64;
        }
        if xmax < xmin {
            xmax = xmin;
        }
        let xmin_u = xmin as usize;
        let xmax_u = xmax as usize;
        let mut ws: Vec<f64> = Vec::with_capacity(xmax_u.saturating_sub(xmin_u));
        let mut ww = 0.0f64;
        for x in xmin_u..xmax_u {
            let arg = (x as f64 - center + 0.5) * ss;
            let w = bicubic(arg);
            ws.push(w);
            ww += w;
        }
        let mut ki = Vec::with_capacity(ws.len());
        for w in ws {
            let wn = if ww != 0.0 { w / ww } else { w };
            ki.push((wn * 4194304.0).round() as i64);
        }
        out.push(Wspolczynnik { xmin: xmin_u, ki });
    }
    out
}

fn przeskaluj_l(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    if w == 64 && h == 64 {
        return data.to_vec();
    }
    let mut cur = data.to_vec();
    let mut cur_w = w;
    if w != 64 {
        let cs = wspolczynniki(w, 64);
        let mut out = vec![0u8; 64 * h];
        for y in 0..h {
            let row = &cur[y * w..(y + 1) * w];
            for (xx, c) in cs.iter().enumerate() {
                let mut s: i64 = 1 << 21;
                for (idx, &k) in c.ki.iter().enumerate() {
                    s += row[c.xmin + idx] as i64 * k;
                }
                out[y * 64 + xx] = (s >> 22).clamp(0, 255) as u8;
            }
        }
        cur = out;
        cur_w = 64;
    }
    if h != 64 {
        let cs = wspolczynniki(h, 64);
        let mut out = vec![0u8; cur_w * 64];
        for x in 0..cur_w {
            for (yy, c) in cs.iter().enumerate() {
                let mut s: i64 = 1 << 21;
                for (idx, &k) in c.ki.iter().enumerate() {
                    s += cur[(c.xmin + idx) * cur_w + x] as i64 * k;
                }
                out[yy * cur_w + x] = (s >> 22).clamp(0, 255) as u8;
            }
        }
        cur = out;
    }
    cur
}

fn roznica(a: &RgbImage, b: &RgbImage) -> f64 {
    let pa = przeskaluj_l(&na_szary(a), a.w, a.h);
    let pb = przeskaluj_l(&na_szary(b), b.w, b.h);
    let mut suma: i64 = 0;
    for (&x, &y) in pa.iter().zip(pb.iter()) {
        suma += (x as i64 - y as i64).abs();
    }
    edytor::zaokraglij(suma as f64 / pa.len() as f64, 2)
}

pub(crate) fn sprawdz(edl: &Dane, film: &Path) -> Result<Dane, BladSkryptu> {
    let segs_d = match edl.get("wyjscie") {
        Some(w) if w.prawda() => match w {
            Dane::Dict(m) => match m.get("segmenty").filter(|v| v.prawda()) {
                Some(v) => v.clone(),
                None => pole(edl, "segmenty")?.clone(),
            },
            inne => {
                return Err(traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_dane(inne)),
                ));
            }
        },
        _ => pole(edl, "segmenty")?.clone(),
    };
    let segs = segs_z_dane(&segs_d)?;
    let ciecia = pozycje_ciec(&segs);
    let fps = eval_fps(film)?;
    let a = pcm(film)?;
    let dur = f64_pole(edl, "dlugosc")?;
    let slowa = if ciecia.is_empty() {
        Vec::new()
    } else {
        lista_pole(edl, "slowa")?
    };
    let mut wyniki: Vec<Dane> = Vec::new();
    let mut podejrzane: Vec<Dane> = Vec::new();
    let mut w_slowie_n = 0i64;
    let mut pyk_n = 0i64;
    let mut jump_n = 0i64;
    let mut max_krot = 0.0f64;
    for (nr, &t) in ciecia.iter().enumerate() {
        let seg_nr = segs.get(nr).cloned().unwrap_or_default();
        let seg_next = segs.get(nr + 1).cloned().unwrap_or_default();
        let s0 = seg_nr.first().copied().unwrap_or(0.0);
        let s1 = seg_nr.get(1).copied().unwrap_or(0.0);
        let n0 = seg_next.first().copied().unwrap_or(0.0);
        let n1 = seg_next.get(1).copied().unwrap_or(0.0);
        let mut problemy: Vec<Dane> = Vec::new();
        let mut uwagi: Vec<Dane> = Vec::new();
        let segs2 = vec![vec![s0, s1], vec![n0, n1]];
        for x in edytor::w_slowie(&slowa, &segs2, dur) {
            let kraw = f64_pole(&x, "krawedz")?;
            if kraw == s1 || kraw == n0 {
                let slowo = pole(&x, "slowo")?.tekst();
                let zr = pole(&x, "zrodlo")?;
                let zl = zr.as_lista().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!("'{}' object is not subscriptable", typ_dane(zr)),
                    )
                })?;
                let a0 = wartosc_f64(element(zl, 0)?)?;
                let a1 = wartosc_f64(element(zl, 1)?)?;
                w_slowie_n += 1;
                problemy.push(Dane::Str(format!(
                    "cięcie w słowie „{slowo}” ({a0:.2}–{a1:.2} s źródła)"
                )));
            }
        }
        let mut audio_fields: Option<(Dane, f64, f64, f64)> = None;
        if !a.is_empty() {
            let dzwiek = trzask(&a, t, 0.02, 1.0);
            let db_przed = db(&a, t - 0.13, t - FADE);
            let db_po = db(&a, t + FADE, t + 0.13);
            let skok_db = edytor::zaokraglij(db_po - db_przed, 1);
            let skok_f = f64_pole(&dzwiek, "skok")?;
            let krot_f = f64_pole(&dzwiek, "krotnosc")?;
            max_krot = max_krot.max(krot_f);
            if dzwiek.get("trzask").is_some_and(Dane::prawda) {
                pyk_n += 1;
                problemy.push(Dane::Str(format!(
                    "pyk: skok fali {} = {}× zwykłego",
                    Dane::Float(skok_f).tekst(),
                    Dane::Float(krot_f).tekst()
                )));
            }
            if skok_db.abs() >= 20.0 && f64::max(db_przed, db_po) > -30.0 {
                uwagi.push(Dane::Str(format!(
                    "skok głośności {} dB: posłuchaj, czy cięcie nie urywa dźwięku",
                    Dane::Float(skok_db).tekst()
                )));
            }
            audio_fields = Some((dzwiek, db_przed, db_po, skok_db));
        }
        let f = edytor::zaokraglij_do_int(t * fps);
        let k0 = klatka_film(film, f - 2, fps)?;
        let k1 = klatka_film(film, f - 1, fps)?;
        let k2 = klatka_film(film, f, fps)?;
        let mut obraz: Option<(f64, f64)> = None;
        if let (Some(k0), Some(k1), Some(k2)) = (k0.as_ref(), k1.as_ref(), k2.as_ref()) {
            let skok = roznica(k1, k2);
            let tlo = roznica(k0, k1);
            obraz = Some((skok, tlo));
            if 2.0 <= skok && skok < 12.0 && skok >= 2.5 * f64::max(tlo, 0.5) {
                jump_n += 1;
                uwagi.push(Dane::Str(format!(
                    "jump cut: ten sam kadr z przeskokiem (różnica {}, tło {}): przykryj zbliżeniem (projekt.py kadr <id> --wypelnij --zoom 1.15) albo przebitką",
                    Dane::Float(skok).tekst(),
                    Dane::Float(tlo).tekst()
                )));
            }
        }
        let mut c = IndexMap::new();
        c.insert("nr".to_owned(), Dane::Int((nr + 1) as i64));
        c.insert("t".to_owned(), Dane::Float(t));
        c.insert(
            "zrodlo".to_owned(),
            Dane::List(vec![
                raw_seg_value(&segs_d, nr, 1, s1),
                raw_seg_value(&segs_d, nr + 1, 0, n0),
            ]),
        );
        c.insert("problemy".to_owned(), Dane::List(problemy));
        c.insert("uwagi".to_owned(), Dane::List(uwagi));
        if let Some((dzwiek, db_przed, db_po, skok_db)) = audio_fields {
            c.insert("dzwiek".to_owned(), dzwiek);
            c.insert("db_przed".to_owned(), Dane::Float(db_przed));
            c.insert("db_po".to_owned(), Dane::Float(db_po));
            c.insert("skok_db".to_owned(), Dane::Float(skok_db));
        }
        if let Some((skok, tlo)) = obraz {
            c.insert("skok_obrazu".to_owned(), Dane::Float(skok));
            c.insert("tlo_obrazu".to_owned(), Dane::Float(tlo));
        }
        let c = Dane::Dict(c);
        let ma_problem = c
            .get("problemy")
            .and_then(Dane::as_lista)
            .is_some_and(|l| !l.is_empty());
        let ma_uwage = c
            .get("uwagi")
            .and_then(Dane::as_lista)
            .is_some_and(|l| !l.is_empty());
        if ma_problem || ma_uwage {
            podejrzane.push(c.clone());
        }
        wyniki.push(c);
    }
    let zr = sciezka(&tekst_pole(edl, "zrodlo")?);
    let mut dr = IndexMap::new();
    let prog_ms = edytor::zaokraglij(500.0 / fps, 1);
    dr.insert("prog_ms".to_owned(), Dane::Float(prog_ms));
    if !a.is_empty() && zr.is_file() {
        let info = probe(&zr)?;
        if info.get("audio").is_some_and(fjson::prawdziwa) {
            let ms = dryf(&zr, film, &segs)?;
            let ms_d = Dane::List(
                ms.iter()
                    .map(|x| match x {
                        Some(v) => Dane::Float(*v),
                        None => Dane::Null,
                    })
                    .collect(),
            );
            dr.insert("ms".to_owned(), ms_d);
            let mut best_abs = -1.0f64;
            let mut best_idx = 0i64;
            let mut any = false;
            for (i, x) in ms.iter().enumerate() {
                if let Some(v) = x {
                    let av = v.abs();
                    if !any || av > best_abs || (av == best_abs && (i as i64) > best_idx) {
                        best_abs = av;
                        best_idx = i as i64;
                        any = true;
                    }
                }
            }
            let (max_ms, kaw) = if any { (best_abs, best_idx) } else { (0.0, 0) };
            dr.insert("max_ms".to_owned(), Dane::Float(max_ms));
            if max_ms > prog_ms {
                let v_kaw = ms.get(kaw as usize).and_then(|x| *x).unwrap_or(0.0);
                dr.insert(
                    "problem".to_owned(),
                    Dane::Str(format!(
                        "dźwięk kawałka {} odjeżdża od obrazu i napisów o {} ms (próg pół klatki {} ms): złóż film od nowa przez `ciecie.py zloz`",
                        kaw + 1,
                        Dane::Float(v_kaw).tekst(),
                        Dane::Float(prog_ms).tekst()
                    )),
                );
            }
        }
    }
    let ok = !wyniki.iter().any(|c| {
        c.get("problemy")
            .and_then(Dane::as_lista)
            .is_some_and(|l| !l.is_empty())
    }) && !dr.contains_key("problem");
    let obejrzyj = format!(
        "krytyka.py ciecia {} --czasy {}",
        as_posix(film),
        ciecia
            .iter()
            .map(|x| Dane::Float(*x).tekst())
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut out = IndexMap::new();
    out.insert("film".to_owned(), Dane::Str(as_posix(film)));
    out.insert("ciec".to_owned(), Dane::Int(ciecia.len() as i64));
    out.insert("w_slowie".to_owned(), Dane::Int(w_slowie_n));
    out.insert("pykniecia".to_owned(), Dane::Int(pyk_n));
    out.insert("jump_cut".to_owned(), Dane::Int(jump_n));
    out.insert(
        "najwiekszy_skok_fali".to_owned(),
        Dane::Float(max_krot),
    );
    out.insert("dryf".to_owned(), Dane::Dict(dr));
    out.insert("podejrzane".to_owned(), Dane::List(podejrzane));
    out.insert("ciecia".to_owned(), Dane::List(wyniki));
    out.insert("ok".to_owned(), Dane::Bool(ok));
    out.insert("obejrzyj".to_owned(), Dane::Str(obejrzyj));
    Ok(Dane::Dict(out))
}

fn klatka_film(film: &Path, f: i64, fps: f64) -> Result<Option<RgbImage>, BladSkryptu> {
    klatka(film, f as f64 / fps - 0.001, KLATKA_W)
}

// ------------------------------------------------------------------ polecenia

fn wyjscie_plik(edl: &Dane) -> Result<Option<String>, BladSkryptu> {
    let wyj = match edl.get("wyjscie") {
        Some(v) if v.prawda() => v,
        _ => return Ok(None),
    };
    match wyj {
        Dane::Dict(m) => match m.get("plik") {
            None | Some(Dane::Null) => Ok(None),
            Some(Dane::Str(s)) => Ok(Some(s.clone())),
            Some(Dane::Path(p)) => Ok(Some(edytor::tekst_sciezki(p))),
            Some(inne) => Ok(Some(inne.tekst())),
        },
        inne => Err(traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_dane(inne)),
        )),
    }
}

fn zawiera_ciecie(v: &Value) -> Result<bool, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m.contains_key("ciecie")),
        Value::Array(a) => Ok(a.iter().any(|x| x.as_str() == Some("ciecie"))),
        Value::String(s) => Ok(s.contains("ciecie")),
        inne => Err(traceback(
            "TypeError",
            format!(
                "argument of type '{}' is not iterable",
                fjson::typ_pythona(inne)
            ),
        )),
    }
}

fn film_z_pola(
    pola: &Map<String, Value>,
    edl: &Dane,
    wymagaj: bool,
    komunikat: &str,
) -> Result<PathBuf, BladSkryptu> {
    if let Some(s) = tekst_opt(pola, "film") {
        return Ok(sciezka(&s));
    }
    let wyj_s = wyjscie_plik(edl)?.unwrap_or_default();
    if wymagaj && wyj_s.is_empty() {
        return Err(BladSkryptu::SystemExit(komunikat.to_owned()));
    }
    Ok(sciezka(&wyj_s))
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    let t0 = Instant::now();
    if cmd == "plan" {
        let plik = tekst_wymagany(&pola, "plik")?;
        let o = tekst_wymagany(&pola, "o")?;
        let src = sciezka(&plik);
        if !src.is_file() {
            return Err(BladSkryptu::SystemExit(format!(
                "Brak pliku: {}",
                edytor::tekst_sciezki(&src)
            )));
        }
        wl::need("ffmpeg")?;
        let info_v = probe(&src)?;
        let info = edytor::dane_z_json(&info_v);
        let slowa_arg = tekst_opt(&pola, "slowa");
        let mowa: Dane = if let Some(slowa_path) = slowa_arg {
            let words = wczytaj_slowa(&sciezka(&slowa_path))?;
            let silences: Vec<Dane> = Vec::new();
            let duration_val = f64_pole(&info, "duration")?;
            let cisze_vec: Vec<Dane> = if info.get("audio").is_some_and(Dane::prawda) {
                cisze(&src)?
            } else {
                Vec::new()
            };
            edytor::speech_data(
                &words,
                &silences,
                Some(duration_val),
                Some(cisze_vec.as_slice()),
                24.0,
                &[],
            )
        } else {
            let d = mowa_nagrania(&src, flaga(&pola, "od_nowa"))?;
            edytor::dane_z_json(&d)
        };
        let words = lista_pole(&mowa, "words")?;
        let dur = match mowa.get("duration").filter(|v| v.prawda()) {
            Some(v) => wartosc_f64(v)?,
            None => f64_pole(&info, "duration")?,
        };
        if words.is_empty() {
            return Err(BladSkryptu::SystemExit(
                "Brak słów: nagranie bez mowy albo transkrypcja pusta.".into(),
            ));
        }
        let liczba_slow = words.len();
        let cisza = pola
            .get("cisza")
            .and_then(Value::as_f64)
            .unwrap_or(edytor::CISZA);
        let bez_dubli = flaga(&pola, "bez_dubli");
        let wypelniacze = flaga(&pola, "wypelniacze");
        let dec = edytor::plan_decyzji(&words, dur, cisza, !bez_dubli, wypelniacze);
        let mut ust = IndexMap::new();
        ust.insert("cisza".to_owned(), Dane::Float(cisza));
        ust.insert("prog_db".to_owned(), Dane::Int(edytor::SILENCE_DB));
        ust.insert(
            "zapas".to_owned(),
            Dane::List(vec![
                Dane::Float(edytor::ZAPAS_MIN),
                Dane::Float(edytor::ZAPAS_MAX),
            ]),
        );
        ust.insert("fade".to_owned(), Dane::Float(FADE));
        ust.insert("duble".to_owned(), Dane::Bool(!bez_dubli));
        ust.insert("wypelniacze".to_owned(), Dane::Bool(wypelniacze));
        let fps_dane = info
            .get("video")
            .filter(|v| v.prawda())
            .and_then(|v| v.get("fps"))
            .filter(|v| v.prawda())
            .cloned()
            .unwrap_or(Dane::Int(0));
        let silences_opt = match mowa.get("silences") {
            Some(Dane::List(l)) => Some(l.clone()),
            Some(Dane::Tuple(l)) => Some(l.clone()),
            _ => None,
        };
        let src_abs = edytor::resolve_sciezki(&src);
        let mut edl = nowy_edl(
            &as_posix(&src_abs),
            dur,
            fps_dane,
            words,
            dec,
            Dane::Dict(ust),
            silences_opt,
        )?;
        let out = sciezka(&o);
        edl.set(
            "plik",
            Dane::Str(as_posix(&edytor::resolve_sciezki(&out))),
        );
        zapisz(&out, &mut edl)?;
        let mut m = IndexMap::new();
        m.insert("edl".to_owned(), Dane::Str(as_posix(&out)));
        m.insert("slowa".to_owned(), Dane::Int(liczba_slow as i64));
        if let Some(Dane::Dict(w)) = edl.get("wynik") {
            for (k, v) in w {
                m.insert(k.clone(), v.clone());
            }
        }
        wypisz(&Dane::Dict(m), t0);
        return Ok(0);
    }
    let path = sciezka(&tekst_wymagany(&pola, "edl")?);
    let mut edl = wczytaj(&path)?;
    match cmd.as_str() {
        "tekst" => {
            przelicz(&mut edl)?;
            let txt = tekst(&edl)?;
            if let Some(o) = tekst_opt(&pola, "o") {
                let p = sciezka(&o);
                zapisz_tekst_jak_write_text(&p, &txt)?;
            }
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(txt.as_bytes());
            let _ = out.flush();
            Ok(0)
        }
        "usun" => {
            let spec = tekst_wymagany(&pola, "slowa")?;
            let powod = pola
                .get("powod")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let n = lista_pole(&edl, "slowa")?.len() as i64;
            let zakresy = zakresy_slow(&spec, n)?;
            let mut nowe: Vec<Dane> = Vec::new();
            for (i, j) in zakresy {
                let d = usun_slowa(&mut edl, i, j, &powod)?;
                nowe.push(Dane::Int(wartosc_i64(pole(&d, "id")?)?));
            }
            zapisz(&path, &mut edl)?;
            let mut m = IndexMap::new();
            m.insert("dodane".to_owned(), Dane::List(nowe));
            if let Some(Dane::Dict(w)) = edl.get("wynik") {
                for (k, v) in w {
                    m.insert(k.clone(), v.clone());
                }
            }
            wypisz(&Dane::Dict(m), t0);
            Ok(0)
        }
        "przywroc" => {
            let zm: Vec<Dane> = if let Some(spec) = tekst_opt(&pola, "slowa") {
                let n = lista_pole(&edl, "slowa")?.len() as i64;
                let zakresy = zakresy_slow(&spec, n)?;
                let mut zm = Vec::new();
                for (i, j) in zakresy {
                    for id in przywroc_slowa(&mut edl, i, j)? {
                        zm.push(Dane::Int(id));
                    }
                }
                zm
            } else {
                let decyzja = pola
                    .get("decyzja")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        traceback("AttributeError", "'NoneType' object has no attribute 'split'")
                    })?;
                let mut ids: Vec<i64> = Vec::new();
                for x in decyzja.split(',') {
                    if !system::py_strip(x).is_empty() {
                        ids.push(int_py(x)?);
                    }
                }
                przywroc_decyzje(&mut edl, &ids)?
                    .into_iter()
                    .map(Dane::Int)
                    .collect()
            };
            zapisz(&path, &mut edl)?;
            let mut m = IndexMap::new();
            m.insert("wylaczone".to_owned(), Dane::List(zm));
            if let Some(Dane::Dict(w)) = edl.get("wynik") {
                for (k, v) in w {
                    m.insert(k.clone(), v.clone());
                }
            }
            wypisz(&Dane::Dict(m), t0);
            Ok(0)
        }
        "zloz" => {
            wl::need("ffmpeg")?;
            przelicz(&mut edl)?;
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let wynik = zloz(&mut edl, &out)?;
            zapisz(&path, &mut edl)?;
            wypisz(&wynik, t0);
            Ok(0)
        }
        "projekt" => {
            let film = film_z_pola(
                &pola,
                &edl,
                true,
                "Podaj --film (albo najpierw `zloz`): projekt leży obok filmu, nie obok nagrania.",
            )?;
            let pp = edytor::project_path(&film);
            if pp.is_file() && !flaga(&pola, "nadpisz") {
                let tekst = przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10)?;
                let v = parsuj_json(&tekst)?;
                if !zawiera_ciecie(&v)? {
                    return Err(BladSkryptu::SystemExit(format!(
                        "{} nie powstał z edl (zmiany w edytorze): --nadpisz, jeśli na pewno",
                        edytor::tekst_sciezki(&pp)
                    )));
                }
            }
            let napisy_arg: Option<String> = match pola.get("napisy") {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Null) if flaga_podana(argv, "--napisy") => Some(String::new()),
                _ => None,
            };
            let slowa = if let Some(napisy) = napisy_arg {
                let wyj = wyjscie_plik(&edl)?;
                let sp: Option<PathBuf> = if !napisy.is_empty() {
                    Some(sciezka(&napisy))
                } else {
                    match wyj.filter(|s| !s.is_empty()) {
                        Some(w) => {
                            let p = sciezka(&w);
                            Some(nazwa_ze_stem(&p, ".slowa.json"))
                        }
                        None => None,
                    }
                };
                let Some(sp) = sp.filter(|p| p.is_file()) else {
                    return Err(BladSkryptu::SystemExit(
                        "--napisy: brak słów filmu (najpierw `zloz` albo podaj plik *.slowa.json)"
                            .into(),
                    ));
                };
                Some(wczytaj_slowa(&sp)?)
            } else {
                None
            };
            przelicz(&mut edl)?;
            let src_path = sciezka(&pole(&edl, "zrodlo")?.tekst());
            let info = util::probe_edytor(&src_path);
            let format = pola
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or("orig");
            let x = pola.get("x").and_then(Value::as_f64);
            let rozmyte = flaga(&pola, "rozmyte");
            let platforma = pola.get("platforma").and_then(Value::as_str);
            let mut proj = projekt_z_edl(
                &edl,
                &info,
                format == "9:16",
                x,
                rozmyte,
                slowa.as_deref(),
                platforma,
            )?;
            projekt::save(&film, &mut proj)?;
            let klipy = lista_pole(&proj, "clips")?.len();
            let napisy_n = lista_pole(&proj, "texts")?.len();
            let canvas = pole(&proj, "canvas")?;
            let kadr = format!(
                "{}×{}",
                pole(canvas, "w")?.tekst(),
                pole(canvas, "h")?.tekst()
            );
            let sek = edytor::zaokraglij(projekt::total(&proj), 2);
            let mut m = IndexMap::new();
            m.insert("projekt".to_owned(), Dane::Str(as_posix(&pp)));
            m.insert("klipy".to_owned(), Dane::Int(klipy as i64));
            m.insert("napisy".to_owned(), Dane::Int(napisy_n as i64));
            m.insert("kadr".to_owned(), Dane::Str(kadr));
            m.insert("sek".to_owned(), Dane::Float(sek));
            wypisz(&Dane::Dict(m), t0);
            Ok(0)
        }
        "sprawdz" => {
            let film = film_z_pola(&pola, &edl, false, "")?;
            if !film.is_file() {
                return Err(BladSkryptu::SystemExit(
                    "Podaj --film albo najpierw `zloz`.".into(),
                ));
            }
            let wynik = sprawdz(&edl, &film)?;
            if let Some(kontrola) = tekst_opt(&pola, "kontrola") {
                wl::dopisz_kontrole(
                    &sciezka(&kontrola),
                    "ciecie",
                    &edytor::json_z_dane(&wynik),
                )?;
            }
            let ok = wynik.get("ok").is_some_and(Dane::prawda);
            wypisz(&wynik, t0);
            Ok(if ok { 0 } else { 1 })
        }
        inne => Err(traceback("KeyError", format!("'{inne}'"))),
    }
}

/// Uruchamia `ciecie.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(BladSkryptu::Traceback { typ, tekst }) if typ == "FFError" => {
            eprintln!("✗ {tekst}");
            1
        }
        Err(blad) => wypisz_blad(&blad),
    }
}
