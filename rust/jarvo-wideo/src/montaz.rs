//! `montaz.py`: montaż nagrań — cięcie fragmentów, kadr pod format, usuwanie ciszy, głośność, czysty głos,
//! stabilizacja nagrań z ręki i transkrypcja. Bez Pythona i PyO3.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::fundament::tekst as ftekst;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane};
use crate::twarze;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/montaz.json")).expect("schemat montaz.json"));
static RE_SILENCE_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_start: (-?[\d.]+)").expect("wzorzec silence_start"));
static RE_SILENCE_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_end: ([\d.]+)").expect("wzorzec silence_end"));
static RE_LOUDNORM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\{[^{}]*"input_i"[^{}]*\}"#).expect("wzorzec loudnorm"));
static RE_LM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(LM (-?\d+) (-?\d+) ").expect("wzorzec LM"));
static RE_ZDANIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?]$").expect("wzorzec końca zdania"));

const AAC: [&str; 8] = ["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-movflags", "+faststart"];

const ZBLIZENIE: (f64, f64) = (1.1, 1.2);

const ZM_AUDIO_KBPS: i64 = 128;
const ZM_ZAPAS: f64 = 0.95;
const ZM_MIN_KBPS: i64 = 300;

const STAB: [(&str, (i64, i64)); 3] = [("lekka", (4, 10)), ("srednia", (6, 15)), ("mocna", (9, 30))];
const DESHAKE: [(&str, i64); 3] = [("lekka", 16), ("srednia", 32), ("mocna", 64)];
const STAB_MAX: i64 = 1920;
const POMIAR_SZER: i64 = 640;
const ODSTRZ: &str = "unsharp=5:5:0.8:3:3:0.4";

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

#[derive(Debug)]
struct KatalogTymczasowy(PathBuf);

impl KatalogTymczasowy {
    fn sciezka(&self) -> &Path {
        &self.0
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn nowy_katalog_tmp(prefix: &str) -> Result<KatalogTymczasowy, BladSkryptu> {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let baza = std::env::temp_dir();
    for _ in 0..1000 {
        let n = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let czas = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let nazwa = format!(
            "{prefix}{:x}{:x}",
            std::process::id(),
            czas ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        );
        let p = baza.join(nazwa);
        let mut db = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            db.mode(0o700);
        }
        match db.create(&p) {
            Ok(()) => return Ok(KatalogTymczasowy(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BladSkryptu::from(Blad::systemu(e, &p))),
        }
    }
    Err(traceback("OSError", "No usable temporary directory name found"))
}

fn parse_f64_tekst(s: &str) -> Result<f64, BladSkryptu> {
    fjson::parsuj::<f64>(s).ok_or_else(|| {
        traceback(
            "ValueError",
            format!("could not convert string to float: {}", system::repr_napisu(s)),
        )
    })
}

fn float_value(v: &Value) -> Result<f64, BladSkryptu> {
    fjson::float_json(v).map_err(BladSkryptu::from)
}

fn int_value(v: &Value) -> Result<i64, BladSkryptu> {
    edytor::int_z_dane(&edytor::dane_z_json(v)).map_err(BladSkryptu::from)
}

fn wypisz_json(d: &Dane) {
    let v = edytor::json_z_dane(d);
    println!("{}", fjson::dumps(&v, false, false, None));
}

fn pole<'a>(d: &'a Dane, klucz: &str) -> Result<&'a Dane, BladSkryptu> {
    d.get(klucz)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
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

fn f64_pola(pola: &Map<String, Value>, klucz: &str, domyslna: f64) -> f64 {
    pola.get(klucz).and_then(Value::as_f64).unwrap_or(domyslna)
}

fn flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(fjson::prawdziwa)
}

fn ze_sufiksem(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

// ------------------------------------------------------------------ czas i cięcie

pub(crate) fn parse_time(s: &str) -> Result<f64, BladSkryptu> {
    let s = system::py_strip(s);
    if s.is_empty() {
        return Err(traceback("ValueError", "pusty czas"));
    }
    let mut val = 0.0f64;
    for p in s.split(':') {
        let replaced = p.replace(',', ".");
        let x = parse_f64_tekst(&replaced)?;
        val = val * 60.0 + x;
    }
    Ok(val)
}

pub(crate) fn parse_ranges(spec: &str) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        if system::py_strip(part).is_empty() {
            continue;
        }
        let (a, b) = match part.find('-') {
            Some(i) => (&part[..i], &part[i + 1..]),
            None => (part, ""),
        };
        let start = parse_time(a)?;
        let end = parse_time(b)?;
        if end <= start {
            return Err(BladSkryptu::SystemExit(format!(
                "Zakres {}: koniec przed początkiem",
                system::repr_napisu(part)
            )));
        }
        out.push((start, end));
    }
    Ok(out)
}

fn has_audio(path: &Path) -> Result<bool, BladSkryptu> {
    let p = probe(path)?;
    Ok(p.get("audio").is_some_and(fjson::prawdziwa))
}

pub(crate) fn pozycje_ciec(ranges: &[(f64, f64)]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut t = 0.0f64;
    for &(a, b) in ranges.iter().take(ranges.len().saturating_sub(1)) {
        t += b - a;
        out.push(edytor::zaokraglij(t, 3));
    }
    out
}

pub(crate) fn cut(src: &Path, ranges: &[(f64, f64)], out: &Path) -> Result<PathBuf, BladSkryptu> {
    let audio = has_audio(src)?;
    let sdr_chain = sdr(src)?;
    let mut fc: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    for (i, &(a, b)) in ranges.iter().enumerate() {
        fc.push(format!(
            "[0:v]trim=start={a:.3}:end={b:.3},setpts=PTS-STARTPTS[v{i}]"
        ));
        labels.push(format!("[v{i}]"));
        if audio {
            let st = f64::max(0.0, b - a - 0.03);
            fc.push(format!(
                "[0:a]atrim=start={a:.3}:end={b:.3},asetpts=PTS-STARTPTS,afade=t=in:d=0.02,afade=t=out:st={st:.3}:d=0.03[a{i}]"
            ));
            labels.push(format!("[a{i}]"));
        }
    }
    let n = ranges.len();
    fc.push(format!(
        "{}concat=n={n}:v=1:a={}[vc]{}",
        labels.join(""),
        if audio { 1 } else { 0 },
        if audio { "[a]" } else { "" }
    ));
    let kod = wl::koder_wideo(19, "medium", true, None)?;
    fc.push(format!(
        "[vc]{}[v]",
        kod.obraz(&wl::z_sdr(&sdr_chain, wl::TV_RANGE))
    ));
    let mut maps: Vec<String> = vec!["-map".into(), "[v]".into()];
    if audio {
        maps.extend(["-map".into(), "[a]".into()]);
    }
    utworz_rodzica(out)?;
    let mut args: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-filter_complex".into(),
        fc.join(";"),
    ]);
    args.extend(maps);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend(AAC.iter().map(|s| (*s).to_owned()));
    args.push(edytor::tekst_sciezki(out));
    run(&args, None, true)?;
    Ok(out.to_path_buf())
}

pub(crate) fn ciecia_edl(path: &Path) -> Result<Vec<f64>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    let d = parsuj_json(&tekst)?;
    let obj = d.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                fjson::typ_pythona(&d)
            ),
        )
    })?;
    let ciecia_val = match obj.get("wyjscie") {
        Some(v) if fjson::prawdziwa(v) => match v.as_object() {
            Some(m) => m.get("ciecia"),
            None => {
                return Err(traceback(
                    "AttributeError",
                    format!(
                        "'{}' object has no attribute 'get'",
                        fjson::typ_pythona(v)
                    ),
                ));
            }
        },
        _ => None,
    };
    if let Some(cv) = ciecia_val.filter(|v| fjson::prawdziwa(v)) {
        let arr = cv.as_array().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(cv)),
            )
        })?;
        let mut out = Vec::with_capacity(arr.len());
        for t in arr {
            out.push(float_value(t)?);
        }
        return Ok(out);
    }
    let segs: Vec<(f64, f64)> = match obj.get("segmenty") {
        Some(v) if fjson::prawdziwa(v) => {
            let arr = v.as_array().ok_or_else(|| {
                traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(v)),
                )
            })?;
            let mut segs = Vec::with_capacity(arr.len());
            for s in arr {
                let l = s.as_array().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!("cannot unpack non-iterable {} object", fjson::typ_pythona(s)),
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
                segs.push((float_value(&l[0])?, float_value(&l[1])?));
            }
            segs
        }
        _ => Vec::new(),
    };
    Ok(pozycje_ciec(&segs))
}

pub(crate) fn kadr_za_twarza(
    src: &Path,
    w: i64,
    h: i64,
    x: f64,
    edl: Option<&Path>,
    zblizenie: f64,
) -> Result<(Option<Vec<twarze::KawalekKadru>>, Dane), BladSkryptu> {
    let info = probe(src)?;
    let video = info
        .get("video")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let w_src = int_value(video.get("width").ok_or_else(|| traceback("KeyError", "'width'"))?)?;
    let h_src = int_value(video.get("height").ok_or_else(|| traceback("KeyError", "'height'"))?)?;
    let dl = duration(src)?;
    let ciecia = if let Some(edl_path) = edl {
        ciecia_edl(edl_path)?
    } else {
        Vec::new()
    };
    let dane = twarze::wykryj_gdzies(src, &[(0.0, dl)], twarze::CO);
    let ma_twarz = dane.as_ref().is_some_and(|d| {
        d.get("probki").and_then(Value::as_array).is_some_and(|arr| {
            arr.iter().any(|p| {
                p.as_array()
                    .and_then(|a| a.get(1))
                    .is_some_and(fjson::prawdziwa)
            })
        })
    });
    let mut tor = Vec::new();
    let sceny: Vec<f64>;
    if let Some(d) = dane.as_ref().filter(|_| ma_twarz) {
        sceny = crate::klipy::sceny(src, 0.35)?;
        let probki = d
            .get("probki")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let co = d.get("co").and_then(Value::as_f64).unwrap_or(twarze::CO);
        let mut granice = sceny.clone();
        granice.extend(ciecia.iter().copied());
        tor = twarze::tor(&probki, &granice, co, twarze::LUKA)?;
    } else {
        sceny = Vec::new();
        eprintln!("uwaga: brak twarzy w nagraniu; kadr ze stałego --x");
    }
    if tor.is_empty() && zblizenie == 0.0 {
        let stats = Dane::slownik([("twarz", Dane::Null)]);
        return Ok((None, stats));
    }
    let kaw = twarze::droga(&tor, w_src, h_src, w, h, dl, &sceny, &ciecia, zblizenie, x);
    if !tor.is_empty() && (kaw.is_empty() || kaw.iter().any(|k| k.klucze.is_empty())) {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let (cw, ch) = twarze::okno(w_src, h_src, w, h, 1.0);
    let staly = (
        edytor::zaokraglij_do_int((w_src - cw) as f64 * x) as f64,
        edytor::zaokraglij_do_int((h_src - ch) as f64 / 2.0) as f64,
        cw as f64,
        ch as f64,
    );
    let (n, przed) = twarze::ucieta(&tor, |_t| staly, w_src, h_src);
    let (_, po) = twarze::ucieta(
        &tor,
        |t| match twarze::pozycja(&kaw, t) {
            Ok((l, g, kw, kh)) => (l, g, kw as f64, kh as f64),
            Err(_) => (0.0, 0.0, 0.0, 0.0),
        },
        w_src,
        h_src,
    );
    let proc_val = |k: usize| -> Dane {
        if n == 0 {
            Dane::Null
        } else {
            Dane::Float(edytor::zaokraglij(100.0 * k as f64 / n as f64, 1))
        }
    };
    let twarz_d = Dane::slownik([
        ("probek", Dane::Int(tor.len() as i64)),
        ("z_twarza", Dane::Int(n as i64)),
        ("ucieta_staly_x_proc", proc_val(przed)),
        ("ucieta_proc", proc_val(po)),
    ]);
    let stats = Dane::slownik([
        ("twarz", twarz_d),
        ("sceny", Dane::Int(sceny.len() as i64)),
        (
            "zblizen",
            Dane::Int(kaw.iter().filter(|k| k.zoom > 1.0).count() as i64),
        ),
    ]);
    Ok((Some(kaw), stats))
}

pub(crate) fn reframe(
    src: &Path,
    out: &Path,
    fmt: &str,
    x: f64,
    mode: &str,
    twarz: bool,
    edl: Option<&Path>,
    zblizenie: f64,
) -> Result<(PathBuf, Dane), BladSkryptu> {
    let (w, h) = wl::parse_format(fmt)?;
    let x = x.min(1.0).max(0.0);
    let sdr_chain = sdr(src)?;
    let kod = wl::koder_wideo(19, "medium", true, None)?;
    let mut kaw: Option<Vec<twarze::KawalekKadru>> = None;
    let mut stats = Dane::pusty();
    let mut zblizenie = zblizenie;
    if zblizenie != 0.0 {
        if edl.is_none() {
            return Err(BladSkryptu::SystemExit(
                "--zblizenie potrzebuje --edl edl.json (cięcia filmu)".into(),
            ));
        }
        zblizenie = zblizenie.min(ZBLIZENIE.1).max(ZBLIZENIE.0);
    }
    if (twarz || zblizenie != 0.0) && mode == "rozmyte" {
        return Err(BladSkryptu::SystemExit(
            "--twarz i --zblizenie tylko z --tryb przytnij (rozmyte pokazuje całe ujęcie)".into(),
        ));
    }
    if twarz || zblizenie != 0.0 {
        let (k, s) = kadr_za_twarza(src, w, h, x, edl, zblizenie)?;
        kaw = k;
        stats = s;
    }
    let mut tmp_guard: Option<KatalogTymczasowy> = None;
    let fc: String;
    if let Some(k) = kaw.as_ref().filter(|k| !k.is_empty()) {
        let tmp = nowy_katalog_tmp("kadr-")?;
        let plik = tmp.sciezka().join("kadr.txt");
        zapisz_tekst_jak_write_text(&plik, &twarze::polecenia(k))?;
        let sciezka_filtra = wl::sciezka_filtra(&plik)?;
        let filtr = twarze::filtr_kadru(k, &sciezka_filtra)?;
        let zs = wl::z_sdr("setsar=1", &sdr_chain);
        fc = format!(
            "[0:v]{filtr},scale={w}:{h}:flags=lanczos,{zs},{}[v]",
            kod.obraz(wl::TV_RANGE)
        );
        tmp_guard = Some(tmp);
    } else if mode == "rozmyte" {
        let zs = wl::z_sdr("setsar=1", &sdr_chain);
        fc = format!(
            "[0:v]split[a][b];[a]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur=24:2,eq=brightness=-0.08[bg];[b]scale={w}:{h}:force_original_aspect_ratio=decrease[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,{zs},{}[v]",
            kod.obraz(wl::TV_RANGE)
        );
    } else {
        let zs = wl::z_sdr("setsar=1", &sdr_chain);
        fc = format!(
            "[0:v]scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,crop={w}:{h}:x=(iw-{w})*{x:.3}:y=(ih-{h})/2,{zs},{}[v]",
            kod.obraz(wl::TV_RANGE)
        );
    }
    let mut maps: Vec<String> = vec!["-map".into(), "[v]".into()];
    if has_audio(src)? {
        maps.extend(["-map".into(), "0:a".into()]);
    }
    utworz_rodzica(out)?;
    let mut args: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-filter_complex".into(),
        fc,
    ]);
    args.extend(maps);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend(AAC.iter().map(|s| (*s).to_owned()));
    args.push(edytor::tekst_sciezki(out));
    let wynik = run(&args, None, true);
    drop(tmp_guard);
    wynik?;
    Ok((out.to_path_buf(), stats))
}

// ------------------------------------------------------------------ cisza, głośność, głos

fn silences(src: &Path, thresh_db: f64, min_len: f64) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let args = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        format!(
            "silencedetect=noise={}dB:d={}",
            edytor::py_float_str(thresh_db),
            edytor::py_float_str(min_len)
        ),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut ss = Vec::new();
    for m in RE_SILENCE_START.captures_iter(&stderr) {
        if let Some(x) = m.get(1) {
            ss.push(parse_f64_tekst(x.as_str())?);
        }
    }
    let mut se = Vec::new();
    for m in RE_SILENCE_END.captures_iter(&stderr) {
        if let Some(x) = m.get(1) {
            se.push(parse_f64_tekst(x.as_str())?);
        }
    }
    let dur = duration(src)?;
    let mut out_sil = Vec::with_capacity(ss.len());
    for (i, s) in ss.into_iter().enumerate() {
        out_sil.push((
            f64::max(0.0, s),
            se.get(i).copied().unwrap_or(dur),
        ));
    }
    Ok(out_sil)
}

pub(crate) fn remove_silence(
    src: &Path,
    out: &Path,
    thresh_db: f64,
    min_len: f64,
    pad: f64,
) -> Result<(PathBuf, Dane), BladSkryptu> {
    if !has_audio(src)? {
        return Err(BladSkryptu::SystemExit(
            "Nagranie bez dźwięku: nie ma czego wycinać.".into(),
        ));
    }
    let dur = duration(src)?;
    let sil = silences(src, thresh_db, min_len)?;
    let mut keep: Vec<(f64, f64)> = Vec::new();
    let mut t = 0.0f64;
    for (s, e) in sil {
        let a = t;
        let b = s + pad;
        if b - a > 0.15 {
            keep.push((a, f64::min(b, dur)));
        }
        t = f64::max(t, e - pad);
    }
    if dur - t > 0.15 {
        keep.push((t, dur));
    }
    if keep.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "Całe nagranie to cisza (sprawdź --prog).".into(),
        ));
    }
    cut(src, &keep, out)?;
    let kept: f64 = keep.iter().map(|(a, b)| b - a).sum();
    let stats = Dane::slownik([
        ("przed_s", Dane::Float(edytor::zaokraglij(dur, 2))),
        ("po_s", Dane::Float(edytor::zaokraglij(kept, 2))),
        (
            "wyciete_s",
            Dane::Float(edytor::zaokraglij(dur - kept, 2)),
        ),
        ("fragmenty", Dane::Int(keep.len() as i64)),
        (
            "ciecia",
            Dane::List(
                pozycje_ciec(&keep)
                    .into_iter()
                    .map(Dane::Float)
                    .collect(),
            ),
        ),
    ]);
    Ok((out.to_path_buf(), stats))
}

fn klucz_json<'a>(v: &'a Value, k: &str) -> Result<&'a Value, BladSkryptu> {
    match v {
        Value::Object(m) => m
            .get(k)
            .ok_or_else(|| traceback("KeyError", format!("'{k}'"))),
        inne => Err(traceback(
            "TypeError",
            format!(
                "'{}' object is not subscriptable",
                fjson::typ_pythona(inne)
            ),
        )),
    }
}

pub(crate) fn loudness(src: &Path, out: &Path, target: f64) -> Result<(PathBuf, Dane), BladSkryptu> {
    let args = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        format!(
            "loudnorm=I={}:TP=-1.5:LRA=11:print_format=json",
            edytor::py_float_str(target)
        ),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let first = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
    let stderr = String::from_utf8_lossy(&first.stderr);
    let Some(m) = RE_LOUDNORM.find(&stderr) else {
        return Err(BladSkryptu::SystemExit(
            "Pomiar głośności nie powiódł się (brak dźwięku?).".into(),
        ));
    };
    let meas = parsuj_json(m.as_str())?;
    let input_i = fjson::tekst_pythona(klucz_json(&meas, "input_i")?);
    let input_tp = fjson::tekst_pythona(klucz_json(&meas, "input_tp")?);
    let input_lra = fjson::tekst_pythona(klucz_json(&meas, "input_lra")?);
    let input_thresh = fjson::tekst_pythona(klucz_json(&meas, "input_thresh")?);
    let target_offset = fjson::tekst_pythona(klucz_json(&meas, "target_offset")?);
    let af = format!(
        "loudnorm=I={}:TP=-1.5:LRA=11:measured_I={input_i}:measured_TP={input_tp}:measured_LRA={input_lra}:measured_thresh={input_thresh}:offset={target_offset}:linear=true,alimiter=limit=0.79:level=false:attack=1:release=50,aresample=48000",
        edytor::py_float_str(target)
    );
    utworz_rodzica(out)?;
    let args2: Vec<String> = vec![
        "ffmpeg".into(),
        "-y".into(),
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-af".into(),
        af,
        "-c:v".into(),
        "copy".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-movflags".into(),
        "+faststart".into(),
        edytor::tekst_sciezki(out),
    ];
    run(&args2, None, true)?;
    let stats = Dane::slownik([
        ("przed_lufs", Dane::Float(parse_f64_tekst(&input_i)?)),
        ("cel_lufs", Dane::Float(target)),
    ]);
    Ok((out.to_path_buf(), stats))
}

pub(crate) fn voice(src: &Path, out: &Path, poziom: &str) -> Result<(PathBuf, Dane), BladSkryptu> {
    if !has_audio(src)? {
        return Err(BladSkryptu::SystemExit("Nagranie nie ma dźwięku.".into()));
    }
    let dur = duration(src)?;
    let args = edytor::szum_cmd(src, "ffmpeg", 0.0, edytor::SZUM_MAX);
    let r = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
    let stderr = String::from_utf8_lossy(&r.stderr);
    let tlo = if r.status.success() {
        edytor::szum_z_logu(&stderr)
    } else {
        None
    };
    let poziom = if poziom == "auto" {
        edytor::glos_auto(tlo)
    } else {
        poziom.to_owned()
    };
    let (wej, chain) = edytor::glos_wejscie(0.0, dur, Some(poziom.as_str()), tlo);
    utworz_rodzica(out)?;
    let mut args2: Vec<String> = vec![
        "ffmpeg".into(),
        "-y".into(),
        "-i".into(),
        edytor::tekst_sciezki(src),
    ];
    args2.extend(wej);
    args2.extend([
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-map".into(),
        "0:v?".into(),
        "-map".into(),
        "1:a:0".into(),
        "-af".into(),
        format!("asetpts=PTS-STARTPTS,{chain},aresample=48000,apad=whole_dur={dur:.3}"),
        "-c:v".into(),
        "copy".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-t".into(),
        format!("{dur:.3}"),
        "-movflags".into(),
        "+faststart".into(),
        edytor::tekst_sciezki(out),
    ]);
    run(&args2, None, true)?;
    let stats = Dane::slownik([
        ("poziom", Dane::Str(poziom)),
        (
            "tlo_db",
            tlo.map(Dane::Float).unwrap_or(Dane::Null),
        ),
    ]);
    Ok((out.to_path_buf(), stats))
}

pub(crate) fn fix(src: &Path, out: &Path, fps: Option<i64>) -> Result<PathBuf, BladSkryptu> {
    let audio: Vec<String> = if has_audio(src)? {
        vec!["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]
    } else {
        Vec::new()
    };
    let kod = wl::koder_wideo(18, "medium", true, None)?;
    let sdr_chain = sdr(src)?;
    let mut vf = wl::z_sdr(&sdr_chain, wl::TV_RANGE);
    let mut czas: Vec<String> = Vec::new();
    if let Some(fps) = fps.filter(|f| *f != 0) {
        let sek = duration(src)?;
        vf = format!("{},{}", wl::stala_klatka(fps, sek), vf);
        let klatki = edytor::zaokraglij_do_int(sek * fps as f64).max(1);
        czas = vec![
            "-t".into(),
            format!("{:.6}", klatki as f64 / fps as f64),
        ];
    }
    utworz_rodzica(out)?;
    let mut args: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-vf".into(),
        kod.obraz(&vf),
    ]);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend(audio);
    args.extend(czas);
    args.extend(["-movflags".into(), "+faststart".into()]);
    args.push(edytor::tekst_sciezki(out));
    run(&args, None, true)?;
    Ok(out.to_path_buf())
}

// ------------------------------------------------------------------ zmniejsz

pub(crate) fn kbps_zmniejsz(
    dur: f64,
    mb: Option<f64>,
    mbps: Option<f64>,
    audio: bool,
) -> Result<i64, BladSkryptu> {
    if let Some(mbps) = mbps.filter(|x| *x != 0.0) {
        return Ok(ZM_MIN_KBPS.max(edytor::zaokraglij_do_int(mbps * 1000.0)));
    }
    let mb = mb.ok_or_else(|| {
        traceback(
            "TypeError",
            "unsupported operand type(s) for *: 'NoneType' and 'int'",
        )
    })?;
    let audio_kbps = if audio {
        ZM_AUDIO_KBPS as f64
    } else {
        0.0
    };
    let kbps = mb * 8000.0 * ZM_ZAPAS / f64::max(dur, 0.1) - audio_kbps;
    if kbps < ZM_MIN_KBPS as f64 {
        return Err(BladSkryptu::SystemExit(format!(
            "{} MB na {dur:.1} s to za mało na obraz (najmniej {ZM_MIN_KBPS} kb/s), więc skróć film albo podnieś limit.",
            edytor::py_float_str(mb)
        )));
    }
    Ok(edytor::zaokraglij_do_int(kbps))
}

pub(crate) fn polecenie_zmniejsz(
    src: &Path,
    out: &Path,
    kbps: i64,
    audio: bool,
    sdr_chain: &str,
) -> Result<Vec<String>, BladSkryptu> {
    let kod = wl::koder_wideo(23, "medium", true, None)?;
    let rc: Vec<String> = vec![
        "-b:v".into(),
        format!("{kbps}k"),
        "-maxrate".into(),
        format!("{kbps}k"),
        "-bufsize".into(),
        format!("{}k", 2 * kbps),
    ];
    let wyj: Vec<String> = if kod.rodzaj == "vaapi" {
        let mut v: Vec<String> = vec![
            "-c:v".into(),
            "h264_vaapi".into(),
            "-rc_mode".into(),
            "VBR".into(),
        ];
        v.extend(rc);
        v.extend(["-filter_threads".into(), "2".into()]);
        v
    } else {
        let mut v: Vec<String> = vec![
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "medium".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
        ];
        v.extend(rc);
        v.extend(edytor::enc_limits());
        v
    };
    let dzwiek: Vec<String> = if audio {
        vec![
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{ZM_AUDIO_KBPS}k"),
            "-ar".into(),
            "48000".into(),
        ]
    } else {
        Vec::new()
    };
    let mut args: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(src),
        "-vf".into(),
        kod.obraz(&wl::z_sdr(sdr_chain, wl::TV_RANGE)),
    ]);
    args.extend(wyj);
    args.extend(dzwiek);
    args.extend(["-movflags".into(), "+faststart".into()]);
    args.push(edytor::tekst_sciezki(out));
    Ok(args)
}

pub(crate) fn zmniejsz(
    src: &Path,
    out: &Path,
    mb: Option<f64>,
    mbps: Option<f64>,
) -> Result<(PathBuf, Dane), BladSkryptu> {
    #[cfg(unix)]
    {
        // SAFETY: `nice` nie dotyka pamięci procesu, tylko obniża priorytet.
        unsafe {
            libc::nice(10);
        }
    }
    let dur = duration(src)?;
    let audio = has_audio(src)?;
    let mut kbps = kbps_zmniejsz(dur, mb, mbps, audio)?;
    let sdr_chain = sdr(src)?;
    utworz_rodzica(out)?;
    let polecenie = polecenie_zmniejsz(src, out, kbps, audio, &sdr_chain)?;
    run(&polecenie, None, true)?;
    if let Some(mb_val) = mb.filter(|m| *m != 0.0) {
        let size = fs::metadata(out)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, out)))?
            .len();
        if size as f64 > mb_val * 1e6 {
            if size == 0 {
                return Err(traceback("ZeroDivisionError", "division by zero"));
            }
            kbps = edytor::zaokraglij_do_int(
                kbps as f64 * mb_val * 1e6 * ZM_ZAPAS / size as f64,
            );
            let polecenie = polecenie_zmniejsz(src, out, kbps, audio, &sdr_chain)?;
            run(&polecenie, None, true)?;
        }
    }
    let size = fs::metadata(out)
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, out)))?
        .len();
    let koder = wl::koder_wideo(23, "medium", true, None)?.rodzaj;
    let mut stats = IndexMap::new();
    stats.insert(
        "mb".to_owned(),
        Dane::Float(edytor::zaokraglij(size as f64 / 1e6, 2)),
    );
    stats.insert("kbps_obrazu".to_owned(), Dane::Int(kbps));
    stats.insert(
        "sek".to_owned(),
        Dane::Float(edytor::zaokraglij(dur, 2)),
    );
    stats.insert("koder".to_owned(), Dane::Str(koder));
    if let Some(mb_val) = mb.filter(|m| *m != 0.0) {
        stats.insert("limit_mb".to_owned(), Dane::Float(mb_val));
    }
    Ok((out.to_path_buf(), Dane::Dict(stats)))
}

// ------------------------------------------------------------------ stabilizacja

pub(crate) fn ma_vidstab() -> Result<bool, BladSkryptu> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(stdout.contains("vidstabdetect") && stdout.contains("vidstabtransform"))
}

pub(crate) fn trf_ascii() -> Result<String, BladSkryptu> {
    // jak lru_cache(1) w Pythonie: wynik polecenia ffmpeg zapamiętany, błąd startu nie jest zapamiętywany
    static CACHE: OnceLock<String> = OnceLock::new();
    if let Some(s) = CACHE.get() {
        return Ok(s.clone());
    }
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "filter=vidstabdetect"])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let wynik = if stdout.contains("fileformat") {
        ":fileformat=ascii".to_owned()
    } else {
        String::new()
    };
    let _ = CACHE.set(wynik.clone());
    Ok(wynik)
}

fn mediana(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

pub(crate) fn ruch_z_trf(tekst: &str) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for line in ftekst::linie(tekst) {
        if !line.starts_with("Frame ") {
            continue;
        }
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for m in RE_LM.captures_iter(line) {
            let x = m
                .get(1)
                .and_then(|z| z.as_str().parse::<f64>().ok())
                .unwrap_or(0.0);
            let y = m
                .get(2)
                .and_then(|z| z.as_str().parse::<f64>().ok())
                .unwrap_or(0.0);
            xs.push(x);
            ys.push(y);
        }
        if xs.is_empty() {
            out.push((0.0, 0.0));
        } else {
            out.push((mediana(&mut xs), mediana(&mut ys)));
        }
    }
    out
}

pub(crate) fn drzenie_z_ruchu(ruch: &[(f64, f64)], szer: i64, okno: usize) -> f64 {
    if ruch.len() < 3 || szer <= 0 {
        return 0.0;
    }
    let mut xs = Vec::with_capacity(ruch.len());
    let mut ys = Vec::with_capacity(ruch.len());
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    for &(dx, dy) in ruch {
        sx += dx;
        sy += dy;
        xs.push(sx);
        ys.push(sy);
    }
    let n = xs.len();
    let mut suma = 0.0f64;
    for i in 0..n {
        let k = okno.min(i).min(n - 1 - i);
        let mut sxx = 0.0f64;
        let mut syy = 0.0f64;
        for j in (i - k)..=(i + k) {
            sxx += xs[j];
            syy += ys[j];
        }
        let denom = (2 * k + 1) as f64;
        let mx = sxx / denom;
        let my = syy / denom;
        suma += (xs[i] - mx).hypot(ys[i] - my);
    }
    edytor::zaokraglij(100.0 * suma / n as f64 / szer as f64, 3)
}

pub(crate) fn drzenie(path: &Path) -> Result<f64, BladSkryptu> {
    let tmp = nowy_katalog_tmp("tmp")?;
    let src_abs = edytor::resolve_sciezki(path);
    let filtr = format!(
        "scale={POMIAR_SZER}:-2,vidstabdetect=shakiness=8:result=ruch.trf{}",
        trf_ascii()?
    );
    let args = vec![
        "ffmpeg".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&src_abs),
        "-vf".to_owned(),
        filtr,
        "-an".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    run(&args, Some(tmp.sciezka()), true)?;
    let plik = tmp.sciezka().join("ruch.trf");
    let dane = fs::read(&plik).map_err(|e| BladSkryptu::from(Blad::systemu(e, &plik)))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(drzenie_z_ruchu(
        &ruch_z_trf(&tekst),
        POMIAR_SZER,
        15,
    ))
}

pub(crate) fn rada_drzenia(proc: f64) -> String {
    if proc < 0.15 {
        "stabilne: nie stabilizuj".to_owned()
    } else if proc < 0.5 {
        "lekkie drżenie: --sila lekka".to_owned()
    } else if proc < 1.5 {
        "z ręki: --sila srednia".to_owned()
    } else {
        "mocno trzęsie: --sila mocna".to_owned()
    }
}

fn stab_params(sila: &str) -> Result<(i64, i64), BladSkryptu> {
    STAB.iter()
        .find(|(k, _)| *k == sila)
        .map(|(_, v)| *v)
        .ok_or_else(|| traceback("KeyError", format!("'{}'", sila)))
}

fn deshake_param(sila: &str) -> Result<i64, BladSkryptu> {
    DESHAKE
        .iter()
        .find(|(k, _)| *k == sila)
        .map(|(_, v)| *v)
        .ok_or_else(|| traceback("KeyError", format!("'{}'", sila)))
}

pub(crate) fn stabilize(
    src: &Path,
    out: &Path,
    sila: &str,
    statyw: bool,
    zoom: f64,
    pomiar: bool,
) -> Result<(PathBuf, Dane), BladSkryptu> {
    let info = probe(src)?;
    let v = info
        .get("video")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .ok_or_else(|| BladSkryptu::SystemExit("Plik bez obrazu.".into()))?;
    let mut w = int_value(v.get("width").ok_or_else(|| traceback("KeyError", "'width'"))?)?;
    let mut h = int_value(v.get("height").ok_or_else(|| traceback("KeyError", "'height'"))?)?;
    let mut skala = String::new();
    if w.max(h) > STAB_MAX {
        let k = STAB_MAX as f64 / w.max(h) as f64;
        w = edytor::zaokraglij_do_int(w as f64 * k / 2.0) * 2;
        h = edytor::zaokraglij_do_int(h as f64 * k / 2.0) * 2;
        skala = format!("scale={w}:{h}:flags=lanczos");
    }
    let vidstab = ma_vidstab()?;
    let przed = if pomiar && vidstab {
        Some(drzenie(src)?)
    } else {
        None
    };
    let sdr_chain = sdr(src)?;
    let statyw_opt = if statyw { ":tripod=1" } else { "" };
    let out = edytor::resolve_sciezki(out);
    utworz_rodzica(&out)?;
    let tmp = nowy_katalog_tmp("tmp")?;
    let ruch: String;
    if vidstab {
        let (shak, wygl) = stab_params(sila)?;
        let mut det_parts: Vec<String> = Vec::new();
        if !skala.is_empty() {
            det_parts.push(skala.clone());
        }
        det_parts.push(format!(
            "vidstabdetect=shakiness={shak}:accuracy=15:result=ruch.trf{statyw_opt}"
        ));
        let src_abs = edytor::resolve_sciezki(src);
        let args = vec![
            "ffmpeg".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(&src_abs),
            "-vf".to_owned(),
            det_parts.join(","),
            "-an".to_owned(),
            "-f".to_owned(),
            "null".to_owned(),
            "-".to_owned(),
        ];
        run(&args, Some(tmp.sciezka()), true)?;
        ruch = format!(
            "vidstabtransform=input=ruch.trf:smoothing={wygl}:optzoom=1:zoom={}:interpol=bilinear{statyw_opt}",
            edytor::py_g(zoom)
        );
    } else {
        let r = deshake_param(sila)?;
        ruch = format!("deshake=rx={r}:ry={r}");
    }
    let mut vf_parts: Vec<String> = Vec::new();
    if !skala.is_empty() {
        vf_parts.push(skala.clone());
    }
    if !sdr_chain.is_empty() {
        vf_parts.push(sdr_chain.clone());
    }
    vf_parts.push(ruch.clone());
    vf_parts.push(ODSTRZ.to_owned());
    vf_parts.push(wl::TV_RANGE.to_owned());
    let vf = vf_parts.join(",");
    let kod = wl::koder_wideo(19, "medium", true, None)?;
    let src_abs = edytor::resolve_sciezki(src);
    let mut args: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-i".into(),
        edytor::tekst_sciezki(&src_abs),
        "-vf".into(),
        kod.obraz(&vf),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
    ]);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend(AAC.iter().map(|s| (*s).to_owned()));
    args.push(edytor::tekst_sciezki(&out));
    run(&args, Some(tmp.sciezka()), true)?;
    drop(tmp);
    let mut stats = IndexMap::new();
    stats.insert("sila".to_owned(), Dane::Str(sila.to_owned()));
    let metoda = if vidstab { "vidstab" } else { "deshake" };
    stats.insert("metoda".to_owned(), Dane::Str(metoda.to_owned()));
    stats.insert("statyw".to_owned(), Dane::Bool(statyw));
    stats.insert("rozmiar".to_owned(), Dane::Str(format!("{w}x{h}")));
    stats.insert(
        "sek".to_owned(),
        Dane::Float(edytor::zaokraglij(duration(&out)?, 2)),
    );
    if let Some(przed) = przed {
        let po = drzenie(&out)?;
        stats.insert("drzenie_przed_proc".to_owned(), Dane::Float(przed));
        stats.insert("drzenie_po_proc".to_owned(), Dane::Float(po));
        if przed < 0.15 {
            stats.insert(
                "uwaga".to_owned(),
                Dane::Str(
                    "nagranie było prawie stabilne: zostaw oryginał, powiększenie kadru nic nie daje"
                        .to_owned(),
                ),
            );
        } else if po > 0.7 * przed {
            stats.insert(
                "uwaga".to_owned(),
                Dane::Str(
                    "drżenie spadło mało: obejrzyj (to może być ruch osoby, nie kamery); spróbuj --sila mocna albo --statyw"
                        .to_owned(),
                ),
            );
        }
    }
    Ok((out, Dane::Dict(stats)))
}

// ------------------------------------------------------------------ transkrypcja

pub(crate) fn transcript(src: &Path, outbase: &Path, every: f64) -> Result<Dane, BladSkryptu> {
    let words = wl::transcribe_words(src)?;
    utworz_rodzica(outbase)?;
    let slowa_path = ze_sufiksem(outbase, ".slowa.json");
    let txt_path = ze_sufiksem(outbase, ".txt");
    let mut arr = Vec::with_capacity(words.len());
    for w in &words {
        let mut m = Map::new();
        m.insert("start".to_owned(), json_float(w.start));
        m.insert("end".to_owned(), json_float(w.end));
        m.insert("text".to_owned(), Value::String(w.text.clone()));
        m.insert("podzial".to_owned(), Value::Bool(w.podzial));
        arr.push(Value::Object(m));
    }
    wl::write_json(&slowa_path, &Value::Array(arr))?;
    let mut lines: Vec<String> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut t0: Option<f64> = None;
    for w in &words {
        if t0.is_none() {
            t0 = Some(w.start);
        }
        cur.push(w.text.clone());
        let start = t0.unwrap_or(w.start);
        let delta = w.end - start;
        if delta >= every || (RE_ZDANIE.is_match(&w.text) && delta >= every / 2.0) {
            lines.push(format!("[{}] {}", mmss(start), cur.join(" ")));
            cur.clear();
            t0 = None;
        }
    }
    if let Some(start) = t0 {
        if !cur.is_empty() {
            lines.push(format!("[{}] {}", mmss(start), cur.join(" ")));
        }
    }
    let tekst = format!("{}\n", lines.join("\n"));
    zapisz_tekst_jak_write_text(&txt_path, &tekst)?;
    let stats = Dane::slownik([
        ("slowa", Dane::Int(words.len() as i64)),
        ("slowa_json", Dane::Str(as_posix(&slowa_path))),
        ("tekst", Dane::Str(as_posix(&txt_path))),
    ]);
    Ok(stats)
}

fn mmss(t: f64) -> String {
    let min = (t / 60.0).floor() as i64;
    let sek = t.rem_euclid(60.0);
    format!("{}:{:05.2}", min, sek)
}

// ------------------------------------------------------------------ główne

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    wl::need("ffmpeg")?;
    let plik = tekst_wymagany(&pola, "plik")?;
    let src = sciezka(&plik);
    if !src.exists() {
        return Err(BladSkryptu::SystemExit(format!(
            "Brak pliku: {}",
            edytor::tekst_sciezki(&src)
        )));
    }
    match cmd.as_str() {
        "wytnij" => {
            let zakresy = parse_ranges(&tekst_wymagany(&pola, "zakresy")?)?;
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let out = cut(&src, &zakresy, &out)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            m.insert(
                "sek".to_owned(),
                Dane::Float(edytor::zaokraglij(duration(&out)?, 2)),
            );
            m.insert(
                "ciecia".to_owned(),
                Dane::List(
                    pozycje_ciec(&zakresy)
                        .into_iter()
                        .map(Dane::Float)
                        .collect(),
                ),
            );
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "kadr" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let format = pola
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or("9:16")
                .to_owned();
            let x = f64_pola(&pola, "x", 0.5);
            let tryb = pola
                .get("tryb")
                .and_then(Value::as_str)
                .unwrap_or("przytnij")
                .to_owned();
            let tryb = if tryb == "rozmyte" {
                "rozmyte".to_owned()
            } else {
                "przytnij".to_owned()
            };
            let twarz = flaga(&pola, "twarz");
            let edl = tekst_opt(&pola, "edl").map(|s| sciezka(&s));
            let zblizenie = match pola.get("zblizenie") {
                Some(Value::Null) => 1.15,
                Some(v) => v.as_f64().unwrap_or(0.0),
                None => 0.0,
            };
            let (out, stats) =
                reframe(&src, &out, &format, x, &tryb, twarz, edl.as_deref(), zblizenie)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            m.insert("format".to_owned(), Dane::Str(format));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "cisza" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let (out, stats) = remove_silence(
                &src,
                &out,
                f64_pola(&pola, "prog", -35.0),
                f64_pola(&pola, "min", 0.5),
                f64_pola(&pola, "zapas", 0.12),
            )?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "glosnosc" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let (out, stats) = loudness(&src, &out, f64_pola(&pola, "lufs", -14.0))?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "glos" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let poziom = pola
                .get("poziom")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let (out, stats) = voice(&src, &out, poziom)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "stabilizuj" => {
            if flaga(&pola, "tylko_pomiar") {
                if !ma_vidstab()? {
                    return Err(BladSkryptu::SystemExit(
                        "FFmpeg bez vidstab: pomiar drżenia niedostępny.".into(),
                    ));
                }
                let proc = drzenie(&src)?;
                let m = Dane::slownik([
                    ("plik", Dane::Str(as_posix(&src))),
                    ("drzenie_proc", Dane::Float(proc)),
                    ("rada", Dane::Str(rada_drzenia(proc))),
                ]);
                wypisz_json(&m);
                return Ok(0);
            }
            let Some(o) = tekst_opt(&pola, "o") else {
                return Err(BladSkryptu::SystemExit(
                    "Podaj -o <wynik> (albo --tylko-pomiar).".into(),
                ));
            };
            let out = sciezka(&o);
            let sila = pola
                .get("sila")
                .and_then(Value::as_str)
                .unwrap_or("srednia");
            let statyw = flaga(&pola, "statyw");
            let zoom = f64_pola(&pola, "zoom", 0.0).max(0.0);
            let pomiar = !flaga(&pola, "bez_pomiaru");
            let (out, stats) = stabilize(&src, &out, sila, statyw, zoom, pomiar)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "zmniejsz" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let mb = pola.get("mb").and_then(Value::as_f64);
            let mbps = pola.get("mbps").and_then(Value::as_f64);
            let (out, stats) = zmniejsz(&src, &out, mb, mbps)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Dane::Dict(s) = stats {
                for (k, v) in s {
                    m.insert(k, v);
                }
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "napraw" => {
            let out = sciezka(&tekst_wymagany(&pola, "o")?);
            let fps = pola.get("fps").and_then(Value::as_i64);
            let out = fix(&src, &out, fps)?;
            let mut m = IndexMap::new();
            m.insert("plik".to_owned(), Dane::Str(as_posix(&out)));
            if let Some(fps_val) = fps.filter(|f| *f != 0) {
                m.insert("fps".to_owned(), Dane::Int(fps_val));
                m.insert(
                    "sek".to_owned(),
                    Dane::Float(edytor::zaokraglij(duration(&out)?, 3)),
                );
            }
            wypisz_json(&Dane::Dict(m));
            Ok(0)
        }
        "transkrypcja" => {
            let base = match tekst_opt(&pola, "o") {
                Some(o) => sciezka(&o),
                None => ze_sufiksem(&src, ""),
            };
            let co = f64_pola(&pola, "co", 20.0);
            let wynik = transcript(&src, &base, co)?;
            wypisz_json(&wynik);
            Ok(0)
        }
        inne => Err(traceback("KeyError", format!("'{inne}'"))),
    }
}

/// Uruchamia `montaz.py` z argumentami `argv` (bez nazwy skryptu).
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
