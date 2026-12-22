//! Arkusze scenorysu filmu (`kadry.arkusze_scenorysu` z `film.py`) bez Pillow.
//!
//! Układ, zawijanie, kolory, rozmiary i nazwy plików jak w `kadry.py`; klatki i tło składane są w surowym RGB,
//! a napisy rysuje `ffmpeg drawtext` z krojami `util::czcionka_plik` (te same DejaVu co PIL). Szerokość znaków
//! do zawijania jest przybliżeniem metryk DejaVu (PIL/FreeType mierzy dokładnie).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use crate::bledy::{traceback, BladSkryptu};
use crate::edytor;
use crate::util;
use crate::wideo_lib;

const SCENORYS_SZER: i64 = 1080;
const SCENORYS_KLATKA: i64 = 760;
const SCENORYS_P: i64 = 28;

#[derive(Debug, Clone)]
pub struct Karta {
    pub obraz: Option<PathBuf>,
    pub nr: i64,
    pub czas: String,
    pub tekst: String,
    pub ekran: Option<Value>,
    pub zrodlo: String,
    pub uwagi: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Arkusz {
    pub plik: String,
    pub sceny: Vec<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kroj {
    Scena,
    Tekst,
    Ekran,
    Drobne,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kolor {
    Scena,
    Tekst,
    Ekran,
    Drobne,
    Uwaga,
    Bialy,
    Tlo,
}

struct Wiersz {
    tekst: String,
    kroj: Kroj,
    kolor: Kolor,
    odstep: i64,
}

fn rgb(hex: u32) -> [u8; 3] {
    [
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    ]
}

fn kolor(c: Kolor) -> [u8; 3] {
    match c {
        Kolor::Scena => rgb(0xffd84d),
        Kolor::Tekst => rgb(0xf2f2f2),
        Kolor::Ekran => rgb(0x7fd1ff),
        Kolor::Drobne => rgb(0xa7adb8),
        Kolor::Uwaga => rgb(0xff7a6b),
        Kolor::Bialy => rgb(0xffffff),
        Kolor::Tlo => rgb(0xd62d20),
    }
}

fn rozmiar_kroju(pion: bool, k: Kroj) -> i64 {
    match (pion, k) {
        (true, Kroj::Scena) => 36,
        (true, Kroj::Tekst) => 33,
        (true, Kroj::Ekran) => 29,
        (true, Kroj::Drobne) => 27,
        (false, Kroj::Scena) => 40,
        (false, Kroj::Tekst) => 38,
        (false, Kroj::Ekran) => 32,
        (false, Kroj::Drobne) => 29,
    }
}

fn gruby(k: Kroj) -> bool {
    matches!(k, Kroj::Scena | Kroj::Ekran)
}

fn szer_znaku(ch: char, gruby_kroj: bool) -> f64 {
    let b = match ch {
        ' ' => 0.318,
        'i' | 'l' | 'j' | 'I' | '!' | '|' | '\'' | '.' | ',' | ':' | ';' => 0.28,
        'f' | 't' | 'r' | '1' => 0.38,
        'm' | 'w' | 'M' | 'W' | '@' => 0.85,
        '„' | '”' | '«' | '»' => 0.45,
        c if c.is_ascii_uppercase() => 0.68,
        c if c.is_ascii_digit() => 0.636,
        c if c.is_ascii_lowercase() => 0.55,
        _ => 0.60,
    };
    if gruby_kroj { b * 1.05 } else { b }
}

fn szerokosc_tekstu(tekst: &str, rozmiar: i64, gruby_kroj: bool) -> f64 {
    tekst
        .chars()
        .map(|c| szer_znaku(c, gruby_kroj) * rozmiar as f64)
        .sum()
}

fn zawijaj(tekst: &str, rozmiar: i64, gruby_kroj: bool, szer: f64, maks: usize) -> Vec<String> {
    let mut linie: Vec<String> = Vec::new();
    for slowo in tekst.split_whitespace() {
        if let Some(ostatnia) = linie.last() {
            let kandydat = format!("{ostatnia} {slowo}");
            if szerokosc_tekstu(&kandydat, rozmiar, gruby_kroj) <= szer {
                if let Some(ostatnia) = linie.last_mut() {
                    ostatnia.push(' ');
                    ostatnia.push_str(slowo);
                }
                continue;
            }
        }
        linie.push(slowo.to_owned());
    }
    if maks > 0 && linie.len() > maks {
        linie.truncate(maks);
        if let Some(ostatnia) = linie.last_mut() {
            while ostatnia.contains(' ')
                && szerokosc_tekstu(&format!("{ostatnia} …"), rozmiar, gruby_kroj) > szer
            {
                if let Some((lewo, _)) = ostatnia.rsplit_once(' ') {
                    *ostatnia = lewo.to_owned();
                } else {
                    break;
                }
            }
            ostatnia.push_str(" …");
        }
    }
    linie
}

fn wiersze_karty(k: &Karta, pion: bool, cw: i64) -> Vec<Wiersz> {
    let mut out: Vec<Wiersz> = Vec::new();
    out.push(Wiersz {
        tekst: format!("Scena {} · {}", k.nr, k.czas),
        kroj: Kroj::Scena,
        kolor: Kolor::Scena,
        odstep: 0,
    });
    let lektor = k.tekst.as_str();
    let tresc = if lektor.is_empty() {
        "(bez lektora)".to_owned()
    } else {
        format!("„{lektor}”")
    };
    for (i, ln) in zawijaj(&tresc, rozmiar_kroju(pion, Kroj::Tekst), false, cw as f64, 8)
        .into_iter()
        .enumerate()
    {
        out.push(Wiersz {
            tekst: ln,
            kroj: Kroj::Tekst,
            kolor: if lektor.is_empty() {
                Kolor::Drobne
            } else {
                Kolor::Tekst
            },
            odstep: if i == 0 { 10 } else { 0 },
        });
    }
    if let Some(ekran) = &k.ekran {
        if prawdziwa(ekran) {
            let tekst = format!("na ekranie: {}", tekst_pythona(ekran));
            for (i, ln) in zawijaj(
                &tekst,
                rozmiar_kroju(pion, Kroj::Ekran),
                true,
                cw as f64,
                3,
            )
            .into_iter()
            .enumerate()
            {
                out.push(Wiersz {
                    tekst: ln,
                    kroj: Kroj::Ekran,
                    kolor: Kolor::Ekran,
                    odstep: if i == 0 { 10 } else { 0 },
                });
            }
        }
    }
    for (i, ln) in zawijaj(
        &k.zrodlo,
        rozmiar_kroju(pion, Kroj::Drobne),
        false,
        cw as f64,
        3,
    )
    .into_iter()
    .enumerate()
    {
        out.push(Wiersz {
            tekst: ln,
            kroj: Kroj::Drobne,
            kolor: Kolor::Drobne,
            odstep: if i == 0 { 10 } else { 0 },
        });
    }
    for u in &k.uwagi {
        let tekst = format!("! {u}");
        for (i, ln) in zawijaj(
            &tekst,
            rozmiar_kroju(pion, Kroj::Drobne),
            false,
            cw as f64,
            3,
        )
        .into_iter()
        .enumerate()
        {
            out.push(Wiersz {
                tekst: ln,
                kroj: Kroj::Drobne,
                kolor: Kolor::Uwaga,
                odstep: if i == 0 { 6 } else { 0 },
            });
        }
    }
    out
}

fn wysokosc_wierszy(ws: &[Wiersz], pion: bool) -> i64 {
    ws.iter()
        .map(|w| {
            edytor::zaokraglij_do_int(rozmiar_kroju(pion, w.kroj) as f64 * 1.28) + w.odstep
        })
        .sum()
}

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy() -> Result<Self, BladSkryptu> {
        let sciezka = wideo_lib::katalog_roboczy("jarvo-arkusz-").map_err(BladSkryptu::from)?;
        Ok(KatalogTymczasowy { sciezka })
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

fn plik_tekstu(
    tmp: &KatalogTymczasowy,
    licznik: &mut usize,
    tekst: &str,
) -> Result<PathBuf, BladSkryptu> {
    let plik = tmp.sciezka.join(format!("t{}.txt", *licznik));
    *licznik += 1;
    fs::write(&plik, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &plik)))?;
    Ok(plik)
}

#[allow(clippy::too_many_arguments)]
fn drawtext_filtr(
    tmp: &KatalogTymczasowy,
    licznik: &mut usize,
    tekst: &str,
    font: Option<&Path>,
    rozmiar: i64,
    kolor: [u8; 3],
    x: i64,
    y: i64,
) -> Result<Option<String>, BladSkryptu> {
    if tekst.is_empty() {
        return Ok(None);
    }
    let plik = plik_tekstu(tmp, licznik, tekst)?;
    let mut opcje: Vec<String> = Vec::new();
    if let Some(f) = font {
        let sf = wideo_lib::sciezka_filtra(f).map_err(BladSkryptu::from)?;
        opcje.push(format!("fontfile={sf}"));
    }
    let st = wideo_lib::sciezka_filtra(&plik).map_err(BladSkryptu::from)?;
    opcje.push(format!("textfile={st}"));
    opcje.push("expansion=none".to_owned());
    opcje.push(format!("fontsize={rozmiar}"));
    opcje.push(format!(
        "fontcolor=0x{:02X}{:02X}{:02X}",
        kolor[0], kolor[1], kolor[2]
    ));
    opcje.push(format!("x={x}"));
    opcje.push(format!("y={y}"));
    Ok(Some(format!("drawtext={}", opcje.join(":"))))
}

#[allow(clippy::too_many_arguments)]
fn wypelnij_rect(
    canvas: &mut [u8],
    w: i64,
    h: i64,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    kolor: [u8; 3],
) {
    let xa = x0.max(0).min(w);
    let xb = x1.max(0).min(w);
    let ya = y0.max(0).min(h);
    let yb = y1.max(0).min(h);
    if xa >= xb || ya >= yb {
        return;
    }
    for y in ya..yb {
        let start = ((y * w + xa) * 3) as usize;
        let koniec = ((y * w + xb) * 3) as usize;
        if koniec > canvas.len() || start >= koniec {
            continue;
        }
        for px in canvas[start..koniec].chunks_exact_mut(3) {
            px[0] = kolor[0];
            px[1] = kolor[1];
            px[2] = kolor[2];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn wklej_obraz(
    canvas: &mut [u8],
    w: i64,
    h: i64,
    img: &[u8],
    iw: i64,
    ih: i64,
    x: i64,
    y: i64,
) {
    if iw <= 0 || ih <= 0 {
        return;
    }
    for row in 0..ih {
        let dy = y + row;
        if dy < 0 || dy >= h {
            continue;
        }
        let src_row = (row * iw * 3) as usize;
        for col in 0..iw {
            let dx = x + col;
            if dx < 0 || dx >= w {
                continue;
            }
            let si = src_row + (col * 3) as usize;
            let di = ((dy * w + dx) * 3) as usize;
            if si + 3 <= img.len() && di + 3 <= canvas.len() {
                canvas[di..di + 3].copy_from_slice(&img[si..si + 3]);
            }
        }
    }
}

fn obraz_rgb(
    ffmpeg: &str,
    path: &Path,
    fw: i64,
    fh: i64,
) -> Result<Vec<u8>, BladSkryptu> {
    let vf = format!(
        "scale={fw}:{fh}:force_original_aspect_ratio=decrease,pad={fw}:{fh}:(ow-iw)/2:(oh-ih)/2:color=black"
    );
    let args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        vf,
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-".to_owned(),
    ];
    let wynik = Command::new(ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(ffmpeg))))?;
    if !wynik.status.success() {
        let err = String::from_utf8_lossy(&wynik.stderr);
        return Err(traceback(
            "OSError",
            format!(
                "scenorys: ffmpeg nie odczytał klatki {}: {}",
                edytor::tekst_sciezki(path),
                ostatnie_znaki(&err, 300)
            ),
        ));
    }
    let oczekiwane = (fw * fh * 3).max(0) as usize;
    if wynik.stdout.len() != oczekiwane {
        return Err(traceback(
            "ValueError",
            format!(
                "scenorys: klatka ma {} bajtów zamiast {oczekiwane}",
                wynik.stdout.len()
            ),
        ));
    }
    Ok(wynik.stdout)
}

fn ostatnie_znaki(tekst: &str, ile: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = znaki.len().saturating_sub(ile);
    znaki[start..].iter().collect()
}

#[allow(clippy::too_many_arguments)]
pub fn arkusze_scenorysu(
    karty: &[Karta],
    naglowek: &str,
    podpis: &str,
    w: i64,
    h: i64,
    out_dir: &Path,
    nazwa: &str,
) -> Result<Vec<Arkusz>, BladSkryptu> {
    if w == 0 || h == 0 {
        return Err(traceback("ZeroDivisionError", "division by zero"));
    }
    let s = SCENORYS_SZER;
    let p = SCENORYS_P;
    let pion = (w as f64) / (h as f64) < 0.9;
    let kol = if pion { 2 } else { 1 };
    let cw = (s - (kol + 1) * p) / kol;
    let fh = SCENORYS_KLATKA.min(edytor::zaokraglij_do_int(
        cw as f64 * h as f64 / w as f64,
    ));
    let fw = cw.min(edytor::zaokraglij_do_int(
        fh as f64 * w as f64 / h as f64,
    ));
    let na = if pion { 4usize } else { 3usize };
    let font_gruby = util::czcionka_plik(true);
    let font_zwykly = util::czcionka_plik(false);
    let ffmpeg = wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    let tmp = KatalogTymczasowy::nowy()?;
    let mut licznik_tekstu = 0usize;
    let grupy: Vec<&[Karta]> = karty.chunks(na).collect();
    let mut wynik: Vec<Arkusz> = Vec::new();
    let tlo = rgb(0x101318);
    let h_tyt = edytor::zaokraglij_do_int(44.0 * 1.3);
    let h_pod = edytor::zaokraglij_do_int(27.0 * 1.3);
    for (indeks_grupy, grupa) in grupy.iter().enumerate() {
        let grupa: &[Karta] = *grupa;
        let nr_arkusza = indeks_grupy + 1;
        let tytul = zawijaj(naglowek, 44, true, (s - 2 * p) as f64, 2);
        let prefiks = if grupy.len() > 1 {
            format!("arkusz {nr_arkusza}/{} · ", grupy.len())
        } else {
            String::new()
        };
        let pod = zawijaj(
            &format!("{prefiks}{podpis}"),
            27,
            false,
            (s - 2 * p) as f64,
            2,
        );
        let gora = p
            + tytul.len() as i64 * h_tyt
            + pod.len() as i64 * h_pod
            + p / 2;
        let uklad: Vec<Vec<Wiersz>> = grupa.iter().map(|k| wiersze_karty(k, pion, cw)).collect();
        let rzedy: Vec<Vec<usize>> = (0..grupa.len())
            .step_by(kol as usize)
            .map(|start| (start..(start + kol as usize).min(grupa.len())).collect())
            .collect();
        let wys_rzedow: Vec<i64> = rzedy
            .iter()
            .map(|rz| {
                let najwyzszy = rz
                    .iter()
                    .map(|&j| wysokosc_wierszy(&uklad[j], pion))
                    .max()
                    .unwrap_or(0);
                fh + 18 + najwyzszy
            })
            .collect();
        let height = gora + wys_rzedow.iter().sum::<i64>() + p * rzedy.len() as i64;
        let mut canvas = vec![0u8; (s * height * 3).max(0) as usize];
        for px in canvas.chunks_exact_mut(3) {
            px[0] = tlo[0];
            px[1] = tlo[1];
            px[2] = tlo[2];
        }
        let mut filtry: Vec<String> = Vec::new();
        for (i, ln) in tytul.iter().enumerate() {
            let y = p + i as i64 * h_tyt;
            if let Some(f) = drawtext_filtr(
                &tmp,
                &mut licznik_tekstu,
                ln,
                font_gruby.as_deref(),
                44,
                rgb(0xffffff),
                p,
                y,
            )? {
                filtry.push(f);
            }
        }
        for (i, ln) in pod.iter().enumerate() {
            let y = p + tytul.len() as i64 * h_tyt + i as i64 * h_pod;
            if let Some(f) = drawtext_filtr(
                &tmp,
                &mut licznik_tekstu,
                ln,
                font_zwykly.as_deref(),
                27,
                rgb(0xa7adb8),
                p,
                y,
            )? {
                filtry.push(f);
            }
        }
        let mut y = gora;
        for (ri, (rz, wr)) in rzedy.iter().zip(wys_rzedow.iter()).enumerate() {
            for (c, &j) in rz.iter().enumerate() {
                let karta = &grupa[j];
                let x = p + c as i64 * (cw + p);
                let fx = x + (cw - fw) / 2;
                if let Some(obraz) = &karta.obraz {
                    let img = obraz_rgb(&ffmpeg, obraz, fw, fh)?;
                    wklej_obraz(&mut canvas, s, height, &img, fw, fh, fx, y);
                } else {
                    wypelnij_rect(
                        &mut canvas,
                        s,
                        height,
                        fx,
                        y,
                        fx + fw,
                        y + fh,
                        rgb(0x262a33),
                    );
                    if let Some(f) = drawtext_filtr(
                        &tmp,
                        &mut licznik_tekstu,
                        "brak klatki",
                        font_zwykly.as_deref(),
                        rozmiar_kroju(pion, Kroj::Drobne),
                        kolor(Kolor::Drobne),
                        fx + 20,
                        y + fh / 2,
                    )? {
                        filtry.push(f);
                    }
                }
                let nr_s = karta.nr.to_string();
                let r_scena = rozmiar_kroju(pion, Kroj::Scena);
                let szer_nr = szerokosc_tekstu(&nr_s, r_scena, true).ceil() as i64;
                let bx0 = fx + 14 - 10;
                let by0 = y + 10 - 6;
                let bx1 = fx + 14 + szer_nr + 10;
                let by1 = y + 10 + r_scena + 6;
                wypelnij_rect(
                    &mut canvas,
                    s,
                    height,
                    bx0,
                    by0,
                    bx1,
                    by1,
                    kolor(Kolor::Tlo),
                );
                if let Some(f) = drawtext_filtr(
                    &tmp,
                    &mut licznik_tekstu,
                    &nr_s,
                    font_gruby.as_deref(),
                    r_scena,
                    kolor(Kolor::Bialy),
                    fx + 14,
                    y + 10,
                )? {
                    filtry.push(f);
                }
                let mut ty = y + fh + 18;
                for wiersz in &uklad[j] {
                    ty += wiersz.odstep;
                    if let Some(f) = drawtext_filtr(
                        &tmp,
                        &mut licznik_tekstu,
                        &wiersz.tekst,
                        if gruby(wiersz.kroj) {
                            font_gruby.as_deref()
                        } else {
                            font_zwykly.as_deref()
                        },
                        rozmiar_kroju(pion, wiersz.kroj),
                        kolor(wiersz.kolor),
                        x,
                        ty,
                    )? {
                        filtry.push(f);
                    }
                    ty += edytor::zaokraglij_do_int(
                        rozmiar_kroju(pion, wiersz.kroj) as f64 * 1.28,
                    );
                }
            }
            y += *wr + p;
            if ri + 1 < rzedy.len() {
                let y_l = y - p / 2;
                wypelnij_rect(
                    &mut canvas,
                    s,
                    height,
                    p,
                    y_l,
                    s - p,
                    y_l + 2,
                    rgb(0x2a2f38),
                );
            }
        }
        let canvas_path = tmp.sciezka.join(format!("canvas{nr_arkusza}.rgb"));
        fs::write(&canvas_path, &canvas)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &canvas_path)))?;
        let dest = out_dir.join(format!("{nazwa}-{nr_arkusza}.jpg"));
        let mut args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-y".to_owned(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgb24".to_owned(),
            "-s".to_owned(),
            format!("{s}x{height}"),
            "-i".to_owned(),
            edytor::tekst_sciezki(&canvas_path),
            "-frames:v".to_owned(),
            "1".to_owned(),
        ];
        if !filtry.is_empty() {
            args.push("-vf".to_owned());
            args.push(filtry.join(","));
        }
        args.push("-q:v".to_owned());
        args.push("3".to_owned());
        args.push(edytor::tekst_sciezki(&dest));
        wideo_lib::run(&args, None, true).map_err(BladSkryptu::from)?;
        wynik.push(Arkusz {
            plik: edytor::tekst_sciezki(&dest),
            sceny: grupa.iter().map(|k| k.nr).collect(),
        });
    }
    Ok(wynik)
}
