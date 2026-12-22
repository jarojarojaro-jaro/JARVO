//! `maskotka.py`: mówiąca maskotka Jarvo (robot z lektorem, oczy i wskaźnik głosu w rytm mowy, mruganie,
//! kołysanie); render natywnie na tablicach pikseli jak Pillow i strumień RGB do ffmpeg.

use std::f64::consts::PI;
use std::process::{Command, Stdio};

use serde_json::{Map, Value};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, zaokraglij};
use crate::narzedzia;
use crate::pil_draw::{Obraz, kolor_pil};
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/maskotka.json")).expect("schemat maskotka.json"));

const MRUGNIECIA_CO: f64 = 3.3;

fn formaty(nazwa: &str) -> Option<(usize, usize)> {
    match nazwa {
        "9x16" => Some((1080, 1920)),
        "1x1" => Some((1080, 1080)),
        "16x9" => Some((1920, 1080)),
        _ => None,
    }
}

fn with_suffix(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

fn as_posix(p: &Path) -> String {
    edytor::tekst_sciezki(p).replace('\\', "/")
}

fn obwiednia(audio: &Path) -> Result<Vec<f64>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let wyjscie = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-i",
            &edytor::tekst_sciezki(audio),
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "s16le",
            "-",
        ])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let raw = wyjscie.stdout;
    let probki: Vec<i32> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i32::from(i16::from_le_bytes([c[0], c[1]])))
        .collect();
    let hop = 80usize;
    let mut env: Vec<f64> = Vec::new();
    if probki.len() > hop {
        let mut i = 0usize;
        while i < probki.len() - hop {
            let mut suma: f64 = 0.0;
            for &x in &probki[i..i + hop] {
                suma += f64::from(x) * f64::from(x);
            }
            env.push((suma / hop as f64).sqrt());
            i += hop;
        }
    }
    let top = if env.is_empty() {
        1.0
    } else {
        let mut posort: Vec<f64> = env.clone();
        posort.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        posort[(env.len() as f64 * 0.95) as usize]
    };
    let dzielnik = if top == 0.0 { 1.0 } else { top };
    Ok(env.into_iter().map(|v| (v / dzielnik).min(1.0)).collect())
}

fn wygladz(env: &[f64], t: f64, okno: f64) -> f64 {
    let i0 = ((t - okno) * 100.0) as i64;
    let i1 = ((t + okno) * 100.0) as i64;
    let a = i0.max(0) as usize;
    let b = (i1 + 1).min(env.len() as i64).max(0) as usize;
    if a >= b {
        return 0.0;
    }
    let wart: &[f64] = &env[a..b];
    wart.iter().sum::<f64>() / wart.len() as f64
}

fn mrug(t: f64) -> f64 {
    let faza = (t + 0.7) % MRUGNIECIA_CO;
    if faza < 0.14 {
        1.0 - 0.9 * (PI * faza / 0.14).sin()
    } else {
        1.0
    }
}

#[allow(clippy::too_many_arguments)]
fn klatka(baza: &Obraz, oczy: &Obraz, w: usize, h: usize, t: f64, glos: f64, tlo: &[u8], akcent: &[u8]) -> Obraz {
    let mut img = Obraz::nowy(w, h, 3, &tlo[..3]);
    let skala = (((w as f64 * 0.62 / baza.w as f64).min(h as f64 * 0.58 / baza.h as f64)) as i64).max(1);
    let rw = baza.w as i64 * skala;
    let rh = baza.h as i64 * skala;
    let bob = (2.0 * PI * t / 2.4).sin() * 0.012 * rh as f64 - glos * 0.01 * rh as f64;
    let x = (w as i64 - rw) / 2;
    let y = if h > w {
        (h as f64 * 0.64 - rh as f64 + bob) as i64
    } else {
        ((h as f64 * 0.9 - rh as f64) / 2.0 + bob) as i64
    };
    // cień kontaktowy (mniejszy, gdy robot „podskakuje” przy mocnej sylabie)
    let mut cien = Obraz::nowy(w, h, 1, &[0]);
    cien.elipsa(
        w as f64 / 2.0 - rw as f64 * 0.34,
        y as f64 + rh as f64 - rh as f64 * 0.02,
        w as f64 / 2.0 + rw as f64 * 0.34,
        y as f64 + rh as f64 + rh as f64 * 0.04,
        &[110],
        true,
        0,
    );
    let cien = cien.gauss_blur_l(18.0);
    img.paste_kolor(&[0, 0, 0], &cien);
    let cialo = baza.przeskaluj_nearest(rw as usize, rh as usize);
    img.paste_obraz(&cialo, x, y, None);
    // oczy: mruganie + poświata sterowana głosem
    let s = mrug(t);
    let o = if s < 1.0 {
        let oh = ((rh as f64 * s) as i64).max(1) as usize;
        oczy.przeskaluj_nearest(rw as usize, oh)
    } else {
        oczy.przeskaluj_nearest(rw as usize, rh as usize)
    };
    let oy = if s < 1.0 {
        y + ((rh - o.h as i64) as f64 * 0.3) as i64
    } else {
        y
    };
    if glos > 0.05 {
        let mut alfa = vec![0u8; o.w * o.h];
        for i in 0..o.w * o.h {
            alfa[i] = o.dane[i * 4 + 3];
        }
        let blask = Obraz {
            w: o.w,
            h: o.h,
            kanaly: 1,
            dane: alfa,
        }
        .gauss_blur_l(10.0 * skala as f64 / 3.0);
        let wsp = (glos * 1.4).min(1.0);
        let blask_pt = Obraz {
            w: blask.w,
            h: blask.h,
            kanaly: 1,
            dane: blask.dane.iter().map(|&v| (f64::from(v) * wsp) as u8).collect(),
        };
        let warstwa = Obraz::nowy(o.w, o.h, 3, &akcent[..3]);
        img.paste_obraz(&warstwa, x, oy, Some(&blask_pt));
    }
    img.paste_obraz(&o, x, oy, None);
    // wskaźnik głosu pod oczami: 5 słupków w kolorze akcentu
    let (ex0, ey0, ex1, ey1) = oczy.getbbox().unwrap_or((0, 0, 0, 0));
    let _ = ey0;
    let cx = x as f64 + (ex0 + ex1) as f64 / 2.0 * skala as f64;
    let cy = y as f64 + (ey1 + 6) as f64 * skala as f64;
    for k in 0..5 {
        let wys = (1.5 + 9.0 * glos * (0.55 + 0.45 * (t * 23.0 + k as f64 * 1.7).sin())) * skala as f64;
        let bx = cx + (k as f64 - 2.0) * 5.0 * skala as f64;
        let _ = img.prostokat(
            bx - 1.5 * skala as f64,
            cy - wys / 2.0,
            bx + 1.5 * skala as f64,
            cy + wys / 2.0,
            &akcent[..3],
            true,
            0,
        );
    }
    img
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
    let tekst_arg = tekst_pola(&pola, "tekst");
    let plik = tekst_pola(&pola, "plik");
    let wyjscie = tekst_pola(&pola, "wyjscie").ok_or_else(|| traceback("KeyError", "'wyjscie'"))?;
    let format = tekst_pola(&pola, "format").unwrap_or_else(|| "9x16".to_owned());
    let glos = tekst_pola(&pola, "glos").unwrap_or_else(|| wl::DEFAULT_VOICE.to_owned());
    let tempo = tekst_pola(&pola, "tempo").unwrap_or_else(|| "+0%".to_owned());
    let tlo_s = tekst_pola(&pola, "tlo").unwrap_or_else(|| "#0E121A".to_owned());
    let akcent_s = tekst_pola(&pola, "akcent").unwrap_or_else(|| "#B8FF3D".to_owned());
    let fps = pola.get("fps").and_then(Value::as_i64).unwrap_or(30);
    let ogon = pola.get("ogon").and_then(Value::as_f64).unwrap_or(0.8);
    let bez_napisow = pola.get("bez_napisow").and_then(Value::as_bool).unwrap_or(false);

    let tekst = if let Some(p) = plik {
        czytaj_tekst(Path::new(&p), Kodowanie::Utf8, 10)?.trim().to_owned()
    } else {
        tekst_arg.unwrap_or_default().trim().to_owned()
    };
    if tekst.is_empty() {
        eprintln!("✗ podaj tekst albo --plik");
        return Ok(2);
    }
    let (w, h) = formaty(&format).ok_or_else(|| traceback("KeyError", "'format'"))?;
    let mut item = Map::new();
    item.insert("text".to_owned(), Value::String(tekst.clone()));
    item.insert("voice".to_owned(), Value::String(glos.clone()));
    item.insert("rate".to_owned(), Value::String(tempo.clone()));
    let mowa = wl::speak_many(&[Value::Object(item)], 4)
        .map_err(BladSkryptu::from)?
        .into_iter()
        .next()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let env = obwiednia(&mowa.audio)?;
    let dur = mowa.duration + ogon;
    let out = PathBuf::from(&wyjscie);
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        std::fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    let slowa = with_suffix(&out, ".slowa.json");
    let lista_slow: Vec<Value> = mowa
        .words
        .iter()
        .map(|w| {
            let mut m = Map::new();
            m.insert(
                "start".to_owned(),
                serde_json::Number::from_f64(w.start).map_or(Value::Null, Value::Number),
            );
            m.insert(
                "end".to_owned(),
                serde_json::Number::from_f64(w.end).map_or(Value::Null, Value::Number),
            );
            m.insert("text".to_owned(), Value::String(w.text.clone()));
            m.insert("podzial".to_owned(), Value::Bool(w.podzial));
            Value::Object(m)
        })
        .collect();
    wl::write_json(&slowa, &Value::Array(lista_slow)).map_err(BladSkryptu::from)?;
    let here = narzedzia::katalog_skryptow_wideo().join("maskotka");
    let baza = Obraz::z_png(&here.join("robot-front.png"))?.na_rgba();
    let oczy = Obraz::z_png(&here.join("robot-eyes.png"))?.na_rgba();
    let surowy = if bez_napisow {
        out.clone()
    } else {
        with_suffix(&out, ".bez-napisow.mp4")
    };
    let kod = wl::koder_wideo(18, "medium", false, None).map_err(BladSkryptu::from)?;
    let obraz_vf = kod.obraz("");
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let mut args: Vec<String> = vec!["-v".to_owned(), "error".to_owned(), "-y".to_owned()];
    args.extend(kod.wejscie.iter().cloned());
    args.extend([
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{w}x{h}"),
        "-r".to_owned(),
        fps.to_string(),
        "-i".to_owned(),
        "-".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&mowa.audio),
        "-af".to_owned(),
        format!("apad=pad_dur={},loudnorm=I=-14:TP=-1.5", edytor::py_float_str(ogon)),
    ]);
    if !obraz_vf.is_empty() {
        args.push("-vf".to_owned());
        args.push(obraz_vf);
    }
    args.extend(kod.wyjscie.iter().cloned());
    args.extend([
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "160k".to_owned(),
        "-t".to_owned(),
        format!("{dur:.3}"),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        edytor::tekst_sciezki(&surowy),
    ]);
    let mut dziecko = Command::new(&ffmpeg)
        .args(&args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    {
        let mut stdin = dziecko
            .stdin
            .take()
            .ok_or_else(|| traceback("AttributeError", "'NoneType' object has no attribute 'write'"))?;
        // Kolory sprawdzane przy pierwszej klatce (jak Pillow w klatka()): błąd zostawia niedokończony film z ffmpeg.
        let kolory = kolor_pil(&tlo_s).and_then(|t| kolor_pil(&akcent_s).map(|a| (t, a)));
        let (tlo, akcent) = match kolory {
            Ok(v) => v,
            Err(e) => {
                drop(stdin);
                let _ = dziecko.wait();
                return Err(e);
            }
        };
        let klatek = (dur * fps as f64) as i64;
        for i in 0..klatek {
            let t = i as f64 / fps as f64;
            let glos_t = wygladz(&env, t, 0.05);
            let kl = klatka(&baza, &oczy, w, h, t, glos_t, &tlo, &akcent);
            stdin
                .write_all(&kl.dane)
                .map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
        }
    }
    let status = dziecko.wait().map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    if !status.success() {
        eprintln!("✗ ffmpeg nie złożył filmu");
        return Ok(2);
    }
    if !bez_napisow {
        let exe = std::env::current_exe().map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("jarvo"))))?;
        let args_proj: Vec<String> = vec![
            "skrypt".to_owned(),
            "projekt".to_owned(),
            "z-kodu".to_owned(),
            edytor::tekst_sciezki(&out),
            "--obraz".to_owned(),
            edytor::tekst_sciezki(&surowy),
            "--glos".to_owned(),
            edytor::tekst_sciezki(&mowa.audio),
            "--slowa".to_owned(),
            format!("{}@0", edytor::tekst_sciezki(&slowa)),
            "--karaoke".to_owned(),
            akcent_s.clone(),
            "--render".to_owned(),
        ];
        let wynik = Command::new(&exe)
            .args(&args_proj)
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &exe)))?;
        if !wynik.status.success() || !out.exists() {
            let stderr = String::from_utf8_lossy(&wynik.stderr).into_owned();
            let stdout = String::from_utf8_lossy(&wynik.stdout).into_owned();
            let zrodlo = if !stderr.is_empty() { stderr } else { stdout };
            let ostatnie: String = zrodlo
                .chars()
                .rev()
                .take(300)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            eprintln!("✗ projekt filmu: {ostatnie}");
            return Ok(2);
        }
        let _ = std::fs::remove_file(&surowy);
    }
    let mut odp = Map::new();
    odp.insert("film".to_owned(), Value::String(as_posix(&out)));
    odp.insert(
        "sek".to_owned(),
        serde_json::Number::from_f64(zaokraglij(dur, 2)).map_or(Value::Null, Value::Number),
    );
    odp.insert("slowa".to_owned(), Value::String(as_posix(&slowa)));
    odp.insert("format".to_owned(), Value::String(format));
    odp.insert("glos".to_owned(), Value::String(glos));
    if !bez_napisow {
        let stem = edytor::rdzen_sciezki(&out);
        let nazwa = format!("{stem}.edycja.json");
        let proj = out.with_file_name(nazwa);
        odp.insert("projekt".to_owned(), Value::String(as_posix(&proj)));
    }
    println!(
        "{}",
        jarvo_fundament::json::dumps(&Value::Object(odp), false, false, None)
    );
    Ok(0)
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
