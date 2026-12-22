//! Natywne wejście generatora grafiki strony `site/tools/swiat.py` (wraz z bibliotekami `px.py` i `postacie.py`).
//!
//! Wyrocznia: `site/tools/{swiat,px,postacie}.py` z commita `0a30e08f` (grafika strony z main).
//! Cała logika rysowania, paleta, dithering, postacie, latarnia, napisy i atlas są tutaj. PIL (Pillow)
//! jest używany wyłącznie w cienkim styku `site/tools/swiat_model.py`: odczyt i resize `robot-front.png`
//! oraz zapis gotowych pikseli RGBA do bezstratnego WebP (`lossless=True, quality=100, method=6`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::Blad as BladR;
use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;

const W: i32 = 600;
const C: i32 = 400;
const S: i32 = 80;
const PH: i32 = 300;

const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[derive(Debug)]
enum BladSwiat {
    Traceback { typ: String, tekst: String },
}

impl BladSwiat {
    fn traceback(typ: impl Into<String>, tekst: impl Into<String>) -> Self {
        BladSwiat::Traceback {
            typ: typ.into(),
            tekst: tekst.into(),
        }
    }
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn blad_systemu(e: io::Error, p: &Path) -> BladSwiat {
    let typ = match e.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::WouldBlock => "BlockingIOError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    };
    BladSwiat::traceback(typ, BladR::systemu(e, p).to_string())
}


// ------------------------------------------------------------------ kolory i płótno (px.py)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kolor([u8; 4]);

fn k(s: &str) -> Kolor {
    let rgb = match s {
        "m0" => [0x0A, 0x0D, 0x14],
        "m1" => [0x0E, 0x12, 0x1A],
        "m2" => [0x17, 0x1D, 0x29],
        "m3" => [0x23, 0x2B, 0x3B],
        "m4" => [0x34, 0x3D, 0x50],
        "m5" => [0x52, 0x5C, 0x72],
        "m6" => [0x74, 0x7D, 0x90],
        "m7" => [0xA7, 0xAE, 0xBE],
        "w0" => [0xFF, 0xFD, 0xF4],
        "w1" => [0xF2, 0xF1, 0xE8],
        "w2" => [0xDE, 0xDB, 0xCD],
        "w3" => [0xC2, 0xBD, 0xAC],
        "w4" => [0x9A, 0x94, 0x84],
        "c0" => [0x24, 0x09, 0x0F],
        "c1" => [0x3D, 0x0D, 0x19],
        "c2" => [0x6A, 0x10, 0x24],
        "c3" => [0x98, 0x16, 0x2C],
        "c4" => [0xD4, 0x21, 0x3D],
        "c5" => [0xEE, 0x44, 0x57],
        "c6" => [0xFF, 0x7E, 0x6B],
        "c7" => [0xFF, 0xB5, 0x8F],
        "l0" => [0x2B, 0x42, 0x10],
        "l1" => [0x5C, 0x85, 0x18],
        "l2" => [0x8F, 0xCB, 0x26],
        "l3" => [0xB8, 0xFF, 0x3D],
        "l4" => [0xE2, 0xFF, 0x9E],
        _ => {
            let h = s.trim_start_matches('#');
            let mut out = [0u8; 3];
            for (i, slot) in out.iter_mut().enumerate() {
                let start = i * 2;
                let czesc = h.get(start..start + 2).unwrap_or_else(|| {
                    panic!("invalid literal for int() with base 16: {s:?}")
                });
                *slot = u8::from_str_radix(czesc, 16).unwrap_or_else(|_| {
                    panic!("invalid literal for int() with base 16: {czesc:?}")
                });
            }
            out
        }
    };
    Kolor([rgb[0], rgb[1], rgb[2], 255])
}

#[derive(Clone, Debug)]
struct Px {
    w: i32,
    h: i32,
    px: Vec<Kolor>,
}

impl Px {
    fn new(w: i32, h: i32, fill: Option<Kolor>) -> Self {
        let tlo = fill.unwrap_or(Kolor([0, 0, 0, 0]));
        Px {
            w,
            h,
            px: vec![tlo; (w.max(0) * h.max(0)) as usize],
        }
    }

    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        if x >= 0 && x < self.w && y >= 0 && y < self.h {
            Some((y * self.w + x) as usize)
        } else {
            None
        }
    }

    fn ustaw(&mut self, x: i32, y: i32, c: Kolor) {
        if let Some(i) = self.idx(x, y) {
            self.px[i] = c;
        }
    }

    fn dot(&mut self, x: i32, y: i32, c: Kolor) {
        self.ustaw(x, y, c);
    }

    fn get(&self, x: i32, y: i32) -> Kolor {
        self.idx(x, y)
            .map(|i| self.px[i])
            .unwrap_or(Kolor([0, 0, 0, 0]))
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Kolor) {
        let j0 = y.max(0);
        let j1 = (y + h).min(self.h);
        let i0 = x.max(0);
        let i1 = (x + w).min(self.w);
        for j in j0..j1 {
            let baza = (j * self.w) as usize;
            for i in i0..i1 {
                self.px[baza + i as usize] = c;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn box_(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        c: Kolor,
        line: Kolor,
        hi: Option<Kolor>,
        lo: Option<Kolor>,
    ) {
        self.rect(x, y, w, h, line);
        self.rect(x + 1, y + 1, w - 2, h - 2, c);
        if let Some(hi) = hi {
            self.rect(x + 1, y + 1, w - 2, 1, hi);
            self.rect(x + 1, y + 1, 1, h - 2, hi);
        }
        if let Some(lo) = lo {
            self.rect(x + 1, y + h - 2, w - 2, 1, lo);
            self.rect(x + w - 2, y + 1, 1, h - 2, lo);
        }
    }

    fn dith<F: FnMut(i32, i32) -> f64>(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        c: Kolor,
        mut lvl: F,
    ) {
        let j0 = y.max(0);
        let j1 = (y + h).min(self.h);
        let i0 = x.max(0);
        let i1 = (x + w).min(self.w);
        for j in j0..j1 {
            let baza = (j * self.w) as usize;
            for i in i0..i1 {
                let v = lvl(i, j);
                if v * 16.0 > f64::from(BAYER[(j & 3) as usize][(i & 3) as usize]) + 0.5 {
                    self.px[baza + i as usize] = c;
                }
            }
        }
    }

    fn vgrad(&mut self, x: i32, y: i32, w: i32, h: i32, cols: &[Kolor]) {
        if cols.len() < 2 {
            return;
        }
        let n = (cols.len() - 1) as i32;
        let j0 = y.max(0);
        let j1 = (y + h).min(self.h);
        let i0 = x.max(0);
        let i1 = (x + w).min(self.w);
        for j in j0..j1 {
            let t = (j - y) as f64 / (h - 1).max(1) as f64 * n as f64;
            let kk = (t as i32).min(n - 1) as usize;
            let f = t - kk as f64;
            let baza = (j * self.w) as usize;
            for i in i0..i1 {
                let c = if f * 16.0 > f64::from(BAYER[(j & 3) as usize][(i & 3) as usize]) + 0.5 {
                    cols[kk + 1]
                } else {
                    cols[kk]
                };
                self.px[baza + i as usize] = c;
            }
        }
    }

    fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: Kolor, t: i32) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut e = dx + dy;
        loop {
            self.rect(x0 - t / 2, y0 - t / 2, t, t, c);
            if x0 == x1 && y0 == y1 {
                return;
            }
            let e2 = 2 * e;
            if e2 >= dy {
                e += dy;
                x0 += sx;
            }
            if e2 <= dx {
                e += dx;
                y0 += sy;
            }
        }
    }

    fn disc(&mut self, cx: f64, cy: f64, r: f64, c: Kolor) {
        self.disc_zakres(cx, cy, r, c, 0.0);
    }

    fn disc_zakres(&mut self, cx: f64, cy: f64, r: f64, c: Kolor, r0: f64) {
        let j_start = (cy - r) as i32 - 1;
        let j_stop = (cy + r) as i32 + 2;
        let i_start = (cx - r) as i32 - 1;
        let i_stop = (cx + r) as i32 + 2;
        for j in j_start..j_stop {
            for i in i_start..i_stop {
                let dx = i as f64 - cx;
                let dy = j as f64 - cy;
                let d = (dx.powf(2.0) + dy.powf(2.0)).powf(0.5);
                if r0 <= d && d <= r {
                    self.ustaw(i, j, c);
                }
            }
        }
    }

    #[allow(dead_code)]
    fn bitmap(&mut self, x: i32, y: i32, rows: &[&str], pal: &[(char, Kolor)], s: i32) {
        for (j, row) in rows.iter().enumerate() {
            for (i, ch) in row.chars().enumerate() {
                if let Some((_, c)) = pal.iter().find(|(znak, _)| *znak == ch) {
                    self.rect(x + i as i32 * s, y + j as i32 * s, s, s, *c);
                }
            }
        }
    }

    fn paste(&mut self, o: &Px, x: i32, y: i32) {
        for sy in 0..o.h {
            for sx in 0..o.w {
                let Some(di) = self.idx(x + sx, y + sy) else {
                    continue;
                };
                let src = o.px[(sy * o.w + sx) as usize];
                let dst = self.px[di];
                let sa = u32::from(src.0[3]);
                let da = u32::from(dst.0[3]);
                if sa == 0 {
                    continue;
                }
                if sa == 255 || da == 0 {
                    self.px[di] = src;
                    continue;
                }
                let blend = (sa * da + 127) / 255;
                let oa = sa + da - blend;
                let mut out = [0u8; 4];
                for c in 0..3 {
                    let num = u32::from(src.0[c]) * sa + u32::from(dst.0[c]) * (da - blend);
                    out[c] = ((num + oa / 2) / oa).min(255) as u8;
                }
                out[3] = oa.min(255) as u8;
                self.px[di] = Kolor(out);
            }
        }
    }

    fn paste_replace(&mut self, o: &Px, x: i32, y: i32) {
        for sy in 0..o.h {
            for sx in 0..o.w {
                if let Some(di) = self.idx(x + sx, y + sy) {
                    self.px[di] = o.px[(sy * o.w + sx) as usize];
                }
            }
        }
    }

    fn crop(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Px {
        let w = (x1 - x0).max(0);
        let h = (y1 - y0).max(0);
        let mut out = Px::new(w, h, None);
        for j in 0..h {
            for i in 0..w {
                out.px[(j * w + i) as usize] = self.get(x0 + i, y0 + j);
            }
        }
        out
    }

    fn outline(&mut self, c: Kolor) {
        let src = self.px.clone();
        let w = self.w;
        let h = self.h;
        let get = |x: i32, y: i32| -> u8 {
            if x >= 0 && x < w && y >= 0 && y < h {
                src[(y * w + x) as usize].0[3]
            } else {
                0
            }
        };
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                if src[idx].0[3] == 0
                    && (get(x + 1, y) != 0
                        || get(x - 1, y) != 0
                        || get(x, y + 1) != 0
                        || get(x, y - 1) != 0)
                {
                    self.px[idx] = c;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ losowość Pythona (random.Random)

#[derive(Debug)]
struct PyRandom {
    mt: [u32; 624],
    i: usize,
}

impl PyRandom {
    fn new(seed: u64) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = 19650218;
        for i in 1..624 {
            mt[i] = 1812433253u32
                .wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        let mut key = Vec::new();
        if seed == 0 {
            key.push(0u32);
        } else {
            let mut a = seed;
            while a > 0 {
                key.push((a & 0xffff_ffff) as u32);
                a >>= 32;
            }
        }
        let mut i = 1usize;
        let mut j = 0usize;
        let kroki = 624usize.max(key.len());
        for _ in 0..kroki {
            let x = mt[i] ^ ((mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1664525));
            mt[i] = x.wrapping_add(key[j]).wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                mt[0] = mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            let x = mt[i] ^ ((mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1566083941));
            mt[i] = x.wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                mt[0] = mt[623];
                i = 1;
            }
        }
        mt[0] = 0x8000_0000;
        PyRandom { mt, i: 624 }
    }

    fn gen_u32(&mut self) -> u32 {
        if self.i >= 624 {
            for i in 0..624 {
                let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
                let mut v = self.mt[(i + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.mt[i] = v;
            }
            self.i = 0;
        }
        let mut y = self.mt[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    fn getrandbits(&mut self, k: u32) -> u64 {
        let words = ((k - 1) / 32 + 1) as usize;
        let mut out = 0u64;
        let mut bits = k;
        for i in 0..words {
            let mut r = u64::from(self.gen_u32());
            if bits < 32 {
                r >>= 32 - bits;
            }
            out |= r << (32 * i);
            bits = bits.saturating_sub(32);
        }
        out
    }

    fn randbelow(&mut self, n: u32) -> u32 {
        let k = 32 - n.leading_zeros();
        loop {
            let r = self.getrandbits(k) as u32;
            if r < n {
                return r;
            }
        }
    }

    fn randint(&mut self, a: i32, b: i32) -> i32 {
        a + self.randbelow((b - a + 1) as u32) as i32
    }

    fn randrange(&mut self, start: i32, stop: i32) -> i32 {
        start + self.randbelow((stop - start) as u32) as i32
    }

    fn random(&mut self) -> f64 {
        let a = f64::from(self.gen_u32() >> 5);
        let b = f64::from(self.gen_u32() >> 6);
        (a * 67108864.0 + b) * (1.0 / 9007199254740992.0)
    }

    fn choice<T: Copy>(&mut self, seq: &[T]) -> T {
        seq[self.randbelow(seq.len() as u32) as usize]
    }
}

fn py_round(x: f64) -> i32 {
    x.round_ties_even() as i32
}

fn py_int(x: f64) -> i32 {
    x as i32
}

fn py_mod_f(a: f64, b: f64) -> f64 {
    let mut r = a % b;
    if r != 0.0 && ((r < 0.0) != (b < 0.0)) {
        r += b;
    }
    r
}

// ------------------------------------------------------------------ postacie.py

const RW: i32 = 56;
const RH: i32 = 91;
const HEAD: i32 = 43;
const LW: i32 = 64;
const LH: i32 = 152;
const CX: i32 = 32;

fn pal_postaci() -> Vec<Kolor> {
    ["m0", "m1", "m2", "m4", "m5", "w0", "w1", "w2", "w3", "c1", "c2", "c3", "c4", "c5", "l3", "l2"]
        .iter()
        .map(|nazwa| k(nazwa))
        .collect()
}

fn near(c: Kolor, pal: &[Kolor]) -> Kolor {
    let mut best = pal[0];
    let mut best_key = i64::MAX;
    for q in pal {
        let dr = i64::from(q.0[0]) - i64::from(c.0[0]);
        let dg = i64::from(q.0[1]) - i64::from(c.0[1]);
        let db = i64::from(q.0[2]) - i64::from(c.0[2]);
        let key = 2 * dr * dr + 4 * dg * dg + 3 * db * db;
        if key < best_key {
            best_key = key;
            best = *q;
        }
    }
    best
}

fn robot(dane: &[u8]) -> Px {
    let pal = pal_postaci();
    let mut r = Px::new(RW, RH, None);
    for y in 0..RH {
        for x in 0..RW {
            let i = ((y * RW + x) * 4) as usize;
            let c = Kolor([dane[i], dane[i + 1], dane[i + 2], dane[i + 3]]);
            if c.0[3] >= 120 {
                r.dot(x, y, near(c, &pal));
            }
        }
    }
    for y in 0..9 {
        for x in 42..52 {
            r.ustaw(x, y, Kolor([0, 0, 0, 0]));
        }
    }
    r.rect(43, 0, 7, 7, k("m0"));
    r.rect(44, 1, 5, 5, k("l3"));
    r.rect(44, 1, 5, 1, k("l4"));
    r.rect(45, 7, 3, 3, k("m0"));
    r.rect(46, 6, 1, 4, k("l2"));
    for y in 15..38 {
        for x in 11..44 {
            let c = r.get(x, y);
            if c.0[3] != 0 && u32::from(c.0[0]) + u32::from(c.0[1]) + u32::from(c.0[2]) < 200 {
                let kolor = if y > 17 || x > 20 - y / 3 { k("m0") } else { k("m1") };
                r.dot(x, y, kolor);
            }
        }
    }
    r
}

fn split(r: &Px) -> (Px, Px, Px) {
    let mut head = Px::new(RW, RH, None);
    let mut body = Px::new(RW, RH, None);
    for y in 0..RH {
        for x in 0..RW {
            let c = r.get(x, y);
            if y < HEAD {
                head.ustaw(x, y, c);
            } else {
                body.ustaw(x, y, c);
            }
        }
    }
    let mut bare = Px::new(RW, RH, None);
    for y in HEAD..RH {
        for x in 0..RW {
            if y >= 68 || (15..=41).contains(&x) {
                bare.ustaw(x, y, body.get(x, y));
            }
        }
    }
    for y in (HEAD + 3)..68 {
        for (x, inn) in [(15, 16), (41, 40)] {
            bare.dot(x, y, k("m0"));
            let c = bare.get(inn, y);
            let suma = u32::from(c.0[0]) + u32::from(c.0[1]) + u32::from(c.0[2]);
            if c.0[3] == 0 || !(120..=600).contains(&suma) {
                bare.dot(inn, y, k("c3"));
            }
        }
    }
    for y in 58..68 {
        for x in [16, 17, 18, 38, 39, 40] {
            let c = bare.get(x, y);
            if c.0[3] != 0 && c.0[0] > 180 && c.0[1] > 150 {
                bare.dot(x, y, if y < 65 { k("c4") } else { k("m2") });
            }
        }
    }
    (head, body, bare)
}

fn cap(a: &mut Px, p: (f64, f64), q: (f64, f64), r0: f64, c: Kolor) {
    let n = (q.0 - p.0).abs().max((q.1 - p.1).abs()) * 2.0 + 1.0;
    let n_i = py_int(n);
    for kk in 0..=n_i {
        let t = f64::from(kk) / n;
        let x = p.0 + (q.0 - p.0) * t;
        let y = p.1 + (q.1 - p.1) * t;
        a.disc(x, y, r0, c);
    }
}

fn arm(pts: [(f64, f64); 3], _up: bool) -> (Px, (i32, i32)) {
    let mut a = Px::new(44, 72, None);
    let (s, e, h) = (pts[0], pts[1], pts[2]);
    cap(&mut a, s, e, 4.4, k("c4"));
    cap(&mut a, e, h, 3.9, k("c4"));
    let base = a.clone();
    for y in 0..a.h {
        for x in 0..a.w {
            if base.get(x, y).0[3] != 0 {
                if x + 2 >= a.w || base.get((a.w - 1).min(x + 2), (a.h - 1).min(y + 1)).0[3] == 0 {
                    a.dot(x, y, k("c3"));
                } else if x < 2 || base.get((x - 2).max(0), (y - 1).max(0)).0[3] == 0 {
                    a.dot(x, y, k("c5"));
                }
            }
        }
    }
    let d = (h.0 - e.0).hypot(h.1 - e.1);
    let ux = (h.0 - e.0) / d;
    let uy = (h.1 - e.1) / d;
    a.disc(h.0, h.1, 4.0, k("c3"));
    let g = (h.0 + ux * 5.0, h.1 + uy * 5.0);
    a.disc(g.0, g.1, 4.6, k("w2"));
    a.disc(g.0 - 0.8, g.1 - 0.8, 3.7, k("w0"));
    a.disc(g.0 + uy * 4.2, g.1 - ux * 4.2, 1.8, k("w1"));
    a.outline(k("m0"));
    (a, (py_round(g.0), py_round(g.1)))
}

fn shade(dx: f64, hw: f64, x: i32, y: i32, ramp: &[Kolor]) -> Kolor {
    let u = (dx / hw + 1.0) / 2.0;
    let v = (u - 0.3).abs() / 0.7 * (ramp.len() as f64 - 0.6);
    let mut kk = py_int(v);
    if (v - f64::from(kk)) * 16.0 > f64::from(BAYER[(y & 3) as usize][(x & 3) as usize]) + 0.5 {
        kk += 1;
    }
    let idx = kk.min(ramp.len() as i32 - 1).max(0) as usize;
    ramp[idx]
}

fn latarnia() -> (Px, BTreeMap<(i32, i32), &'static str>) {
    let mut t = Px::new(LW, LH, None);
    let mut mat: BTreeMap<(i32, i32), &'static str> = BTreeMap::new();

    fn put(t: &mut Px, mat: &mut BTreeMap<(i32, i32), &'static str>, x: i32, y: i32, c: Kolor, m: &'static str) {
        if (0..LW).contains(&x) && (0..LH).contains(&y) {
            t.dot(x, y, c);
            mat.insert((x, y), m);
        }
    }

    let red = [k("c5"), k("c4"), k("c4"), k("c3"), k("c2")];
    let wht = [k("w0"), k("w1"), k("w1"), k("w2"), k("w4")];
    let sto = [k("m6"), k("m5"), k("m5"), k("m4"), k("m3")];

    for y in 0..10 {
        put(&mut t, &mut mat, CX, y, k("m6"), "rod");
        if y > 3 {
            put(&mut t, &mut mat, CX - 1, y, k("m4"), "rod");
        }
    }
    for y in 2..5 {
        for x in (CX - 2)..(CX + 2) {
            put(&mut t, &mut mat, x, y, if x < CX { k("c5") } else { k("c3") }, "ball");
        }
    }
    for y in 9..24 {
        let kk = f64::from(y - 9) / 14.0;
        let hw = 2.0 + 15.0 * kk.powf(0.62);
        let r = py_round(hw);
        for dx in -r..r {
            let c = shade(f64::from(dx), hw, CX + dx, y, &red);
            put(&mut t, &mut mat, CX + dx, y, c, "dome");
        }
    }
    for x in (CX - 18)..(CX + 18) {
        put(&mut t, &mut mat, x, 24, k("c3"), "eave");
        put(&mut t, &mut mat, x, 25, k("c2"), "eave");
    }
    for y in 26..42 {
        for x in (CX - 14)..(CX + 14) {
            let d = x - (CX - 14);
            if d == 0 || d == 1 || d == 26 || d == 27 || d == 8 || d == 19 {
                let c = if d < 14 { k("w1") } else { k("w3") };
                let m = ["post0", "post1", "post2", "post3"][(d / 7) as usize];
                put(&mut t, &mut mat, x, y, c, m);
            } else {
                let g = if (x + y).rem_euclid(11) < 2 { k("m3") } else { k("m2") };
                put(&mut t, &mut mat, x, y, g, "glass");
            }
        }
    }
    for x in (CX - 14)..(CX + 14) {
        put(&mut t, &mut mat, x, 41, k("m4"), "sill");
    }
    for x in (CX - 21)..(CX + 21) {
        put(&mut t, &mut mat, x, 42, k("m6"), "deck");
        put(&mut t, &mut mat, x, 43, k("m5"), "deck");
        put(&mut t, &mut mat, x, 44, k("m3"), "deck");
    }
    for x in ((CX - 21)..(CX - 14)).chain((CX + 14)..(CX + 21)) {
        put(&mut t, &mut mat, x, 34, k("w2"), "rail");
        if (x - CX) % 3 == 0 {
            for y in 35..42 {
                put(&mut t, &mut mat, x, y, k("w3"), "rail");
            }
        }
    }
    for y in 45..52 {
        let hw = 18.0 - f64::from(y - 45) * 0.8;
        let r = py_round(hw);
        for dx in -r..r {
            let c = shade(f64::from(dx), hw, CX + dx, y, &sto);
            put(&mut t, &mut mat, CX + dx, y, c, "neck");
        }
    }
    let y0 = 52;
    let y1 = 138;
    for y in y0..y1 {
        let kk = f64::from(y - y0) / f64::from(y1 - y0);
        let hw = 12.5 + 7.5 * kk + 2.2 * kk.powf(4.0);
        let r = py_round(hw);
        for dx in -r..r {
            let ang = ((f64::from(dx) + 0.5) / hw).clamp(-1.0, 1.0).asin();
            let s = py_mod_f(f64::from(y - y0) + ang / std::f64::consts::PI * 30.0, 44.0);
            let red_pass = s < 22.0;
            let c = shade(f64::from(dx), hw, CX + dx, y, if red_pass { &red } else { &wht });
            put(&mut t, &mut mat, CX + dx, y, c, if red_pass { "red" } else { "white" });
        }
    }
    for (wx, wy) in [(CX - 3, 62), (CX + 3, 86), (CX - 5, 107)] {
        for y in wy..(wy + 9) {
            for x in (wx - 3)..(wx + 3) {
                let edge = x == wx - 3 || x == wx + 2 || y == wy || y == wy + 8;
                if y == wy && (x == wx - 3 || x == wx + 2) {
                    continue;
                }
                put(
                    &mut t,
                    &mut mat,
                    x,
                    y,
                    if edge { k("m4") } else { k("m1") },
                    if edge { "winf" } else { "win" },
                );
            }
        }
    }
    for y in y1..LH {
        let hw = if y < y1 + 3 {
            25
        } else if y < LH - 3 {
            27
        } else {
            30
        };
        for dx in -hw..hw {
            let mut c = shade(f64::from(dx), f64::from(hw), CX + dx, y, &sto);
            let row = (y - y1) / 4;
            if (y - y1) % 4 == 3 || (dx + row * 5) % 11 == 0 {
                c = k("m3");
            }
            let m = if y < y1 + 3 {
                "cap"
            } else if y < LH - 3 {
                "plinth"
            } else {
                "step"
            };
            put(&mut t, &mut mat, CX + dx, y, c, m);
        }
    }
    for y in 120..(LH - 3) {
        for x in (CX - 6)..(CX + 6) {
            let srodek = f64::from(x) + 0.5 - f64::from(CX);
            if y < 124 && srodek.abs() > f64::from(y - 119) * 1.5 {
                continue;
            }
            let edge = x == CX - 6
                || x == CX + 5
                || y < 122
                || (y < 124 && srodek.abs() > f64::from(y - 120) * 1.5);
            let c = if edge {
                k("m4")
            } else if x % 3 != 0 {
                k("c2")
            } else {
                k("c1")
            };
            put(&mut t, &mut mat, x, y, c, if edge { "doorf" } else { "door" });
        }
    }
    put(&mut t, &mut mat, CX + 2, 136, k("l3"), "knob");
    put(&mut t, &mut mat, CX + 2, 137, k("l3"), "knob");
    (t, mat)
}

fn rysunek(mat: &BTreeMap<(i32, i32), &'static str>) -> (Px, Px) {
    let mut ink = Px::new(LW, LH, None);
    for (&(x, y), &m) in mat {
        let n = [
            mat.get(&(x + 1, y)).copied(),
            mat.get(&(x, y + 1)).copied(),
            mat.get(&(x - 1, y)).copied(),
            mat.get(&(x, y - 1)).copied(),
        ];
        if n.iter().any(|v| v.is_none()) || n[0] != Some(m) || n[1] != Some(m) {
            ink.dot(x, y, k("m2"));
        }
    }
    let mut ex = Px::new(100, LH + 12, None);
    let ox = 18;
    let oy = 4;
    for y in -3..(LH + 5) {
        if !matches!(y.rem_euclid(9), 5 | 7) {
            ex.dot(CX + ox, y + oy, k("c4"));
        }
    }
    let x = CX + ox + 41;
    for y in 9..LH {
        ex.dot(x, y + oy, k("m5"));
    }
    for (y0, s) in [(9, 1), (LH - 1, -1)] {
        for kk in 1..4 {
            ex.dot(x - kk, y0 + oy + s * kk, k("m5"));
            ex.dot(x + kk, y0 + oy + s * kk, k("m5"));
        }
        for q in ((x - 12)..(x + 5)).step_by(2) {
            ex.dot(q, y0 + oy, k("m5"));
        }
    }
    for y in [52, 95, 138] {
        for q in (x - 3)..(x + 1) {
            ex.dot(q, y + oy, k("m5"));
        }
    }
    for q in (CX + ox - 38)..(x + 6) {
        ex.dot(q, LH + oy, k("m2"));
        if q % 4 == 0 {
            ex.dot(q - 1, LH + oy + 1, k("m5"));
            ex.dot(q - 2, LH + oy + 2, k("m5"));
            ex.dot(q - 3, LH + oy + 3, k("m5"));
        }
    }
    for a in (0..360).step_by(6) {
        if (a / 12) % 2 != 0 {
            let kat = f64::from(a) * (std::f64::consts::PI / 180.0);
            let px = py_round(f64::from(CX) - 0.5 + f64::from(ox) + 22.0 * kat.cos());
            let py = py_round(33.5 + f64::from(oy) + 22.0 * kat.sin());
            ex.dot(px, py, k("c4"));
        }
    }
    for kk in 0..20 {
        if kk % 4 < 2 {
            let px = CX + ox - 24 - kk / 2;
            let py1 = py_round(33.0 + f64::from(oy) - 4.0 - f64::from(kk) * 0.35);
            let py2 = py_round(33.0 + f64::from(oy) + 4.0 + f64::from(kk) * 0.35);
            ex.dot(px, py1, k("c4"));
            ex.dot(px, py2, k("c4"));
        }
    }
    (ink, ex)
}

// ------------------------------------------------------------------ swiat.py: tła, stropy, napisy

fn shaft(a: &mut Px, y0: i32, h: i32, back: Kolor, rail: Kolor, hi: Kolor, lo: Kolor) {
    a.rect(C - S, y0, 2 * S, h, back);
    a.dith(C - S, y0, 26, h, lo, |x, _y| {
        0.75 - f64::from(x - (C - S)) / 30.0
    });
    for x in [C - S, C + S - 5] {
        a.rect(x, y0, 5, h, rail);
        a.rect(x, y0, 1, h, hi);
        a.rect(x + 4, y0, 1, h, lo);
        for y in ((y0 + 6)..(y0 + h)).step_by(16) {
            a.rect(x + 2, y, 1, 3, lo);
        }
    }
}

fn cloud(a: &mut Px, x: i32, y: i32, w: i32, c: Kolor, hi: Option<Kolor>, rng: &mut PyRandom) {
    let n = 3.max(w / 12);
    for kk in 0..n {
        let q = x + py_round(f64::from(kk) * f64::from(w) / f64::from(n));
        let r = 3
            + py_round(5.0 * (((f64::from(kk) + 0.6) / f64::from(n)) * std::f64::consts::PI).sin())
            + rng.randint(0, 2);
        for j in 0..r {
            let t = f64::from(j) / f64::from(r);
            let ww = py_round((1.0 - t.powf(2.0)).powf(0.5) * f64::from(r) * 1.7);
            a.rect(q - ww, y - j, ww * 2, 1, c);
        }
        if let Some(hi) = hi {
            a.rect(q - r, y - r + 1, r, 1, hi);
        }
    }
    a.rect(x - 14, y, w + 22, 2, c);
    a.dith(x - 26, y + 1, w + 48, 1, c, |_, _| 0.6);
}

fn hero(rng: &mut PyRandom) -> Px {
    let h = 430;
    let mut a = Px::new(W, h, Some(k("m1")));
    let base = h - 44;
    a.vgrad(
        0,
        base - 230,
        W,
        232,
        &[
            k("m1"),
            k("m1"),
            k("17111F"),
            k("c0"),
            k("c1"),
            k("c2"),
            k("c3"),
            k("c4"),
        ],
    );
    a.rect(0, base, W, 44, k("m1"));
    let (sx, sy, r) = (C, base - 52, 78);
    for y in (sy - r)..base {
        for x in (sx - r)..=(sx + r) {
            if (x - sx).pow(2) + (y - sy).pow(2) <= r * r {
                let t = f64::from(y - (sy - r)) / f64::from(2 * r) * 3.4;
                let kk = py_int(t);
                let ramp = [k("c5"), k("c6"), k("c7"), k("FFD9AE"), k("FFD9AE")];
                let dodaj = if (t - f64::from(kk)) * 16.0
                    > f64::from(BAYER[(y & 3) as usize][(x & 3) as usize]) + 0.5
                {
                    1
                } else {
                    0
                };
                a.dot(x, y, ramp[(kk + dodaj).min(4) as usize]);
            }
        }
    }
    a.dith(
        sx - r - 12,
        sy - r - 12,
        2 * r + 24,
        base - sy + r + 12,
        k("c4"),
        |x, y| {
            let d = f64::from(x - sx).hypot(f64::from(y - sy));
            let rr = f64::from(r);
            if rr < d && d < rr + 5.0 {
                0.42
            } else if rr < d && d < rr + 11.0 {
                0.16
            } else {
                0.0
            }
        },
    );
    cloud(&mut a, 150, base - 104, 84, k("c2"), Some(k("c3")), rng);
    cloud(&mut a, 30, base - 76, 120, k("c2"), Some(k("c4")), rng);
    cloud(&mut a, 250, base - 56, 56, k("c3"), Some(k("c5")), rng);
    cloud(&mut a, 470, base - 92, 90, k("c2"), Some(k("c4")), rng);
    cloud(&mut a, 424, base - 40, 60, k("c4"), Some(k("c6")), rng);

    #[allow(clippy::too_many_arguments)]
    fn city(
        a: &mut Px,
        base: i32,
        hmin: i32,
        hmax: i32,
        c: Kolor,
        win: &[Kolor],
        dens: f64,
        seed: u64,
        gap: (i32, i32),
    ) {
        let mut q = PyRandom::new(seed);
        let mut x = -4;
        while x < W {
            let w = q.randint(gap.0, gap.1);
            let mut h = q.randint(hmin, hmax);
            if (f64::from(x) + f64::from(w) / 2.0 - f64::from(C)).abs() < 74.0 {
                h = py_round(f64::from(h) * 0.42);
            }
            a.rect(x, base - h, w, h, c);
            let kk = q.random();
            if kk < 0.25 {
                a.rect(x + w / 2, base - h - 7, 1, 7, c);
            } else if kk < 0.45 {
                a.rect(x + 3, base - h - 3, (w - 6).max(2), 3, c);
            } else if kk < 0.6 {
                for j in 0..(w / 2) {
                    a.rect(x + j, base - h - j / 2 - 1, w - 2 * j, 1, c);
                }
            }
            for yy in ((base - h + 4)..(base - 2)).step_by(5) {
                for xx in ((x + 2)..(x + w - 2)).step_by(4) {
                    if q.random() < dens {
                        let kolor = q.choice(win);
                        a.rect(xx, yy, 2, 2, kolor);
                    }
                }
            }
            x += w;
        }
    }

    city(
        &mut a,
        base,
        26,
        62,
        k("c2"),
        &[k("c3"), k("c4")],
        0.16,
        3,
        (10, 26),
    );
    city(
        &mut a,
        base,
        12,
        42,
        k("19101C"),
        &[k("c6"), k("FFD9AE"), k("c3"), k("c3")],
        0.2,
        11,
        (14, 30),
    );

    fn tank(a: &mut Px, base: i32, x: i32) {
        for q in [x, x + 22] {
            let xx = if q == x { x + 1 } else { q };
            a.rect(xx, base - 18, 2, 18, k("m0"));
        }
        a.line(x + 2, base - 1, x + 22, base - 17, k("m0"), 1);
        a.line(x + 22, base - 1, x + 2, base - 17, k("m0"), 1);
        a.box_(
            x - 3,
            base - 46,
            30,
            29,
            k("m3"),
            k("m0"),
            None,
            None,
        );
        for kk in (1..28).step_by(4) {
            a.rect(x - 3 + kk, base - 45, 1, 27, k("m2"));
        }
        a.rect(x + 21, base - 45, 4, 27, k("m2"));
        a.rect(x - 2, base - 45, 2, 27, k("c3"));
        a.rect(x - 3, base - 36, 30, 1, k("m0"));
        a.rect(x - 3, base - 25, 30, 1, k("m0"));
        for j in 0..9 {
            a.rect(x - 5 + j * 2, base - 47 - j, 34 - j * 4, 1, k("m0"));
            a.rect(x - 4 + j * 2, base - 47 - j, 5, 1, k("c3"));
        }
    }

    tank(&mut a, base, 120);
    a.box_(
        214,
        base - 22,
        16,
        22,
        k("m2"),
        k("m0"),
        None,
        None,
    );
    a.rect(211, base - 26, 22, 5, k("m0"));
    a.rect(212, base - 25, 20, 2, k("m3"));
    a.box_(
        236,
        base - 14,
        11,
        14,
        k("m2"),
        k("m0"),
        None,
        None,
    );
    for j in 0..13 {
        let w = py_round((169.0 - f64::from(j).powf(2.0)).powf(0.5));
        a.rect(286 - w, base - 26 + j, w * 2, 1, k("m0"));
        a.rect(
            286 - w + 1,
            base - 26 + j,
            (w * 2 - 2).max(0),
            1,
            if j < 3 { k("m4") } else { k("m3") },
        );
    }
    a.rect(285, base - 34, 1, 9, k("m0"));
    a.rect(284, base - 36, 3, 3, k("c4"));
    a.rect(284, base - 14, 4, 14, k("m0"));
    a.box_(
        508,
        base - 30,
        34,
        30,
        k("m2"),
        k("m0"),
        None,
        None,
    );
    a.disc(525.0, f64::from(base - 15), 11.0, k("m0"));
    a.disc(525.0, f64::from(base - 15), 9.0, k("m1"));
    for kk in 0..4 {
        let t = f64::from(kk) * std::f64::consts::PI / 2.0 + 0.5;
        a.line(
            525,
            base - 15,
            py_round(525.0 + 8.0 * t.cos()),
            py_round(f64::from(base - 15) + 8.0 * t.sin()),
            k("m5"),
            2,
        );
    }
    a.rect(560, base - 50, 2, 50, k("m0"));
    a.rect(552, base - 46, 18, 1, k("m0"));
    a.rect(554, base - 38, 14, 1, k("m0"));
    a.rect(560, base - 53, 2, 3, k("c5"));
    a
}

fn dach(rng: &mut PyRandom) -> Px {
    let mut a = Px::new(W, 44, Some(k("m2")));
    a.rect(0, 0, W, 5, k("m4"));
    a.rect(0, 0, W, 1, k("c6"));
    a.rect(0, 1, W, 1, k("m6"));
    a.rect(0, 5, W, 2, k("m0"));
    for (j, y) in (7..34).step_by(6).enumerate() {
        let start = -((j as i32) % 2) * 9;
        for x in (start..W).step_by(18) {
            let q = rng.random();
            let c = if q < 0.75 {
                k("m3")
            } else if q < 0.87 {
                k("343D50")
            } else {
                k("1D2432")
            };
            a.rect(x, y, 17, 5, c);
            a.rect(x, y, 17, 1, k("2C3547"));
        }
    }
    a.rect(0, 37, W, 7, k("m4"));
    a.rect(0, 37, W, 1, k("m6"));
    a.rect(0, 42, W, 2, k("m1"));
    for x in (8..W).step_by(24) {
        a.rect(x, 40, 2, 1, k("m1"));
    }
    a
}

fn belka(c: Kolor, hi: Kolor, lo: Kolor, nity: bool) -> Px {
    let mut a = Px::new(W, 16, Some(c));
    a.rect(0, 0, W, 1, hi);
    a.rect(0, 1, W, 1, hi);
    a.rect(0, 11, W, 5, lo);
    a.rect(0, 15, W, 1, k("m0"));
    if nity {
        for x in (6..W).step_by(20) {
            a.rect(x, 5, 2, 2, hi);
            a.dot(x + 1, 6, lo);
        }
    }
    a
}

fn term(rng: &mut PyRandom) -> (Px, Px) {
    let mut a = Px::new(W, PH, Some(k("m2")));
    let f = PH - 16;
    for x in (0..W).step_by(40) {
        a.rect(x, 0, 1, f, k("m1"));
        a.rect(x + 1, 0, 1, f, k("1C2331"));
    }
    for y in [f - 100, f - 180, f - 260] {
        a.rect(0, y, W, 1, k("m1"));
        a.rect(0, y + 1, W, 1, k("1C2331"));
    }
    shaft(&mut a, 0, f, k("m1"), k("m4"), k("m6"), k("m0"));
    for (kk, &c) in ["c4", "c3", "l2"].iter().enumerate() {
        for x in (150 + kk as i32 * 14)..(C - S) {
            let yy = f - 74
                + kk as i32 * 5
                + py_round(
                    8.0 * (f64::from(x) / 38.0 + kk as f64).sin() * if x < 300 { 1.0 } else { 0.4 },
                );
            a.rect(x, yy, 1, 2, k(c));
            a.dot(x, yy + 2, k("m1"));
        }
    }
    for (x, n) in [(490, 11), (532, 9), (574, 11)] {
        let h = 10 + n * 12;
        a.box_(
            x,
            f - h,
            38,
            h,
            k("m3"),
            k("m0"),
            Some(k("m5")),
            Some(k("m1")),
        );
        for j in 0..n {
            let y = f - h + 6 + j * 12;
            a.rect(x + 4, y, 30, 9, k("m1"));
            a.rect(x + 4, y, 30, 1, k("m4"));
            for q in 0..5 {
                let kol = rng.choice(&[k("l3"), k("l3"), k("m4"), k("l1"), k("c4")]);
                a.rect(x + 7 + q * 3, y + 4, 2, 2, kol);
            }
            a.rect(x + 25, y + 3, 6, 1, k("m4"));
            a.rect(x + 25, y + 5, 6, 1, k("m4"));
        }
    }
    let t = f - 34;
    a.rect(40, t, 266, 5, k("m5"));
    a.rect(40, t, 266, 1, k("m7"));
    a.rect(40, t + 4, 266, 1, k("m1"));
    for x in [52, 160, 288] {
        a.rect(x, t + 5, 6, 29, k("m4"));
        a.rect(x + 5, t + 5, 1, 29, k("m1"));
    }
    a.box_(
        70,
        t + 8,
        82,
        24,
        k("m3"),
        k("m0"),
        Some(k("m4")),
        None,
    );
    a.rect(104, t + 18, 14, 2, k("m6"));
    a.rect(70, t + 13, 82, 1, k("m1"));
    a.box_(
        180,
        t + 10,
        40,
        24,
        k("m3"),
        k("m0"),
        Some(k("m5")),
        Some(k("m1")),
    );
    a.rect(186, t + 16, 28, 1, k("m1"));
    a.rect(186, t + 19, 28, 1, k("m1"));
    a.rect(188, t + 26, 3, 3, k("l3"));
    a.rect(193, t + 26, 3, 3, k("c4"));
    for (j, &(w, c)) in [(44, "c4"), (40, "m5"), (46, "c3")].iter().enumerate() {
        let x = 250 - (j as i32 % 2) * 2;
        let y = t - 9 * (3 - j as i32);
        a.box_(x, y, w, 9, k("m2"), k("m0"), Some(k("m4")), None);
        a.rect(x + w - 9, y + 2, 7, 5, k(c));
        a.rect(x + 5, y + 4, 18 - j as i32 * 2, 2, k("w1"));
    }
    a.box_(222, t - 12, 5, 8, k("m2"), k("w2"), None, None);
    a.box_(
        208,
        t - 15,
        15,
        15,
        k("w1"),
        k("m0"),
        Some(k("w0")),
        Some(k("w3")),
    );
    for (x, d) in [(212, 1), (219, -1)] {
        a.rect(x, t - 10, 1, 6, k("m1"));
        a.dot(x + d, t - 10, k("m1"));
        a.dot(x + d, t - 5, k("m1"));
    }
    let mut pl = Px::new(60, 40, None);
    for (ang, ln, c, hi) in [
        (-2.75_f64, 19, "l1", "l2"),
        (-0.4, 19, "l1", "l2"),
        (-2.25, 23, "l2", "l3"),
        (-0.9, 23, "l2", "l3"),
        (-1.57, 24, "l2", "l3"),
    ] {
        let mut lf = Px::new(60, 40, None);
        for kk in 0..(ln * 2) {
            let q = f64::from(kk) / f64::from(ln) / 2.0;
            let x = 30.0 + ang.cos() * f64::from(ln) * q;
            let y = 38.0 + ang.sin() * f64::from(ln) * q + 7.0 * q * q * ang.cos().abs();
            let prom = 0.6 + 2.7 * ((q * 1.05).min(1.0) * std::f64::consts::PI).sin().powf(0.8);
            lf.disc(x, y, prom, k(c));
            if q > 0.15 {
                lf.dot(py_round(x), py_round(y - 1.0), k(hi));
            }
        }
        lf.outline(k("m0"));
        pl.paste(&lf, 0, 0);
    }
    a.paste(&pl, 87, t - 49);
    a.box_(
        106,
        t - 12,
        22,
        12,
        k("m6"),
        k("m0"),
        Some(k("m7")),
        Some(k("m4")),
    );
    a.rect(104, t - 14, 26, 4, k("m0"));
    a.rect(105, t - 13, 24, 2, k("m7"));
    a.box_(144, t - 5, 50, 6, k("m4"), k("m0"), Some(k("m6")), None);
    for x in (147..191).step_by(3) {
        a.rect(x, t - 3, 2, 1, k("m2"));
    }
    (a, belka(k("m4"), k("m6"), k("m2"), true))
}

fn term_tel(a: &mut Px) {
    let f = PH - 16;
    let mut q = PyRandom::new(5);
    let (x, h) = (C + 6, 184);
    a.box_(
        x,
        f - h,
        60,
        h,
        k("m3"),
        k("m0"),
        Some(k("m5")),
        Some(k("m1")),
    );
    for j in 0..13 {
        let y = f - h + 7 + j * 13;
        a.rect(x + 5, y, 50, 10, k("m1"));
        a.rect(x + 5, y, 50, 1, k("m4"));
        for kk in 0..7 {
            let kol = q.choice(&[k("l3"), k("l3"), k("m4"), k("l1"), k("c4")]);
            a.rect(x + 9 + kk * 4, y + 4, 2, 2, kol);
        }
        a.rect(x + 41, y + 3, 10, 1, k("m4"));
        a.rect(x + 41, y + 5, 10, 1, k("m4"));
        a.rect(x + 41, y + 7, 6, 1, k("m4"));
    }
    for (kk, &c) in ["c4", "l2"].iter().enumerate() {
        a.rect(x + 14 + kk as i32 * 5, 0, 2, f - h, k(c));
    }
    let lx = C - 44;
    let ly = f - 150;
    a.dith(lx - 40, ly + 12, 80, f - ly - 12, k("m4"), |xx, yy| {
        if f64::from((xx - lx).abs()) < 12.0 + f64::from(yy - ly) * 0.3 {
            0.4 * (1.0 - f64::from(yy - ly) / f64::from(f - ly))
        } else {
            0.0
        }
    });
    a.rect(lx - 1, 0, 2, ly, k("m0"));
    for j in 0..10 {
        a.rect(
            lx - 4 - j,
            ly + j,
            8 + j * 2,
            1,
            if j < 8 { k("c4") } else { k("c3") },
        );
    }
    a.rect(lx - 9, ly + 10, 18, 2, k("l3"));
}

fn cien() -> Px {
    let mut a = Px::new(W, 12, None);
    a.dith(0, 0, W, 12, Kolor([10, 13, 20, 90]), |_x, y| {
        0.95 - f64::from(y) / 12.0
    });
    a
}

fn mini(a: &mut Px, x: i32, y: i32, kk: i32) {
    let c = k("m3");
    for j in 0..4 {
        a.rect(x + 5 - j, y + j, 2 + j * 2, 1, k("c4"));
    }
    a.box_(
        x + 2,
        y + 4,
        8,
        6,
        if kk == 1 { k("w0") } else { k("l3") },
        c,
        None,
        None,
    );
    if kk == 1 {
        a.line(x + 3, y + 10, x + 1, y + 22, c, 1);
        a.line(x + 8, y + 10, x + 10, y + 22, c, 1);
    } else {
        for j in 0..12 {
            let w = 6 + j / 3;
            a.rect(
                x + 6 - w / 2,
                y + 10 + j,
                w,
                1,
                if (j / 3) % 2 != 0 { k("c4") } else { k("w2") },
            );
        }
    }
    a.rect(x - 1, y + 22, 14, 1, c);
}

fn plan() -> (Px, Px) {
    let mut a = Px::new(W, PH, Some(k("w1")));
    let f = PH - 16;
    for x in (0..W).step_by(8) {
        a.rect(
            x,
            0,
            1,
            f,
            if x % 40 != 0 { k("E6E4D9") } else { k("D3D0C3") },
        );
    }
    for y in ((f % 8)..f).step_by(8) {
        a.rect(
            0,
            y,
            W,
            1,
            if (f - y) % 40 != 0 { k("E6E4D9") } else { k("D3D0C3") },
        );
    }
    a.rect(C - S, 0, 2 * S, f, k("w0"));
    for y in ((f % 8)..f).step_by(8) {
        a.rect(C - S, y, 2 * S, 1, k("EFEDE2"));
    }
    for x in ((C - S)..(C + S)).step_by(8) {
        a.rect(x, 0, 1, f, k("EFEDE2"));
    }
    a.dith(C - S + 5, 0, 12, f, k("w2"), |x, _y| {
        0.6 - f64::from(x - (C - S)) / 26.0
    });
    for x in [C - S, C + S - 5] {
        a.rect(x, 0, 5, f, k("w3"));
        a.rect(x, 0, 1, f, k("w4"));
        a.rect(x + 4, 0, 1, f, k("w4"));
        for y in (4..f).step_by(8) {
            a.rect(x + 1, y, if y % 40 == 4 { 3 } else { 1 }, 1, k("m3"));
        }
    }
    let t = f - 34;
    for (x0, x1) in [(72, 92), (196, 176)] {
        a.line(x0, f - 1, x1, t, k("m3"), 3);
    }
    a.rect(80, f - 12, 110, 2, k("m3"));
    for j in 0..32 {
        a.rect(
            62 + j / 3,
            t - 28 + j,
            140,
            1,
            if j == 0 || j == 31 { k("m3") } else { k("w0") },
        );
        a.rect(62 + j / 3, t - 28 + j, 2, 1, k("m3"));
        a.rect(200 + j / 3, t - 28 + j, 2, 1, k("m3"));
    }
    a.rect(64, t + 4, 154, 4, k("m4"));
    a.rect(64, t + 4, 154, 1, k("m6"));
    for (x0, y0, x1, y1, c) in [
        (90, 22, 90, 10, "m5"),
        (90, 10, 106, 4, "m5"),
        (106, 4, 122, 10, "m5"),
        (122, 10, 122, 22, "m5"),
        (82, 22, 132, 22, "m5"),
        (144, 8, 176, 8, "c4"),
        (144, 13, 168, 13, "m6"),
        (144, 18, 172, 18, "m6"),
    ] {
        a.line(x0 + y0 / 3, t - 28 + y0, x1 + y1 / 3, t - 28 + y1, k(c), 1);
    }
    a.line(158, t - 6, 180, t - 20, k("c4"), 2);
    a.rect(156, t - 6, 3, 3, k("m1"));
    a.line(212, t + 3, 224, t - 18, k("m2"), 2);
    a.line(224, t - 18, 204, t - 30, k("m2"), 2);
    a.disc(224.0, f64::from(t - 18), 3.0, k("c4"));
    for j in 0..9 {
        a.rect(
            198 - j,
            t - 34 + j,
            8 + j * 2,
            1,
            if j < 7 { k("c4") } else { k("c3") },
        );
    }
    a.rect(194, t - 25, 16, 2, k("l3"));
    for (x, h, c) in [(271, 46, "w0"), (279, 58, "w2"), (287, 42, "w0"), (295, 52, "c4")] {
        a.box_(x, f - h, 9, h, k(c), k("m3"), None, None);
        a.rect(x + 3, f - h + 2, 3, 2, k("m3"));
    }
    a.box_(
        267,
        f - 28,
        41,
        28,
        k("m4"),
        k("m1"),
        Some(k("m6")),
        Some(k("m2")),
    );
    for x in (272..306).step_by(6) {
        a.rect(x, f - 24, 2, 20, k("m3"));
    }
    for (kk, (x, y)) in [(1, (268, 172)), (2, (278, 124))] {
        a.rect(x + 2, f - y + 2, 32, 34, k("w3"));
        a.box_(x, f - y, 32, 34, k("w0"), k("m4"), None, None);
        a.rect(x + 15, f - y - 1, 3, 3, k("c4"));
        mini(&mut a, x + 10, f - y + 6, kk);
    }
    fn pin(a: &mut Px, x: i32, y: i32, w: i32, h: i32, c: Kolor) {
        a.rect(x + 2, y + 2, w, h, k("w3"));
        a.box_(x, y, w, h, c, k("m4"), None, None);
        a.rect(x + w / 2 - 1, y - 1, 3, 3, k("c4"));
    }
    let y = f - 172;
    pin(&mut a, 492, y, 40, 34, k("w0"));
    a.rect(495, y + 7, 34, 1, k("m5"));
    a.rect(497, y + 4, 2, 1, k("c4"));
    a.rect(500, y + 4, 2, 1, k("m6"));
    a.rect(497, y + 11, 18, 3, k("m4"));
    a.rect(497, y + 16, 14, 1, k("m6"));
    a.rect(497, y + 19, 14, 1, k("m6"));
    a.rect(497, y + 24, 9, 5, k("l2"));
    a.rect(517, y + 11, 10, 18, k("w2"));
    pin(&mut a, 540, y + 6, 32, 40, k("w0"));
    for kk in 0..6 {
        a.rect(545, y + 14 + kk * 5, [22, 16, 22, 19, 22, 11][kk as usize], 1, k("m5"));
    }
    pin(&mut a, 498, y + 42, 32, 28, k("m2"));
    for kk in 0..7 {
        a.rect(510 + kk, y + 48 + kk, 2, 15 - 2 * kk + 1, k("l3"));
    }
    a.box_(
        490,
        f - 60,
        104,
        60,
        k("w3"),
        k("m3"),
        Some(k("w0")),
        Some(k("w4")),
    );
    for j in 0..4 {
        a.box_(
            494,
            f - 56 + j * 14,
            96,
            13,
            k("w2"),
            k("w4"),
            Some(k("w0")),
            None,
        );
        a.rect(530, f - 51 + j * 14, 16, 2, k("m4"));
    }
    a.disc(546.0, f64::from(f - 78), 13.0, k("m3"));
    a.disc(546.0, f64::from(f - 78), 11.6, k("m6"));
    for (x, yy, w, h) in [
        (538, 86, 7, 4),
        (541, 82, 6, 5),
        (548, 78, 7, 6),
        (545, 72, 5, 4),
        (552, 84, 3, 3),
    ] {
        a.rect(x, f - yy, w, h, k("l2"));
    }
    a.rect(545, f - 65, 3, 3, k("m3"));
    a.rect(539, f - 63, 15, 2, k("m3"));
    let mut b = belka(k("w3"), k("w0"), k("w4"), false);
    for x in (0..W).step_by(4) {
        let h = if x % 40 == 0 {
            6
        } else if x % 20 == 0 {
            4
        } else {
            2
        };
        b.rect(x, 2, 1, h, k("m4"));
    }
    (a, b)
}

#[allow(clippy::too_many_arguments)]
fn gear(a: &mut Px, cx: f64, cy: f64, r: f64, n: i32, c: Kolor, hi: Kolor, hole: Kolor, ph: f64) {
    let y_start = py_int(cy - r - 7.0);
    let y_stop = py_int(cy + r + 8.0);
    let x_start = py_int(cx - r - 7.0);
    let x_stop = py_int(cx + r + 8.0);
    for y in y_start..y_stop {
        for x in x_start..x_stop {
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            let d = dx.hypot(dy);
            let ang = dy.atan2(dx);
            let t = py_mod_f(ang / (2.0 * std::f64::consts::PI) * f64::from(n) + ph, 1.0);
            if d < r || (d < r + 5.0 && t > 0.22 && t < 0.72) {
                let hole_cond = d < r * 0.28
                    || (d > r * 0.5
                        && d < r * 0.76
                        && py_mod_f(ang / std::f64::consts::PI * 2.5 + ph, 1.0) > 0.26);
                if hole_cond {
                    a.dot(x, y, hole);
                } else {
                    let kolor = if dx + dy < -r * 0.55 { hi } else { c };
                    a.dot(x, y, kolor);
                }
            }
        }
    }
}

fn cube(a: &mut Px, x: i32, y: i32, s: i32, kk: &str) {
    let (c, hi, lo) = match kk {
        "r" => ("c4", "c6", "c3"),
        "w" => ("w1", "w0", "w3"),
        _ => ("l3", "l4", "l2"),
    };
    a.box_(x, y, s, s, k(c), k("m0"), Some(k(hi)), Some(k(lo)));
}

fn build(rng: &mut PyRandom) -> (Px, Px) {
    let mut a = Px::new(W, PH, Some(k("c2")));
    let f = PH - 16;
    for (j, y) in (0..f).step_by(8).enumerate() {
        a.rect(0, y + 7, W, 1, k("581020"));
        for x in ((((j as i32) % 2) * 10)..W).step_by(20) {
            a.rect(x, y, 1, 7, k("581020"));
            if rng.random() < 0.1 {
                a.rect(x + 1, y, 19, 7, k("761329"));
            }
        }
    }
    shaft(&mut a, 0, f, k("c1"), k("m3"), k("m5"), k("m0"));
    gear(&mut a, 62.0, f64::from(f - 40), 34.0, 12, k("c1"), k("c3"), k("c0"), 0.0);
    gear(&mut a, 114.0, f64::from(f - 24), 17.0, 8, k("c3"), k("c5"), k("c1"), 0.3);
    for (x, c, hi) in [(560, "m4", "m6"), (576, "m3", "m5")] {
        a.rect(x, 0, 9, f - 90, k(c));
        a.rect(x + 1, 0, 2, f - 90, k(hi));
        a.rect(x + 8, 0, 1, f - 90, k("m0"));
        for y in ((f - 250)..(f - 100)).step_by(60) {
            a.box_(x - 2, y, 13, 6, k(c), k("m0"), Some(k(hi)), None);
        }
    }
    let y = f - 196;
    a.rect(484, y, 116, 7, k("m3"));
    a.rect(484, y, 116, 1, k("m6"));
    a.rect(484, y + 6, 116, 1, k("m0"));
    a.box_(
        510,
        y + 4,
        18,
        11,
        k("l3"),
        k("m0"),
        Some(k("l4")),
        Some(k("l2")),
    );
    a.rect(518, y + 15, 2, 40, k("m0"));
    a.box_(
        513,
        y + 54,
        12,
        10,
        k("l3"),
        k("m0"),
        Some(k("l4")),
        Some(k("l2")),
    );
    a.rect(518, y + 64, 2, 5, k("m6"));
    for (x, yy, w, h) in [(522, 68, 3, 8), (516, 75, 8, 3), (514, 71, 3, 5)] {
        a.rect(x, y + yy, w, h, k("m6"));
    }
    let h = 92;
    a.box_(
        488,
        f - h,
        74,
        h,
        k("m2"),
        k("m0"),
        Some(k("m4")),
        Some(k("m1")),
    );
    a.box_(
        494,
        f - h + 6,
        62,
        12,
        k("m3"),
        k("m0"),
        Some(k("m5")),
        None,
    );
    for kk in 0..3 {
        a.rect(499 + kk * 7, f - h + 10, 4, 4, k(["l3", "l3", "c4"][kk as usize]));
    }
    a.rect(526, f - h + 10, 24, 4, k("m1"));
    a.rect(526, f - h + 10, 15, 4, k("l3"));
    a.box_(500, f - 66, 50, 42, k("c4"), k("m0"), None, None);
    a.vgrad(
        501,
        f - 65,
        48,
        40,
        &[k("c3"), k("c4"), k("c5"), k("c6"), k("c7"), k("FFD9AE")],
    );
    for x in (506..549).step_by(7) {
        a.rect(x, f - 65, 2, 40, k("m1"));
    }
    a.rect(494, f - 18, 62, 3, k("m4"));
    a.rect(494, f - 12, 62, 3, k("m4"));
    let t = f - 24;
    a.box_(134, t, 132, 11, k("m3"), k("m0"), Some(k("m5")), None);
    for x in (140..264).step_by(13) {
        a.disc(f64::from(x) + 0.5, f64::from(t) + 5.5, 3.6, k("m1"));
        a.disc(f64::from(x) + 0.5, f64::from(t) + 5.5, 2.0, k("m6"));
    }
    for x in [146, 246] {
        a.rect(x, t + 11, 6, 13, k("m3"));
        a.rect(x, t + 11, 1, 13, k("m5"));
    }
    for (x, kk) in [(146, "r"), (178, "w"), (206, "l"), (238, "r")] {
        let s = if kk == "l" { 11 } else { 15 };
        cube(&mut a, x, t - s, s, kk);
    }
    cube(&mut a, 148, t - 26, 11, "w");
    a.box_(
        270,
        f - 168,
        44,
        88,
        k("c1"),
        k("m0"),
        Some(k("c3")),
        None,
    );
    for x in (274..312).step_by(6) {
        for yy in ((f - 164)..(f - 84)).step_by(6) {
            a.dot(x, yy, k("c2"));
        }
    }
    a.rect(281, f - 158, 3, 30, k("m6"));
    a.rect(276, f - 161, 13, 7, k("m7"));
    a.rect(276, f - 161, 13, 1, k("w1"));
    a.rect(300, f - 154, 4, 26, k("m6"));
    a.disc(302.0, f64::from(f - 155), 4.8, k("m6"));
    a.rect(301, f - 161, 3, 6, k("c1"));
    a.rect(276, f - 110, 5, 18, k("l3"));
    a.rect(277, f - 122, 3, 12, k("m7"));
    a.rect(290, f - 118, 18, 3, k("m7"));
    a.rect(290, f - 115, 18, 3, k("m5"));
    a.rect(298, f - 112, 7, 16, k("c4"));
    a.rect(300, f - 109, 3, 10, k("c5"));
    let mut b = belka(k("m3"), k("m5"), k("m1"), false);
    for x in (-16..W).step_by(16) {
        for j in 0..8 {
            b.rect(x + j, 2 + j, 8, 1, k("l3"));
        }
    }
    b.rect(0, 10, W, 1, k("m0"));
    (a, b)
}

fn review() -> (Px, Px) {
    let mut a = Px::new(W, PH, Some(k("l3")));
    let f = PH - 16;
    for y in ((f % 20)..f).step_by(20) {
        a.rect(0, y, W, 1, k("A6EC2F"));
    }
    for x in (0..W).step_by(20) {
        a.rect(x, 0, 1, f, k("A6EC2F"));
    }
    a.rect(0, f - 24, W, 24, k("9FE02C"));
    a.rect(0, f - 25, W, 1, k("l2"));
    a.rect(C - S, 0, 2 * S, f, k("D3FF7E"));
    for y in ((f % 10)..f).step_by(10) {
        a.rect(C - S, y, 2 * S, 1, k("C4F564"));
    }
    for x in [C - S, C + S - 9] {
        a.rect(x, 0, 9, f, k("m1"));
        for y in (2..f).step_by(4) {
            let w = if (y - 2) % 40 == 0 {
                5
            } else if (y - 2) % 20 == 0 {
                3
            } else {
                1
            };
            a.rect(x + 2, y, w, 1, k("l3"));
        }
    }
    let top = f - 172;
    a.box_(
        490,
        top,
        76,
        68,
        k("w1"),
        k("m1"),
        Some(k("w0")),
        Some(k("w3")),
    );
    for (kk, &s) in [13, 9, 6, 4].iter().enumerate() {
        let y = top + 8 + [0, 19, 34, 46][kk];
        let n = [1, 2, 4, 6][kk];
        let g = 2.max(s / 2);
        let x0 = 528 - (n * s + (n - 1) * g) / 2;
        for i in 0..n {
            let xx = x0 + i * (s + g);
            let q = 1.max(s / 4);
            let o = (i * 7 + kk as i32 * 3) % 4;
            a.rect(xx, y, s, s, k("m1"));
            if o == 0 {
                a.rect(xx + q, y + q, s - q, s - 2 * q, k("w1"));
                a.rect(xx + q, y + s / 2 - q / 2, s - q, q, k("m1"));
            }
            if o == 1 {
                a.rect(xx, y + q, s - q, s - 2 * q, k("w1"));
                a.rect(xx, y + s / 2 - q / 2, s - q, q, k("m1"));
            }
            if o == 2 {
                a.rect(xx + q, y + q, s - 2 * q, s - q, k("w1"));
                a.rect(xx + s / 2 - q / 2, y + q, q, s - q, k("m1"));
            }
            if o == 3 {
                a.rect(xx + q, y, s - 2 * q, s - q, k("w1"));
                a.rect(xx + s / 2 - q / 2, y, q, s - q, k("m1"));
            }
        }
    }
    let t = f - 38;
    a.rect(490, t, 110, 5, k("m2"));
    a.rect(490, t, 110, 1, k("m5"));
    a.rect(498, t + 5, 6, 33, k("m2"));
    a.rect(560, t + 5, 6, 33, k("m2"));
    a.rect(510, t - 4, 34, 4, k("m1"));
    a.rect(536, t - 34, 6, 30, k("m1"));
    a.rect(516, t - 14, 24, 3, k("m1"));
    a.line(520, t - 20, 530, t - 44, k("m1"), 7);
    a.line(521, t - 22, 530, t - 43, k("w1"), 3);
    a.rect(526, t - 50, 9, 5, k("c4"));
    a.disc(539.0, f64::from(t - 24), 5.0, k("c4"));
    a.disc(539.0, f64::from(t - 24), 2.0, k("m1"));
    a.rect(82, f - 72, 186, 4, k("m1"));
    for (x, r) in [(96, 6), (120, 8), (150, 10), (186, 13), (232, 16)] {
        a.rect(x, f - 68, 2, 4, k("m1"));
        let cy = f - 64 + r;
        a.disc(f64::from(x) + 0.5, f64::from(cy), f64::from(r), k("m1"));
        a.disc(
            f64::from(x) + 0.5,
            f64::from(cy),
            f64::from(r) - 2.4,
            k("E9FFB9"),
        );
        for j in 0..r {
            for i in -r..r {
                let d = f64::from(i).hypot(f64::from(j - r + r / 2));
                if d < f64::from(r) * 0.55
                    && f64::from(i + j) < f64::from(r) * 0.3
                    && (i + j) % 2 != 0
                {
                    a.dot(x + i, cy - r + j + 3, k("w0"));
                }
            }
        }
        a.rect(x - 1, cy + r - 1, 4, 5 + r / 4, k("c4"));
        a.rect(x - 1, cy + r - 1, 1, 5 + r / 4, k("c6"));
    }
    for (x, w, h) in [(104, 34, 22), (144, 22, 15)] {
        a.box_(
            x,
            f - h,
            w,
            h,
            k("w2"),
            k("m1"),
            Some(k("w0")),
            Some(k("w3")),
        );
        a.rect(x + w / 2 - 2, f - h + 1, 5, h - 2, k("c4"));
    }
    a.box_(
        291,
        f - 104,
        16,
        104,
        k("w1"),
        k("m1"),
        Some(k("w0")),
        Some(k("w3")),
    );
    for y in (6..100).step_by(4) {
        let w = if y % 20 == 6 {
            9
        } else if y % 20 == 14 {
            5
        } else {
            3
        };
        a.rect(293, f - y, w, 1, k("m1"));
    }
    a.box_(
        284,
        f - 78,
        30,
        7,
        k("c4"),
        k("m1"),
        Some(k("c6")),
        Some(k("c3")),
    );
    let mut b = belka(k("m2"), k("m4"), k("m1"), false);
    for x in (10..W).step_by(40) {
        b.rect(x, 5, 14, 3, k("l3"));
        b.rect(x, 5, 14, 1, k("l4"));
    }
    (a, b)
}

fn sea(rng: &mut PyRandom) -> Px {
    let h = 470;
    let mut a = Px::new(W, h, Some(k("m0")));
    let f = h - 44;
    let hz = f - 34;
    a.vgrad(
        0,
        60,
        W,
        hz - 60,
        &[
            k("m0"),
            k("m0"),
            k("m1"),
            k("m1"),
            k("121A30"),
            k("18234A"),
            k("26305E"),
            k("4A3566"),
            k("8C3A5C"),
            k("c5"),
        ],
    );
    cloud(&mut a, 40, hz - 40, 130, k("1B2342"), Some(k("3B3F72")), rng);
    cloud(&mut a, 210, hz - 62, 70, k("151C36"), Some(k("2C3564")), rng);
    cloud(&mut a, 470, hz - 48, 110, k("1B2342"), Some(k("3B3F72")), rng);
    cloud(&mut a, 130, hz - 12, 70, k("6B2F55"), Some(k("c5")), rng);
    for (x0, w, hh, c) in [
        (-20, 120, 15, "1A1B38"),
        (60, 70, 9, "10142A"),
        (500, 130, 20, "1A1B38"),
        (560, 60, 12, "10142A"),
    ] {
        for x in 0..w {
            let wartosc = f64::from(hh)
                * (f64::from(x) / f64::from(w) * std::f64::consts::PI)
                    .sin()
                    .powf(0.7)
                + 1.6 * (f64::from(x) * 0.7).sin();
            let wysokosc = py_round(wartosc).max(0);
            a.rect(x0 + x, hz - wysokosc, 1, wysokosc, k(c));
        }
    }
    a.vgrad(
        0,
        hz,
        W,
        h - hz,
        &[
            k("4A2F5E"),
            k("2A2A56"),
            k("1A2142"),
            k("141B33"),
            k("m2"),
            k("m1"),
        ],
    );
    let pal_woda = [
        [k("8C3A5C"), k("c5"), k("5A4A86")],
        [k("3B3F72"), k("2A2A56"), k("m4")],
        [k("m3"), k("m2"), k("m4")],
    ];
    for y in hz..h {
        let t = f64::from(y - hz) / f64::from(h - hz);
        let ile = py_round(22.0 - 12.0 * t);
        for _ in 0..ile {
            let x = rng.randrange(0, W);
            let w = rng.randint(3, 6 + py_round(14.0 * t));
            let pal: &[Kolor] = if t < 0.2 {
                &pal_woda[0]
            } else if t < 0.6 {
                &pal_woda[1]
            } else {
                &pal_woda[2]
            };
            let kol = rng.choice(pal);
            a.rect(x, y, w, 1, kol);
        }
    }
    a.rect(0, hz, W, 1, k("c6"));
    a.rect(0, 0, W, 5, k("m3"));
    a.rect(0, 5, W, 1, k("m0"));
    a.rect(0, 24, W, 5, k("m3"));
    a.rect(0, 24, W, 1, k("m5"));
    a.rect(0, 28, W, 2, k("m0"));
    for x in (-12..W).step_by(24) {
        a.line(x, 5, x + 12, 24, k("m4"), 2);
        a.line(x + 12, 24, x + 24, 5, k("m3"), 2);
    }
    for (x, l) in [(40, 44), (66, 26), (268, 34), (512, 52), (540, 24)] {
        for y in (30..(30 + l)).step_by(4) {
            a.rect(
                x,
                y,
                2,
                3,
                if y % 8 != 0 { k("m4") } else { k("m5") },
            );
        }
        a.rect(x - 1, 30 + l, 4, 3, k("c4"));
    }
    a
}

fn skala(rng: &mut PyRandom) -> Px {
    let h = 60;
    let mut a = Px::new(W, h, None);
    let top = 16;
    let mut prof = BTreeMap::new();
    for x in (C - 118)..(C + 112) {
        let d = f64::from((x - C - 2).abs()) / 112.0;
        let mut y = if d < 0.74 {
            top
        } else {
            top + py_round(((d - 0.74) / 0.26).powf(1.4) * 30.0)
        };
        if d > 0.74 {
            y += rng.randint(0, 1);
        }
        prof.insert(x, y);
        a.rect(x, y, 1, h - y, k("m3"));
    }
    for x in (C - 118)..(C + 112) {
        let y = prof[&x];
        a.rect(
            x,
            y,
            1,
            2,
            if (x - C).abs() < 84 { k("m7") } else { k("m6") },
        );
        a.rect(x, y + 2, 1, 1, k("m5"));
    }
    for _ in 0..70 {
        let x = rng.randrange(C - 112, C + 100);
        let y = rng.randrange(top + 4, h - 6);
        let py = prof.get(&x).copied().unwrap_or(99);
        let py2 = prof.get(&(x + 12)).copied().unwrap_or(99);
        if y > py + 3 && y > py2 + 3 {
            let w = rng.randint(8, 18);
            let hh = rng.randint(4, 8);
            let kol = rng.choice(&[k("m4"), k("m3"), k("2B3446")]);
            a.rect(x, y, w, hh, kol);
            a.rect(x, y, w, 1, k("m5"));
            a.rect(x, y + hh - 1, w, 1, k("m2"));
            a.rect(x + w - 1, y, 1, hh, k("m2"));
        }
    }
    for x in 0..W {
        let y_prof = prof.get(&x).copied().unwrap_or(99);
        for y in 0..h {
            if y < y_prof {
                a.ustaw(x, y, Kolor([0, 0, 0, 0]));
            }
        }
    }
    for x in ((C - 196)..(C - 84)).step_by(28) {
        a.rect(x, top + 8, 5, 40, k("4A2A25"));
        a.rect(x, top + 8, 1, 40, k("7A4A38"));
        a.rect(x + 4, top + 8, 1, 40, k("m0"));
    }
    a.rect(C - 204, top + 5, 122, 5, k("7A4A38"));
    a.rect(C - 204, top + 5, 122, 1, k("B9805C"));
    a.rect(C - 204, top + 9, 122, 1, k("2A1518"));
    for x in ((C - 204)..(C - 82)).step_by(9) {
        a.rect(x, top + 5, 1, 4, k("4A2A25"));
    }
    a.rect(C - 200, top - 4, 3, 10, k("4A2A25"));
    a.rect(C - 200, top - 4, 3, 2, k("c4"));
    for (kk, &(y0, c, hi, am)) in [
        (38, "1A2142", "m6", 1.6),
        (46, "m2", "m6", 2.0),
        (53, "m1", "m4", 1.6),
    ]
    .iter()
    .enumerate()
    {
        for x in 0..W {
            let wartosc = am
                * (f64::from(x) / (9.0 + kk as f64 * 3.0) + kk as f64 * 2.0).sin()
                + (f64::from(x) / 23.0 + kk as f64).sin();
            let y = y0 + py_round(wartosc);
            a.rect(x, y, 1, h - y, k(c));
            if (f64::from(x) / (9.0 + kk as f64 * 3.0) + kk as f64 * 2.0 - 0.9).sin() > 0.1 {
                a.dot(x, y, k(hi));
            }
        }
    }
    for x in (C - 122)..(C + 118) {
        let y = 38
            + py_round(
                1.6 * (f64::from(x) / 9.0).sin() + (f64::from(x) / 23.0).sin(),
            );
        if (x * 7) % 11 < 7 {
            a.rect(x, y - 1, 1, 1 + (x * 5) % 2, k("w1"));
        }
    }
    a
}

fn gl(ch: char) -> &'static [&'static str] {
    match ch {
        'P' => &[
            "#######.",
            "########",
            "###..###",
            "###..###",
            "########",
            "#######.",
            "###.....",
            "###.....",
            "###.....",
        ],
        'L' => &[
            "###....",
            "###....",
            "###....",
            "###....",
            "###....",
            "###....",
            "###....",
            "#######",
            "#######",
        ],
        'A' => &[
            "..####..",
            ".######.",
            "###..###",
            "###..###",
            "########",
            "########",
            "###..###",
            "###..###",
            "###..###",
        ],
        'N' => &[
            "###..###",
            "####.###",
            "########",
            "########",
            "########",
            "###.####",
            "###..###",
            "###..###",
            "###..###",
        ],
        'B' => &[
            "#######.",
            "########",
            "###..###",
            "#######.",
            "########",
            "###..###",
            "###..###",
            "########",
            "#######.",
        ],
        'U' => &[
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "########",
            ".######.",
        ],
        'I' => &["###", "###", "###", "###", "###", "###", "###", "###", "###"],
        'D' => &[
            "#######.",
            "########",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "########",
            "#######.",
        ],
        'R' => &[
            "#######.",
            "########",
            "###..###",
            "###..###",
            "#######.",
            "########",
            "###..###",
            "###..###",
            "###..###",
        ],
        'E' => &[
            "#######",
            "#######",
            "###....",
            "######.",
            "######.",
            "###....",
            "###....",
            "#######",
            "#######",
        ],
        'V' => &[
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            ".######.",
            "..####..",
            "...##...",
        ],
        'W' => &[
            "###...###",
            "###...###",
            "###.#.###",
            "###.#.###",
            "###.#.###",
            "#########",
            "#########",
            ".###.###.",
            ".##...##.",
        ],
        _ => panic!("KeyError: {ch:?}"),
    }
}

fn zapisz_tekst_py(p: &Path, tekst: &str) -> Result<(), BladSwiat> {
    let dane = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(p, dane.as_bytes()).map_err(|e| blad_systemu(e, p))
}

fn napis(word: &str, color: &str, out: &Path) -> Result<i32, BladSwiat> {
    let mut x = 0i32;
    let mut rects = String::new();
    for ch in word.chars() {
        let rows = gl(ch);
        for (j, row) in rows.iter().enumerate() {
            let bytes = row.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'#' {
                    let start = i;
                    while i < bytes.len() && bytes[i] == b'#' {
                        i += 1;
                    }
                    let n = i - start;
                    rects.push_str(&format!(
                        "M{} {}h{}v1h-{}z",
                        x + start as i32,
                        j,
                        n,
                        n
                    ));
                } else {
                    i += 1;
                }
            }
        }
        x += rows[0].len() as i32 + 1;
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} 9" shape-rendering="crispEdges"><title>{}</title><path fill="{}" d="{}"/></svg>\n"#,
        x - 1,
        word,
        color,
        rects
    );
    let p = out.join(format!("{}.svg", word.to_lowercase()));
    zapisz_tekst_py(&p, &svg)?;
    Ok(x - 1)
}

fn ikona(name: &str, out: &Path) -> Result<(), BladSwiat> {
    let rows: &[&str] = match name {
        "dokument" => &[
            "#########...",
            "#########.#.",
            "##.....##.##",
            "##.....#####",
            "##.....#####",
            "##........##",
            "##.#####..##",
            "##........##",
            "##.######.##",
            "##........##",
            "##.####...##",
            "##........##",
            "############",
            "############",
        ],
        "kod" => &[
            "....##......##..##....",
            "...###.....###..###...",
            "..###......##....###..",
            ".###......###.....###.",
            "###.......##.......###",
            "###......###.......###",
            ".###.....##.......###.",
            "..###...###......###..",
            "...###..##......###...",
            "....##..##......##....",
        ],
        "oko" => &[
            "......######......",
            "...####....####...",
            "..##...####...##..",
            ".##...######...##.",
            "##....######....##",
            "##....######....##",
            ".##...######...##.",
            "..##...####...##..",
            "...####....####...",
            "......######......",
        ],
        _ => panic!("KeyError: {name:?}"),
    };
    let mut d = String::new();
    for (j, r) in rows.iter().enumerate() {
        for (i, c) in r.chars().enumerate() {
            if c == '#' {
                d.push_str(&format!("M{i} {j}h1v1h-1z"));
            }
        }
    }
    let kolor = match name {
        "dokument" => "#D4213D",
        "kod" => "#B8FF3D",
        _ => "#98162C",
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" shape-rendering="crispEdges"><path fill="{}" d="{}"/></svg>\n"#,
        rows[0].len(),
        rows.len(),
        kolor,
        d
    );
    let p = out.join(format!("{name}.svg"));
    zapisz_tekst_py(&p, &svg)?;
    wypisz_stdout(&format!("{name} {} {}\n", rows[0].len(), rows.len()));
    Ok(())
}

// ------------------------------------------------------------------ cienki styk PIL (site/tools/swiat_model.py)

struct Most {
    dziecko: Child,
    wejscie: ChildStdin,
    wyjscie: BufReader<ChildStdout>,
}

impl Most {
    fn nowy() -> Result<Self, BladSwiat> {
        let helper = znajdz_most().ok_or_else(|| {
            BladSwiat::traceback(
                "FileNotFoundError",
                "brak cienkiego styku site/tools/swiat_model.py (Pillow)",
            )
        })?;
        let mut ostatni: Option<BladSwiat> = None;
        for py in python_kandydaci() {
            match Self::uruchom(&py, &helper) {
                Ok(mut most) => match most.ping() {
                    Ok(()) => return Ok(most),
                    Err(e) => {
                        if ostatni.is_none() {
                            ostatni = Some(e);
                        }
                    }
                },
                Err(e) => {
                    if ostatni.is_none() {
                        ostatni = Some(e);
                    }
                }
            }
        }
        Err(ostatni.unwrap_or_else(|| {
            BladSwiat::traceback("ModuleNotFoundError", "No module named 'PIL'")
        }))
    }

    fn uruchom(python: &OsString, helper: &Path) -> Result<Self, BladSwiat> {
        let mut cmd = Command::new(python);
        cmd.arg("-I")
            .arg("-B")
            .arg(helper)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut dziecko = cmd.spawn().map_err(|e| {
            BladSwiat::traceback("FileNotFoundError", format!("{e}: {}", python.to_string_lossy()))
        })?;
        let wejscie = dziecko
            .stdin
            .take()
            .ok_or_else(|| BladSwiat::traceback("RuntimeError", "styk obrazu: brak stdin"))?;
        let wyjscie = dziecko
            .stdout
            .take()
            .ok_or_else(|| BladSwiat::traceback("RuntimeError", "styk obrazu: brak stdout"))?;
        Ok(Most {
            dziecko,
            wejscie,
            wyjscie: BufReader::new(wyjscie),
        })
    }

    fn wyslij(&mut self, polecenie: &Value) -> Result<(), BladSwiat> {
        let mut linia = serde_json::to_string(polecenie)
            .map_err(|e| BladSwiat::traceback("RuntimeError", e.to_string()))?;
        linia.push('\n');
        self.wejscie
            .write_all(linia.as_bytes())
            .map_err(|e| BladSwiat::traceback("BrokenPipeError", e.to_string()))?;
        self.wejscie
            .flush()
            .map_err(|e| BladSwiat::traceback("BrokenPipeError", e.to_string()))
    }

    fn czytaj_linie(&mut self) -> Result<String, BladSwiat> {
        let mut linia = String::new();
        let n = self
            .wyjscie
            .read_line(&mut linia)
            .map_err(|e| BladSwiat::traceback("OSError", e.to_string()))?;
        if n == 0 {
            return Err(BladSwiat::traceback(
                "RuntimeError",
                "styk obrazu zamknął wyjście",
            ));
        }
        Ok(linia.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn sprawdz_odpowiedz(linia: &str) -> Result<(), BladSwiat> {
        if linia == "ok" {
            return Ok(());
        }
        let mut czesci = linia.splitn(3, '\t');
        let pierwsze = czesci.next().unwrap_or("");
        if pierwsze == "blad" {
            let typ = czesci.next().unwrap_or("RuntimeError");
            let tekst = czesci.next().unwrap_or("");
            return Err(BladSwiat::traceback(typ, tekst));
        }
        Err(BladSwiat::traceback(
            "RuntimeError",
            format!("styk obrazu: {linia}"),
        ))
    }

    fn ping(&mut self) -> Result<(), BladSwiat> {
        self.wyslij(&json!({"op": "stan"}))?;
        let linia = self.czytaj_linie()?;
        Self::sprawdz_odpowiedz(&linia)
    }

    fn robot(&mut self, src: &Path) -> Result<Vec<u8>, BladSwiat> {
        self.wyslij(&json!({"op": "robot", "src": tekst_sciezki(src)}))?;
        let linia = self.czytaj_linie()?;
        Self::sprawdz_odpowiedz(&linia)?;
        let mut dane = vec![0u8; (RW * RH * 4) as usize];
        self.wyjscie
            .read_exact(&mut dane)
            .map_err(|e| BladSwiat::traceback("OSError", e.to_string()))?;
        Ok(dane)
    }

    fn save(&mut self, w: i32, h: i32, px: &[Kolor], dst: &Path) -> Result<(), BladSwiat> {
        let mut linia = serde_json::to_string(&json!({
            "op": "save",
            "w": w,
            "h": h,
            "dst": tekst_sciezki(dst)
        }))
        .map_err(|e| BladSwiat::traceback("RuntimeError", e.to_string()))?;
        linia.push('\n');
        self.wejscie
            .write_all(linia.as_bytes())
            .map_err(|e| BladSwiat::traceback("BrokenPipeError", e.to_string()))?;
        let mut surowe = Vec::with_capacity(px.len() * 4);
        for c in px {
            surowe.extend_from_slice(&c.0);
        }
        self.wejscie
            .write_all(&surowe)
            .map_err(|e| BladSwiat::traceback("BrokenPipeError", e.to_string()))?;
        self.wejscie
            .flush()
            .map_err(|e| BladSwiat::traceback("BrokenPipeError", e.to_string()))?;
        let odp = self.czytaj_linie()?;
        Self::sprawdz_odpowiedz(&odp)
    }
}

impl Drop for Most {
    fn drop(&mut self) {
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
    }
}

fn python_kandydaci() -> Vec<OsString> {
    if let Some(v) = std::env::var_os("JARVO_HERMES_PYTHON").filter(|v| !v.is_empty()) {
        return vec![v];
    }
    let mut wynik = Vec::new();
    for nazwa in ["JARVO_TOOLS_PYTHON"] {
        if let Some(v) = std::env::var_os(nazwa).filter(|v| !v.is_empty())
            && !wynik.iter().any(|x: &OsString| x == &v)
        {
            wynik.push(v);
        }
    }
    for nazwa in ["python3", "python"] {
        let v = OsString::from(nazwa);
        if !wynik.iter().any(|x| x == &v) {
            wynik.push(v);
        }
    }
    wynik
}

fn znajdz_most() -> Option<PathBuf> {
    let wzgledna = ["site", "tools", "swiat_model.py"];
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let mut p = PathBuf::from(repo);
        for czesc in wzgledna {
            p.push(czesc);
        }
        kandydaci.push(p);
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            let mut p = przodek.to_path_buf();
            for czesc in wzgledna {
                p.push(czesc);
            }
            kandydaci.push(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            let mut p = przodek.to_path_buf();
            for czesc in wzgledna {
                p.push(czesc);
            }
            kandydaci.push(p);
        }
    }
    kandydaci.into_iter().find(|p| p.is_file())
}

fn katalog_tools() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo).join("site").join("tools");
        if p.join("swiat.py").is_file() || p.is_dir() {
            return p;
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            let p = przodek.join("site").join("tools");
            if p.join("swiat.py").is_file() {
                return p;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            let p = przodek.join("site").join("tools");
            if p.join("swiat.py").is_file() {
                return p;
            }
        }
    }
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return PathBuf::from(repo).join("site").join("tools");
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("site")
        .join("tools")
}

fn utworz_katalog(p: &Path) -> Result<(), BladSwiat> {
    fs::create_dir_all(p).map_err(|e| blad_systemu(e, p))
}

fn save(a: &Px, name: &str, out: &Path, most: &mut Most) -> Result<(), BladSwiat> {
    let p = out.join(format!("{name}.webp"));
    most.save(a.w, a.h, &a.px, &p)?;
    let size = fs::metadata(&p).map_err(|e| blad_systemu(e, &p))?.len();
    wypisz_stdout(&format!("{name} ({}, {}) {size}\n", a.w, a.h));
    Ok(())
}

fn atlas(out: &Path, most: &mut Most) -> Result<(), BladSwiat> {
    let tools = katalog_tools();
    let robot_png = tools.join("robot-front.png");
    let surowe = most.robot(&robot_png)?;
    let r = robot(&surowe);
    let (head, body, bare) = split(&r);
    let (t, mat) = latarnia();
    let (ink, ex) = rysunek(&mat);
    let (up, gu) = arm([(7.0, 50.0), (19.0, 47.0), (25.0, 27.0)], true);
    let (out_arm, go) = arm([(7.0, 31.0), (18.0, 33.0), (30.0, 26.0)], true);
    let parts = [
        ("head", head.crop(0, 0, 56, 43)),
        ("body", body.crop(0, 43, 56, 91)),
        ("bare", bare.crop(0, 43, 56, 91)),
        ("up", up),
        ("out", out_arm),
        ("tower", t),
        ("ink", ink),
        ("extra", ex),
    ];
    let total_w: i32 = parts.iter().map(|(_, p)| p.w).sum();
    let max_h: i32 = parts.iter().map(|(_, p)| p.h).max().unwrap_or(0);
    let mut im = Px::new(total_w, max_h, None);
    let mut x = 0;
    let mut pos = Map::new();
    for (nazwa, p) in &parts {
        im.paste_replace(p, x, 0);
        pos.insert(
            (*nazwa).to_owned(),
            json!([x, 0, p.w, p.h]),
        );
        x += p.w;
    }
    save(&im, "atlas", out, most)?;
    wypisz_stdout(&format!(
        "{} dłoń w górze ({}, {}) dłoń w bok ({}, {})\n",
        dumps(&Value::Object(pos), false, false, None),
        gu.0,
        gu.1,
        go.0,
        go.1
    ));
    Ok(())
}

fn glowny() -> Result<(), BladSwiat> {
    let tools = katalog_tools();
    let out = tools.join("..").join("assets");
    let mut most = Most::nowy()?;
    utworz_katalog(&out)?;
    let mut rng = PyRandom::new(7);
    save(&hero(&mut rng), "dach-tlo", &out, &mut most)?;
    save(&dach(&mut rng), "dach-przod", &out, &mut most)?;
    let (mut a, b) = term(&mut rng);
    save(&a, "terminal-tlo", &out, &mut most)?;
    save(&b, "terminal-przod", &out, &mut most)?;
    term_tel(&mut a);
    save(&a, "terminal-tlo-tel", &out, &mut most)?;
    let (a, b) = plan();
    save(&a, "plan-tlo", &out, &mut most)?;
    save(&b, "plan-przod", &out, &mut most)?;
    let (a, b) = build(&mut rng);
    save(&a, "build-tlo", &out, &mut most)?;
    save(&b, "build-przod", &out, &mut most)?;
    let (a, b) = review();
    save(&a, "review-tlo", &out, &mut most)?;
    save(&b, "review-przod", &out, &mut most)?;
    save(&cien(), "cien", &out, &mut most)?;
    save(&sea(&mut rng), "morze-tlo", &out, &mut most)?;
    save(&skala(&mut rng), "morze-przod", &out, &mut most)?;
    for (word, color) in [
        ("PLAN", "#0E121A"),
        ("BUILD", "#F2F1E8"),
        ("REVIEW", "#0E121A"),
    ] {
        let szerokosc = napis(word, color, &out)?;
        wypisz_stdout(&format!("{word} {szerokosc}\n"));
    }
    for nazwa in ["dokument", "kod", "oko"] {
        ikona(nazwa, &out)?;
    }
    atlas(&out, &mut most)?;
    Ok(())
}

/// Uruchamia `swiat.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(_argv: &[String]) -> i32 {
    match glowny() {
        Ok(()) => 0,
        Err(BladSwiat::Traceback { typ, tekst }) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
            1
        }
    }
}
