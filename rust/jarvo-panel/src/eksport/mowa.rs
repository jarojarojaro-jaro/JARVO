//! Analiza mowy i napisy z `hq/plugin/edytor.py`: `parse_silences`, `speech_data`, `mowa_v2`,
//! `lines_from_words` (zasady Netflix), duble, plan cięcia i krawędzie słów.

#![allow(dead_code)]

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::edytor::{BladEdycji, MAX_DURATION, speech_path};
use super::util::{fnum, float_py, py_round, py_round_int, str_py, tekst_sciezki};

pub const SILENCE_DB: i64 = -35;
pub const SILENCE_MIN: f64 = 0.35;
pub const CISZA_SLOWA: f64 = 0.08;
const NAPIS_ZNAKI: i64 = 42;
const NAPIS_LINIE: i64 = 2;
const NAPIS_CPS: f64 = 17.0;
const NAPIS_MIN: f64 = 0.83;
const NAPIS_MAX: f64 = 7.0;
const NAPIS_PRZERWA: i64 = 2;
const NAPIS_DOMKNIJ: i64 = 12;
const NAPIS_PAUZA: f64 = 0.8;
const NAPIS_WEJSCIE: f64 = 0.25;
const NAPIS_WYJSCIE: f64 = 0.5;
const PLAN_CISZA: f64 = 0.3;
const DOCIAGNIJ: f64 = 0.15;
const ZAPAS_MIN: f64 = 0.03;
const ZAPAS_MAX: f64 = 0.2;
const FRAZA: f64 = 0.25;
const DUBEL_SLOWA: usize = 20;
const DUBEL_ODSTEP: f64 = 6.0;
const W_SLOWIE: f64 = 0.01;

static FILLER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(y+|e+|ee+m*|m+|h?m+|ym+|em+|uh+m*|um+|eh+m*|ah+|yhm+|mhm+)\z")
        .expect("wzorzec wtrąceń")
});
static NONWORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W").expect("wzorzec \\W"));
static KONIEC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[.!?…](?:\n)?\z").expect("wzorzec końca zdania"));
static PRZECINEK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[,;:–—]["'”»)\]]*(?:\n)?\z"#).expect("wzorzec przecinka")
});
static SILENCE_START_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_start: (-?[\d.]+)").expect("wzorzec ciszy"));
static SILENCE_END_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_end: ([\d.]+)").expect("wzorzec końca ciszy"));
static NIE_NA_KONCU: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "a i o u w z we ze do na od po za ku przy przez pod nad bez dla przed między oraz lub albo ani czy ale lecz \
że żeby aby bo by gdy kiedy jeśli jeżeli niż jak nie który która które którzy którego której którym \
an the of to in on at for with from by into onto about as and or nor but if than that who which whose when \
where while because until since my your his her its our their"
        .split_whitespace()
        .collect()
});
static NOWA_FRAZA: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "a i ale bo że żeby aby gdy kiedy jeśli który która które którzy oraz lub albo czyli \
and but or because so when while if which who that where although"
        .split_whitespace()
        .collect()
});
static LICZEBNIKI: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen \
eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety hundred thousand jeden jedna dwa dwie trzy \
cztery pięć sześć siedem osiem dziewięć dziesięć jedenaście dwanaście dwadzieścia trzydzieści sto tysiąc"
        .split_whitespace()
        .collect()
});

#[derive(Clone, Debug)]
pub struct SlowoMowy {
    pub start: f64,
    pub end: f64,
    pub tekst: String,
    pub podzial: bool,
}

pub fn is_filler(word: &str) -> bool {
    let lower = word.to_lowercase();
    let w = NONWORD_RE.replace_all(&lower, "");
    !w.is_empty() && FILLER_RE.is_match(&w)
}

fn rdzen(slowo: &str) -> String {
    let lower = slowo.to_lowercase();
    NONWORD_RE.replace_all(&lower, "").into_owned()
}

fn slowo_norm(t: &str) -> String {
    rdzen(t)
}

fn koniec_zdania(s: &str) -> bool {
    KONIEC_RE.is_match(s)
}

fn przecinek(s: &str) -> bool {
    PRZECINEK_RE.is_match(s)
}

pub fn parse_silences(log: &str, duration: Option<f64>) -> Vec<Vec<f64>> {
    let mut out: Vec<Vec<f64>> = Vec::new();
    let mut start: Option<f64> = None;
    for line in log.lines() {
        if let Some(c) = SILENCE_START_RE.captures(line)
            && let Some(m) = c.get(1)
            && let Some(v) = jarvo_rdzen::fundament::json::parsuj::<f64>(m.as_str())
        {
            start = Some(v.max(0.0));
            continue;
        }
        if let Some(c) = SILENCE_END_RE.captures(line)
            && let Some(m) = c.get(1)
            && let Some(v) = jarvo_rdzen::fundament::json::parsuj::<f64>(m.as_str())
            && let Some(st) = start
        {
            out.push(vec![py_round(st, 3), py_round(v, 3)]);
            start = None;
        }
    }
    if let Some(st) = start
        && let Some(dur) = duration
        && dur != 0.0
    {
        out.push(vec![py_round(st, 3), py_round(dur, 3)]);
    }
    out.retain(|x| x[1] - x[0] > 0.05);
    out
}

pub fn cisze_cmd(src: &Path, ffmpeg: &str) -> Vec<String> {
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-threads".to_owned(),
        "2".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        format!("silencedetect=noise={SILENCE_DB}dB:d={CISZA_SLOWA}"),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

fn parse_words(words_val: &Value) -> Result<Vec<SlowoMowy>, BladEdycji> {
    if !super::util::prawda(words_val) {
        return Ok(Vec::new());
    }
    let Some(arr) = words_val.as_array() else {
        return Err(BladEdycji::Wewnetrzny("words".to_owned()));
    };
    let mut out = Vec::with_capacity(arr.len());
    for w in arr {
        let Some(a) = w.as_array() else {
            return Err(BladEdycji::Wewnetrzny("word".to_owned()));
        };
        if a.len() < 3 {
            return Err(BladEdycji::Wewnetrzny("IndexError".to_owned()));
        }
        let start = float_py(&a[0]).ok_or_else(|| BladEdycji::Wewnetrzny("float".to_owned()))?;
        let end = float_py(&a[1]).ok_or_else(|| BladEdycji::Wewnetrzny("float".to_owned()))?;
        let tekst = str_py(Some(&a[2]));
        let podzial = a.len() > 3 && super::util::prawda(&a[3]);
        out.push(SlowoMowy {
            start,
            end,
            tekst,
            podzial,
        });
    }
    Ok(out)
}

fn dociagnij(words: &[SlowoMowy], cisze: &[Vec<f64>]) -> Vec<SlowoMowy> {
    let mut cs: Vec<(f64, f64)> = cisze
        .iter()
        .filter(|s| s.len() >= 2)
        .map(|s| (s[0], s[1]))
        .collect();
    cs.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let konce: Vec<f64> = cs.iter().map(|(_, b)| *b).collect();
    let mut out: Vec<SlowoMowy> = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let mut s = w.start;
        let mut e = w.end;
        let prev_e = out.last().map(|x| x.end).unwrap_or(0.0);
        let next_s = words.get(i + 1).map(|x| x.start).unwrap_or(f64::INFINITY);
        let mut k = konce.partition_point(|&b| b <= s - DOCIAGNIJ);
        while k < cs.len() && cs[k].0 < e + DOCIAGNIJ {
            let (a, b) = cs[k];
            k += 1;
            if a <= s + 0.02 && b >= e - 0.02 {
                continue;
            }
            if s < a && a < e + DOCIAGNIJ && b >= e - 0.02 && a < next_s && a - s >= 0.04 {
                e = a;
            }
            if s - DOCIAGNIJ < b && b < e && a <= s + 0.02 && b > prev_e && e - b >= 0.04 {
                s = b;
            }
        }
        out.push(SlowoMowy {
            start: py_round(s, 3),
            end: py_round(e, 3),
            tekst: w.tekst.clone(),
            podzial: false,
        });
    }
    out
}

fn przerwa(words: &[SlowoMowy], k: i64, dur: f64) -> f64 {
    let a = if k >= 0 {
        words.get(k as usize).map(|w| w.end).unwrap_or(0.0)
    } else {
        0.0
    };
    let b = if k + 1 >= 0 && (k + 1) < words.len() as i64 {
        words[(k + 1) as usize].start
    } else {
        dur
    };
    (b - a).max(0.0)
}

fn krawedz_po(words: &[SlowoMowy], k: i64, dur: f64) -> (f64, bool) {
    let g = przerwa(words, k, dur);
    let w = &words[k as usize];
    if g < 2.0 * ZAPAS_MIN {
        (py_round(w.end + g / 2.0, 3), true)
    } else {
        (py_round(w.end + ZAPAS_MAX.min(g / 2.0), 3), false)
    }
}

fn krawedz_przed(words: &[SlowoMowy], k: i64, dur: f64) -> (f64, bool) {
    let g = przerwa(words, k - 1, dur);
    let w = &words[k as usize];
    if g < 2.0 * ZAPAS_MIN {
        (py_round(w.start - g / 2.0, 3), true)
    } else {
        (py_round(w.start - ZAPAS_MAX.min(g / 2.0), 3), false)
    }
}

fn zakres_slow(words: &[SlowoMowy], i: i64, j: i64, dur: f64) -> (f64, f64, bool) {
    let (od, c1) = if i > 0 {
        krawedz_po(words, i - 1, dur)
    } else {
        (0.0, false)
    };
    let (do_, c2) = if j + 1 < words.len() as i64 {
        krawedz_przed(words, j + 1, dur)
    } else {
        (py_round(dur, 3), false)
    };
    (od, do_, c1 || c2)
}

fn zakres_ciszy(words: &[SlowoMowy], k: i64, dur: f64) -> (f64, f64) {
    let g = przerwa(words, k, dur);
    let zap = ZAPAS_MAX.min(ZAPAS_MIN.max(g / 4.0));
    let od = if k >= 0 {
        words[k as usize].end + zap
    } else {
        0.0
    };
    let do_ = if k + 1 >= 0 && (k + 1) < words.len() as i64 {
        words[(k + 1) as usize].start - zap
    } else {
        dur
    };
    (py_round(od, 3), py_round(do_, 3))
}

fn frazy(words: &[SlowoMowy]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let nowa = match out.last().and_then(|f| f.last()) {
            Some(&last) => {
                w.start - words[last].end >= FRAZA || koniec_zdania(&words[last].tekst)
            }
            None => true,
        };
        if nowa {
            out.push(vec![i]);
        } else if let Some(last) = out.last_mut() {
            last.push(i);
        }
    }
    out
}

fn zgodny_poczatek(a: &[String], b: &[String]) -> usize {
    if a.is_empty() || b.is_empty() || a[0] != b[0] {
        return 0;
    }
    let mut m = 0usize;
    while m < a.len().min(b.len()) && a[m] == b[m] {
        m += 1;
    }
    let mut best = m;
    for (da, db) in [(0usize, 1usize), (1, 0)] {
        let i = m + da;
        let j = m + db;
        let mut n = 0usize;
        while i + n < a.len() && j + n < b.len() && a[i + n] == b[j + n] {
            n += 1;
        }
        if n > 0 {
            best = best.max(m + n);
        }
    }
    best
}

fn tresc(f: &[usize], words: &[SlowoMowy]) -> Vec<usize> {
    f.iter()
        .copied()
        .filter(|i| !is_filler(&words[*i].tekst))
        .collect()
}

fn duble(words: &[SlowoMowy]) -> Vec<(usize, usize, usize, String)> {
    let fr_all = frazy(words);
    let fr: Vec<Vec<usize>> = fr_all
        .into_iter()
        .filter(|f| !tresc(f, words).is_empty())
        .collect();
    let mut out: Vec<(usize, usize, usize, String)> = Vec::new();
    for (k, f) in fr.iter().enumerate() {
        let idx = tresc(f, words);
        let tok: Vec<String> = idx.iter().map(|i| slowo_norm(&words[*i].tekst)).collect();
        if k + 1 < fr.len()
            && tok.len() <= DUBEL_SLOWA
            && words[fr[k + 1][0]].start - words[*f.last().unwrap()].end <= DUBEL_ODSTEP
        {
            let nast_idx = tresc(&fr[k + 1], words);
            let nast: Vec<String> = nast_idx
                .iter()
                .map(|i| slowo_norm(&words[*i].tekst))
                .collect();
            let m = zgodny_poczatek(&tok, &nast);
            if (m >= 2 && (2 * m >= tok.len() || m >= 3))
                || (m == tok.len() && tok.len() == 1 && tok[0].chars().count() >= 4)
            {
                let tekst = f
                    .iter()
                    .map(|i| words[*i].tekst.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push((f[0], *f.last().unwrap(), fr[k + 1][0], tekst));
                continue;
            }
        }
        let mut p = 0usize;
        while p < idx.len() {
            let mut znalazl = false;
            let max_n = 8usize.min((idx.len() - p) / 2);
            if max_n >= 2 {
                for n in (2..=max_n).rev() {
                    for dn in [0i64, 1, -1] {
                        let q = p + n;
                        let n_plus = n as i64 + dn;
                        if n_plus < 2 || q + n_plus as usize > idx.len() {
                            continue;
                        }
                        let ok = if dn == 0 {
                            tok[p..q] == tok[q..q + n]
                        } else {
                            zgodny_poczatek(&tok[p..q], &tok[q..q + n_plus as usize])
                                >= (n as i64 - if dn < 0 { 1 } else { 0 }) as usize
                                && n >= 3
                        };
                        if ok {
                            let tekst = idx[p..q]
                                .iter()
                                .map(|i| words[*i].tekst.as_str())
                                .collect::<Vec<_>>()
                                .join(" ");
                            out.push((idx[p], idx[q - 1], idx[q], tekst));
                            p = q;
                            znalazl = true;
                            break;
                        }
                    }
                    if znalazl {
                        break;
                    }
                }
            }
            if !znalazl {
                p += 1;
            }
        }
    }
    out
}

fn znak_nazwy(t: &str) -> bool {
    let s = NONWORD_RE.replace_all(t, "");
    if s.is_empty() {
        return false;
    }
    if s.chars().any(|c| c.is_numeric()) {
        return true;
    }
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() == 1 && znaki[0].is_alphabetic() && znaki[0].is_uppercase() {
        return true;
    }
    LICZEBNIKI.contains(s.to_lowercase().as_str())
}

fn wtracenie_w_nazwie(words: &[SlowoMowy], i: usize, j: usize) -> Option<String> {
    if (i..=j).any(|k| slowo_norm(&words[k].tekst).chars().count() > 2) {
        return None;
    }
    let mut n = 0usize;
    let mut k = i as i64 - 1;
    while k >= 0
        && znak_nazwy(&words[k as usize].tekst)
        && words[(k + 1) as usize].start - words[k as usize].end < FRAZA
    {
        n += 1;
        k -= 1;
    }
    let mut k = j + 1;
    while k < words.len()
        && znak_nazwy(&words[k].tekst)
        && words[k].start - words[k - 1].end < FRAZA
    {
        n += 1;
        k += 1;
    }
    if n < 2 {
        return None;
    }
    Some("nie wycięte automatem, bo stoi bez pauzy wśród pojedynczych liter i liczebników (literowana nazwa, model albo skrót), a wycinasz je ręcznie tylko wtedy, gdy w nagraniu to naprawdę wtrącenie".to_owned())
}

fn decyzja(
    words: &[SlowoMowy],
    dur: f64,
    rodzaj: &str,
    i: usize,
    j: usize,
    powod: &str,
) -> Map<String, Value> {
    let (od, do_, ciasno) = zakres_slow(words, i as i64, j as i64, dur);
    let mut d = Map::new();
    d.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
    d.insert(
        "slowa".to_owned(),
        Value::Array(vec![Value::from(i as i64), Value::from(j as i64)]),
    );
    d.insert("od".to_owned(), fnum(od));
    d.insert("do".to_owned(), fnum(do_));
    d.insert("sek".to_owned(), fnum(py_round(do_ - od, 3)));
    d.insert(
        "tekst".to_owned(),
        Value::String(
            words[i..=j]
                .iter()
                .map(|w| w.tekst.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        ),
    );
    d.insert("powod".to_owned(), Value::String(powod.to_owned()));
    d.insert("aktywna".to_owned(), Value::Bool(true));
    if ciasno {
        d.insert(
            "uwaga".to_owned(),
            Value::String(
                "ciasno: słowa stykają się, krawędź na środku przerwy krótszej niż 60 ms".to_owned(),
            ),
        );
    }
    d
}

fn plan_decyzji(
    words: &[SlowoMowy],
    dur: f64,
    cisza: f64,
    dubel: bool,
    wypelniacze: bool,
) -> Vec<Value> {
    let mut out: Vec<Map<String, Value>> = Vec::new();
    for k in -1..words.len() as i64 {
        let g = przerwa(words, k, dur);
        if g > cisza && !words.is_empty() {
            let (od, do_) = zakres_ciszy(words, k, dur);
            if do_ - od > 0.05 {
                let gdzie = if k < 0 {
                    "przed pierwszym słowem".to_owned()
                } else if k + 1 >= words.len() as i64 {
                    "po ostatnim słowie".to_owned()
                } else {
                    format!(
                        "między „{}” a „{}”",
                        words[k as usize].tekst, words[(k + 1) as usize].tekst
                    )
                };
                let mut d = Map::new();
                d.insert("rodzaj".to_owned(), Value::String("cisza".to_owned()));
                d.insert("po_slowie".to_owned(), Value::from(k));
                d.insert("od".to_owned(), fnum(od));
                d.insert("do".to_owned(), fnum(do_));
                d.insert("sek".to_owned(), fnum(py_round(do_ - od, 3)));
                d.insert("przerwa".to_owned(), fnum(py_round(g, 3)));
                d.insert(
                    "tekst".to_owned(),
                    Value::String(format!("cisza {g:.2} s {gdzie}")),
                );
                d.insert(
                    "powod".to_owned(),
                    Value::String(format!(
                        "cisza {g:.2} s, zostaje oddech {:.2} s",
                        g - (do_ - od)
                    )),
                );
                d.insert("aktywna".to_owned(), Value::Bool(true));
                out.push(d);
            }
        }
    }
    if dubel {
        for (i, j, z, _txt) in duble(words) {
            let powod = format!(
                "dubel: to samo zaczyna się od słowa {z} („{}”), zostaje ostatnie podejście",
                words[z].tekst
            );
            out.push(decyzja(words, dur, "dubel", i, j, &powod));
        }
    }
    if wypelniacze {
        let mut i = 0usize;
        while i < words.len() {
            if is_filler(&words[i].tekst) {
                let mut j = i;
                while j + 1 < words.len() && is_filler(&words[j + 1].tekst) {
                    j += 1;
                }
                let mut d = decyzja(words, dur, "wypelniacz", i, j, "wtrącenie bez treści");
                if let Some(wstrzymana) = wtracenie_w_nazwie(words, i, j) {
                    d.insert("aktywna".to_owned(), Value::Bool(false));
                    d.insert("wstrzymana".to_owned(), Value::String(wstrzymana));
                }
                out.push(d);
                i = j + 1;
            } else {
                i += 1;
            }
        }
    }
    out.sort_by(|a, b| {
        let od = |m: &Map<String, Value>| m.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        let do_ = |m: &Map<String, Value>| m.get("do").and_then(Value::as_f64).unwrap_or(0.0);
        od(a).partial_cmp(&od(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| do_(a).partial_cmp(&do_(b)).unwrap_or(std::cmp::Ordering::Equal))
    });
    out.into_iter()
        .enumerate()
        .map(|(n, mut d)| {
            d.insert("id".to_owned(), Value::from((n + 1) as i64));
            Value::Object(d)
        })
        .collect()
}

fn koszt_podzialu(slowo: &str, nastepne: Option<&str>) -> f64 {
    if koniec_zdania(slowo) {
        return 0.0;
    }
    if przecinek(slowo) {
        return 0.4;
    }
    if NIE_NA_KONCU.contains(rdzen(slowo).as_str()) {
        return 6.0;
    }
    if nastepne.is_some_and(|n| NOWA_FRAZA.contains(rdzen(n).as_str())) {
        0.8
    } else {
        1.5
    }
}

fn podzial_linii(
    p: &[i64],
    kp: &[f64],
    i: usize,
    j: usize,
    max_chars: i64,
    max_lines: i64,
) -> Option<(usize, f64)> {
    if p[j] - p[i] + (j - i - 1) as i64 <= max_chars {
        return Some((0, 0.0));
    }
    if max_lines < 2 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for k in (i + 1)..j {
        let g = p[k] - p[i] + (k - i - 1) as i64;
        let d = p[j] - p[k] + (j - k - 1) as i64;
        if g > max_chars || d > max_chars {
            continue;
        }
        let koszt = kp[k]
            + 0.6 * (g - d).abs() as f64 / max_chars as f64
            + 0.15 * if g > d { 1.0 } else { 0.0 };
        if best.is_none_or(|(_, b)| koszt < b) {
            best = Some((k, koszt));
        }
    }
    best
}

pub fn lines_from_words(
    words: &[SlowoMowy],
    max_chars: i64,
    max_lines: i64,
    fps: f64,
    ciecia: &[f64],
    max_gap: f64,
    max_dur: f64,
    cps: f64,
    min_dur: f64,
) -> Vec<Value> {
    let ws: Vec<SlowoMowy> = words
        .iter()
        .filter(|w| !is_filler(&w.tekst))
        .cloned()
        .collect();
    let n = ws.len();
    if n == 0 {
        return Vec::new();
    }
    let mut cuts: Vec<f64> = ciecia.to_vec();
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut wymuszony = vec![false; n + 1];
    wymuszony[n] = true;
    let mut ci = 0usize;
    for k in 1..n {
        let a = &ws[k - 1];
        let b = &ws[k];
        while ci < cuts.len() && cuts[ci] <= (a.start + a.end) / 2.0 {
            ci += 1;
        }
        let pauza = max_gap
            * if NIE_NA_KONCU.contains(rdzen(&a.tekst).as_str()) && !przecinek(&a.tekst) {
                2.5
            } else {
                1.0
            };
        wymuszony[k] = b.start - a.end > pauza
            || a.podzial
            || (ci < cuts.len() && cuts[ci] <= (b.start + b.end) / 2.0);
    }
    let mut p: Vec<i64> = vec![0];
    for w in &ws {
        let l = w.tekst.chars().count() as i64;
        p.push(*p.last().unwrap() + l);
    }
    let mut kp: Vec<f64> = Vec::with_capacity(n + 1);
    kp.push(0.0);
    for k in 1..n {
        kp.push(koszt_podzialu(&ws[k - 1].tekst, Some(&ws[k].tekst)));
    }
    kp.push(0.0);
    let zdanie: Vec<bool> = ws.iter().map(|w| koniec_zdania(&w.tekst)).collect();
    let limit_znakow = max_chars * max_lines + max_lines - 1;
    let mut best: Vec<Option<(f64, i64, i64)>> = vec![None; n + 1];
    best[0] = Some((0.0, -1, 0));
    for i in 0..n {
        let Some(bi) = best[i] else {
            continue;
        };
        let mut zdania = 0i64;
        for j in (i + 1)..=n {
            let znaki = p[j] - p[i] + (j - i - 1) as i64;
            if j - i > 1 {
                if znaki > limit_znakow || ws[j - 1].end - ws[i].start > max_dur {
                    break;
                }
                zdania += if zdanie[j - 2] { 1 } else { 0 };
            }
            let mut podz = podzial_linii(&p, &kp, i, j, max_chars, max_lines);
            if podz.is_none() {
                if j - i > 1 {
                    break;
                }
                podz = Some((0, 10.0));
            }
            let podz = podz.unwrap();
            let koniec = if j < n {
                ws[j].start
            } else {
                ws[j - 1].end + 1.0
            };
            let czas = koniec.min(ws[i].start + max_dur) - ws[i].start;
            let mut koszt = bi.0
                + 1.0
                + podz.1
                + 2.0 * ((znaki as f64 / czas.max(1e-3)) - cps).max(0.0) / cps
                + 1.2 * zdania as f64;
            if j < n && !wymuszony[j] {
                koszt += kp[j];
            }
            if j - i == 1 && !(wymuszony[i] || i == 0) && !wymuszony[j] {
                koszt += 1.5;
            }
            if best[j].is_none_or(|b| koszt < b.0) {
                best[j] = Some((koszt, i as i64, podz.0 as i64));
            }
            if wymuszony[j] {
                break;
            }
        }
    }
    let mut grupy: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut j = n;
    while j > 0 {
        let (_, i, k) = best[j].unwrap();
        let i = i as usize;
        let k = k as usize;
        let toks: Vec<&str> = ws[i..j].iter().map(|w| w.tekst.as_str()).collect();
        let linie = if k == 0 {
            vec![toks.join(" ")]
        } else {
            vec![toks[..k - i].join(" "), toks[k - i..].join(" ")]
        };
        grupy.push((i, j, linie));
        j = i;
    }
    grupy.reverse();
    let f = fps;
    let g: i64 = if max_lines > 1 { NAPIS_PRZERWA } else { 0 };
    let dom = NAPIS_DOMKNIJ;
    let cf: Vec<i64> = cuts.iter().map(|c| py_round_int(*c * f)).collect();
    let max_f = py_round_int(max_dur * f);
    let wej: Vec<(i64, i64)> = grupy
        .iter()
        .map(|(i, _, _)| {
            let w = &ws[*i];
            (
                ((w.start - NAPIS_WEJSCIE) * f - 1e-6).ceil() as i64,
                ((w.start + NAPIS_WEJSCIE) * f + 1e-6).floor() as i64,
            )
        })
        .collect();
    let wyj: Vec<i64> = grupy
        .iter()
        .map(|(_, j, _)| ((ws[j - 1].end + NAPIS_WYJSCIE) * f + 1e-6).floor() as i64)
        .collect();
    let mut s_f: Vec<i64> = Vec::with_capacity(grupy.len());
    for (k, (i, _, _)) in grupy.iter().enumerate() {
        let s = py_round_int(ws[*i].start * f);
        let srodek = (ws[*i].start + ws[*i].end) / 2.0 * f;
        let c = cf
            .iter()
            .copied()
            .find(|c| *c > s && *c <= s + g && (*c as f64) <= srodek && *c <= wej[k].1);
        let c = if c.is_none() {
            cf.iter()
                .rev()
                .copied()
                .find(|c| {
                    *c >= wej[k].0
                        && *c <= s
                        && s_f.last().is_none_or(|prev| *prev < *c)
                })
        } else {
            c
        };
        s_f.push(c.unwrap_or(s));
    }
    let mut ramy: Vec<(i64, i64, f64)> = Vec::with_capacity(grupy.len());
    let mut prev_e: Option<i64> = None;
    for (k, (i, j, linie)) in grupy.iter().enumerate() {
        let mut s = match prev_e {
            Some(pe) => s_f[k].max(pe + g),
            None => s_f[k],
        };
        let cut_po = cf.iter().copied().find(|c| *c > s);
        let cut_przed = cf.iter().rev().copied().find(|c| *c <= s);
        let mut granice: Vec<i64> = Vec::new();
        if k + 1 < grupy.len() {
            granice.push(s_f[k + 1] - g);
        }
        if let Some(cp) = cut_po {
            granice.push(cp - g);
        }
        let granica = granice.into_iter().min();
        let mut limity: Vec<i64> = vec![s + max_f, wyj[k]];
        if let Some(gr) = granica {
            limity.push(gr);
        }
        let limit = *limity.iter().min().unwrap();
        let znaki = linie.join(" ").chars().count() as f64;
        let trzeba = (min_dur.max(znaki / cps) * f - 1e-6).ceil() as i64;
        let mut e = (s + 1)
            .max((ws[j - 1].end * f - 1e-6).ceil() as i64)
            .max(s + trzeba)
            .min(limit);
        if let Some(gr) = granica
            && limit == gr
            && gr - e < dom
        {
            e = gr;
        }
        if e - s < trzeba {
            let mut dol_kand: Vec<i64> = Vec::new();
            if let Some(pe) = prev_e {
                dol_kand.push(pe + g);
            }
            if let Some(cp) = cut_przed {
                dol_kand.push(cp);
            }
            dol_kand.push(wej[k].0);
            dol_kand.push(0);
            let dol = *dol_kand.iter().max().unwrap();
            s = s.min(e - trzeba).max(dol);
        }
        e = e.max(s + 1);
        prev_e = Some(e);
        ramy.push((s, e, min_dur.max(znaki / cps) * f));
    }
    let mut zmiana = true;
    for _ in 0..50 {
        if !zmiana {
            break;
        }
        zmiana = false;
        for k in 0..ramy.len().saturating_sub(1) {
            let (s1, e1, t1) = ramy[k];
            let (s2, e2, t2) = ramy[k + 1];
            let ok1 = (e1 - s1) as f64 >= t1 - 1e-9;
            let ok2 = (e2 - s2) as f64 >= t2 - 1e-9;
            if s2 - e1 != g || (ok1 && ok2) {
                continue;
            }
            if cf.iter().any(|c| *c > e1 && *c <= s2) {
                continue;
            }
            let lo = (s1 + 1).max(wej[k + 1].0 - g);
            let hi = (e2 - g - 1).min(wej[k + 1].1 - g).min(wyj[k]);
            if lo > hi {
                continue;
            }
            let nowe = if ok2 {
                let cel = (s1 + (t1 - 1e-9).ceil() as i64)
                    .min(e2 - g - (t2 - 1e-9).ceil() as i64)
                    .min(hi);
                cel.max(lo)
            } else if ok1 {
                let cel = (e2 - g - (t2 - 1e-9).ceil() as i64)
                    .max(s1 + (t1 - 1e-9).ceil() as i64)
                    .max(lo);
                cel.min(hi)
            } else {
                let cel = s1 as f64 + (e2 - g - s1) as f64 * t1 / (t1 + t2);
                let c1 = (cel.floor() as i64).clamp(lo, hi);
                let c2 = (cel.ceil() as i64).clamp(lo, hi);
                let koszt = |x: i64| {
                    (t1 / (x - s1) as f64).max(t2 / (e2 - x - g) as f64)
                };
                if koszt(c2) < koszt(c1) { c2 } else { c1 }
            };
            let stare = (t1 / (e1 - s1) as f64).max(t2 / (e2 - s2) as f64);
            let nowy = (t1 / (nowe - s1) as f64).max(t2 / (e2 - nowe - g) as f64);
            if nowy < stare - 1e-9 {
                ramy[k].1 = nowe;
                ramy[k + 1].0 = nowe + g;
                zmiana = true;
            }
        }
    }
    let mut out: Vec<Value> = Vec::with_capacity(grupy.len());
    for ((i, j, linie), (s, e, _t)) in grupy.iter().zip(ramy.iter()) {
        let a = *s as f64 / f;
        let b = *e as f64 / f;
        let mut m = Map::new();
        m.insert("start".to_owned(), fnum(py_round(a, 3)));
        m.insert("end".to_owned(), fnum(py_round(b, 3)));
        m.insert("text".to_owned(), Value::String(linie.join("\n")));
        let slowa: Vec<Value> = ws[*i..*j]
            .iter()
            .map(|w| {
                Value::Array(vec![
                    fnum(py_round((w.start - a).max(0.0), 3)),
                    fnum(py_round((w.end - a).max(0.0), 3)),
                    Value::String(w.tekst.clone()),
                ])
            })
            .collect();
        m.insert("words".to_owned(), Value::Array(slowa));
        m.insert(
            "mowa".to_owned(),
            Value::Array(vec![
                fnum(py_round(ws[*i].start, 3)),
                fnum(py_round(ws[*j - 1].end, 3)),
            ]),
        );
        out.push(Value::Object(m));
    }
    out
}

pub fn speech_data(
    words_val: &Value,
    silences_val: &Value,
    duration: &Value,
    cisze: Option<&Vec<Vec<f64>>>,
    fps: f64,
    ciecia: &[f64],
) -> Result<Value, BladEdycji> {
    let mut words = parse_words(words_val)?;
    let silences_out;
    let words_out;
    if let Some(cisze) = cisze {
        words = dociagnij(&words, cisze);
        silences_out = Value::Array(
            cisze
                .iter()
                .filter(|s| s.len() >= 2 && s[1] - s[0] >= SILENCE_MIN)
                .map(|s| Value::Array(vec![fnum(s[0]), fnum(s[1])]))
                .collect(),
        );
        words_out = Value::Array(
            words
                .iter()
                .map(|w| {
                    Value::Array(vec![
                        fnum(w.start),
                        fnum(w.end),
                        Value::String(w.tekst.clone()),
                    ])
                })
                .collect(),
        );
    } else {
        silences_out = if super::util::prawda(silences_val) {
            silences_val.clone()
        } else {
            Value::Array(Vec::new())
        };
        words_out = if super::util::prawda(words_val) {
            words_val.clone()
        } else {
            Value::Array(Vec::new())
        };
    }
    let dur = if super::util::prawda(duration) {
        float_py(duration).ok_or_else(|| BladEdycji::Wewnetrzny("duration".to_owned()))?
    } else if let Some(last) = words.last() {
        last.end
    } else {
        0.0
    };
    let mut kraw: Vec<Value> = Vec::with_capacity(words.len());
    for k in 0..words.len() {
        let (p, cp) = krawedz_przed(&words, k as i64, dur);
        let (q, cq) = krawedz_po(&words, k as i64, dur);
        kraw.push(Value::Array(vec![
            fnum(p),
            fnum(q),
            Value::from((cp as i64) | ((cq as i64) << 1)),
        ]));
    }
    let fillers: Vec<Value> = words
        .iter()
        .enumerate()
        .filter(|(_, w)| is_filler(&w.tekst))
        .map(|(i, _)| Value::from(i as i64))
        .collect();
    let lines = lines_from_words(
        &words,
        NAPIS_ZNAKI,
        NAPIS_LINIE,
        fps,
        ciecia,
        NAPIS_PAUZA,
        NAPIS_MAX,
        NAPIS_CPS,
        NAPIS_MIN,
    );
    let plan = plan_decyzji(&words, dur, PLAN_CISZA, true, true);
    let mut out = Map::new();
    out.insert(
        "v".to_owned(),
        Value::from(if cisze.is_some() { 2i64 } else { 1 }),
    );
    out.insert("duration".to_owned(), duration.clone());
    out.insert("words".to_owned(), words_out);
    out.insert("silences".to_owned(), silences_out);
    out.insert("fillers".to_owned(), Value::Array(fillers));
    out.insert("lines".to_owned(), Value::Array(lines));
    out.insert("plan".to_owned(), Value::Array(plan));
    out.insert("krawedzie".to_owned(), Value::Array(kraw));
    Ok(Value::Object(out))
}

pub fn mowa_v2(data: &Value, cisze: Vec<Vec<f64>>) -> Result<Value, BladEdycji> {
    let Some(d) = data.as_object() else {
        return Err(BladEdycji::Wewnetrzny("data".to_owned()));
    };
    let words = match d.get("words") {
        Some(v) if super::util::prawda(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    let silences = match d.get("silences") {
        Some(v) if super::util::prawda(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    let duration = d.get("duration").cloned().unwrap_or(Value::Null);
    speech_data(&words, &silences, &duration, Some(&cisze), 24.0, &[])
}

pub fn to_srt(lines: &Value) -> String {
    let mut out = String::new();
    let Some(arr) = lines.as_array() else {
        return out;
    };
    let ts = |t: f64| -> String {
        let ms = py_round_int(t * 1000.0);
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            (ms / 60_000) % 60,
            (ms / 1000) % 60,
            ms % 1000
        )
    };
    for (i, x) in arr.iter().enumerate() {
        let start = x.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let end = x.get("end").and_then(Value::as_f64).unwrap_or(0.0);
        let tekst = x.get("text").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            ts(start),
            ts(end),
            tekst
        ));
    }
    out
}

pub fn mowa_z_pliku(src: &Path) -> Option<Value> {
    let p = speech_path(src);
    if !p.is_file() {
        return None;
    }
    let tekst = fs::read_to_string(&p).ok()?;
    let v = serde_json::from_str::<Value>(&tekst).ok()?;
    if v.is_null() { None } else { Some(v) }
}

#[allow(dead_code)]
fn _w_slowie(segs: &[(f64, f64)], words: &[SlowoMowy], dur: f64) -> Vec<Value> {
    let mut out = Vec::new();
    for (a, b) in segs {
        for (e, strona) in [(*a, "początek kawałka"), (*b, "koniec kawałka")] {
            if e > 0.0 && e < dur {
                for w in words {
                    if w.start + W_SLOWIE < e && e < w.end - W_SLOWIE {
                        let mut m = Map::new();
                        m.insert("krawedz".to_owned(), fnum(e));
                        m.insert("strona".to_owned(), Value::String(strona.to_owned()));
                        m.insert("slowo".to_owned(), Value::String(w.tekst.clone()));
                        m.insert(
                            "zrodlo".to_owned(),
                            Value::Array(vec![fnum(w.start), fnum(w.end)]),
                        );
                        out.push(Value::Object(m));
                    }
                }
            }
        }
    }
    out
}

#[allow(dead_code)]
const MAX_DURATION_REF: f64 = MAX_DURATION;
