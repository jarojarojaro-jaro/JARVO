//! `dwa_ekrany.py`: dwa nagrania albo zdjęcia w jednym kadrze (obok, góra-dół, przed/po z kreską, telefony),
//! nakładka rysowana natywnie jak Pillow, składanie przez ffmpeg i test pauzy (freezedetect).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::json as fjson;
use jarvo_fundament::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, tekst_sciezki, zaokraglij, zaokraglij_do_int};
use crate::pil_draw::Obraz;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/dwa_ekrany.json")).expect("schemat dwa_ekrany.json"));
static RE_FREEZE_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"freeze_start: ([\d.]+)").expect("regex freeze_start"));
static RE_FREEZE_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"freeze_end: ([\d.]+)").expect("regex freeze_end"));

const AAC: [&str; 8] = ["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-movflags", "+faststart"];
const UKLADY: [&str; 4] = ["obok", "gora-dol", "przed-po", "telefony"];
const SEK_ZDJECIA: f64 = 6.0;
const KRESKA: f64 = 0.006;
const EKRAN_PROPORCJA: f64 = 19.5 / 9.0;
const BEZRUCH_SPLIT: f64 = 1.5;
const BEZRUCH_PRZED_PO: f64 = 2.5;

fn kolor(hexa: &str, alfa: i64) -> Result<[u8; 4], BladSkryptu> {
    let h = hexa.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(BladSkryptu::SystemExit(format!(
            "Kolor {}: podaj #rrggbb",
            system::repr_napisu(hexa)
        )));
    }
    let par = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    Ok([par(0), par(2), par(4), alfa as u8])
}

fn kadr_xy(spec: &str) -> Result<(f64, f64), BladSkryptu> {
    let czesci: Vec<&str> = spec.split(',').collect();
    let ok = if czesci.len() == 2 {
        match (czesci[0].trim().parse::<f64>(), czesci[1].trim().parse::<f64>()) {
            (Ok(x), Ok(y)) => Some((x, y)),
            _ => None,
        }
    } else {
        None
    };
    let Some((x, y)) = ok else {
        return Err(BladSkryptu::SystemExit(format!(
            "--kadr {}: podaj x,y (np. 0.5,0.4)",
            system::repr_napisu(spec)
        )));
    };
    let clamp = |v: f64| {
        let v = if v > 0.0 { v } else { 0.0 };
        if v < 1.0 { v } else { 1.0 }
    };
    Ok((clamp(x), clamp(y)))
}

fn okna(uklad: &str, w: i64, h: i64) -> Vec<(i64, i64, i64, i64)> {
    let k = wl::even(2.0f64.max(w.min(h) as f64 * KRESKA));
    if uklad == "obok" {
        let lw = wl::even((w - k) as f64 / 2.0);
        return vec![(0, 0, lw, h), (lw + k, 0, w - lw - k, h)];
    }
    if uklad == "gora-dol" {
        let gh = wl::even((h - k) as f64 / 2.0);
        return vec![(0, 0, w, gh), (0, gh + k, w, h - gh - k)];
    }
    if uklad == "przed-po" {
        return vec![(0, 0, w, h), (0, 0, w, h)];
    }
    let sw = wl::even((w as f64 * 0.40).min(h as f64 * 0.70 / EKRAN_PROPORCJA));
    let sh = wl::even(sw as f64 * EKRAN_PROPORCJA);
    let odstep = w as f64 * 0.06;
    let x0 = (w as f64 - 2.0 * sw as f64 - odstep) / 2.0;
    let y0 = wl::even((h - sh) as f64 / 2.0 - h as f64 * 0.03);
    vec![
        (wl::even(x0), y0, sw, sh),
        (wl::even(x0 + sw as f64 + odstep), y0, sw, sh),
    ]
}

fn podpis(img: &mut Obraz, tekst: &str, mut x: f64, y: f64, rozm: i64, kotwica: &str) -> Result<(), BladSkryptu> {
    let Some((l, t, r, b)) = Obraz::bbox_tekstu(tekst, rozm, true) else {
        return Err(traceback("OSError", "cannot load font for text drawing"));
    };
    let px = rozm as f64 * 0.55;
    let py = rozm as f64 * 0.32;
    let pw = (r - l) as f64 + 2.0 * px;
    let ph = (b - t) as f64 + 2.0 * py;
    if kotwica == "mt" {
        x -= pw / 2.0;
    }
    img.zaokraglony_prostokat(x, y, x + pw, y + ph, ph / 2.0, Some(&[0, 0, 0, 150]), None, 0)?;
    img.tekst(
        x + px - l as f64,
        y + py - t as f64,
        tekst,
        rozm,
        true,
        &[255, 255, 255, 255],
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn nakladka(
    uklad: &str,
    w: i64,
    h: i64,
    sloty: &[(i64, i64, i64, i64)],
    podpisy: &[String],
    tlo: &str,
    kreska_kolor: &str,
) -> Result<Obraz, BladSkryptu> {
    let mut img = Obraz::nowy(w as usize, h as usize, 4, &[0, 0, 0, 0]);
    let s = w.min(h) as f64 / 1080.0;
    let rozm = zaokraglij_do_int(46.0 * s);
    let m = wl::safe_margins(w, h);
    let marg = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    if uklad == "obok" || uklad == "gora-dol" {
        let (ax, ay, aw, ah) = sloty[0];
        let (bx, by, _, _) = sloty[1];
        if uklad == "obok" {
            img.prostokat(
                (ax + aw) as f64,
                0.0,
                (bx - 1) as f64,
                h as f64,
                &kolor(kreska_kolor, 255)?,
                true,
                0,
            )?;
        } else {
            img.prostokat(
                0.0,
                (ay + ah) as f64,
                w as f64,
                (by - 1) as f64,
                &kolor(kreska_kolor, 255)?,
                true,
                0,
            )?;
        }
        for (i, tekst) in podpisy.iter().take(2).enumerate() {
            let (x, y) = (sloty[i].0, sloty[i].1);
            let px = if x == 0 {
                (x as f64 + 24.0 * s).max(marg("l"))
            } else {
                x as f64 + 24.0 * s
            };
            let py = if y == 0 {
                (y as f64 + 24.0 * s).max(marg("gora"))
            } else {
                y as f64 + 24.0 * s
            };
            podpis(&mut img, tekst, px, py, rozm, "lt")?;
        }
    } else if uklad == "przed-po" {
        if let Some(p) = podpisy.first() {
            podpis(&mut img, p, marg("l"), marg("gora"), rozm, "lt")?;
        }
        if podpisy.len() > 1 {
            let (l, _, r, _) = Obraz::bbox_tekstu(&podpisy[1], rozm, true)
                .ok_or_else(|| traceback("OSError", "cannot load font for text drawing"))?;
            podpis(
                &mut img,
                &podpisy[1],
                w as f64 - marg("r") - (r - l) as f64 - 1.1 * rozm as f64,
                marg("gora"),
                rozm,
                "lt",
            )?;
        }
    } else {
        let tlo_rgba = kolor(tlo, 255)?;
        img.prostokat(0.0, 0.0, w as f64, h as f64, &tlo_rgba, true, 0)?;
        for (i, &(x, y, sw, sh)) in sloty.iter().enumerate() {
            let ramka = sw as f64 * 0.045;
            let rr = sw as f64 * 0.13;
            img.zaokraglony_prostokat(
                x as f64 - ramka,
                y as f64 - ramka,
                x as f64 + sw as f64 + ramka,
                y as f64 + sh as f64 + ramka,
                rr + ramka,
                Some(&[24, 25, 29, 255]),
                Some(&[70, 72, 80, 255]),
                2i64.max(zaokraglij_do_int(3.0 * s)),
            )?;
            img.zaokraglony_prostokat(
                x as f64,
                y as f64,
                x as f64 + sw as f64,
                y as f64 + sh as f64,
                rr,
                Some(&[0, 0, 0, 0]),
                None,
                0,
            )?;
            let wy = sw as f64 * 0.30;
            let ww_ = sw as f64 * 0.085;
            img.zaokraglony_prostokat(
                x as f64 + (sw as f64 - wy) / 2.0,
                y as f64 + sw as f64 * 0.035,
                x as f64 + (sw as f64 + wy) / 2.0,
                y as f64 + sw as f64 * 0.035 + ww_,
                ww_ / 2.0,
                Some(&[0, 0, 0, 255]),
                None,
                0,
            )?;
            if i < podpisy.len() && !podpisy[i].is_empty() {
                podpis(
                    &mut img,
                    &podpisy[i],
                    x as f64 + sw as f64 / 2.0,
                    y as f64 + sh as f64 + ramka + 28.0 * s,
                    rozm,
                    "mt",
                )?;
            }
        }
    }
    Ok(img)
}

fn punkty_kreski(spec: Option<&str>, sek: f64) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else {
        return Ok(vec![
            (0.0, 0.0),
            (0.15 * sek, 0.0),
            (0.4 * sek, 0.5),
            (0.6 * sek, 0.5),
            (0.85 * sek, 1.0),
            (sek, 1.0),
        ]);
    };
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for part in spec.split(',') {
        let (t, u) = match part.split_once('=') {
            Some((a, b)) => (a, b),
            None => (part, ""),
        };
        match (t.trim().parse::<f64>(), u.trim().parse::<f64>()) {
            (Ok(tv), Ok(uv)) => pts.push((0.0f64.max(tv), 1.0f64.min(0.0f64.max(uv)))),
            _ => {
                return Err(BladSkryptu::SystemExit(format!(
                    "--kreska {}: podaj sekunda=udział (np. 2=0.5)",
                    system::repr_napisu(part)
                )));
            }
        }
    }
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if pts.is_empty() {
        return Err(BladSkryptu::SystemExit("--kreska: brak punktów".to_owned()));
    }
    Ok(pts)
}

fn wyrazenie_kreski(pts: &[(f64, f64)]) -> String {
    let ostatni = pts[pts.len() - 1];
    let mut expr = format!("{:.4}", ostatni.1);
    for para in pts.windows(2).rev() {
        let (t0, u0) = para[0];
        let (t1, u1) = para[1];
        if t1 <= t0 {
            continue;
        }
        let k = format!("((t-{:.3})/{:.3})", t0, t1 - t0);
        expr = format!(
            "if(lt(t,{:.3}),{:.4}+({:.4})*{k}*{k}*(3-2*{k}),{expr})",
            t1,
            u0,
            u1 - u0
        );
    }
    format!("if(lt(t,{:.3}),{:.4},{expr})", pts[0].0, pts[0].1)
}

fn dlugosc(pliki: &[PathBuf], sondy: &[Option<Value>; 2], sek: Option<f64>) -> Result<f64, BladSkryptu> {
    if let Some(s) = sek.filter(|s| *s != 0.0) {
        return Ok(s);
    }
    let mut filmy = Vec::new();
    for (i, p) in pliki.iter().enumerate() {
        if !wl::is_image(p) {
            let d = sondy[i]
                .as_ref()
                .and_then(|pr| pr.get("duration"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            filmy.push(d);
        }
    }
    if filmy.is_empty() {
        Ok(SEK_ZDJECIA)
    } else {
        let mx = filmy.into_iter().fold(f64::NEG_INFINITY, f64::max);
        Ok(zaokraglij(mx, 3))
    }
}

fn wejscie(p: &Path, sek: f64) -> Vec<String> {
    if wl::is_image(p) {
        vec![
            "-loop".to_owned(),
            "1".to_owned(),
            "-framerate".to_owned(),
            wl::FPS.to_string(),
            "-t".to_owned(),
            format!("{sek:.3}"),
            "-i".to_owned(),
            tekst_sciezki(p),
        ]
    } else {
        vec!["-i".to_owned(), tekst_sciezki(p)]
    }
}

fn okno_filtr(
    i: usize,
    p: &Path,
    sonda: Option<&Value>,
    sw: i64,
    sh: i64,
    xy: (f64, f64),
    sek: f64,
) -> Result<String, BladSkryptu> {
    let (x, y) = xy;
    let chain = format!(
        "[{i}:v]scale={sw}:{sh}:force_original_aspect_ratio=increase:flags=lanczos,crop={sw}:{sh}:x=(iw-{sw})*{x:.3}:y=(ih-{sh})*{y:.3},setsar=1"
    );
    let sdr = if wl::is_image(p) {
        String::new()
    } else {
        match sonda {
            Some(pr) => wl::sdr_z_probe(p, pr).map_err(blad_ff)?,
            None => wl::sdr(p).map_err(blad_ff)?,
        }
    };
    let chain = wl::z_sdr(&chain, &sdr);
    Ok(format!(
        "{chain},fps={},tpad=stop_mode=clone:stop_duration={sek:.3},trim=duration={sek:.3},setpts=PTS-STARTPTS,format=yuv420p[o{i}]",
        wl::FPS
    ))
}

fn ma_dzwiek(p: &Path, sonda: Option<&Value>) -> Result<bool, BladSkryptu> {
    if wl::is_image(p) {
        return Ok(false);
    }
    let probe = match sonda {
        Some(pr) => pr.clone(),
        None => wl::probe(p).map_err(blad_ff)?,
    };
    Ok(probe.get("audio").is_some_and(fjson::prawdziwa))
}

fn zrodlo_dzwieku(wybor: &str, pliki: &[PathBuf], sondy: &[Option<Value>; 2]) -> Result<Vec<usize>, BladSkryptu> {
    let ma = [
        ma_dzwiek(&pliki[0], sondy[0].as_ref())?,
        ma_dzwiek(&pliki[1], sondy[1].as_ref())?,
    ];
    Ok(match wybor {
        "brak" => vec![],
        "a" => {
            if ma[0] {
                vec![0]
            } else {
                vec![]
            }
        }
        "b" => {
            if ma[1] {
                vec![1]
            } else {
                vec![]
            }
        }
        "oba" => (0..2).filter(|&i| ma[i]).collect(),
        _ => {
            if ma[0] {
                vec![0]
            } else if ma[1] {
                vec![1]
            } else {
                vec![]
            }
        }
    })
}

fn bezruchy(plik: &Path, sloty: &[(i64, i64, i64, i64)], sek: f64, prog: f64) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let mut okresy: Vec<Vec<(f64, f64)>> = Vec::new();
    for &(x, y, sw, sh) in sloty {
        let ff = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
        let wyjscie = Command::new(&ff)
            .args([
                "-nostdin",
                "-hide_banner",
                "-i",
                &tekst_sciezki(plik),
                "-vf",
                &format!("crop={sw}:{sh}:{x}:{y},scale=320:-2,freezedetect=n=0.002:d={prog:.2}"),
                "-an",
                "-f",
                "null",
                "-",
            ])
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ff))))?;
        let stderr = String::from_utf8_lossy(&wyjscie.stderr);
        let st: Vec<f64> = RE_FREEZE_START
            .captures_iter(&stderr)
            .filter_map(|c| c.get(1).and_then(|m| m.as_str().parse::<f64>().ok()))
            .collect();
        let en: Vec<f64> = RE_FREEZE_END
            .captures_iter(&stderr)
            .filter_map(|c| c.get(1).and_then(|m| m.as_str().parse::<f64>().ok()))
            .collect();
        okresy.push(
            st.iter()
                .enumerate()
                .map(|(i, &a)| (a, if i < en.len() { en[i] } else { sek }))
                .collect(),
        );
    }
    if okresy.len() == 1 {
        return Ok(okresy.remove(0));
    }
    let mut wspolne = Vec::new();
    for &(a0, a1) in &okresy[0] {
        for &(b0, b1) in &okresy[1] {
            let o0 = a0.max(b0);
            let o1 = a1.min(b1);
            if o1 - o0 >= prog {
                wspolne.push((zaokraglij(o0, 2), zaokraglij(o1, 2)));
            }
        }
    }
    Ok(wspolne)
}

fn blad_ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("wideo_lib.FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

#[allow(clippy::too_many_arguments)]
fn zloz(
    a: &Path,
    b: &Path,
    out: &Path,
    uklad: Option<&str>,
    fmt: &str,
    podpisy: &[String],
    dzwiek: &str,
    sek: Option<f64>,
    kadr_a: &str,
    kadr_b: &str,
    kreska: Option<&str>,
    tlo: &str,
    kreska_kolor: &str,
    test_pauzy: bool,
) -> Result<(PathBuf, Value), BladSkryptu> {
    let (w, h) = wl::parse_format(fmt).map_err(BladSkryptu::from)?;
    let uklad = uklad.unwrap_or(if h > w { "gora-dol" } else { "obok" }).to_owned();
    if !UKLADY.contains(&uklad.as_str()) {
        return Err(BladSkryptu::SystemExit(format!(
            "Nieznany układ {}. Dostępne: {}",
            system::repr_napisu(&uklad),
            UKLADY.join(", ")
        )));
    }
    let podpisy: Vec<String> = podpisy
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    let pliki = [a.to_path_buf(), b.to_path_buf()];
    let mut sondy: [Option<Value>; 2] = [None, None];
    for (i, p) in pliki.iter().enumerate() {
        if !p.exists() {
            return Err(BladSkryptu::SystemExit(format!("Brak pliku: {}", tekst_sciezki(p))));
        }
        if !wl::is_image(p) {
            let probe = wl::probe(p).map_err(blad_ff)?;
            if !probe.get("video").is_some_and(fjson::prawdziwa) {
                return Err(BladSkryptu::SystemExit(format!(
                    "{}: plik bez obrazu",
                    edytor::nazwa_sciezki(p)
                )));
            }
            sondy[i] = Some(probe);
        }
    }
    let sek = dlugosc(&pliki, &sondy, sek)?;
    let sloty = okna(&uklad, w, h);
    let xy = [kadr_xy(kadr_a)?, kadr_xy(kadr_b)?];
    let audio = zrodlo_dzwieku(dzwiek, &pliki, &sondy)?;
    let out = out.canonicalize().unwrap_or_else(|_| {
        if out.is_absolute() {
            out.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|d| d.join(out))
                .unwrap_or_else(|_| out.to_path_buf())
        }
    });
    if let Some(par) = out.parent() {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    let tmp = wl::katalog_roboczy("tmp").map_err(BladSkryptu::from)?;
    let wynik = (|| -> Result<Value, BladSkryptu> {
        let nak = nakladka(&uklad, w, h, &sloty, &podpisy, tlo, kreska_kolor)?;
        nak.zapisz_png(&tmp.join("nakladka.png"))?;
        let kod = wl::koder_wideo(19, "medium", true, None).map_err(BladSkryptu::from)?;
        let mut args: Vec<String> = Vec::new();
        args.extend(wejscie(a, sek));
        args.extend(wejscie(b, sek));
        args.extend([
            "-loop".to_owned(),
            "1".to_owned(),
            "-framerate".to_owned(),
            wl::FPS.to_string(),
            "-t".to_owned(),
            format!("{sek:.3}"),
            "-i".to_owned(),
            tekst_sciezki(&tmp.join("nakladka.png")),
        ]);
        let mut fc: Vec<String> = Vec::new();
        for (i, p) in pliki.iter().enumerate() {
            fc.push(okno_filtr(i, p, sondy[i].as_ref(), sloty[i].2, sloty[i].3, xy[i], sek)?);
        }
        if uklad == "przed-po" {
            let mut maska = Obraz::nowy(2 * w as usize, h as usize, 1, &[0]);
            maska.prostokat(w as f64, 0.0, 2.0 * w as f64, h as f64, &[255], true, 0)?;
            maska.zapisz_png(&tmp.join("maska.png"))?;
            let k = wl::even(2.0f64.max(w.min(h) as f64 * KRESKA));
            let mut pasek = Obraz::nowy((k + 8) as usize, h as usize, 4, &[0, 0, 0, 60]);
            pasek.prostokat(
                4.0,
                0.0,
                (4 + k - 1) as f64,
                h as f64,
                &kolor(kreska_kolor, 255)?,
                true,
                0,
            )?;
            pasek.zapisz_png(&tmp.join("kreska.png"))?;
            for plik in ["maska.png", "kreska.png"] {
                args.extend([
                    "-loop".to_owned(),
                    "1".to_owned(),
                    "-framerate".to_owned(),
                    wl::FPS.to_string(),
                    "-t".to_owned(),
                    format!("{sek:.3}"),
                    "-i".to_owned(),
                    tekst_sciezki(&tmp.join(plik)),
                ]);
            }
            let u = wyrazenie_kreski(&punkty_kreski(kreska, sek)?);
            fc.push(format!("[3:v]format=gray,crop={w}:{h}:x='{w}*({u})':y=0[m]"));
            fc.push("[o1][m]alphamerge[ob]".to_owned());
            fc.push("[o0][ob]overlay=0:0[p1]".to_owned());
            fc.push(format!(
                "[p1][4:v]overlay=x='{w}*(1-({u}))-{:.1}':y=0[p2]",
                (k + 8) as f64 / 2.0
            ));
            fc.push(format!("[p2][2:v]overlay=0:0,{}[v]", kod.obraz(wl::TV_RANGE)));
        } else {
            let tlo_ff = format!("0x{}", tlo.trim().trim_start_matches('#'));
            fc.push(format!("color=c={tlo_ff}:s={w}x{h}:r={}:d={sek:.3}[bg]", wl::FPS));
            fc.push(format!("[bg][o0]overlay={}:{}[p0]", sloty[0].0, sloty[0].1));
            fc.push(format!("[p0][o1]overlay={}:{}[p1]", sloty[1].0, sloty[1].1));
            fc.push(format!("[p1][2:v]overlay=0:0,{}[v]", kod.obraz(wl::TV_RANGE)));
        }
        let mut maps: Vec<String> = vec!["-map".to_owned(), "[v]".to_owned()];
        if audio.len() == 2 {
            fc.push("[0:a][1:a]amix=inputs=2:duration=longest:normalize=1,apad[a]".to_owned());
            maps.extend(["-map".to_owned(), "[a]".to_owned()]);
        } else if !audio.is_empty() {
            fc.push(format!("[{}:a]apad[a]", audio[0]));
            maps.extend(["-map".to_owned(), "[a]".to_owned()]);
        }
        let mut cmd: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
        cmd.extend(kod.wejscie.iter().cloned());
        cmd.extend(args);
        cmd.extend(["-filter_complex".to_owned(), fc.join(";")]);
        cmd.extend(maps);
        cmd.extend(["-t".to_owned(), format!("{sek:.3}")]);
        cmd.extend(kod.wyjscie.iter().cloned());
        cmd.extend(AAC.iter().map(|s| (*s).to_owned()));
        cmd.push(tekst_sciezki(&out));
        wl::run(&cmd, None, true).map_err(blad_ff)?;
        let dur = wl::duration(&out).map_err(blad_ff)?;
        let mut stats = Map::new();
        stats.insert("uklad".to_owned(), Value::String(uklad.clone()));
        stats.insert("format".to_owned(), Value::String(fmt.to_owned()));
        stats.insert("rozmiar".to_owned(), Value::String(format!("{w}x{h}")));
        stats.insert(
            "sek".to_owned(),
            serde_json::Number::from_f64(zaokraglij(dur, 2)).map_or(Value::Null, Value::Number),
        );
        let wybrane: Vec<Value> = sloty
            .iter()
            .take(if uklad == "przed-po" { 1 } else { 2 })
            .map(|&(x, y, sw, sh)| Value::Array(vec![Value::from(x), Value::from(y), Value::from(sw), Value::from(sh)]))
            .collect();
        stats.insert("okna".to_owned(), Value::Array(wybrane));
        let dz = if audio.is_empty() {
            "brak".to_owned()
        } else if audio.len() == 2 {
            "oba".to_owned()
        } else {
            if audio[0] == 0 { "a" } else { "b" }.to_owned()
        };
        stats.insert("dzwiek".to_owned(), Value::String(dz));
        let mut uwagi: Vec<Value> = Vec::new();
        if test_pauzy {
            let prog = if uklad == "przed-po" {
                BEZRUCH_PRZED_PO
            } else {
                BEZRUCH_SPLIT
            };
            let wyb = if uklad == "przed-po" { &sloty[..1] } else { &sloty[..] };
            let stoi = bezruchy(&out, wyb, sek, prog)?;
            if !stoi.is_empty() {
                let opis: Vec<String> = stoi.iter().map(|(a, b)| format!("{a:.1}–{b:.1} s")).collect();
                uwagi.push(Value::String(format!(
                    "test pauzy: w {} nic się nie rusza w żadnym oknie; dodaj ruch (nagranie, przewijanie, kreska) albo skróć film",
                    opis.join(", ")
                )));
            }
        }
        stats.insert("uwagi".to_owned(), Value::Array(uwagi));
        Ok(Value::Object(stats))
    })();
    let _ = fs::remove_dir_all(&tmp);
    let stats = wynik?;
    Ok((out, stats))
}

fn tekst_pola(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let a = PathBuf::from(tekst_pola(&pola, "a").ok_or_else(|| traceback("KeyError", "'a'"))?);
    let b = PathBuf::from(tekst_pola(&pola, "b").ok_or_else(|| traceback("KeyError", "'b'"))?);
    let o = tekst_pola(&pola, "o").ok_or_else(|| traceback("KeyError", "'o'"))?;
    let uklad = tekst_pola(&pola, "uklad");
    let fmt = tekst_pola(&pola, "format").unwrap_or_else(|| "9:16".to_owned());
    let podpisy: Vec<String> = pola
        .get("podpisy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| fjson::tekst_pythona(v)))
                .collect()
        })
        .unwrap_or_default();
    let dzwiek = tekst_pola(&pola, "dzwiek").unwrap_or_else(|| "auto".to_owned());
    let sek = pola.get("sek").and_then(Value::as_f64);
    let kadr_a = tekst_pola(&pola, "kadr_a").unwrap_or_else(|| "0.5,0.4".to_owned());
    let kadr_b = tekst_pola(&pola, "kadr_b").unwrap_or_else(|| "0.5,0.4".to_owned());
    let kreska = tekst_pola(&pola, "kreska");
    let tlo = tekst_pola(&pola, "tlo").unwrap_or_else(|| "#0e0f13".to_owned());
    let kreska_kolor = tekst_pola(&pola, "kolor").unwrap_or_else(|| "#ffffff".to_owned());
    let bez_testu = pola.get("bez_testu").and_then(Value::as_bool).unwrap_or(false);
    wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let wynik = zloz(
        &a,
        &b,
        Path::new(&o),
        uklad.as_deref(),
        &fmt,
        &podpisy,
        &dzwiek,
        sek,
        &kadr_a,
        &kadr_b,
        kreska.as_deref(),
        &tlo,
        &kreska_kolor,
        !bez_testu,
    );
    match wynik {
        Ok((out, stats)) => {
            let mut odp = Map::new();
            odp.insert(
                "plik".to_owned(),
                Value::String(edytor::tekst_sciezki(&out).replace('\\', "/")),
            );
            if let Value::Object(m) = stats {
                for (k, v) in m {
                    odp.insert(k, v);
                }
            }
            println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
            Ok(0)
        }
        Err(BladSkryptu::Traceback { typ, tekst }) if typ == "wideo_lib.FFError" => {
            eprintln!("✗ {tekst}");
            Ok(1)
        }
        Err(e) => Err(e),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
