//! `jarvo skrypt napisy`: napisy PL do gotowego nagrania (SRT/ASS, wypalanie, kontrola, tłumaczenie).

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, tekst_pythona};
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane, ZasadyNapisy};
use crate::wideo_lib::{self, SubStyle, Word};

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/napisy.json")).expect("schemat napisy.json"));
static SCHEMAT_SPRAWDZ: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/napisy-sprawdz.json")).expect("schemat napisy-sprawdz.json")
});
static SCHEMAT_TLUMACZENIE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/napisy-tlumaczenie.json")).expect("schemat napisy-tlumaczenie.json")
});

fn p_str(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn p_f64(pola: &Map<String, Value>, klucz: &str) -> Option<f64> {
    pola.get(klucz).and_then(Value::as_f64)
}

fn p_bool(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn blad_sys(e: std::io::Error, p: &Path) -> BladSkryptu {
    BladSkryptu::from(Blad::systemu(e, p))
}

fn czytaj_json(path: &Path) -> Result<Value, BladSkryptu> {
    let tekst = czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    parsuj_json(&tekst).map_err(BladSkryptu::from)
}

fn f64_z_value(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_i64().map(|x| x as f64)).unwrap_or(0.0)
}

fn wczytaj_glosariusz(path: &Path) -> Result<Dane, BladSkryptu> {
    let tekst = czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    if path.extension().and_then(OsStr::to_str).map(|s| s.to_lowercase()) == Some("json".to_owned()) {
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        let obj = v
            .as_object()
            .ok_or_else(|| traceback("AttributeError", "'list' object has no attribute 'items'"))?;
        let mut m = Map::new();
        for (k, v) in obj {
            m.insert(k.clone(), Value::String(tekst_pythona(v)));
        }
        return Ok(edytor::dane_z_json(&Value::Object(m)));
    }
    let mut m = Map::new();
    for ln in tekst.lines() {
        if ln.trim_start().starts_with('#') || !ln.contains('=') {
            continue;
        }
        let (k, v) = ln.split_once('=').unwrap();
        let k = k.trim();
        let v = v.trim();
        if !k.is_empty() && !v.is_empty() {
            m.insert(k.to_owned(), Value::String(v.to_owned()));
        }
    }
    Ok(edytor::dane_z_json(&Value::Object(m)))
}

fn pozycje_ciec(segs: &[Vec<f64>]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut t = 0.0;
    for (i, s) in segs.iter().enumerate() {
        if i + 1 == segs.len() {
            break;
        }
        if s.len() >= 2 {
            t += s[1] - s[0];
            out.push(edytor::zaokraglij(t, 3));
        }
    }
    out
}

fn segmenty_z_value(v: &Value) -> Vec<Vec<f64>> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_array().map(|p| p.iter().map(f64_z_value).collect::<Vec<f64>>()))
                .collect()
        })
        .unwrap_or_default()
}

fn slowa_wyjscia(words: &[Value], segs: &[Vec<f64>]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut t = 0.0;
    for seg in segs {
        if seg.len() < 2 {
            continue;
        }
        let a = seg[0];
        let b = seg[1];
        for w in words {
            let p = w.as_array().map(|x| x.as_slice()).unwrap_or(&[]);
            if p.len() < 3 {
                continue;
            }
            let s = f64_z_value(&p[0]);
            let e = f64_z_value(&p[1]);
            let sr = (s + e) / 2.0;
            if a <= sr && sr < b {
                let start = edytor::zaokraglij(t + (s.max(a) - a), 3);
                let end = edytor::zaokraglij(t + (e.min(b) - a), 3);
                out.push(json!([start, end, p[2].clone()]));
            }
        }
        t += b - a;
    }
    out
}

#[derive(Debug, Clone, Default)]
struct Opcje {
    fps: Option<f64>,
    ciecia: Option<String>,
    edl: Option<String>,
    prog: f64,
    o: Option<String>,
}

fn z_pol(pola: &Map<String, Value>) -> Opcje {
    Opcje {
        fps: p_f64(pola, "fps"),
        ciecia: p_str(pola, "ciecia"),
        edl: p_str(pola, "edl"),
        prog: p_f64(pola, "prog").unwrap_or(2.0),
        o: p_str(pola, "o"),
    }
}

fn os_filmu(a: &mut Opcje) -> Result<(f64, Vec<f64>), BladSkryptu> {
    let mut fps = a.fps;
    let mut ciecia: Vec<f64> = Vec::new();
    for x in a.ciecia.as_deref().unwrap_or("").split(',').map(str::trim) {
        if x.is_empty() {
            continue;
        }
        let Ok(t) = x.parse() else {
            return Err(BladSkryptu::SystemExit(format!(
                "--ciecia: liczby po przecinku, nie {}",
                system::repr_napisu(x)
            )));
        };
        ciecia.push(t);
    }
    if let Some(edl_path) = a.edl.clone() {
        let edl = czytaj_json(Path::new(&edl_path))?;
        let z_wyjscia = edl
            .get("wyjscie")
            .and_then(|w| w.get("ciecia"))
            .and_then(Value::as_array);
        if let Some(c) = z_wyjscia {
            ciecia = c.iter().map(f64_z_value).collect();
        } else if let Some(segs) = edl.get("segmenty") {
            ciecia = pozycje_ciec(&segmenty_z_value(segs));
        }
        if fps.is_none() {
            fps = edl.get("fps").and_then(Value::as_f64);
        }
    }
    Ok((fps.unwrap_or(24.0), ciecia))
}

fn slowa_z_json(path: &Path, a: &mut Opcje) -> Result<Vec<Dane>, BladSkryptu> {
    let d = czytaj_json(path)?;
    if let Some(obj) = d.as_object()
        && obj.contains_key("slowa")
    {
        if a.edl.is_none() {
            a.edl = Some(posix(path));
        }
        let slowa = obj.get("slowa").and_then(Value::as_array).cloned().unwrap_or_default();
        let segs_v = obj
            .get("wyjscie")
            .and_then(|w| w.get("segmenty"))
            .filter(|v| !v.is_null())
            .or_else(|| obj.get("segmenty"))
            .cloned()
            .unwrap_or(Value::Null);
        let segs = segmenty_z_value(&segs_v);
        let wyj = slowa_wyjscia(&slowa, &segs);
        let arr = Value::Array(wyj);
        return Ok(dane_lista(&arr));
    }
    let arr = d
        .as_array()
        .ok_or_else(|| traceback("TypeError", "'dict' object is not iterable"))?;
    let mut out = Vec::with_capacity(arr.len());
    for w in arr {
        let obj = w
            .as_object()
            .ok_or_else(|| traceback("AttributeError", "'list' object has no attribute 'get'"))?;
        let start = obj
            .get("start")
            .map(f64_z_value)
            .ok_or_else(|| traceback("KeyError", "'start'"))?;
        let end = obj
            .get("end")
            .map(f64_z_value)
            .ok_or_else(|| traceback("KeyError", "'end'"))?;
        let tekst = obj
            .get("text")
            .or_else(|| obj.get("word"))
            .map(tekst_pythona)
            .unwrap_or_default();
        let podzial = obj.get("podzial").is_some_and(jarvo_fundament::json::prawdziwa);
        out.push(Dane::List(vec![
            Dane::Float(start),
            Dane::Float(end),
            Dane::Str(tekst),
            Dane::Bool(podzial),
        ]));
    }
    Ok(out)
}

fn dane_lista(v: &Value) -> Vec<Dane> {
    match v {
        Value::Array(a) => a.iter().map(edytor::dane_z_json).collect(),
        _ => Vec::new(),
    }
}

fn raport(
    napisy: &[Dane],
    fps: f64,
    ciecia: &[f64],
    a: &Opcje,
    glos: Option<&[Dane]>,
    slowa: Option<&[Dane]>,
) -> Result<i32, BladSkryptu> {
    let r = edytor::sprawdz_napisy(
        napisy,
        fps,
        ciecia,
        slowa,
        edytor::NAPIS_ZNAKI,
        edytor::NAPIS_LINIE,
        edytor::NAPIS_CPS,
        edytor::NAPIS_MIN,
        edytor::NAPIS_MAX,
    );
    let mut v = edytor::json_z_dane(&r);
    let obj = v.as_object_mut().ok_or_else(|| traceback("TypeError", "not a dict"))?;
    if let Some(g) = glos {
        obj.insert(
            "glosariusz".to_owned(),
            Value::Array(g.iter().map(edytor::json_z_dane).collect()),
        );
    }
    if let Some(o) = &a.o {
        let tekst = edytor::to_srt(napisy);
        fs::write(o, tekst.as_bytes()).map_err(|e| blad_sys(e, Path::new(o)))?;
        obj.insert("srt".to_owned(), Value::String(posix(Path::new(o))));
    }
    let odsetek = obj.get("odsetek").map(f64_z_value).unwrap_or(0.0);
    let ma_glos = glos.is_some_and(|g| !g.is_empty());
    println!("{}", dumps(&v, false, false, Some(1)));
    Ok(i32::from(odsetek > a.prog || ma_glos))
}

fn cmd_sprawdz(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT_SPRAWDZ, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(b) => return Err(b.into()),
    };
    let mut a = z_pol(&pola);
    let plik = PathBuf::from(p_str(&pola, "plik").ok_or_else(|| traceback("KeyError", "'plik'"))?);
    let ext = plik.extension().and_then(OsStr::to_str).map(|s| s.to_lowercase());
    if ext.as_deref() == Some("srt") {
        let slowa = if let Some(sp) = p_str(&pola, "slowa") {
            Some(slowa_z_json(Path::new(&sp), &mut a)?)
        } else {
            None
        };
        let (fps, ciecia) = os_filmu(&mut a)?;
        let tekst = czytaj_tekst(&plik, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let napisy = edytor::parse_srt(&tekst, 5000)?;
        return raport(&napisy, fps, &ciecia, &a, None, slowa.as_deref());
    }
    let slowa = slowa_z_json(&plik, &mut a)?;
    let (fps, ciecia) = os_filmu(&mut a)?;
    let zasady = ZasadyNapisy {
        fps,
        ciecia: ciecia.clone(),
        ..Default::default()
    };
    let napisy = edytor::lines_from_words(&slowa, &zasady);
    raport(&napisy, fps, &ciecia, &a, None, None)
}

fn cmd_tlumaczenie(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT_TLUMACZENIE, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(b) => return Err(b.into()),
    };
    let mut a = z_pol(&pola);
    let zrodlo = PathBuf::from(p_str(&pola, "zrodlo").ok_or_else(|| traceback("KeyError", "'zrodlo'"))?);
    let przeklad = PathBuf::from(p_str(&pola, "przeklad").ok_or_else(|| traceback("KeyError", "'przeklad'"))?);
    let zr_tekst = czytaj_tekst(&zrodlo, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let zr = edytor::parse_srt(&zr_tekst, 5000)?;
    let tekst = czytaj_tekst(&przeklad, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    let teksty: Vec<String> = if przeklad.to_string_lossy().to_lowercase().ends_with(".json") {
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        v.as_array()
            .ok_or_else(|| traceback("TypeError", "'dict' object is not iterable"))?
            .iter()
            .map(tekst_pythona)
            .collect()
    } else {
        let re = Regex::new(r"\n\s*\n").unwrap();
        re.split(tekst.trim())
            .map(|b| system::py_strip(b).to_owned())
            .filter(|b| !b.is_empty())
            .collect()
    };
    let (fps, ciecia) = os_filmu(&mut a)?;
    let zasady = ZasadyNapisy {
        fps,
        ciecia: ciecia.clone(),
        ..Default::default()
    };
    let napisy = match edytor::napisy_przelozone(&zr, &teksty, &zasady) {
        Ok(n) => n,
        Err(e) => return Err(BladSkryptu::SystemExit(e.to_string())),
    };
    let glos = if let Some(gp) = p_str(&pola, "glosariusz") {
        let g = wczytaj_glosariusz(Path::new(&gp))?;
        let zrodlo_teksty: Vec<String> = zr
            .iter()
            .map(|x| x.get("text").map(Dane::tekst).unwrap_or_default())
            .collect();
        Some(edytor::bledy_glosariusza(&zrodlo_teksty, &teksty, &g))
    } else {
        None
    };
    raport(&napisy, fps, &ciecia, &a, glos.as_deref(), None)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    if argv.first().map(String::as_str) == Some("sprawdz") {
        return cmd_sprawdz(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("tlumaczenie") {
        return cmd_tlumaczenie(&argv[1..]);
    }
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(b) => return Err(b.into()),
    };
    wideo_lib::need("ffmpeg")?;
    let video = PathBuf::from(p_str(&pola, "plik").ok_or_else(|| traceback("KeyError", "'plik'"))?);
    if !video.exists() {
        return Err(BladSkryptu::SystemExit(format!("Brak pliku: {}", video.display())));
    }
    let words: Vec<Word> = if let Some(sp) = p_str(&pola, "slowa") {
        let v = czytaj_json(Path::new(&sp))?;
        let arr = v
            .as_array()
            .ok_or_else(|| traceback("TypeError", "'dict' object is not iterable"))?;
        let mut out = Vec::new();
        for w in arr {
            let obj = w
                .as_object()
                .ok_or_else(|| traceback("AttributeError", "'list' object has no attribute 'get'"))?;
            let start = obj
                .get("start")
                .map(f64_z_value)
                .ok_or_else(|| traceback("KeyError", "'start'"))?;
            let end = obj
                .get("end")
                .map(f64_z_value)
                .ok_or_else(|| traceback("KeyError", "'end'"))?;
            let tekst = obj
                .get("text")
                .or_else(|| obj.get("word"))
                .map(tekst_pythona)
                .unwrap_or_default();
            let podzial = obj.get("podzial").is_some_and(jarvo_fundament::json::prawdziwa);
            out.push(Word {
                start,
                end,
                text: tekst,
                podzial,
            });
        }
        out
    } else if let Some(sp) = p_str(&pola, "srt") {
        let tekst = czytaj_tekst(Path::new(&sp), Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let linie = wideo_lib::parse_srt(&tekst)?;
        wideo_lib::words_from_lines(&linie)
    } else {
        wideo_lib::transcribe_words(&video)?
    };
    if words.is_empty() {
        return Err(BladSkryptu::SystemExit("Brak słów (cisza albo pusty SRT).".to_owned()));
    }
    let info = wideo_lib::probe(&video)?;
    let info_v = info.get("video").and_then(Value::as_object);
    let fps = info_v
        .and_then(|m| m.get("fps"))
        .and_then(Value::as_f64)
        .unwrap_or(24.0);
    let srt_out = video.with_extension("srt");
    let srt_arg = p_str(&pola, "srt");
    let bez_zapisu = srt_arg
        .as_deref()
        .is_some_and(|s| abs_path(Path::new(s)) == abs_path(&srt_out));
    if !bez_zapisu {
        let tekst = wideo_lib::build_srt(&words, fps, &[]);
        fs::write(&srt_out, tekst.as_bytes()).map_err(|e| blad_sys(e, &srt_out))?;
    }
    let w = info_v
        .and_then(|m| m.get("width"))
        .and_then(Value::as_i64)
        .unwrap_or(1080);
    let h = info_v
        .and_then(|m| m.get("height"))
        .and_then(Value::as_i64)
        .unwrap_or(1920);
    let styl = p_str(&pola, "styl").unwrap_or_else(|| "karaoke".to_owned());
    let style = SubStyle {
        styl,
        font: p_str(&pola, "font").unwrap_or_else(|| "Inter".to_owned()),
        kolor: p_str(&pola, "kolor").unwrap_or_else(|| "#FFFFFF".to_owned()),
        akcent: p_str(&pola, "akcent").unwrap_or_else(|| "#FFD400".to_owned()),
        pozycja: p_str(&pola, "pozycja").unwrap_or_else(|| "dol".to_owned()),
        wielkie: !p_bool(&pola, "male"),
        rozmiar: p_f64(&pola, "rozmiar").unwrap_or(1.0),
        ..Default::default()
    };
    let ass = video.with_extension("ass");
    let pion = wideo_lib::napisy_w_pionie(w, h, p_str(&pola, "platforma").as_deref(), 58.0);
    let dol_px = pion.get("dol").and_then(Value::as_f64);
    let ass_tekst = wideo_lib::build_ass(w, h, &words, &style, None, dol_px, fps, &[])?;
    fs::write(&ass, ass_tekst.as_bytes()).map_err(|e| blad_sys(e, &ass))?;
    let mut result = json!({
        "srt": posix(&srt_out),
        "ass": posix(&ass),
        "slowa": words.len(),
    });
    if p_bool(&pola, "wypal") {
        let out = video.with_file_name(format!(
            "{}.napisy.mp4",
            video.file_stem().and_then(OsStr::to_str).unwrap_or("")
        ));
        let tmp = TmpDir::now();
        fs::copy(&ass, tmp.0.join("n.ass")).map_err(|e| blad_sys(e, &ass))?;
        let mut extra = wideo_lib::opcja_fontsdir(None);
        if let Some(fp) = p_str(&pola, "font_plik") {
            let fonts = tmp.0.join("fonts");
            fs::create_dir_all(&fonts).map_err(|e| blad_sys(e, &fonts))?;
            let cel = fonts.join(Path::new(&fp).file_name().unwrap_or_else(|| OsStr::new("font")));
            fs::copy(&fp, &cel).map_err(|e| blad_sys(e, Path::new(&fp)))?;
            extra = ":fontsdir=fonts".to_owned();
        }
        let audio = if !matches!(info.get("audio"), None | Some(Value::Null)) {
            vec!["-c:a".to_owned(), "copy".to_owned()]
        } else {
            Vec::new()
        };
        let sdr = wideo_lib::sdr(&video)?;
        let vf = wideo_lib::z_sdr(&sdr, &format!("ass=n.ass{extra}"));
        let kod = wideo_lib::koder_wideo(19, "medium", true, None)?;
        let mut args = vec!["ffmpeg".to_owned(), "-y".to_owned()];
        args.extend(kod.wejscie.iter().cloned());
        args.push("-i".to_owned());
        args.push(abs_path(&video).to_string_lossy().into_owned());
        args.push("-vf".to_owned());
        args.push(kod.obraz(&format!("{vf},{}", wideo_lib::TV_RANGE)));
        args.extend(kod.wyjscie.iter().cloned());
        args.extend(audio);
        args.extend(["-movflags".to_owned(), "+faststart".to_owned()]);
        args.push(abs_path(&out).to_string_lossy().into_owned());
        wideo_lib::run(&args, Some(tmp.0.as_path()), false)?;
        if let Some(obj) = result.as_object_mut() {
            obj.insert("wideo".to_owned(), Value::String(posix(&out)));
        }
    }
    println!("{}", dumps(&result, false, false, None));
    Ok(0)
}

fn posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn abs_path(p: &Path) -> PathBuf {
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

struct TmpDir(PathBuf);

impl TmpDir {
    fn now() -> TmpDir {
        let mut p = std::env::temp_dir();
        p.push(format!("jarvo-napisy-{}", std::process::id()));
        let _ = fs::create_dir_all(&p);
        TmpDir(p)
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Uruchamia `jarvo skrypt napisy` z argumentami `argv` (bez nazwy skryptu).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::{Katalog, lavfi};

    #[test]
    fn zla_liczba_w_cieciach_to_blad() {
        let os = |ciecia: &str| {
            os_filmu(&mut Opcje {
                ciecia: Some(ciecia.to_owned()),
                ..Default::default()
            })
        };
        assert_eq!(os("1, 2.5,").unwrap().1, [1.0, 2.5]);
        let Err(BladSkryptu::SystemExit(blad)) = os("1,x,3") else {
            panic!("zła wartość zniknęła po cichu");
        };
        assert!(blad.contains("'x'"), "{blad}");
    }

    /// Różnicę widać na maszynie, której pierwsza karta w /dev/dri nie koduje h264: tam film ma powstać na
    /// następnej karcie albo na procesorze.
    #[test]
    fn wypalenie_napisow_daje_film_na_kazdej_maszynie() {
        if crate::testowe::bez_ffmpeg() {
            return;
        }
        let t = Katalog::nowy();
        let (film, srt) = (t.sciezka().join("film.mp4"), t.sciezka().join("tekst.srt"));
        lavfi("testsrc=s=128x128:r=10:d=2", &[], &film);
        fs::write(&srt, "1\n00:00:00,200 --> 00:00:01,500\nDzień dobry\n").unwrap();
        let argv = [
            film.to_string_lossy().into_owned(),
            "--srt".to_owned(),
            srt.to_string_lossy().into_owned(),
            "--wypal".to_owned(),
        ];
        assert_eq!(main(&argv).unwrap(), 0);
        let info = wideo_lib::probe(&t.sciezka().join("film.napisy.mp4")).unwrap();
        assert_eq!(info["video"]["width"], 128);
    }
}
