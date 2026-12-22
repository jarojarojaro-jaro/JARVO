//! `kolor.py`: tor koloru Wideografa (pomiar, auto, dopasowanie ujęć, looki, nauka looku, arkusz, scopes, LUT).
//!
//! Obliczenia są w `kolor_math` (port z panelu), tu są argumenty, pliki, ffmpeg i komunikaty jak w Pythonie.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, typ_pythona};
use jarvo_rdzen::fundament::sciezka::zlacz;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::kolor_math::{self, Info, Klatka, Pomiar, Twarze};
use crate::tor;
use crate::util;
use crate::wideo_lib;

const SKORA_LINIA: f64 = 123.0;
const ARKUSZ_W: usize = 640;
const CECHY: usize = 10;
const KOLUMN: usize = CECHY + 3;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/kolor.json")).expect("schemat kolor.json"));

fn stan() -> crate::Stan {
    crate::Stan {
        plugin_dir: util::kontekst_edytora().katalog,
    }
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn tekst_pola(pola: &Map<String, Value>, klucz: &str) -> Result<String, BladSkryptu> {
    pola.get(klucz)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
}

fn opt_tekst<'a>(pola: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    pola.get(klucz).and_then(Value::as_str)
}

fn opt_f64(pola: &Map<String, Value>, klucz: &str) -> Option<f64> {
    pola.get(klucz).and_then(Value::as_f64)
}

fn flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(prawdziwa)
}

fn klatek_z_pola(pola: &Map<String, Value>) -> i64 {
    pola.get("klatek")
        .and_then(Value::as_i64)
        .unwrap_or(kolor_math::KLATEK as i64)
}

fn drukuj(v: &Value) {
    println!("{}", dumps(v, false, false, Some(1)));
}

fn rodzic_utworz(p: &Path) -> Result<(), BladSkryptu> {
    let parent = edytor::rodzic_sciezki(p);
    if parent.as_path() == Path::new(".") || parent.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(&parent).map_err(|e| Blad::systemu(e, &parent))?;
    Ok(())
}

fn zapisz_json_do(d: &Value, p: &Path) -> Result<(), BladSkryptu> {
    rodzic_utworz(p)?;
    let tekst = dumps(d, false, false, Some(1));
    przenosne::zapisz_platformowo(p, &tekst)?;
    Ok(())
}

fn zapisz_json(d: &Value, o: Option<&str>) -> Result<(), BladSkryptu> {
    match o.filter(|s| !s.is_empty()) {
        Some(o) => zapisz_json_do(d, &sciezka(o)),
        None => Ok(()),
    }
}

fn wczytaj_grade(s: Option<&str>) -> Result<Map<String, Value>, BladSkryptu> {
    let Some(s) = s else {
        return Ok(Map::new());
    };
    if s.is_empty() {
        return Ok(Map::new());
    }
    let p = sciezka(s);
    let tekst = if p.is_file() {
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?
    } else {
        s.to_owned()
    };
    let mut d = parsuj_json(&tekst)?;
    if let Value::Object(m) = &d
        && let Some(g) = m.get("grade")
        && g.is_object()
    {
        d = g.clone();
    }
    Ok(tor::kolor_norm(&d).unwrap_or_default())
}

fn ff_limit() -> Vec<String> {
    let watki = std::env::var("JARVO_KOLOR_WATKI").unwrap_or_else(|_| "2".to_owned());
    vec![
        "-threads".to_owned(),
        watki.clone(),
        "-filter_threads".to_owned(),
        watki.clone(),
        "-filter_complex_threads".to_owned(),
        watki,
    ]
}

fn katalog_looki(plugin_dir: &Path) -> PathBuf {
    let bezposredni = plugin_dir.join("looki");
    if bezposredni.is_dir() {
        return bezposredni;
    }
    let mut p = plugin_dir;
    while let Some(up) = p.parent() {
        if up == p {
            break;
        }
        let kandydat = up
            .join("profiles")
            .join("jarvo-wideo")
            .join("scripts")
            .join("looki");
        if kandydat.is_dir() {
            return kandydat;
        }
        p = up;
    }
    bezposredni
}

fn blad_obliczen(err: String) -> BladSkryptu {
    if err == "brak klatek" {
        traceback("ValueError", "need at least one array to concatenate")
    } else {
        traceback("RuntimeError", err)
    }
}

type KlatkiTwarze = (Vec<f64>, Vec<Klatka>, Option<Twarze>, Option<String>);
type PomiarPliku = (Vec<f64>, Vec<Klatka>, Option<Twarze>);

fn klatki_i_twarze(
    stan: &crate::Stan,
    src: &Path,
    od: Option<f64>,
    do_: Option<f64>,
    n: i64,
    grade: Option<&Map<String, Value>>,
    z_twarzami: bool,
) -> Result<KlatkiTwarze, BladSkryptu> {
    let info = kolor_math::info(stan, src)?;
    let ts = kolor_math::chwile(&info, od, do_, n);
    let fr = kolor_math::klatki_info(stan, src, &info, &ts, kolor_math::BOK, grade)?;
    let (tw, uw) = if z_twarzami {
        kolor_math::twarze_z_uwaga(&fr, true)
    } else {
        (None, None)
    };
    Ok((ts, fr, tw, uw))
}

fn pomiar_pliku(
    stan: &crate::Stan,
    src: &Path,
    od: Option<f64>,
    do_: Option<f64>,
    n: i64,
    grade: Option<&Map<String, Value>>,
    z_twarzami: bool,
) -> Result<PomiarPliku, BladSkryptu> {
    let (ts, fr, tw, uw) = klatki_i_twarze(stan, src, od, do_, n, grade, z_twarzami)?;
    if let Some(u) = uw.filter(|s| !s.is_empty()) {
        eprintln!("uwaga: {u}");
    }
    Ok((ts, fr, tw))
}

// ------------------------------------------------------------------ looki

fn looki(stan: &crate::Stan) -> Result<Vec<Value>, BladSkryptu> {
    let kat = katalog_looki(&stan.plugin_dir);
    let rd = match fs::read_dir(&kat) {
        Ok(rd) => rd,
        Err(_) => return Ok(Vec::new()),
    };
    let mut pliki: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.ends_with(".json"))
        })
        .collect();
    pliki.sort();
    let mut out = Vec::with_capacity(pliki.len());
    for p in pliki {
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let d = parsuj_json(&tekst)?;
        let Some(obj) = d.as_object() else {
            return Err(traceback(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(&d)),
            ));
        };
        let nazwa = edytor::rdzen_sciezki(&p);
        let do_czego = obj
            .get("do_czego")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let mut wpis = Map::new();
        wpis.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
        wpis.insert("do_czego".to_owned(), do_czego);
        for (k, v) in tor::kolor_look_domyslne(&nazwa, &stan.plugin_dir) {
            wpis.insert(k, v);
        }
        wpis.insert("plik".to_owned(), Value::String(edytor::as_posix(&p)));
        out.push(Value::Object(wpis));
    }
    Ok(out)
}

// ------------------------------------------------------------------ naucz_tablice

fn cechy(r: f64, g: f64, b: f64) -> [f64; CECHY] {
    [r, g, b, r * r, g * g, b * b, r * g, r * b, g * b, 1.0]
}

fn rozwiaz_normalne(ata: &[[f64; CECHY]; CECHY], aty: &[[f64; 3]; CECHY]) -> [[f64; 3]; CECHY] {
    let mut a = [[0.0f64; KOLUMN]; CECHY];
    for i in 0..CECHY {
        for j in 0..CECHY {
            a[i][j] = ata[i][j];
        }
        for c in 0..3 {
            a[i][CECHY + c] = aty[i][c];
        }
    }
    let mut max_abs = 0.0f64;
    for i in 0..CECHY {
        for j in 0..CECHY {
            max_abs = max_abs.max(a[i][j].abs());
        }
    }
    let tol = max_abs * 1e-12;
    let mut pivot_row: [Option<usize>; CECHY] = [None; CECHY];
    let mut row = 0usize;
    for col in 0..CECHY {
        if row >= CECHY {
            break;
        }
        let mut best = 0.0f64;
        let mut piv = row;
        for r in row..CECHY {
            let v = a[r][col].abs();
            if v > best {
                best = v;
                piv = r;
            }
        }
        if best <= tol {
            continue;
        }
        if piv != row {
            a.swap(row, piv);
        }
        let diag = a[row][col];
        for r in (row + 1)..CECHY {
            let f = a[r][col] / diag;
            if f != 0.0 {
                for c in col..KOLUMN {
                    a[r][c] -= f * a[row][c];
                }
            }
        }
        pivot_row[col] = Some(row);
        row += 1;
    }
    let mut w = [[0.0f64; 3]; CECHY];
    for col in (0..CECHY).rev() {
        if let Some(r) = pivot_row[col] {
            let diag = a[r][col];
            for c in 0..3 {
                let mut s = a[r][CECHY + c];
                for j in (col + 1)..CECHY {
                    s -= a[r][j] * w[j][c];
                }
                w[col][c] = s / diag;
            }
        }
    }
    w
}

fn naucz_tablice(
    zrodlo: &[Klatka],
    wzor: &[Klatka],
    n: usize,
) -> Result<Vec<(f64, f64, f64)>, BladSkryptu> {
    let px_z: usize = zrodlo.iter().map(|f| f.px.len() / 3).sum();
    let px_w: usize = wzor.iter().map(|f| f.px.len() / 3).sum();
    if px_z == 0 || px_w == 0 {
        return Err(traceback(
            "ValueError",
            "need at least one array to concatenate",
        ));
    }
    if px_z != px_w {
        return Err(traceback("LinAlgError", "Incompatible dimensions"));
    }
    if n < 2 {
        return Err(traceback("LinAlgError", "Incompatible dimensions"));
    }
    let mut ata = [[0.0f64; CECHY]; CECHY];
    let mut aty = [[0.0f64; 3]; CECHY];
    let mut cnt = vec![0.0f64; n * n * n];
    let mut suma = vec![[0.0f64; 3]; n * n * n];
    let skala = (n - 1) as f64;
    let it_z = zrodlo.iter().flat_map(|f| f.px.chunks_exact(3));
    let it_w = wzor.iter().flat_map(|f| f.px.chunks_exact(3));
    for (pz, pw) in it_z.zip(it_w) {
        let (r, g, b) = (pz[0] as f64, pz[1] as f64, pz[2] as f64);
        let f = cechy(r, g, b);
        for i in 0..CECHY {
            for j in 0..=i {
                ata[i][j] += f[i] * f[j];
            }
            for c in 0..3 {
                aty[i][c] += f[i] * pw[c] as f64;
            }
        }
        let ir = (r * skala).round_ties_even().clamp(0.0, skala) as usize;
        let ig = (g * skala).round_ties_even().clamp(0.0, skala) as usize;
        let ib = (b * skala).round_ties_even().clamp(0.0, skala) as usize;
        let k = ir + n * ig + n * n * ib;
        cnt[k] += 1.0;
        suma[k][0] += pw[0] as f64;
        suma[k][1] += pw[1] as f64;
        suma[k][2] += pw[2] as f64;
    }
    for i in 0..CECHY {
        for j in 0..i {
            ata[j][i] = ata[i][j];
        }
    }
    let wsp = rozwiaz_normalne(&ata, &aty);
    let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let mut tab = Vec::with_capacity(n * n * n);
    for ib in 0..n {
        for ig in 0..n {
            for ir in 0..n {
                let k = ir + n * ig + n * n * ib;
                let f = cechy(s[ir], s[ig], s[ib]);
                let mut baza = [0.0f64; 3];
                for i in 0..CECHY {
                    for c in 0..3 {
                        baza[c] += f[i] * wsp[i][c];
                    }
                }
                let c = cnt[k];
                let waga = c / (c + 20.0);
                let mian = c.max(1.0);
                let mut p = [0.0f32; 3];
                for ch in 0..3 {
                    let v = waga * (suma[k][ch] / mian) + (1.0 - waga) * baza[ch];
                    p[ch] = v.clamp(0.0, 1.0) as f32;
                }
                tab.push(p);
            }
        }
    }
    let m = edytor::KOLOR_LUT_N;
    let sm: Vec<f64> = (0..m).map(|i| i as f64 / (m - 1) as f64).collect();
    let mut px = Vec::with_capacity(m * m * m * 3);
    for ib in 0..m {
        for ig in 0..m {
            for ir in 0..m {
                px.push(sm[ir] as f32);
                px.push(sm[ig] as f32);
                px.push(sm[ib] as f32);
            }
        }
    }
    let grid = Klatka {
        w: m * m * m,
        h: 1,
        px,
    };
    let duza = kolor_math::zastosuj_tab(&tab, n, &grid);
    Ok(duza
        .px
        .chunks_exact(3)
        .map(|p| (p[0] as f64, p[1] as f64, p[2] as f64))
        .collect())
}

// ------------------------------------------------------------------ opis i arkusz

fn opis(m: &Pomiar) -> String {
    let mut s = format!(
        "jasność {:.2} (p10 {:.2}, p90 {:.2})  przepalenia {:.1}%  czernie {:.1}%  dominanta {:.1}  nasycenie {:.0}",
        m.jasnosc, m.p10, m.p90, m.przepalenia, m.czernie, m.dominanta, m.nasycenie
    );
    if let Some(sk) = &m.skora {
        s.push_str(&format!("  skóra {:.0}° {:.2}", sk.odcien, sk.jasnosc));
    }
    s
}

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy() -> Result<Self, BladSkryptu> {
        let baza = std::env::temp_dir();
        for _ in 0..1000 {
            let nr = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
            let p = baza.join(format!("jarvo-kolor-{}-{nr}", std::process::id()));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self { sciezka: p }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Blad::systemu(e, &p).into()),
            }
        }
        Err(traceback(
            "FileExistsError",
            "[Errno 17] No usable temporary directory name found",
        ))
    }

    fn plik(&self, nazwa: &str) -> PathBuf {
        self.sciezka.join(nazwa)
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        if let Ok(rd) = fs::read_dir(&self.sciezka) {
            for e in rd.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        let _ = fs::remove_dir(&self.sciezka);
    }
}

struct Wiersz {
    src: PathBuf,
    info: Info,
    t: f64,
    h: usize,
    grade: Map<String, Value>,
    podpis: String,
    przed: Pomiar,
    po: Pomiar,
    skora_uwaga: Option<String>,
}

fn klatka_rgb8(
    ffmpeg: &str,
    plugin_dir: &Path,
    w: &Wiersz,
    grade: Option<&Map<String, Value>>,
) -> Result<Vec<u8>, BladSkryptu> {
    let raw = kolor_math::klatka_rgb(
        OsStr::new(ffmpeg),
        plugin_dir,
        &w.src,
        &w.info,
        w.t,
        (ARKUSZ_W, w.h),
        grade,
    )?;
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        let u = (v * 65535.0f32).round() as u16;
        out.push((u >> 8) as u8);
    }
    Ok(out)
}

fn kopiuj_obraz(canvas: &mut [u8], cw: usize, img: &[u8], w: usize, h: usize, x: usize, y: usize) {
    for row in 0..h {
        let src = row * w * 3;
        let dst = ((y + row) * cw + x) * 3;
        canvas[dst..dst + w * 3].copy_from_slice(&img[src..src + w * 3]);
    }
}

#[allow(clippy::too_many_arguments)]
fn drawtext_filtr(
    tmp: &KatalogTymczasowy,
    licznik: &mut usize,
    tekst: &str,
    font: Option<&Path>,
    rozmiar: i32,
    kolor: u32,
    obramowanie: Option<i32>,
    x: i64,
    y: i64,
) -> Result<Option<String>, BladSkryptu> {
    if tekst.is_empty() {
        return Ok(None);
    }
    let plik = tmp.plik(&format!("t{}.txt", *licznik));
    *licznik += 1;
    fs::write(&plik, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
    let mut opcje = Vec::new();
    if let Some(f) = font {
        opcje.push(format!("fontfile={}", wideo_lib::sciezka_filtra(f)?));
    }
    opcje.push(format!("textfile={}", wideo_lib::sciezka_filtra(&plik)?));
    opcje.push("expansion=none".to_owned());
    opcje.push(format!("fontsize={rozmiar}"));
    opcje.push(format!("fontcolor=0x{kolor:06X}"));
    if let Some(w) = obramowanie {
        opcje.push(format!("borderw={w}"));
        opcje.push("bordercolor=0x000000".to_owned());
    }
    opcje.push(format!("x={x}"));
    opcje.push(format!("y={y}"));
    Ok(Some(format!("drawtext={}", opcje.join(":"))))
}

fn arkusz_obraz(
    stan: &crate::Stan,
    wiersze: &[Wiersz],
    out: &Path,
    tytul: &str,
) -> Result<(), BladSkryptu> {
    let ffmpeg = wideo_lib::need("ffmpeg")?;
    let font_gruby = util::czcionka_plik(true);
    let font_maly = util::czcionka_plik(false);
    let gora = if tytul.is_empty() { 0usize } else { 44usize };
    let width = 2 * ARKUSZ_W + 12;
    let height = gora + wiersze.iter().map(|w| w.h + 64).sum::<usize>();
    let mut canvas = vec![24u8; width * height * 3];
    let mut y_img = gora;
    for w in wiersze {
        let przed = klatka_rgb8(&ffmpeg, &stan.plugin_dir, w, None)?;
        let po = klatka_rgb8(&ffmpeg, &stan.plugin_dir, w, Some(&w.grade))?;
        kopiuj_obraz(&mut canvas, width, &przed, ARKUSZ_W, w.h, 0, y_img);
        kopiuj_obraz(&mut canvas, width, &po, ARKUSZ_W, w.h, ARKUSZ_W + 12, y_img);
        y_img += w.h + 64;
    }
    let tmp = KatalogTymczasowy::nowy()?;
    let mut filtry = Vec::new();
    let mut licznik = 0usize;
    if !tytul.is_empty() {
        if let Some(f) = drawtext_filtr(
            &tmp,
            &mut licznik,
            tytul,
            font_gruby.as_deref(),
            22,
            0xF0F0F0,
            None,
            12,
            10,
        )? {
            filtry.push(f);
        }
    }
    let mut y_txt = gora as i64;
    for w in wiersze {
        let h = w.h as i64;
        if let Some(f) = drawtext_filtr(
            &tmp,
            &mut licznik,
            "przed",
            font_maly.as_deref(),
            16,
            0xFFFFFF,
            Some(2),
            8,
            y_txt + 6,
        )? {
            filtry.push(f);
        }
        if let Some(f) = drawtext_filtr(
            &tmp,
            &mut licznik,
            &format!("po {}", w.podpis),
            font_maly.as_deref(),
            16,
            0xFFFFFF,
            Some(2),
            ARKUSZ_W as i64 + 20,
            y_txt + 6,
        )? {
            filtry.push(f);
        }
        if let Some(f) = drawtext_filtr(
            &tmp,
            &mut licznik,
            &format!("przed: {}", opis(&w.przed)),
            font_maly.as_deref(),
            16,
            0xC8C8C8,
            None,
            8,
            y_txt + h + 6,
        )? {
            filtry.push(f);
        }
        if let Some(f) = drawtext_filtr(
            &tmp,
            &mut licznik,
            &format!("po:    {}", opis(&w.po)),
            font_maly.as_deref(),
            16,
            0xFFE696,
            None,
            8,
            y_txt + h + 32,
        )? {
            filtry.push(f);
        }
        y_txt += h + 64;
    }
    let canvas_path = tmp.plik("canvas.rgb");
    fs::write(&canvas_path, &canvas).map_err(|e| Blad::systemu(e, &canvas_path))?;
    rodzic_utworz(out)?;
    let vf = if filtry.is_empty() {
        "null".to_owned()
    } else {
        filtry.join(",")
    };
    let mut args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    args.extend(ff_limit());
    args.extend([
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{width}x{height}"),
        "-i".to_owned(),
        edytor::tekst_sciezki(&canvas_path),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        vf,
        "-q:v".to_owned(),
        "2".to_owned(),
        edytor::tekst_sciezki(out),
    ]);
    let wynik = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&ffmpeg)))?;
    if !wynik.status.success() {
        let err = String::from_utf8_lossy(&wynik.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "arkusz: ffmpeg {}",
            kolor_math::ostatnie_znaki(&err, 400)
        )));
    }
    Ok(())
}

// ------------------------------------------------------------------ scopes

#[allow(clippy::too_many_arguments)]
fn rysuj_linie(
    raw: &mut [u8],
    w: usize,
    h: usize,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    kolor: [u8; 3],
) {
    let dx = (x1 - x0).abs();
    let dy = (y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut x = x0;
    let mut y = y0;
    let mut err = dx - dy;
    loop {
        if x >= 0 && x < w as i64 && y >= 0 && y < h as i64 {
            let idx = ((y as usize) * w + x as usize) * 3;
            raw[idx] = kolor[0];
            raw[idx + 1] = kolor[1];
            raw[idx + 2] = kolor[2];
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 > -dy {
            err -= dy;
            x += sx;
        }
        if e2 < dx {
            err += dx;
            y += sy;
        }
    }
}

fn scopes_obraz(
    stan: &crate::Stan,
    src: &Path,
    t: f64,
    grade: &Map<String, Value>,
    out: &Path,
) -> Result<(), BladSkryptu> {
    let info = kolor_math::info(stan, src)?;
    rodzic_utworz(out)?;
    let ffmpeg = wideo_lib::need("ffmpeg")?;
    let vf = tor::kolor_scopes_vf(grade, &info.sdr, &stan.plugin_dir)?;
    let mut args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    args.extend(ff_limit());
    args.extend([
        "-ss".to_owned(),
        format!("{t:.3}"),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-filter_complex".to_owned(),
        vf,
        edytor::tekst_sciezki(out),
    ]);
    let wynik = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&ffmpeg)))?;
    if !wynik.status.success() {
        let err = String::from_utf8_lossy(&wynik.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "scopes: ffmpeg {}",
            kolor_math::ostatnie_znaki(&err, 400)
        )));
    }
    let out_s = edytor::tekst_sciezki(out);
    let mut dec_args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
    ];
    dec_args.extend(ff_limit());
    dec_args.extend([
        "-i".to_owned(),
        out_s.clone(),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-".to_owned(),
    ]);
    let dec = Command::new(&ffmpeg)
        .args(&dec_args)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&ffmpeg)))?;
    let potrzebne = 1280usize * 720 * 3;
    if !dec.status.success() || dec.stdout.len() < potrzebne {
        let err = String::from_utf8_lossy(&dec.stderr);
        return Err(traceback(
            "OSError",
            format!(
                "cannot identify image file {}: {}",
                system::repr_napisu(&out_s),
                kolor_math::ostatnie_znaki(&err, 200)
            ),
        ));
    }
    let mut raw = dec.stdout[..potrzebne].to_vec();
    let cx = 640 + 140 + 180i64;
    let cy = 360 + 180i64;
    let rr = 170.0f64;
    let a = SKORA_LINIA.to_radians();
    let x1 = (cx as f64 + rr * a.cos()) as i64;
    let y1 = (cy as f64 - rr * a.sin()) as i64;
    rysuj_linie(&mut raw, 1280, 720, cx, cy, x1, y1, [255, 200, 150]);
    let tmp = KatalogTymczasowy::nowy()?;
    let raw_path = tmp.plik("scopes.rgb");
    fs::write(&raw_path, &raw).map_err(|e| Blad::systemu(e, &raw_path))?;
    let raw_s = edytor::tekst_sciezki(&raw_path);
    let mut enc_args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    enc_args.extend(ff_limit());
    enc_args.extend([
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        "1280x720".to_owned(),
        "-i".to_owned(),
        raw_s,
        "-frames:v".to_owned(),
        "1".to_owned(),
        out_s,
    ]);
    let enc = Command::new(&ffmpeg)
        .args(&enc_args)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&ffmpeg)))?;
    if !enc.status.success() {
        let err = String::from_utf8_lossy(&enc.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "scopes: ffmpeg {}",
            kolor_math::ostatnie_znaki(&err, 400)
        )));
    }
    Ok(())
}

// ------------------------------------------------------------------ naloz

fn karta_vaapi() -> Option<String> {
    let ffmpeg = wideo_lib::need("ffmpeg").ok()?;
    for karta in edytor::karty_vaapi() {
        let mut args: Vec<String> = vec![
            ffmpeg.clone(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-vaapi_device".to_owned(),
            karta.clone(),
            "-f".to_owned(),
            "lavfi".to_owned(),
            "-i".to_owned(),
            "color=c=black:s=64x64:r=30:d=0.1".to_owned(),
            "-vf".to_owned(),
            edytor::VAAPI_KONIEC.to_owned(),
        ];
        args.extend(edytor::_vaapi_wyjscie(18, "medium", true, Some((1080, 1920))));
        args.extend(["-f".to_owned(), "null".to_owned(), "-".to_owned()]);
        let Ok(mut dziecko) = Command::new(&args[0])
            .args(&args[1..])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let start = Instant::now();
        let ok = loop {
            match dziecko.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    break false;
                }
            }
        };
        if ok {
            return Some(karta);
        }
    }
    None
}

fn koder_wideo(w: i64, h: i64) -> Result<edytor::Koder, BladSkryptu> {
    let tryb = edytor::tryb_kodera();
    let karta = if tryb == "auto" {
        karta_vaapi()
    } else if tryb == "vaapi" {
        Some(
            edytor::karty_vaapi()
                .into_iter()
                .next()
                .unwrap_or_else(|| edytor::KARTA_DOMYSLNA.to_owned()),
        )
    } else {
        None
    };
    let enc = edytor::enc_limits();
    edytor::koder_wideo_z(
        18,
        "medium",
        true,
        Some((w, h)),
        &tryb,
        karta.as_deref(),
        &enc,
    )
    .map_err(BladSkryptu::from)
}

fn naloz(
    stan: &crate::Stan,
    src: &Path,
    grade: &Map<String, Value>,
    out: &Path,
    od: Option<f64>,
    do_: Option<f64>,
) -> Result<Map<String, Value>, BladSkryptu> {
    let info = kolor_math::info(stan, src)?;
    if info.w <= 0 || info.h <= 0 {
        return Err(traceback(
            "TypeError",
            "'NoneType' object is not subscriptable",
        ));
    }
    let kod = koder_wideo(info.w, info.h)?;
    let lanc = tor::kolor_lancuch(
        &Value::Object(grade.clone()),
        &info.sdr,
        info.w.min(info.h),
        "k",
        &stan.plugin_dir,
    )?;
    let mut czesci: Vec<String> = Vec::new();
    if !lanc.is_empty() {
        czesci.push(lanc);
    }
    czesci.push("setsar=1".to_owned());
    czesci.push("format=yuv420p".to_owned());
    let vf = kod.obraz(&czesci.join(","));
    let ffmpeg = wideo_lib::need("ffmpeg")?;
    let mut args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    args.extend(ff_limit());
    args.extend(kod.wejscie.iter().cloned());
    if let Some(od) = od.filter(|x| *x != 0.0) {
        args.push("-ss".to_owned());
        args.push(format!("{od:.3}"));
    }
    args.push("-i".to_owned());
    args.push(edytor::tekst_sciezki(src));
    if let Some(do_) = do_.filter(|x| *x != 0.0) {
        args.push("-t".to_owned());
        args.push(format!("{:.3}", do_ - od.unwrap_or(0.0)));
    }
    args.extend([
        "-filter_complex".to_owned(),
        format!("[0:v]{vf}[v]"),
        "-map".to_owned(),
        "[v]".to_owned(),
        "-map".to_owned(),
        "0:a?".to_owned(),
    ]);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend([
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "192k".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        edytor::tekst_sciezki(out),
    ]);
    let t0 = SystemTime::now();
    let wynik = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&ffmpeg)))?;
    let sek = SystemTime::now()
        .duration_since(t0)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    if !wynik.status.success() {
        let err = String::from_utf8_lossy(&wynik.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "naloz: ffmpeg {}",
            kolor_math::ostatnie_znaki(&err, 500)
        )));
    }
    let mut wynik_map = Map::new();
    wynik_map.insert("plik".to_owned(), Value::String(edytor::as_posix(out)));
    wynik_map.insert(
        "sek".to_owned(),
        serde_json::Number::from_f64(edytor::zaokraglij(sek, 2)).map_or(Value::Null, Value::Number),
    );
    wynik_map.insert("koder".to_owned(), Value::String(kod.rodzaj.clone()));
    Ok(wynik_map)
}

// ------------------------------------------------------------------ główne

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'cmd'"))?;
    let stan = stan();
    match cmd {
        "pomiar" => {
            let src = sciezka(&tekst_pola(&pola, "plik")?);
            let grade = wczytaj_grade(opt_tekst(&pola, "grade"))?;
            let klatek = klatek_z_pola(&pola);
            let (ts, fr, tw, uw) = klatki_i_twarze(
                &stan,
                &src,
                opt_f64(&pola, "od"),
                opt_f64(&pola, "do"),
                klatek,
                Some(&grade),
                !flaga(&pola, "bez_twarzy"),
            )?;
            let p = kolor_math::pomiar(&fr, tw.as_ref()).map_err(blad_obliczen)?;
            let mut wynik = Map::new();
            wynik.insert("plik".to_owned(), Value::String(edytor::as_posix(&src)));
            wynik.insert(
                "chwile".to_owned(),
                Value::Array(
                    ts.iter()
                        .map(|&x| serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number))
                        .collect(),
                ),
            );
            if let Value::Object(pm) = p.to_value() {
                for (k, v) in pm {
                    wynik.insert(k, v);
                }
            }
            if let Some(u) = uw.filter(|s| !s.is_empty()) {
                wynik.insert("skora_uwaga".to_owned(), Value::String(u));
            }
            drukuj(&Value::Object(wynik));
        }
        "auto" => {
            let src = sciezka(&tekst_pola(&pola, "plik")?);
            let klatek = klatek_z_pola(&pola);
            let (_, fr, tw, uw) = klatki_i_twarze(
                &stan,
                &src,
                opt_f64(&pola, "od"),
                opt_f64(&pola, "do"),
                klatek,
                None,
                !flaga(&pola, "bez_twarzy"),
            )?;
            let baza = wczytaj_grade(opt_tekst(&pola, "grade"))?;
            let w = kolor_math::auto(&fr, tw.as_ref(), &baza, &stan.plugin_dir).map_err(blad_obliczen)?;
            let mut wynik = Map::new();
            wynik.insert("plik".to_owned(), Value::String(edytor::as_posix(&src)));
            wynik.insert("grade".to_owned(), Value::Object(w.grade));
            wynik.insert("przed".to_owned(), w.przed.to_value());
            wynik.insert("po".to_owned(), w.po.to_value());
            wynik.insert("kroki".to_owned(), Value::Array(w.kroki));
            if let Some(u) = uw.filter(|s| !s.is_empty()) {
                wynik.insert("skora_uwaga".to_owned(), Value::String(u));
            }
            let val = Value::Object(wynik);
            zapisz_json(&val, opt_tekst(&pola, "wyjscie"))?;
            drukuj(&val);
        }
        "dopasuj" => {
            let wzor_src = sciezka(&tekst_pola(&pola, "wzor")?);
            let klatek = klatek_z_pola(&pola);
            let bez_twarzy = flaga(&pola, "bez_twarzy");
            let (_, fw, tw) = pomiar_pliku(
                &stan,
                &wzor_src,
                opt_f64(&pola, "od"),
                opt_f64(&pola, "do"),
                klatek,
                None,
                !bez_twarzy,
            )?;
            let wzor = kolor_math::pomiar(&fw, tw.as_ref()).map_err(blad_obliczen)?;
            let sila = opt_f64(&pola, "sila").unwrap_or(0.7);
            let ujecia = pola
                .get("ujecia")
                .and_then(Value::as_array)
                .ok_or_else(|| traceback("KeyError", "'ujecia'"))?;
            let out_dir = opt_tekst(&pola, "wyjscie").filter(|s| !s.is_empty());
            let mut wyniki = Vec::with_capacity(ujecia.len());
            for u in ujecia {
                let u = u
                    .as_str()
                    .ok_or_else(|| traceback("TypeError", "ujęcie to nie napis"))?;
                let src = sciezka(u);
                let (_, fr, tu) =
                    pomiar_pliku(&stan, &src, None, None, klatek, None, !bez_twarzy)?;
                let dop = kolor_math::dopasuj(
                    &wzor,
                    &fr,
                    tu.as_ref(),
                    &Map::new(),
                    sila,
                    &stan.plugin_dir,
                )
                .map_err(blad_obliczen)?;
                let mut w = Map::new();
                w.insert("plik".to_owned(), Value::String(edytor::as_posix(&src)));
                for (k, v) in dop.to_map() {
                    w.insert(k, v);
                }
                if let Some(out) = out_dir {
                    let plik = zlacz(
                        &sciezka(out),
                        Path::new(&format!("{}.kolor.json", edytor::rdzen_sciezki(&src))),
                    );
                    zapisz_json_do(&Value::Object(w.clone()), &plik)?;
                }
                wyniki.push(Value::Object(w));
            }
            drukuj(&Value::Array(wyniki));
        }
        "look" => {
            let nazwa = tekst_pola(&pola, "nazwa")?;
            if nazwa == "lista" {
                drukuj(&Value::Array(looki(&stan)?));
            } else if nazwa == "wypiecz" {
                let kat = katalog_looki(&stan.plugin_dir);
                let pliki = kolor_math::wypiecz_looki(&kat, &stan.plugin_dir)?;
                let lista: Vec<Value> = pliki
                    .iter()
                    .map(|p| Value::String(edytor::as_posix(p.as_path())))
                    .collect();
                drukuj(&Value::Array(lista));
            } else {
                if tor::kolor_look_plik(&nazwa, &stan.plugin_dir).is_none() {
                    return Err(BladSkryptu::SystemExit(format!(
                        "nie ma looku {}: kolor.py look lista",
                        system::repr_napisu(&nazwa)
                    )));
                }
                let grade = wczytaj_grade(opt_tekst(&pola, "grade"))?;
                let g = tor::kolor_z_lookiem(
                    &grade,
                    &nazwa,
                    opt_f64(&pola, "sila"),
                    &stan.plugin_dir,
                );
                let val = Value::Object(g);
                zapisz_json(&val, opt_tekst(&pola, "wyjscie"))?;
                drukuj(&val);
            }
        }
        "naucz" => {
            let wzorzec = sciezka(&tekst_pola(&pola, "wzorzec")?);
            let nazwa = tekst_pola(&pola, "nazwa")?;
            let klatek = klatek_z_pola(&pola);
            let (_, fw, _) = pomiar_pliku(
                &stan,
                &wzorzec,
                opt_f64(&pola, "od"),
                opt_f64(&pola, "do"),
                klatek,
                None,
                false,
            )?;
            let kat = match opt_tekst(&pola, "wyjscie").filter(|s| !s.is_empty()) {
                Some(s) => sciezka(s),
                None => wideo_lib::cache_dir(&["looki"])?,
            };
            fs::create_dir_all(&kat).map_err(|e| Blad::systemu(e, &kat))?;
            if flaga(&pola, "para") {
                let Some(zrodlo) = opt_tekst(&pola, "zrodlo").filter(|s| !s.is_empty()) else {
                    return Err(BladSkryptu::SystemExit(
                        "--para wymaga --zrodlo (te same klatki przed gradem)".to_owned(),
                    ));
                };
                let zrodlo = sciezka(zrodlo);
                let (_, fz, _) = pomiar_pliku(
                    &stan,
                    &zrodlo,
                    opt_f64(&pola, "od"),
                    opt_f64(&pola, "do"),
                    klatek,
                    None,
                    false,
                )?;
                let lut = naucz_tablice(&fz, &fw, 17)?;
                let cube = zlacz(&kat, Path::new(&format!("{nazwa}.cube")));
                let tekst = edytor::kolor_cube_tekst(&lut, edytor::KOLOR_LUT_N, &nazwa);
                przenosne::zapisz_platformowo(&cube, &tekst)?;
                let cube_s = edytor::as_posix(&cube);
                let mut look = Map::new();
                look.insert("nazwa".to_owned(), Value::String(cube_s.clone()));
                look.insert(
                    "sila".to_owned(),
                    serde_json::Number::from_f64(1.0).map_or(Value::Null, Value::Number),
                );
                let mut grade = Map::new();
                grade.insert("look".to_owned(), Value::Object(look));
                let mut wynik = Map::new();
                wynik.insert("look".to_owned(), Value::String(cube_s));
                wynik.insert("rodzaj".to_owned(), Value::String("LUT z pary".to_owned()));
                wynik.insert("grade".to_owned(), Value::Object(grade));
                drukuj(&Value::Object(wynik));
            } else {
                let fz = match opt_tekst(&pola, "zrodlo").filter(|s| !s.is_empty()) {
                    Some(z) => {
                        let (_, f, _) =
                            pomiar_pliku(&stan, &sciezka(z), None, None, klatek, None, false)?;
                        Some(f)
                    }
                    None => None,
                };
                let g = kolor_math::naucz_przepis(&fw, fz.as_deref()).map_err(blad_obliczen)?;
                let plik = zlacz(&kat, Path::new(&format!("{nazwa}.json")));
                let mut rec = Map::new();
                rec.insert(
                    "do_czego".to_owned(),
                    Value::String(format!("nauczony z {}", edytor::nazwa_sciezki(&wzorzec))),
                );
                rec.insert("grade".to_owned(), Value::Object(g.clone()));
                let tekst = dumps(&Value::Object(rec), false, false, Some(1));
                przenosne::zapisz_platformowo(&plik, &tekst)?;
                let wypiecz = kolor_math::wypiecz_looki(&kat, &stan.plugin_dir)?;
                let cubes: Vec<Value> = wypiecz
                    .iter()
                    .filter(|p| edytor::rdzen_sciezki(p.as_path()) == nazwa)
                    .map(|p| Value::String(edytor::as_posix(p.as_path())))
                    .collect();
                let mut wynik = Map::new();
                wynik.insert("look".to_owned(), Value::String(edytor::as_posix(&plik)));
                wynik.insert("cube".to_owned(), Value::Array(cubes));
                wynik.insert(
                    "rodzaj".to_owned(),
                    Value::String("przepis ze statystyk".to_owned()),
                );
                wynik.insert("grade".to_owned(), Value::Object(g));
                drukuj(&Value::Object(wynik));
            }
        }
        "naloz" => {
            let grade = wczytaj_grade(opt_tekst(&pola, "grade"))?;
            let src = sciezka(&tekst_pola(&pola, "plik")?);
            let out = sciezka(&tekst_pola(&pola, "wyjscie")?);
            let wynik = naloz(
                &stan,
                &src,
                &grade,
                &out,
                opt_f64(&pola, "od"),
                opt_f64(&pola, "do"),
            )?;
            drukuj(&Value::Object(wynik));
        }
        "arkusz" => {
            let pliki = pola
                .get("pliki")
                .and_then(Value::as_array)
                .ok_or_else(|| traceback("KeyError", "'pliki'"))?;
            let bez_twarzy = flaga(&pola, "bez_twarzy");
            let chwila = opt_f64(&pola, "chwila");
            let mut wiersze = Vec::with_capacity(pliki.len());
            for f in pliki {
                let f = f
                    .as_str()
                    .ok_or_else(|| traceback("TypeError", "plik to nie napis"))?;
                let (nazwa, sek) = match f.rfind('@') {
                    Some(i) => (&f[..i], &f[i + 1..]),
                    None => ("", f),
                };
                let bez = sek.replacen('.', "", 1);
                let ma_sek = !nazwa.is_empty() && !bez.is_empty() && bez.chars().all(|c| c.is_ascii_digit());
                let src = if ma_sek {
                    sciezka(nazwa)
                } else {
                    sciezka(f)
                };
                let info = kolor_math::info(&stan, &src)?;
                let dur = info.duration;
                let t = if ma_sek {
                    let mut s = sek.to_owned();
                    if s.starts_with('.') {
                        s.insert(0, '0');
                    }
                    if s.ends_with('.') {
                        s.push('0');
                    }
                    s.parse::<f64>().map_err(|_| {
                        traceback(
                            "ValueError",
                            format!("could not convert string to float: {}", system::repr_napisu(sek)),
                        )
                    })?
                } else if let Some(ch) = chwila {
                    ch
                } else {
                    dur / 2.0
                };
                let ts = vec![t];
                let fr0 = kolor_math::klatki_info(
                    &stan,
                    &src,
                    &info,
                    &ts,
                    kolor_math::BOK,
                    None,
                )?;
                let (tw, uw) = if bez_twarzy {
                    (None, None)
                } else {
                    kolor_math::twarze_z_uwaga(&fr0, true)
                };
                let mut g = wczytaj_grade(opt_tekst(&pola, "grade"))?;
                let mut podpis = "grade".to_owned();
                if flaga(&pola, "auto") {
                    let w = kolor_math::auto(&fr0, tw.as_ref(), &g, &stan.plugin_dir)
                        .map_err(blad_obliczen)?;
                    g = w.grade;
                    podpis = "auto".to_owned();
                }
                if let Some(look) = opt_tekst(&pola, "look").filter(|s| !s.is_empty()) {
                    g = tor::kolor_z_lookiem(
                        &g,
                        look,
                        opt_f64(&pola, "sila"),
                        &stan.plugin_dir,
                    );
                    let stem = edytor::rdzen_sciezki(&sciezka(look));
                    let sila = g
                        .get("look")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("sila"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    podpis = format!("{podpis} + {stem} {}", edytor::py_g(sila));
                }
                let przed = kolor_math::pomiar(&fr0, tw.as_ref()).map_err(blad_obliczen)?;
                let fr_po = kolor_math::klatki_info(
                    &stan,
                    &src,
                    &info,
                    &ts,
                    kolor_math::BOK,
                    Some(&g),
                )?;
                let po = kolor_math::pomiar(&fr_po, tw.as_ref()).map_err(blad_obliczen)?;
                let h = wideo_lib::even(
                    (ARKUSZ_W as f64) * (info.h as f64) / (info.w.max(1) as f64),
                ) as usize;
                wiersze.push(Wiersz {
                    src,
                    info,
                    t,
                    h,
                    grade: g,
                    podpis,
                    przed,
                    po,
                    skora_uwaga: uw,
                });
            }
            let out = sciezka(&tekst_pola(&pola, "wyjscie")?);
            let tytul = opt_tekst(&pola, "tytul").unwrap_or("");
            arkusz_obraz(&stan, &wiersze, &out, tytul)?;
            let lista: Vec<Value> = wiersze
                .iter()
                .map(|w| {
                    let mut m = Map::new();
                    m.insert("plik".to_owned(), Value::String(edytor::as_posix(&w.src)));
                    m.insert("grade".to_owned(), Value::Object(w.grade.clone()));
                    m.insert("przed".to_owned(), w.przed.to_value());
                    m.insert("po".to_owned(), w.po.to_value());
                    if let Some(u) = &w.skora_uwaga
                        && !u.is_empty()
                    {
                        m.insert("skora_uwaga".to_owned(), Value::String(u.clone()));
                    }
                    Value::Object(m)
                })
                .collect();
            drukuj(&Value::Array(lista));
            println!("MEDIA:{}", edytor::tekst_sciezki(&out));
        }
        "scopes" => {
            let src = sciezka(&tekst_pola(&pola, "plik")?);
            let chwila = opt_f64(&pola, "chwila").unwrap_or(0.0);
            let grade = wczytaj_grade(opt_tekst(&pola, "grade"))?;
            let out = sciezka(&tekst_pola(&pola, "wyjscie")?);
            scopes_obraz(&stan, &src, chwila, &grade, &out)?;
            println!("MEDIA:{}", edytor::tekst_sciezki(&out));
        }
        "lut" => {
            let g = wczytaj_grade(opt_tekst(&pola, "grade"))?;
            let out = sciezka(&tekst_pola(&pola, "wyjscie")?);
            rodzic_utworz(&out)?;
            if edytor::sufiks_sciezki(&out).to_lowercase() == ".png" {
                let png = tor::kolor_lut_png(&g, edytor::KOLOR_LUT_N, &stan.plugin_dir);
                fs::write(&out, png).map_err(|e| Blad::systemu(e, &out))?;
            } else {
                let n = edytor::KOLOR_LUT_N;
                let lut = tor::kolor_lut(&Value::Object(g), n, &stan.plugin_dir)
                    .unwrap_or_else(|| {
                        let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
                        let mut identity = Vec::with_capacity(n * n * n);
                        for &b in &s {
                            for &gg in &s {
                                for &r in &s {
                                    identity.push((r, gg, b));
                                }
                            }
                        }
                        identity
                    });
                let tytul = edytor::rdzen_sciezki(&out);
                let tekst = edytor::kolor_cube_tekst(&lut, n, &tytul);
                przenosne::zapisz_platformowo(&out, &tekst)?;
            }
            println!("{}", edytor::as_posix(&out));
        }
        inne => {
            return Err(BladSkryptu::SystemExit(format!(
                "nieznane polecenie {}",
                system::repr_napisu(inne)
            )));
        }
    }
    Ok(0)
}

/// Uruchamia `kolor.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn naucz_tablice_grad_liniowy() {
        let s = [0.0f32, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let mut px = Vec::new();
        let mut wz = Vec::new();
        for &b in &s {
            for &g in &s {
                for &r in &s {
                    px.extend_from_slice(&[r, g, b]);
                    wz.extend_from_slice(&[r * 0.9, g * 0.8, b * 0.7]);
                }
            }
        }
        let zrodlo = [Klatka { w: 64, h: 1, px }];
        let wzor = [Klatka { w: 64, h: 1, px: wz }];
        let lut = naucz_tablice(&zrodlo, &wzor, 17).expect("LUT z pary");
        let m = edytor::KOLOR_LUT_N;
        assert_eq!(lut.len(), m * m * m);
        for ib in 0..m {
            for ig in 0..m {
                for ir in 0..m {
                    let idx = ir + m * ig + m * m * ib;
                    let r = ir as f64 / (m - 1) as f64;
                    let g = ig as f64 / (m - 1) as f64;
                    let b = ib as f64 / (m - 1) as f64;
                    let (lr, lg, lb) = lut[idx];
                    assert!((lr - r * 0.9).abs() < 3e-3, "r {r}: {lr}");
                    assert!((lg - g * 0.8).abs() < 3e-3, "g {g}: {lg}");
                    assert!((lb - b * 0.7).abs() < 3e-3, "b {b}: {lb}");
                }
            }
        }
    }
}
