//! Silnik FFmpeg i natywna obsługa zdjęć (Pillow przez ffmpeg oraz zdjęcia → PDF).

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::formaty::{
    parse_rozmiar, skala_ffmpeg, Opcje, Rozmiar, AUDIO, FF_BEZ_METADANYCH, WIDEO,
};
use super::narzedzia::{program, run, usun_plik, TempDir, Blad};

#[derive(Debug, Clone, Default)]
struct Info {
    v: Option<Map<String, Value>>,
    a: Option<Map<String, Value>>,
    ok: bool,
}

fn tekst_pola(mapa: Option<&Map<String, Value>>, klucz: &str) -> Option<String> {
    mapa.and_then(|m| m.get(klucz))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn wczytaj_kodeki() -> (String, String) {
    let enc = super::narzedzia::proc(
        &[
            "ffmpeg".to_owned(),
            "-hide_banner".to_owned(),
            "-encoders".to_owned(),
        ],
        Some(60.0),
        None,
        None,
    )
    .ok()
    .map(|r| r.stdout)
    .unwrap_or_default();
    let dec = super::narzedzia::proc(
        &[
            "ffmpeg".to_owned(),
            "-hide_banner".to_owned(),
            "-decoders".to_owned(),
        ],
        Some(60.0),
        None,
        None,
    )
    .ok()
    .map(|r| r.stdout)
    .unwrap_or_default();
    (enc, dec)
}

static KODEKI: LazyLock<(String, String)> = LazyLock::new(wczytaj_kodeki);

fn kodeki() -> &'static (String, String) {
    &KODEKI
}

fn ma(enc: &str) -> bool {
    let wzor = format!(r"(?m)^\s*\S+\s+{}\s", regex::escape(enc));
    Regex::new(&wzor)
        .ok()
        .is_some_and(|re| re.is_match(&kodeki().0))
}

static LUKS_R: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*\S+\s+librsvg\s").unwrap());

pub fn ffmpeg_dostepny() -> bool {
    program("ffmpeg").is_some()
}

pub fn ffmpeg_krawedzie() -> Vec<(String, String, f64)> {
    let mut k: Vec<(String, String, f64)> = Vec::new();
    let wid: Vec<&str> = WIDEO
        .iter()
        .copied()
        .filter(|f| *f != "webm" || ma("libvpx-vp9") || ma("libsvtav1"))
        .collect();
    let aud: Vec<&str> = AUDIO
        .iter()
        .copied()
        .filter(|f| {
            (*f != "mp3" || ma("libmp3lame")) && (*f != "opus" || ma("libopus"))
        })
        .collect();
    let mut zrodla: Vec<&str> = WIDEO.to_vec();
    zrodla.push("gif");
    for a in zrodla {
        for b in &wid {
            k.push((a.to_owned(), (*b).to_owned(), 1.0));
        }
        if a != "gif" {
            k.push((a.to_owned(), "gif".to_owned(), 1.0));
            for b in &aud {
                k.push((a.to_owned(), (*b).to_owned(), 1.0));
            }
        }
    }
    for a in AUDIO {
        for b in &aud {
            k.push(((*a).to_owned(), (*b).to_owned(), 1.0));
        }
    }
    if LUKS_R.is_match(&kodeki().1) {
        k.push(("svg".to_owned(), "png".to_owned(), 1.0));
    }
    k
}

fn probe(src: &Path) -> Info {
    if program("ffprobe").is_none() {
        return Info::default();
    }
    let cmd = vec![
        "ffprobe".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-show_entries".to_owned(),
        "stream=codec_type,codec_name,color_transfer,color_primaries,color_space".to_owned(),
        "-of".to_owned(),
        "json".to_owned(),
        src.to_string_lossy().into_owned(),
    ];
    let Ok(r) = super::narzedzia::proc(&cmd, Some(300.0), None, None) else {
        return Info::default();
    };
    let tekst = if r.stdout.is_empty() {
        "{}"
    } else {
        r.stdout.as_str()
    };
    let Ok(v) = serde_json::from_str::<Value>(tekst) else {
        return Info::default();
    };
    let streams = v.get("streams").and_then(Value::as_array);
    let mut info = Info {
        v: None,
        a: None,
        ok: true,
    };
    if let Some(streams) = streams {
        for s in streams {
            let Some(m) = s.as_object() else { continue };
            match m.get("codec_type").and_then(Value::as_str) {
                Some("video") if info.v.is_none() => info.v = Some(m.clone()),
                Some("audio") if info.a.is_none() => info.a = Some(m.clone()),
                _ => {}
            }
        }
    }
    info
}

fn hdr_vf(v: Option<&Map<String, Value>>) -> String {
    let trc = tekst_pola(v, "color_transfer").unwrap_or_default();
    if trc != "arib-std-b67" && trc != "smpte2084" {
        return String::new();
    }
    let prim = tekst_pola(v, "color_primaries").filter(|s| !s.is_empty()).unwrap_or_else(|| "bt2020".to_owned());
    let mat = tekst_pola(v, "color_space").filter(|s| !s.is_empty()).unwrap_or_else(|| "bt2020nc".to_owned());
    format!(
        "zscale=tin={trc}:pin={prim}:min={mat}:rin=tv:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p"
    )
}

fn audio_args(na: &str, jakosc: Option<i64>) -> Vec<String> {
    let kbps = jakosc.map(|j| {
        ((j as f64) * 3.2)
            .round_ties_even()
            .clamp(64.0, 320.0) as i64
    });
    let mut out: Vec<String> = Vec::new();
    match na {
        "wav" => out.extend(["-c:a".to_owned(), "pcm_s16le".to_owned()]),
        "flac" => out.extend(["-c:a".to_owned(), "flac".to_owned()]),
        "mp3" => {
            out.extend(["-c:a".to_owned(), "libmp3lame".to_owned()]);
            if let Some(k) = kbps {
                out.extend(["-b:a".to_owned(), format!("{k}k")]);
            } else {
                out.extend(["-q:a".to_owned(), "2".to_owned()]);
            }
        }
        "ogg" => {
            out.extend(["-c:a".to_owned(), "libvorbis".to_owned()]);
            if let Some(k) = kbps {
                out.extend(["-b:a".to_owned(), format!("{k}k")]);
            } else {
                out.extend(["-q:a".to_owned(), "5".to_owned()]);
            }
        }
        "opus" => out.extend([
            "-c:a".to_owned(),
            "libopus".to_owned(),
            "-b:a".to_owned(),
            format!("{}k", kbps.unwrap_or(128)),
        ]),
        _ => out.extend([
            "-c:a".to_owned(),
            "aac".to_owned(),
            "-b:a".to_owned(),
            format!("{}k", kbps.unwrap_or(192)),
        ]),
    }
    out
}

fn wideo_args(na: &str, jakosc: Option<i64>) -> Vec<String> {
    let q = jakosc.map_or(75, |j| j.clamp(1, 100));
    if na == "webm" {
        let aud = if ma("libopus") {
            vec!["-c:a", "libopus", "-b:a", "128k"]
        } else {
            vec!["-c:a", "libvorbis", "-q:a", "5"]
        };
        if ma("libvpx-vp9") {
            let crf = (50.0 - q as f64 * 0.25).round_ties_even() as i64;
            let mut out = vec![
                "-c:v".to_owned(),
                "libvpx-vp9".to_owned(),
                "-crf".to_owned(),
                crf.to_string(),
                "-b:v".to_owned(),
                "0".to_owned(),
                "-row-mt".to_owned(),
                "1".to_owned(),
                "-deadline".to_owned(),
                "good".to_owned(),
                "-cpu-used".to_owned(),
                "4".to_owned(),
                "-pix_fmt".to_owned(),
                "yuv420p".to_owned(),
            ];
            out.extend(aud.into_iter().map(str::to_owned));
            return out;
        }
        let crf = (50.0 - q as f64 * 0.2).round_ties_even() as i64;
        let mut out = vec![
            "-c:v".to_owned(),
            "libsvtav1".to_owned(),
            "-crf".to_owned(),
            crf.to_string(),
            "-preset".to_owned(),
            "8".to_owned(),
            "-pix_fmt".to_owned(),
            "yuv420p".to_owned(),
        ];
        out.extend(aud.into_iter().map(str::to_owned));
        return out;
    }
    if na == "avi" {
        let aud = if ma("libmp3lame") {
            vec!["-c:a", "libmp3lame", "-q:a", "3"]
        } else {
            vec!["-c:a", "pcm_s16le"]
        };
        let qv = (2.0 + (100 - q) as f64 / 12.0).round_ties_even() as i64;
        let mut out = vec![
            "-c:v".to_owned(),
            "mpeg4".to_owned(),
            "-q:v".to_owned(),
            qv.to_string(),
        ];
        out.extend(aud.into_iter().map(str::to_owned));
        return out;
    }
    let crf = (35.0 - q as f64 * 0.18).round_ties_even() as i64;
    vec![
        "-c:v".to_owned(),
        "libx264".to_owned(),
        "-preset".to_owned(),
        "medium".to_owned(),
        "-crf".to_owned(),
        crf.to_string(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "192k".to_owned(),
    ]
}

fn polecenia(
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    opt: &Opcje,
    info: &Info,
) -> Result<Vec<Vec<String>>, Blad> {
    let v = info.v.as_ref();
    let a = info.a.as_ref();
    let spec = parse_rozmiar(opt.rozmiar.as_deref())?;
    let mut wej: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        src.to_string_lossy().into_owned(),
    ];
    if z == "svg" {
        let sk = skala_ffmpeg(spec, false);
        let mut cmd = wej;
        cmd.extend([
            "-frames:v".to_owned(),
            "1".to_owned(),
        ]);
        if !sk.is_empty() {
            cmd.extend(["-vf".to_owned(), sk]);
        }
        cmd.extend(["-update".to_owned(), "1".to_owned(), dst.to_string_lossy().into_owned()]);
        return Ok(vec![cmd]);
    }
    wej.extend(FF_BEZ_METADANYCH.iter().map(|s| (*s).to_owned()));
    if AUDIO.contains(&na) {
        if info.ok && a.is_none() {
            return Err(Blad(
                "Ten plik nie ma dźwięku: nie ma czego zapisać jako audio.".to_owned(),
            ));
        }
        let mut cmd = wej;
        cmd.extend([
            "-vn".to_owned(),
            "-map".to_owned(),
            "0:a:0".to_owned(),
        ]);
        cmd.extend(audio_args(na, opt.jakosc));
        cmd.push(dst.to_string_lossy().into_owned());
        return Ok(vec![cmd]);
    }
    if na == "gif" {
        let fps = "fps=12";
        let skala = skala_ffmpeg(spec.or(Some(Rozmiar::Dluzszy(480))), false);
        let hdr = hdr_vf(v);
        let mut czesci: Vec<String> = Vec::new();
        if !hdr.is_empty() {
            czesci.push(hdr);
        }
        czesci.push(fps.to_owned());
        if !skala.is_empty() {
            czesci.push(skala);
        }
        let vf = format!(
            "{},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
            czesci.join(",")
        );
        let mut cmd = wej;
        cmd.extend([
            "-an".to_owned(),
            "-vf".to_owned(),
            vf,
            "-loop".to_owned(),
            "0".to_owned(),
            dst.to_string_lossy().into_owned(),
        ]);
        return Ok(vec![cmd]);
    }
    let mut out: Vec<Vec<String>> = Vec::new();
    let hdr = hdr_vf(v);
    let codec_v = tekst_pola(v, "codec_name");
    let codec_a = tekst_pola(a, "codec_name");
    let kopiuj = opt.jakosc.is_none()
        && spec.is_none()
        && hdr.is_empty()
        && matches!(na, "mp4" | "mov" | "mkv")
        && codec_v.as_deref() == Some("h264")
        && matches!(codec_a.as_deref(), None | Some("aac") | Some("mp3"));
    let start: Vec<String> = if matches!(na, "mp4" | "mov") {
        vec!["-movflags".to_owned(), "+faststart".to_owned()]
    } else {
        Vec::new()
    };
    let mapy = vec![
        "-map".to_owned(),
        "0:v:0".to_owned(),
        "-map".to_owned(),
        "0:a:0?".to_owned(),
    ];
    if kopiuj {
        let mut cmd = wej.clone();
        cmd.extend(mapy.clone());
        cmd.extend(["-c".to_owned(), "copy".to_owned()]);
        cmd.extend(start.clone());
        cmd.push(dst.to_string_lossy().into_owned());
        out.push(cmd);
    }
    let skala = skala_ffmpeg(spec, true);
    let vf = if hdr.is_empty() {
        skala
    } else if skala.is_empty() {
        hdr
    } else {
        format!("{hdr},{skala}")
    };
    let mut cmd = wej;
    cmd.extend(mapy);
    cmd.extend(["-vf".to_owned(), vf]);
    cmd.extend(wideo_args(na, opt.jakosc));
    cmd.extend(start);
    cmd.push(dst.to_string_lossy().into_owned());
    out.push(cmd);
    Ok(out)
}

pub fn ffmpeg_zamien(
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    opt: &Opcje,
    _tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    let info = if z != "svg" { probe(src) } else { Info::default() };
    let cmds = polecenia(src, dst, z, na, opt, &info)?;
    let ile = cmds.len();
    for (i, cmd) in cmds.into_iter().enumerate() {
        match run(&cmd, "FFmpeg", 3 * 3600, None, &[0], None) {
            Ok(_) => break,
            Err(e) => {
                usun_plik(dst);
                if i + 1 == ile {
                    return Err(e);
                }
            }
        }
    }
    Ok(vec![dst.to_path_buf()])
}

// --------------------------------------------------------------------------- zdjęcia (Pillow)

const PIL_NAZWY: &[(&str, &str)] = &[
    ("jpg", "JPEG"),
    ("png", "PNG"),
    ("webp", "WEBP"),
    ("avif", "AVIF"),
    ("gif", "GIF"),
    ("tiff", "TIFF"),
    ("bmp", "BMP"),
    ("ico", "ICO"),
    ("tga", "TGA"),
    ("ppm", "PPM"),
    ("qoi", "QOI"),
    ("psd", "PSD"),
    ("heic", "HEIF"),
    ("pdf", "PDF"),
];

pub fn pillow_dostepny() -> bool {
    program("ffmpeg").is_some()
}

pub fn pillow_otwiera(fmt: &str) -> bool {
    PIL_NAZWY
        .iter()
        .any(|(f, _)| *f == fmt && *f != "pdf")
}

pub fn pillow_krawedzie() -> Vec<(String, String, f64)> {
    let mut k = Vec::new();
    let wej: Vec<&str> = PIL_NAZWY
        .iter()
        .map(|(f, _)| *f)
        .filter(|f| *f != "pdf")
        .collect();
    let wyj: Vec<&str> = PIL_NAZWY
        .iter()
        .map(|(f, _)| *f)
        .filter(|f| *f != "psd")
        .collect();
    for a in &wej {
        for b in &wyj {
            k.push(((*a).to_owned(), (*b).to_owned(), 1.0));
        }
    }
    k
}

fn rozmiar_obrazu(src: &Path) -> Option<(i64, i64)> {
    if program("ffprobe").is_none() {
        return None;
    }
    let cmd = vec![
        "ffprobe".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-select_streams".to_owned(),
        "v:0".to_owned(),
        "-show_entries".to_owned(),
        "stream=width,height".to_owned(),
        "-of".to_owned(),
        "csv=p=0".to_owned(),
        src.to_string_lossy().into_owned(),
    ];
    let r = super::narzedzia::proc(&cmd, Some(60.0), None, None).ok()?;
    let linia = r.stdout.lines().next()?.trim();
    let mut czesci = linia.split(',');
    let w: i64 = czesci.next()?.trim().parse().ok()?;
    let h: i64 = czesci.next()?.trim().parse().ok()?;
    Some((w, h))
}

fn filtr_skali(src: &Path, opt: &Opcje) -> Result<String, Blad> {
    let spec = parse_rozmiar(opt.rozmiar.as_deref())?;
    let Some(spec) = spec else {
        return Ok(String::new());
    };
    if let Some((w, h)) = rozmiar_obrazu(src) {
        let (nw, nh) = super::formaty::nowy_rozmiar(w, h, Some(spec));
        if (nw, nh) != (w, h) {
            return Ok(format!("scale={nw}:{nh}:flags=lanczos"));
        }
        return Ok(String::new());
    }
    Ok(skala_ffmpeg(Some(spec), false))
}

fn q_jpeg(q: i64) -> i64 {
    let q = q.clamp(1, 100);
    (31.0 - (q as f64 - 1.0) * 29.0 / 99.0)
        .round_ties_even()
        .clamp(2.0, 31.0) as i64
}

fn pil_zapisz_obraz(src: &Path, dst: &Path, na: &str, opt: &Opcje) -> Result<(), Blad> {
    let q = opt.jakosc.unwrap_or(85).clamp(1, 100);
    let mut vf = filtr_skali(src, opt)?;
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        src.to_string_lossy().into_owned(),
    ];
    cmd.extend(FF_BEZ_METADANYCH.iter().map(|s| (*s).to_owned()));
    if na == "gif" {
        let paleta = "split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4";
        vf = if vf.is_empty() {
            paleta.to_owned()
        } else {
            format!("{vf},{paleta}")
        };
    }
    if !vf.is_empty() {
        cmd.extend(["-vf".to_owned(), vf]);
    }
    if !matches!(na, "gif" | "webp" | "png") {
        cmd.extend(["-frames:v".to_owned(), "1".to_owned()]);
    }
    match na {
        "jpg" => {
            cmd.extend(["-c:v".to_owned(), "mjpeg".to_owned(), "-q:v".to_owned(), q_jpeg(q).to_string()]);
        }
        "png" => {
            cmd.extend(["-c:v".to_owned(), "png".to_owned(), "-compression_level".to_owned(), "9".to_owned()]);
        }
        "webp" => {
            cmd.extend(["-c:v".to_owned(), "libwebp".to_owned(), "-quality".to_owned(), q.to_string()]);
        }
        "avif" => {
            let crf = (63.0 - q as f64 * 0.45).round_ties_even().clamp(0.0, 63.0) as i64;
            cmd.extend([
                "-c:v".to_owned(),
                "libsvtav1".to_owned(),
                "-crf".to_owned(),
                crf.to_string(),
                "-preset".to_owned(),
                "6".to_owned(),
                "-pix_fmt".to_owned(),
                "yuv420p".to_owned(),
            ]);
        }
        "heic" => {
            let crf = (51.0 - q as f64 * 0.36).round_ties_even().clamp(0.0, 51.0) as i64;
            cmd.extend([
                "-c:v".to_owned(),
                "libx265".to_owned(),
                "-crf".to_owned(),
                crf.to_string(),
                "-pix_fmt".to_owned(),
                "yuv420p".to_owned(),
                "-tag:v".to_owned(),
                "hvc1".to_owned(),
            ]);
        }
        "gif" => {
            cmd.extend(["-loop".to_owned(), "0".to_owned()]);
        }
        "tiff" => {
            cmd.extend([
                "-c:v".to_owned(),
                "tiff".to_owned(),
                "-compression_algo".to_owned(),
                "lzw".to_owned(),
            ]);
        }
        "bmp" => {
            cmd.extend(["-c:v".to_owned(), "bmp".to_owned()]);
        }
        "ico" => {
            cmd.extend(["-c:v".to_owned(), "ico".to_owned()]);
        }
        "tga" => {
            cmd.extend(["-c:v".to_owned(), "targa".to_owned()]);
        }
        "ppm" => {
            cmd.extend(["-c:v".to_owned(), "ppm".to_owned()]);
        }
        "qoi" => {
            cmd.extend(["-c:v".to_owned(), "qoi".to_owned()]);
        }
        _ => {
            return Err(Blad(format!("Pillow: nie zapiszę formatu {na}")));
        }
    }
    cmd.push(dst.to_string_lossy().into_owned());
    run(&cmd, "FFmpeg", 3 * 3600, None, &[0], None)?;
    Ok(())
}

fn wymiary_jpeg(dane: &[u8]) -> Option<(i64, i64)> {
    let mut i = 2usize;
    while i + 4 <= dane.len() {
        if dane[i] != 0xff {
            i += 1;
            continue;
        }
        let marker = dane[i + 1];
        i += 2;
        if marker == 0xd8 || marker == 0xd9 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if i + 2 > dane.len() {
            break;
        }
        let dl = usize::from(u16::from_be_bytes([dane[i], dane[i + 1]]));
        if matches!(
            marker,
            0xc0 | 0xc1 | 0xc2 | 0xc3 | 0xc5 | 0xc6 | 0xc7 | 0xc9 | 0xca | 0xcb | 0xcd | 0xce | 0xcf
        ) {
            if i + 7 <= dane.len() {
                let h = i64::from(u16::from_be_bytes([dane[i + 3], dane[i + 4]]));
                let w = i64::from(u16::from_be_bytes([dane[i + 5], dane[i + 6]]));
                return Some((w, h));
            }
            return None;
        }
        if dl < 2 {
            break;
        }
        i += dl;
    }
    None
}

fn liczba_pdf(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

fn pdf_z_jpegow(obrazy: &[(Vec<u8>, i64, i64)], dpi: f64) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsety: Vec<usize> = Vec::new();
    let n = obrazy.len();
    let pisz_obj = |out: &mut Vec<u8>, offsety: &mut Vec<usize>, tresc: &[u8]| {
        offsety.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsety.len()).as_bytes());
        out.extend_from_slice(tresc);
        out.extend_from_slice(b"\nendobj\n");
    };
    pisz_obj(&mut out, &mut offsety, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + 3 * i)).collect();
    let pages = format!(
        "<< /Type /Pages /Kids [{}] /Count {n} >>",
        kids.join(" ")
    );
    pisz_obj(&mut out, &mut offsety, pages.as_bytes());
    let dpi = if dpi > 0.0 { dpi } else { 150.0 };
    for (i, (jpeg, w, h)) in obrazy.iter().enumerate() {
        let nr_img = 4 + 3 * i;
        let nr_tresc = 5 + 3 * i;
        let pw = *w as f64 * 72.0 / dpi;
        let ph = *h as f64 * 72.0 / dpi;
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {nr_tresc} 0 R /Resources << /XObject << /Im0 {nr_img} 0 R >> >> >>",
            liczba_pdf(pw),
            liczba_pdf(ph)
        );
        pisz_obj(&mut out, &mut offsety, page.as_bytes());
        let naglowek = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        );
        offsety.push(out.len());
        out.extend_from_slice(format!("{nr_img} 0 obj\n").as_bytes());
        out.extend_from_slice(naglowek.as_bytes());
        out.extend_from_slice(jpeg);
        out.extend_from_slice(b"\nendstream\nendobj\n");
        let tresc = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q", liczba_pdf(pw), liczba_pdf(ph));
        let strumien = format!("<< /Length {} >>\nstream\n{tresc}\nendstream", tresc.len());
        pisz_obj(&mut out, &mut offsety, strumien.as_bytes());
    }
    let xref = out.len();
    let ile = offsety.len() + 1;
    out.extend_from_slice(format!("xref\n0 {ile}\n0000000000 65535 f \n").as_bytes());
    for &off in &offsety {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {ile} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    out
}

fn obrazy_do_pdf(srcs: &[PathBuf], dst: &Path, opt: &Opcje) -> Result<(), Blad> {
    let tmp = TempDir::nowy("konwertuj-pdf-")
        .map_err(|e| Blad(format!("nie utworzę katalogu tymczasowego: {e}")))?;
    let mut obrazy: Vec<(Vec<u8>, i64, i64)> = Vec::new();
    for (i, src) in srcs.iter().enumerate() {
        let jpeg = tmp.sciezka().join(format!("img-{i}.jpg"));
        pil_zapisz_obraz(src, &jpeg, "jpg", opt)?;
        let dane = super::narzedzia::czytaj_dane(&jpeg)?;
        let (w, h) = wymiary_jpeg(&dane).unwrap_or((72, 72));
        obrazy.push((dane, w, h));
    }
    let pdf = pdf_z_jpegow(&obrazy, opt.dpi as f64);
    super::narzedzia::zapisz_dane(dst, &pdf)
}

pub fn pillow_zamien(
    src: &Path,
    dst: &Path,
    _z: &str,
    na: &str,
    opt: &Opcje,
    _tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    if na == "pdf" {
        obrazy_do_pdf(&[src.to_path_buf()], dst, opt)?;
    } else {
        pil_zapisz_obraz(src, dst, na, opt)?;
    }
    Ok(vec![dst.to_path_buf()])
}

pub fn pil_obrazy_do_pdf(srcs: &[PathBuf], dst: &Path, opt: &Opcje) -> Result<(), Blad> {
    obrazy_do_pdf(srcs, dst, opt)
}
